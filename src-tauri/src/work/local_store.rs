use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use rand::RngCore;
use rusqlite::types::ToSql;
use rusqlite::{named_params, params, Connection, OptionalExtension, Row};
use serde_json::Value;

use super::now_iso;
use super::types::{
    ClusterRow, IntegrationConnection, PurgeCounts, SaveIntegrationConnectionArgs, SyncState,
    VectorHit, WorkItem, WorkRelation, WorkSearchArgs, WorkSearchResult,
};

const DEFAULT_LIMIT: f64 = 80.0;
const SCHEMA_VERSION: i64 = 9;
pub const VECTOR_DIM: usize = 384;

const SCHEMA_V1: &str = r#"
  CREATE TABLE IF NOT EXISTS connections (
    id TEXT PRIMARY KEY,
    source TEXT NOT NULL UNIQUE,
    label TEXT NOT NULL,
    base_url TEXT,
    cloud_id TEXT,
    tenant_id TEXT,
    account_hint TEXT,
    has_secret INTEGER NOT NULL DEFAULT 0,
    secret_ciphertext BLOB,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
  );

  CREATE TABLE IF NOT EXISTS sync_states (
    source TEXT PRIMARY KEY,
    last_sync_at TEXT,
    cursor TEXT,
    status TEXT NOT NULL,
    message TEXT,
    progress_current INTEGER,
    progress_total INTEGER,
    updated_at TEXT NOT NULL
  );

  CREATE TABLE IF NOT EXISTS work_items (
    id TEXT PRIMARY KEY,
    source TEXT NOT NULL,
    type TEXT NOT NULL,
    title TEXT NOT NULL,
    summary TEXT NOT NULL,
    content TEXT NOT NULL,
    url TEXT,
    author TEXT,
    external_id TEXT NOT NULL,
    updated_at TEXT,
    created_at TEXT NOT NULL,
    metadata_json TEXT NOT NULL
  );
  CREATE INDEX IF NOT EXISTS idx_work_items_source ON work_items(source);
  CREATE INDEX IF NOT EXISTS idx_work_items_updated_at ON work_items(updated_at);
  CREATE INDEX IF NOT EXISTS idx_work_items_external_id ON work_items(external_id);

  CREATE VIRTUAL TABLE IF NOT EXISTS work_items_fts USING fts5(
    title,
    summary,
    content,
    author,
    content='work_items',
    content_rowid='rowid'
  );

  CREATE TRIGGER IF NOT EXISTS work_items_ai AFTER INSERT ON work_items BEGIN
    INSERT INTO work_items_fts(rowid, title, summary, content, author)
    VALUES (new.rowid, new.title, new.summary, new.content, COALESCE(new.author, ''));
  END;
  CREATE TRIGGER IF NOT EXISTS work_items_ad AFTER DELETE ON work_items BEGIN
    INSERT INTO work_items_fts(work_items_fts, rowid, title, summary, content, author)
    VALUES ('delete', old.rowid, old.title, old.summary, old.content, COALESCE(old.author, ''));
  END;
  CREATE TRIGGER IF NOT EXISTS work_items_au AFTER UPDATE ON work_items BEGIN
    INSERT INTO work_items_fts(work_items_fts, rowid, title, summary, content, author)
    VALUES ('delete', old.rowid, old.title, old.summary, old.content, COALESCE(old.author, ''));
    INSERT INTO work_items_fts(rowid, title, summary, content, author)
    VALUES (new.rowid, new.title, new.summary, new.content, COALESCE(new.author, ''));
  END;

  CREATE TABLE IF NOT EXISTS work_relations (
    id TEXT PRIMARY KEY,
    from_item_id TEXT NOT NULL,
    to_item_id TEXT NOT NULL,
    type TEXT NOT NULL,
    status TEXT NOT NULL,
    reason TEXT NOT NULL,
    confidence REAL NOT NULL,
    created_at TEXT NOT NULL,
    UNIQUE (from_item_id, to_item_id, type, reason)
  );
  CREATE INDEX IF NOT EXISTS idx_work_relations_from ON work_relations(from_item_id);
  CREATE INDEX IF NOT EXISTS idx_work_relations_to ON work_relations(to_item_id);
"#;

const SCHEMA_V2: &str = r#"
  ALTER TABLE connections ADD COLUMN client_id TEXT;
  ALTER TABLE connections ADD COLUMN has_oauth INTEGER NOT NULL DEFAULT 0;
"#;

// sqlite-vec (vec0) is not available from Rust here, so work_vectors is a
// plain rowid → f32-LE blob table searched by brute force (see knn()).
const SCHEMA_V3: &str = r#"
  CREATE TABLE IF NOT EXISTS work_vector_keys (
    vec_id INTEGER PRIMARY KEY AUTOINCREMENT,
    item_id TEXT UNIQUE NOT NULL,
    embed_model TEXT NOT NULL,
    embed_hash TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    FOREIGN KEY (item_id) REFERENCES work_items(id) ON DELETE CASCADE
  );
  CREATE TABLE IF NOT EXISTS work_vectors (
    vec_id INTEGER PRIMARY KEY,
    embedding BLOB NOT NULL
  );
"#;

const SCHEMA_V4: &str = r#"
  CREATE TABLE IF NOT EXISTS work_clusters (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    label TEXT,
    summary TEXT,
    item_count INTEGER NOT NULL DEFAULT 0,
    updated_at TEXT NOT NULL
  );
  CREATE TABLE IF NOT EXISTS work_item_clusters (
    item_id TEXT PRIMARY KEY,
    cluster_id INTEGER NOT NULL,
    distance REAL,
    FOREIGN KEY (item_id) REFERENCES work_items(id) ON DELETE CASCADE,
    FOREIGN KEY (cluster_id) REFERENCES work_clusters(id) ON DELETE CASCADE
  );
  CREATE INDEX IF NOT EXISTS idx_work_item_clusters_cluster ON work_item_clusters(cluster_id);
"#;

const SCHEMA_RESET_VECTORS: &str = r#"
  DROP TABLE IF EXISTS work_vectors;
  DELETE FROM work_vector_keys;
  DELETE FROM work_item_clusters;
  DELETE FROM work_clusters;
  CREATE TABLE work_vectors (
    vec_id INTEGER PRIMARY KEY,
    embedding BLOB NOT NULL
  );
"#;

const SCHEMA_V8: &str = r#"
  ALTER TABLE connections ADD COLUMN selected_spaces_json TEXT;
"#;

const SCHEMA_V9: &str = r#"
  ALTER TABLE work_clusters ADD COLUMN label_source TEXT NOT NULL DEFAULT 'local';
  ALTER TABLE work_clusters ADD COLUMN signature TEXT;
"#;

const MIGRATIONS: [&str; 9] = [
    SCHEMA_V1,
    SCHEMA_V2,
    SCHEMA_V3,
    SCHEMA_V4,
    SCHEMA_RESET_VECTORS,
    SCHEMA_RESET_VECTORS,
    SCHEMA_RESET_VECTORS,
    SCHEMA_V8,
    SCHEMA_V9,
];

const ITEM_COLS: &str = "id, source, type, title, summary, content, url, author, external_id, updated_at, created_at, metadata_json";
const ITEM_COLS_I: &str = "i.id, i.source, i.type, i.title, i.summary, i.content, i.url, i.author, i.external_id, i.updated_at, i.created_at, i.metadata_json";
const RELATION_COLS: &str =
    "id, from_item_id, to_item_id, type, status, reason, confidence, created_at";
const CONNECTION_COLS: &str = "id, source, label, base_url, cloud_id, tenant_id, client_id, account_hint, has_secret, has_oauth, secret_ciphertext, selected_spaces_json, created_at, updated_at";
const SYNC_COLS: &str =
    "source, last_sync_at, cursor, status, message, progress_current, progress_total";

const SECRET_MAGIC: &[u8] = b"dt1";

#[derive(Debug, Clone)]
struct ConnectionRow {
    id: String,
    source: String,
    label: String,
    base_url: Option<String>,
    cloud_id: Option<String>,
    tenant_id: Option<String>,
    client_id: Option<String>,
    account_hint: Option<String>,
    has_secret: i64,
    has_oauth: i64,
    secret_ciphertext: Option<Vec<u8>>,
    selected_spaces_json: Option<String>,
    created_at: String,
    updated_at: String,
}

#[derive(Debug, Clone)]
pub struct NewCluster {
    pub label: Option<String>,
    pub label_source: String,
    pub signature: Option<String>,
    pub item_ids: Vec<String>,
}

fn empty_sync_state(source: &str) -> SyncState {
    SyncState {
        source: source.to_string(),
        last_sync_at: None,
        cursor: None,
        status: "idle".to_string(),
        message: None,
        progress_current: None,
        progress_total: None,
    }
}

fn parse_space_keys(json: Option<&str>) -> Vec<String> {
    let Some(json) = json.filter(|s| !s.is_empty()) else {
        return Vec::new();
    };
    match serde_json::from_str::<Value>(json) {
        Ok(Value::Array(values)) => values
            .into_iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect(),
        _ => Vec::new(),
    }
}

fn row_to_connection(row: &ConnectionRow) -> IntegrationConnection {
    IntegrationConnection {
        id: row.id.clone(),
        source: row.source.clone(),
        label: row.label.clone(),
        base_url: row.base_url.clone(),
        cloud_id: row.cloud_id.clone(),
        tenant_id: row.tenant_id.clone(),
        client_id: row.client_id.clone(),
        account_hint: row.account_hint.clone(),
        has_secret: row.has_secret == 1,
        has_oauth: row.has_oauth == 1,
        selected_space_keys: parse_space_keys(row.selected_spaces_json.as_deref()),
        created_at: row.created_at.clone(),
        updated_at: row.updated_at.clone(),
    }
}

fn read_connection(row: &Row) -> rusqlite::Result<ConnectionRow> {
    Ok(ConnectionRow {
        id: row.get(0)?,
        source: row.get(1)?,
        label: row.get(2)?,
        base_url: row.get(3)?,
        cloud_id: row.get(4)?,
        tenant_id: row.get(5)?,
        client_id: row.get(6)?,
        account_hint: row.get(7)?,
        has_secret: row.get(8)?,
        has_oauth: row.get(9)?,
        secret_ciphertext: row.get(10)?,
        selected_spaces_json: row.get(11)?,
        created_at: row.get(12)?,
        updated_at: row.get(13)?,
    })
}

fn read_sync_state(row: &Row) -> rusqlite::Result<SyncState> {
    Ok(SyncState {
        source: row.get(0)?,
        last_sync_at: row.get(1)?,
        cursor: row.get(2)?,
        status: row.get(3)?,
        message: row.get(4)?,
        progress_current: row.get(5)?,
        progress_total: row.get(6)?,
    })
}

fn read_item(row: &Row) -> rusqlite::Result<WorkItem> {
    let metadata_json: String = row.get(11)?;
    Ok(WorkItem {
        id: row.get(0)?,
        source: row.get(1)?,
        item_type: row.get(2)?,
        title: row.get(3)?,
        summary: row.get(4)?,
        content: row.get(5)?,
        url: row.get(6)?,
        author: row.get(7)?,
        external_id: row.get(8)?,
        updated_at: row.get(9)?,
        created_at: row.get(10)?,
        metadata: serde_json::from_str(&metadata_json).unwrap_or(Value::Null),
    })
}

fn read_relation(row: &Row) -> rusqlite::Result<WorkRelation> {
    Ok(WorkRelation {
        id: row.get(0)?,
        from_item_id: row.get(1)?,
        to_item_id: row.get(2)?,
        relation_type: row.get(3)?,
        status: row.get(4)?,
        reason: row.get(5)?,
        confidence: row.get(6)?,
        created_at: row.get(7)?,
    })
}

pub fn fts_query_for(value: &str) -> String {
    let tokens: Vec<String> = value
        .split_whitespace()
        .map(|t| t.replace(['"', '\''], ""))
        .filter(|t| t.encode_utf16().count() >= 2)
        .collect();
    tokens
        .iter()
        .map(|t| format!("\"{t}\"*"))
        .collect::<Vec<_>>()
        .join(" AND ")
}

fn vec_to_blob(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn blob_to_vec(b: &[u8]) -> Vec<f32> {
    b.chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect()
}

fn l2_distance(a: &[f32], b: &[f32]) -> f64 {
    a.iter()
        .zip(b)
        .map(|(x, y)| (x - y) * (x - y))
        .sum::<f32>()
        .sqrt() as f64
}

// Brute-force KNN with vec0's default L2 metric; fine at Work-item scale.
pub fn knn(all: &[(String, Vec<f32>)], query: &[f32], k: usize) -> Vec<VectorHit> {
    let mut hits: Vec<VectorHit> = all
        .iter()
        .filter(|(_, v)| v.len() == query.len())
        .map(|(id, v)| VectorHit {
            item_id: id.clone(),
            distance: l2_distance(query, v),
        })
        .collect();
    hits.sort_by(|a, b| a.distance.total_cmp(&b.distance));
    hits.truncate(k);
    hits
}

fn placeholders(n: usize) -> String {
    vec!["?"; n].join(",")
}

fn count(conn: &Connection, sql: &str, p: &[&dyn ToSql]) -> rusqlite::Result<i64> {
    conn.query_row(sql, p, |r| r.get(0))
}

pub struct WorkLocalStore {
    dir_path: PathBuf,
    db_path: PathBuf,
    conn: Mutex<Option<Connection>>,
}

impl WorkLocalStore {
    pub fn new(base_path: &Path) -> Self {
        let dir_path = base_path.join("work-integrations");
        let db_path = dir_path.join("work.db");
        Self {
            dir_path,
            db_path,
            conn: Mutex::new(None),
        }
    }

    pub fn init(&self) -> Result<(), String> {
        let mut guard = self.lock();
        if guard.is_some() {
            return Ok(());
        }
        std::fs::create_dir_all(&self.dir_path).map_err(|e| e.to_string())?;
        let conn = Connection::open(&self.db_path).map_err(|e| e.to_string())?;
        conn.pragma_update(None, "journal_mode", "WAL")
            .map_err(|e| e.to_string())?;
        conn.pragma_update(None, "foreign_keys", "ON")
            .map_err(|e| e.to_string())?;
        run_migrations(&conn)?;
        *guard = Some(conn);
        Ok(())
    }

    pub fn close(&self) {
        *self.lock() = None;
    }

    pub fn get_schema(&self) -> String {
        SCHEMA_V1.to_string()
    }

    fn lock(&self) -> MutexGuard<'_, Option<Connection>> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn with<T>(&self, f: impl FnOnce(&mut Connection) -> rusqlite::Result<T>) -> Result<T, String> {
        let mut guard = self.lock();
        let conn = guard
            .as_mut()
            .ok_or_else(|| "work store is not initialized".to_string())?;
        f(conn).map_err(|e| e.to_string())
    }

    fn connection_row(conn: &Connection, source: &str) -> rusqlite::Result<Option<ConnectionRow>> {
        conn.query_row(
            &format!("SELECT {CONNECTION_COLS} FROM connections WHERE source = ?"),
            [source],
            read_connection,
        )
        .optional()
    }

    pub fn list_connections(&self) -> Result<Vec<IntegrationConnection>, String> {
        self.with(|conn| {
            let mut stmt = conn.prepare(&format!(
                "SELECT {CONNECTION_COLS} FROM connections ORDER BY source"
            ))?;
            let rows = stmt.query_map([], read_connection)?;
            rows.map(|r| r.map(|row| row_to_connection(&row))).collect()
        })
    }

    pub fn find_connection(&self, source: &str) -> Result<Option<IntegrationConnection>, String> {
        Ok(self
            .list_connections()?
            .into_iter()
            .find(|c| c.source == source))
    }

    pub fn save_connection(
        &self,
        args: &SaveIntegrationConnectionArgs,
    ) -> Result<IntegrationConnection, String> {
        let trimmed = |v: &Option<String>| {
            v.as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        };
        let token = args
            .access_token
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_string);
        let new_ciphertext = token.map(|t| self.encrypt_secret(&t));
        self.with(|conn| {
            let timestamp = now_iso();
            let existing = Self::connection_row(conn, &args.source)?;
            let id = existing
                .as_ref()
                .map(|e| e.id.clone())
                .unwrap_or_else(|| format!("{}-{}", args.source, uuid::Uuid::new_v4()));
            let label = match args.label.trim() {
                "" => args.source.clone(),
                l => l.to_string(),
            };
            let base_url = trimmed(&args.base_url);
            let cloud_id = trimmed(&args.cloud_id);
            let tenant_id = trimmed(&args.tenant_id);
            let client_id = trimmed(&args.client_id);
            let account_hint = trimmed(&args.account_hint);

            let mut secret = existing.as_ref().and_then(|e| e.secret_ciphertext.clone());
            let mut has_secret = existing.as_ref().map(|e| e.has_secret).unwrap_or(0) == 1;
            if let Some(ct) = new_ciphertext {
                secret = Some(ct);
                has_secret = true;
            }
            let has_oauth = existing.as_ref().map(|e| e.has_oauth).unwrap_or(0) == 1;
            let selected = existing.as_ref().and_then(|e| e.selected_spaces_json.clone());
            let created_at = existing
                .as_ref()
                .map(|e| e.created_at.clone())
                .unwrap_or_else(|| timestamp.clone());

            conn.execute(
                "INSERT INTO connections
                   (id, source, label, base_url, cloud_id, tenant_id, client_id, account_hint, has_secret, has_oauth, secret_ciphertext, selected_spaces_json, created_at, updated_at)
                 VALUES
                   (@id, @source, @label, @base_url, @cloud_id, @tenant_id, @client_id, @account_hint, @has_secret, @has_oauth, @secret_ciphertext, @selected_spaces_json, @created_at, @updated_at)
                 ON CONFLICT(source) DO UPDATE SET
                   label = excluded.label,
                   base_url = excluded.base_url,
                   cloud_id = excluded.cloud_id,
                   tenant_id = excluded.tenant_id,
                   client_id = excluded.client_id,
                   account_hint = excluded.account_hint,
                   has_secret = excluded.has_secret,
                   secret_ciphertext = excluded.secret_ciphertext,
                   updated_at = excluded.updated_at",
                named_params! {
                    "@id": id,
                    "@source": args.source,
                    "@label": label,
                    "@base_url": base_url,
                    "@cloud_id": cloud_id,
                    "@tenant_id": tenant_id,
                    "@client_id": client_id,
                    "@account_hint": account_hint,
                    "@has_secret": has_secret as i64,
                    "@has_oauth": has_oauth as i64,
                    "@secret_ciphertext": secret,
                    "@selected_spaces_json": selected,
                    "@created_at": created_at,
                    "@updated_at": timestamp,
                },
            )?;

            Ok(IntegrationConnection {
                id,
                source: args.source.clone(),
                label,
                base_url,
                cloud_id,
                tenant_id,
                client_id,
                account_hint,
                has_secret,
                has_oauth,
                selected_space_keys: parse_space_keys(selected.as_deref()),
                created_at,
                updated_at: timestamp,
            })
        })
    }

    pub fn set_space_filter(
        &self,
        source: &str,
        space_keys: &[String],
    ) -> Result<IntegrationConnection, String> {
        let existing = self.with(|conn| Self::connection_row(conn, source))?;
        let Some(mut existing) = existing else {
            return Err(format!("{source} connection is not configured"));
        };
        let mut seen = HashSet::new();
        let cleaned: Vec<String> = space_keys
            .iter()
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty() && seen.insert(k.clone()))
            .collect();
        let json = if cleaned.is_empty() {
            None
        } else {
            Some(serde_json::to_string(&cleaned).map_err(|e| e.to_string())?)
        };
        let timestamp = now_iso();
        self.with(|conn| {
            conn.execute(
                "UPDATE connections SET selected_spaces_json = ?, updated_at = ? WHERE source = ?",
                params![json, timestamp, source],
            )
        })?;
        existing.selected_spaces_json = json;
        existing.updated_at = timestamp;
        Ok(row_to_connection(&existing))
    }

    pub fn delete_connection(&self, source: &str) -> Result<(), String> {
        self.with(|conn| {
            let tx = conn.transaction()?;
            tx.execute("DELETE FROM connections WHERE source = ?", [source])?;
            tx.execute("DELETE FROM sync_states WHERE source = ?", [source])?;
            let removed: Vec<String> = {
                let mut stmt =
                    tx.prepare("DELETE FROM work_items WHERE source = ? RETURNING id")?;
                let rows = stmt.query_map([source], |r| r.get(0))?;
                rows.collect::<rusqlite::Result<_>>()?
            };
            for id in removed {
                tx.execute(
                    "DELETE FROM work_relations WHERE from_item_id = ? OR to_item_id = ?",
                    params![id, id],
                )?;
            }
            tx.commit()
        })
    }

    pub fn purge_all_data(&self) -> Result<PurgeCounts, String> {
        self.with(|conn| {
            let tx = conn.transaction()?;
            let relations = count(&tx, "SELECT COUNT(*) AS n FROM work_relations", &[])?;
            let items = count(&tx, "SELECT COUNT(*) AS n FROM work_items", &[])?;
            let vectors = count(&tx, "SELECT COUNT(*) AS n FROM work_vector_keys", &[])?;
            let clusters = count(&tx, "SELECT COUNT(*) AS n FROM work_clusters", &[])?;
            tx.execute_batch(
                "DELETE FROM work_relations;
                 DELETE FROM work_item_clusters;
                 DELETE FROM work_clusters;
                 DELETE FROM work_vectors;
                 DELETE FROM work_vector_keys;
                 DELETE FROM work_items;",
            )?;
            tx.execute(
                "UPDATE sync_states
                 SET last_sync_at = NULL,
                     cursor = NULL,
                     status = 'idle',
                     message = NULL,
                     progress_current = NULL,
                     progress_total = NULL,
                     updated_at = ?",
                [now_iso()],
            )?;
            tx.commit()?;
            Ok(PurgeCounts {
                items,
                relations,
                vectors,
                clusters,
            })
        })
    }

    pub fn purge_source_data(&self, source: &str) -> Result<PurgeCounts, String> {
        self.with(|conn| {
            let tx = conn.transaction()?;
            let items = count(
                &tx,
                "SELECT COUNT(*) AS n FROM work_items WHERE source = ?",
                &[&source],
            )?;
            let relations = tx.execute(
                "DELETE FROM work_relations
                 WHERE from_item_id IN (SELECT id FROM work_items WHERE source = ?)
                    OR to_item_id IN (SELECT id FROM work_items WHERE source = ?)",
                params![source, source],
            )? as i64;
            let vectors = count(
                &tx,
                "SELECT COUNT(*) FROM work_vector_keys
                 WHERE item_id IN (SELECT id FROM work_items WHERE source = ?)",
                &[&source],
            )?;
            tx.execute(
                "DELETE FROM work_vectors WHERE vec_id IN (
                   SELECT vec_id FROM work_vector_keys
                   WHERE item_id IN (SELECT id FROM work_items WHERE source = ?))",
                [source],
            )?;
            tx.execute(
                "DELETE FROM work_vector_keys
                 WHERE item_id IN (SELECT id FROM work_items WHERE source = ?)",
                [source],
            )?;
            tx.execute(
                "DELETE FROM work_item_clusters
                 WHERE item_id IN (SELECT id FROM work_items WHERE source = ?)",
                [source],
            )?;
            let clusters = tx.execute(
                "DELETE FROM work_clusters WHERE id NOT IN (SELECT cluster_id FROM work_item_clusters)",
                [],
            )? as i64;
            tx.execute(
                "UPDATE work_clusters
                 SET item_count = (
                   SELECT COUNT(*) FROM work_item_clusters c WHERE c.cluster_id = work_clusters.id
                 )",
                [],
            )?;
            tx.execute("DELETE FROM work_items WHERE source = ?", [source])?;
            tx.execute(
                "UPDATE sync_states
                 SET last_sync_at = NULL,
                     cursor = NULL,
                     status = 'idle',
                     message = NULL,
                     progress_current = NULL,
                     progress_total = NULL,
                     updated_at = ?
                 WHERE source = ?",
                params![now_iso(), source],
            )?;
            tx.commit()?;
            Ok(PurgeCounts {
                items,
                relations,
                vectors,
                clusters,
            })
        })
    }

    // Electron used safeStorage (Keychain-held key). No keychain crate is
    // available, so tokens are AES-256-GCM sealed with a 0600 key file that
    // lives next to work.db; if the key can't be created, fall back to plain
    // UTF-8 exactly like safeStorage.isEncryptionAvailable() === false.
    fn secret_key(&self) -> Option<[u8; 32]> {
        let path = self.dir_path.join("secret.key");
        if let Ok(bytes) = std::fs::read(&path) {
            return <[u8; 32]>::try_from(bytes.as_slice()).ok();
        }
        let mut key = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut key);
        write_private(&path, &key).ok()?;
        Some(key)
    }

    fn encrypt_secret(&self, token: &str) -> Vec<u8> {
        let Some(key) = self.secret_key() else {
            return token.as_bytes().to_vec();
        };
        let cipher = Aes256Gcm::new_from_slice(&key).expect("32-byte key");
        let mut nonce = [0u8; 12];
        rand::thread_rng().fill_bytes(&mut nonce);
        match cipher.encrypt(Nonce::from_slice(&nonce), token.as_bytes()) {
            Ok(ct) => [SECRET_MAGIC, &nonce, &ct].concat(),
            Err(_) => token.as_bytes().to_vec(),
        }
    }

    fn decrypt_secret(&self, blob: &[u8]) -> String {
        let plain = || String::from_utf8_lossy(blob).into_owned();
        let Some(rest) = blob.strip_prefix(SECRET_MAGIC).filter(|r| r.len() > 12) else {
            return plain();
        };
        let Some(key) = self.secret_key() else {
            return plain();
        };
        let cipher = Aes256Gcm::new_from_slice(&key).expect("32-byte key");
        match cipher.decrypt(Nonce::from_slice(&rest[..12]), &rest[12..]) {
            Ok(pt) => String::from_utf8_lossy(&pt).into_owned(),
            Err(_) => plain(),
        }
    }

    pub fn get_secret(&self, connection_id: &str) -> Result<Option<String>, String> {
        let blob: Option<Option<Vec<u8>>> = self.with(|conn| {
            conn.query_row(
                "SELECT secret_ciphertext FROM connections WHERE id = ?",
                [connection_id],
                |r| r.get(0),
            )
            .optional()
        })?;
        Ok(blob
            .flatten()
            .filter(|b| !b.is_empty())
            .map(|b| self.decrypt_secret(&b)))
    }

    pub fn upsert_items(&self, source: &str, items: &[WorkItem]) -> Result<usize, String> {
        if items.is_empty() {
            return Ok(0);
        }
        self.with(|conn| {
            let existing: HashSet<String> = {
                let mut stmt = conn.prepare("SELECT id FROM work_items WHERE source = ?")?;
                let rows = stmt.query_map([source], |r| r.get(0))?;
                rows.collect::<rusqlite::Result<_>>()?
            };
            let tx = conn.transaction()?;
            let mut imported = 0;
            {
                let mut stmt = tx.prepare(
                    "INSERT INTO work_items
                       (id, source, type, title, summary, content, url, author, external_id, updated_at, created_at, metadata_json)
                     VALUES
                       (@id, @source, @type, @title, @summary, @content, @url, @author, @external_id, @updated_at, @created_at, @metadata_json)
                     ON CONFLICT(id) DO UPDATE SET
                       source = excluded.source,
                       type = excluded.type,
                       title = excluded.title,
                       summary = excluded.summary,
                       content = excluded.content,
                       url = excluded.url,
                       author = excluded.author,
                       external_id = excluded.external_id,
                       updated_at = excluded.updated_at,
                       metadata_json = excluded.metadata_json",
                )?;
                for item in items {
                    if !existing.contains(&item.id) {
                        imported += 1;
                    }
                    let metadata = if item.metadata.is_null() {
                        "{}".to_string()
                    } else {
                        item.metadata.to_string()
                    };
                    stmt.execute(named_params! {
                        "@id": item.id,
                        "@source": item.source,
                        "@type": item.item_type,
                        "@title": item.title,
                        "@summary": item.summary,
                        "@content": item.content,
                        "@url": item.url,
                        "@author": item.author,
                        "@external_id": item.external_id,
                        "@updated_at": item.updated_at,
                        "@created_at": item.created_at,
                        "@metadata_json": metadata,
                    })?;
                }
            }
            tx.commit()?;
            Ok(imported)
        })
    }

    pub fn upsert_relations(&self, relations: &[WorkRelation]) -> Result<usize, String> {
        if relations.is_empty() {
            return Ok(0);
        }
        self.with(|conn| {
            let tx = conn.transaction()?;
            let mut imported = 0;
            {
                let mut stmt = tx.prepare(
                    "INSERT INTO work_relations
                       (id, from_item_id, to_item_id, type, status, reason, confidence, created_at)
                     VALUES
                       (@id, @from_item_id, @to_item_id, @type, @status, @reason, @confidence, @created_at)
                     ON CONFLICT(from_item_id, to_item_id, type, reason) DO UPDATE SET
                       confidence = excluded.confidence,
                       status = excluded.status",
                )?;
                for r in relations {
                    let changes = stmt.execute(named_params! {
                        "@id": r.id,
                        "@from_item_id": r.from_item_id,
                        "@to_item_id": r.to_item_id,
                        "@type": r.relation_type,
                        "@status": r.status,
                        "@reason": r.reason,
                        "@confidence": r.confidence,
                        "@created_at": r.created_at,
                    })?;
                    if changes > 0 {
                        imported += 1;
                    }
                }
            }
            tx.commit()?;
            Ok(imported)
        })
    }

    // cursor: None keeps the stored cursor (JS `undefined`), Some(x) sets it.
    pub fn update_sync_state(
        &self,
        source: &str,
        status: &str,
        message: Option<&str>,
        cursor: Option<Option<&str>>,
        progress: Option<(Option<i64>, Option<i64>)>,
    ) -> Result<(), String> {
        self.with(|conn| {
            let existing = conn
                .query_row(
                    &format!("SELECT {SYNC_COLS} FROM sync_states WHERE source = ?"),
                    [source],
                    read_sync_state,
                )
                .optional()?;
            let last_sync_at = if matches!(status, "ok" | "error" | "needs_config") {
                Some(now_iso())
            } else {
                existing.as_ref().and_then(|e| e.last_sync_at.clone())
            };
            let next_cursor = match cursor {
                None => existing.as_ref().and_then(|e| e.cursor.clone()),
                Some(c) => c.map(str::to_string),
            };
            let (current, total) = progress.unwrap_or((None, None));
            conn.execute(
                "INSERT INTO sync_states
                   (source, last_sync_at, cursor, status, message, progress_current, progress_total, updated_at)
                 VALUES
                   (@source, @last_sync_at, @cursor, @status, @message, @progress_current, @progress_total, @updated_at)
                 ON CONFLICT(source) DO UPDATE SET
                   last_sync_at = excluded.last_sync_at,
                   cursor = excluded.cursor,
                   status = excluded.status,
                   message = excluded.message,
                   progress_current = excluded.progress_current,
                   progress_total = excluded.progress_total,
                   updated_at = excluded.updated_at",
                named_params! {
                    "@source": source,
                    "@last_sync_at": last_sync_at,
                    "@cursor": next_cursor,
                    "@status": status,
                    "@message": message,
                    "@progress_current": current,
                    "@progress_total": total,
                    "@updated_at": now_iso(),
                },
            )?;
            Ok(())
        })
    }

    pub fn get_sync_state(&self, source: &str) -> Result<SyncState, String> {
        let row = self.with(|conn| {
            conn.query_row(
                &format!("SELECT {SYNC_COLS} FROM sync_states WHERE source = ?"),
                [source],
                read_sync_state,
            )
            .optional()
        })?;
        Ok(row.unwrap_or_else(|| empty_sync_state(source)))
    }

    pub fn list_sync_states(&self) -> Result<Vec<SyncState>, String> {
        self.with(|conn| {
            let mut stmt = conn.prepare(&format!("SELECT {SYNC_COLS} FROM sync_states"))?;
            let rows = stmt.query_map([], read_sync_state)?;
            rows.collect()
        })
    }

    pub fn search(&self, args: &WorkSearchArgs) -> Result<WorkSearchResult, String> {
        let limit = args.limit.unwrap_or(DEFAULT_LIMIT).min(250.0).max(1.0) as i64;
        let fts = fts_query_for(args.query.as_deref().unwrap_or(""));
        let source = args.source.clone().filter(|s| s != "all");
        let item_type = args.item_type.clone().filter(|t| t != "all");

        let mut conditions = Vec::new();
        let mut params: Vec<(&str, &dyn ToSql)> = vec![("@limit", &limit)];
        if !fts.is_empty() {
            conditions.push(
                "rowid IN (SELECT rowid FROM work_items_fts WHERE work_items_fts MATCH @fts)",
            );
            params.push(("@fts", &fts));
        }
        if let Some(s) = &source {
            conditions.push("source = @source");
            params.push(("@source", s));
        }
        if let Some(t) = &item_type {
            conditions.push("type = @type");
            params.push(("@type", t));
        }
        let where_clause = if conditions.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", conditions.join(" AND "))
        };
        let sql = format!(
            "SELECT {ITEM_COLS} FROM work_items
             {where_clause}
             ORDER BY COALESCE(updated_at, created_at) DESC
             LIMIT @limit"
        );
        let items: Vec<WorkItem> = self.with(|conn| {
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params.as_slice(), read_item)?;
            rows.collect()
        })?;
        let ids: Vec<String> = items.iter().map(|i| i.id.clone()).collect();
        let relations = self.get_relations_for_items(&ids)?;
        let total_items =
            self.with(|conn| count(conn, "SELECT COUNT(*) as c FROM work_items", &[]))?;
        Ok(WorkSearchResult {
            items,
            relations,
            sync_states: self.list_sync_states()?,
            total_items,
        })
    }

    pub fn get_all_items(&self) -> Result<Vec<WorkItem>, String> {
        self.with(|conn| {
            let mut stmt = conn.prepare_cached(&format!(
                "SELECT {ITEM_COLS} FROM work_items ORDER BY COALESCE(updated_at, created_at) DESC"
            ))?;
            let rows = stmt.query_map([], read_item)?;
            rows.collect()
        })
    }

    pub fn get_relations_for_items(
        &self,
        item_ids: &[String],
    ) -> Result<Vec<WorkRelation>, String> {
        if item_ids.is_empty() {
            return Ok(Vec::new());
        }
        let p = placeholders(item_ids.len());
        let sql = format!(
            "SELECT {RELATION_COLS} FROM work_relations
             WHERE from_item_id IN ({p}) OR to_item_id IN ({p})"
        );
        self.with(|conn| {
            let mut stmt = conn.prepare(&sql)?;
            let args = item_ids.iter().chain(item_ids.iter());
            let rows = stmt.query_map(rusqlite::params_from_iter(args), read_relation)?;
            rows.collect()
        })
    }

    pub fn get_embedding_meta(&self) -> Result<HashMap<String, (String, String)>, String> {
        self.with(|conn| {
            let mut stmt =
                conn.prepare("SELECT item_id, embed_model, embed_hash FROM work_vector_keys")?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?;
            rows.collect()
        })
    }

    pub fn upsert_vector(
        &self,
        item_id: &str,
        embedding: &[f32],
        model: &str,
        hash: &str,
    ) -> Result<(), String> {
        if embedding.len() != VECTOR_DIM {
            return Err(format!(
                "embedding dimension {} does not match expected {VECTOR_DIM}",
                embedding.len()
            ));
        }
        let blob = vec_to_blob(embedding);
        self.with(|conn| {
            let existing: Option<i64> = conn
                .query_row(
                    "SELECT vec_id FROM work_vector_keys WHERE item_id = ?",
                    [item_id],
                    |r| r.get(0),
                )
                .optional()?;
            let vec_id = match existing {
                Some(id) => {
                    conn.execute(
                        "UPDATE work_vector_keys
                         SET embed_model = ?, embed_hash = ?, updated_at = ?
                         WHERE item_id = ?",
                        params![model, hash, now_iso(), item_id],
                    )?;
                    id
                }
                None => {
                    conn.execute(
                        "INSERT INTO work_vector_keys (item_id, embed_model, embed_hash, updated_at)
                         VALUES (?, ?, ?, ?)",
                        params![item_id, model, hash, now_iso()],
                    )?;
                    conn.last_insert_rowid()
                }
            };
            conn.execute("DELETE FROM work_vectors WHERE rowid = ?", [vec_id])?;
            conn.execute(
                "INSERT INTO work_vectors(rowid, embedding) VALUES (?, ?)",
                params![vec_id, blob],
            )?;
            Ok(())
        })
    }

    pub fn all_embeddings(&self) -> Result<Vec<(String, Vec<f32>)>, String> {
        self.with(|conn| {
            let mut stmt = conn.prepare(
                "SELECT k.item_id, v.embedding
                 FROM work_vectors v
                 JOIN work_vector_keys k ON v.rowid = k.vec_id
                 ORDER BY k.item_id",
            )?;
            let rows = stmt.query_map([], |r| {
                let blob: Vec<u8> = r.get(1)?;
                Ok((r.get(0)?, blob_to_vec(&blob)))
            })?;
            rows.collect()
        })
    }

    pub fn vector_search(&self, query: &[f32], limit: usize) -> Result<Vec<VectorHit>, String> {
        if query.len() != VECTOR_DIM {
            return Err(format!(
                "query dimension {} does not match expected {VECTOR_DIM}",
                query.len()
            ));
        }
        Ok(knn(&self.all_embeddings()?, query, limit))
    }

    pub fn get_embedded_item_ids(&self) -> Result<Vec<String>, String> {
        self.with(|conn| {
            let mut stmt = conn.prepare("SELECT item_id FROM work_vector_keys ORDER BY item_id")?;
            let rows = stmt.query_map([], |r| r.get(0))?;
            rows.collect()
        })
    }

    pub fn get_embedding_by_item_id(&self, item_id: &str) -> Result<Option<Vec<f32>>, String> {
        let blob: Option<Vec<u8>> = self.with(|conn| {
            conn.query_row(
                "SELECT v.embedding
                 FROM work_vectors v
                 JOIN work_vector_keys k ON v.rowid = k.vec_id
                 WHERE k.item_id = ?",
                [item_id],
                |r| r.get(0),
            )
            .optional()
        })?;
        Ok(blob.map(|b| blob_to_vec(&b)))
    }

    pub fn replace_clusters(&self, clusters: &[NewCluster]) -> Result<(), String> {
        self.with(|conn| {
            let tx = conn.transaction()?;
            tx.execute_batch("DELETE FROM work_item_clusters; DELETE FROM work_clusters;")?;
            {
                let mut insert_cluster = tx.prepare(
                    "INSERT INTO work_clusters
                       (label, summary, item_count, updated_at, label_source, signature)
                     VALUES (?, NULL, ?, ?, ?, ?)",
                )?;
                let mut insert_membership = tx.prepare(
                    "INSERT INTO work_item_clusters (item_id, cluster_id, distance)
                     VALUES (?, ?, NULL)",
                )?;
                let timestamp = now_iso();
                for cluster in clusters {
                    if cluster.item_ids.is_empty() {
                        continue;
                    }
                    let cluster_id = insert_cluster.insert(params![
                        cluster.label,
                        cluster.item_ids.len() as i64,
                        timestamp,
                        cluster.label_source,
                        cluster.signature
                    ])?;
                    for item_id in &cluster.item_ids {
                        insert_membership.execute(params![item_id, cluster_id])?;
                    }
                }
            }
            tx.commit()
        })
    }

    pub fn set_cluster_summary(
        &self,
        cluster_id: i64,
        summary: Option<&str>,
    ) -> Result<(), String> {
        self.with(|conn| {
            conn.execute(
                "UPDATE work_clusters SET summary = ?, updated_at = ? WHERE id = ?",
                params![summary, now_iso(), cluster_id],
            )
            .map(|_| ())
        })
    }

    pub fn set_cluster_label(
        &self,
        cluster_id: i64,
        label: Option<&str>,
        source: &str,
        signature: Option<&str>,
    ) -> Result<(), String> {
        self.with(|conn| {
            conn.execute(
                "UPDATE work_clusters
                    SET label = ?, label_source = ?, signature = ?, updated_at = ?
                  WHERE id = ?",
                params![label, source, signature, now_iso(), cluster_id],
            )
            .map(|_| ())
        })
    }

    pub fn list_clusters(&self) -> Result<Vec<ClusterRow>, String> {
        self.with(|conn| {
            let mut agg: HashMap<i64, (BTreeMap<String, i64>, BTreeMap<String, i64>)> =
                HashMap::new();
            {
                let mut stmt = conn.prepare(
                    "SELECT m.cluster_id AS clusterId,
                            i.source     AS source,
                            COALESCE(CAST(json_extract(i.metadata_json, '$.fields.status.name') AS TEXT), '') AS status,
                            COUNT(*)     AS n
                       FROM work_item_clusters m
                       JOIN work_items i ON i.id = m.item_id
                      GROUP BY m.cluster_id, i.source, status",
                )?;
                let rows = stmt.query_map([], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, i64>(3)?,
                    ))
                })?;
                for row in rows {
                    let (cluster_id, source, status, n) = row?;
                    let entry = agg.entry(cluster_id).or_default();
                    let key = if status.is_empty() {
                        "unknown".to_string()
                    } else {
                        status
                    };
                    *entry.0.entry(key).or_default() += n;
                    *entry.1.entry(source).or_default() += n;
                }
            }
            let mut stmt = conn.prepare(
                "SELECT id, label, summary, label_source, signature, item_count, updated_at
                   FROM work_clusters
                  ORDER BY item_count DESC, id ASC",
            )?;
            let rows = stmt.query_map([], |r| {
                let id: i64 = r.get(0)?;
                let (status_counts, source_counts) = agg.remove(&id).unwrap_or_default();
                Ok(ClusterRow {
                    id,
                    label: r.get(1)?,
                    summary: r.get(2)?,
                    label_source: r.get(3)?,
                    signature: r.get(4)?,
                    item_count: r.get(5)?,
                    updated_at: r.get(6)?,
                    status_counts,
                    source_counts,
                })
            })?;
            rows.collect()
        })
    }

    pub fn list_cluster_members(&self, cluster_id: i64) -> Result<Vec<WorkItem>, String> {
        self.with(|conn| {
            let mut stmt = conn.prepare(&format!(
                "SELECT {ITEM_COLS_I} FROM work_items i
                 JOIN work_item_clusters m ON m.item_id = i.id
                 WHERE m.cluster_id = ?
                 ORDER BY COALESCE(i.updated_at, i.created_at) DESC"
            ))?;
            let rows = stmt.query_map([cluster_id], read_item)?;
            rows.collect()
        })
    }

    pub fn get_item_cluster_map(&self) -> Result<HashMap<String, i64>, String> {
        self.with(|conn| {
            let mut stmt = conn.prepare("SELECT item_id, cluster_id FROM work_item_clusters")?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect()
        })
    }
}

fn run_migrations(conn: &Connection) -> Result<(), String> {
    let mut user_version: i64 = conn
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .map_err(|e| e.to_string())?;
    for (i, sql) in MIGRATIONS.iter().enumerate() {
        let target = i as i64 + 1;
        if user_version < target {
            conn.execute_batch(sql).map_err(|e| e.to_string())?;
            conn.pragma_update(None, "user_version", target)
                .map_err(|e| e.to_string())?;
            user_version = target;
        }
    }
    if user_version != SCHEMA_VERSION {
        return Err(format!(
            "unexpected work.db schema version {user_version}, expected {SCHEMA_VERSION}"
        ));
    }
    Ok(())
}

fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    f.write_all(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::work::test_util::{item, temp_dir, temp_store, unit};

    fn save_args(source: &str, token: Option<&str>) -> SaveIntegrationConnectionArgs {
        SaveIntegrationConnectionArgs {
            source: source.to_string(),
            label: "  ".to_string(),
            base_url: Some(" https://x.atlassian.net ".to_string()),
            account_hint: Some("".to_string()),
            access_token: token.map(str::to_string),
            ..Default::default()
        }
    }

    #[test]
    fn work_fts_query() {
        assert_eq!(fts_query_for("   "), "");
        assert_eq!(fts_query_for("a b"), "");
        assert_eq!(fts_query_for("foo \"bar\" x"), "\"foo\"* AND \"bar\"*");
    }

    #[test]
    fn work_migrations_reach_v9_and_are_idempotent() {
        let dir = temp_dir();
        let store = WorkLocalStore::new(&dir);
        store.init().unwrap();
        store.close();
        store.init().unwrap();
        let v: i64 = store
            .with(|c| c.pragma_query_value(None, "user_version", |r| r.get(0)))
            .unwrap();
        assert_eq!(v, 9);
        assert!(store.get_schema().contains("work_items_fts"));
    }

    #[test]
    fn work_connection_roundtrip_and_secret() {
        let store = temp_store();
        let saved = store
            .save_connection(&save_args("jira", Some(" tok ")))
            .unwrap();
        assert_eq!(saved.label, "jira");
        assert_eq!(saved.base_url.as_deref(), Some("https://x.atlassian.net"));
        assert_eq!(saved.account_hint, None);
        assert!(saved.has_secret);
        assert_eq!(store.get_secret(&saved.id).unwrap().as_deref(), Some("tok"));
        let raw: Vec<u8> = store
            .with(|c| {
                c.query_row("SELECT secret_ciphertext FROM connections", [], |r| {
                    r.get(0)
                })
            })
            .unwrap();
        assert!(raw.starts_with(SECRET_MAGIC));

        let again = store.save_connection(&save_args("jira", None)).unwrap();
        assert_eq!(again.id, saved.id);
        assert_eq!(again.created_at, saved.created_at);
        assert!(again.has_secret);
        assert_eq!(store.get_secret(&saved.id).unwrap().as_deref(), Some("tok"));

        let filtered = store
            .set_space_filter("jira", &[" A ".into(), "B".into(), "A".into(), "".into()])
            .unwrap();
        assert_eq!(filtered.selected_space_keys, vec!["A", "B"]);
        assert_eq!(
            store.list_connections().unwrap()[0].selected_space_keys,
            vec!["A", "B"]
        );
        assert!(store.set_space_filter("confluence", &[]).is_err());

        store.delete_connection("jira").unwrap();
        assert!(store.list_connections().unwrap().is_empty());
    }

    #[test]
    fn work_plaintext_secret_falls_back() {
        let store = temp_store();
        let saved = store.save_connection(&save_args("jira", None)).unwrap();
        store
            .with(|c| {
                c.execute(
                    "UPDATE connections SET secret_ciphertext = ?",
                    [b"plain".to_vec()],
                )
            })
            .unwrap();
        assert_eq!(
            store.get_secret(&saved.id).unwrap().as_deref(),
            Some("plain")
        );
    }

    #[test]
    fn work_items_search_and_purge() {
        let store = temp_store();
        let mut a = item("jira:a", "jira", "Payment gateway outage");
        a.author = Some("kim@example.com".into());
        let b = item("confluence:b", "confluence", "Release notes");
        assert_eq!(store.upsert_items("jira", &[a.clone()]).unwrap(), 1);
        assert_eq!(store.upsert_items("jira", &[a.clone()]).unwrap(), 0);
        store.upsert_items("confluence", &[b.clone()]).unwrap();
        store
            .upsert_relations(&[WorkRelation {
                id: "r1".into(),
                from_item_id: a.id.clone(),
                to_item_id: b.id.clone(),
                relation_type: "mentions".into(),
                status: "confirmed".into(),
                reason: "mentions X".into(),
                confidence: 1.0,
                created_at: now_iso(),
            }])
            .unwrap();

        let r = store
            .search(&WorkSearchArgs {
                query: Some("paym".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(r.items.len(), 1);
        assert_eq!(r.items[0], a);
        assert_eq!(r.relations.len(), 1);
        assert_eq!(r.total_items, 2);

        let r = store
            .search(&WorkSearchArgs {
                source: Some("confluence".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(r.items, vec![b.clone()]);

        store
            .upsert_vector(&a.id, &unit(VECTOR_DIM, &[(0, 1.0)]), "m", "h")
            .unwrap();
        store
            .update_sync_state("jira", "ok", Some("done"), Some(Some("c1")), None)
            .unwrap();
        let counts = store.purge_source_data("jira").unwrap();
        assert_eq!(
            counts,
            PurgeCounts {
                items: 1,
                relations: 1,
                vectors: 1,
                clusters: 0
            }
        );
        let state = store.get_sync_state("jira").unwrap();
        assert_eq!(state.status, "idle");
        assert_eq!(state.cursor, None);
        let counts = store.purge_all_data().unwrap();
        assert_eq!(counts.items, 1);
        assert!(store.get_all_items().unwrap().is_empty());
    }

    #[test]
    fn work_sync_state_cursor_semantics() {
        let store = temp_store();
        assert_eq!(store.get_sync_state("jira").unwrap().status, "idle");
        store
            .update_sync_state(
                "jira",
                "syncing",
                None,
                Some(Some("c")),
                Some((Some(1), None)),
            )
            .unwrap();
        let s = store.get_sync_state("jira").unwrap();
        assert_eq!(s.last_sync_at, None);
        assert_eq!(s.progress_current, Some(1));
        store
            .update_sync_state("jira", "ok", Some("m"), None, None)
            .unwrap();
        let s = store.get_sync_state("jira").unwrap();
        assert_eq!(s.cursor.as_deref(), Some("c"));
        assert!(s.last_sync_at.is_some());
        assert_eq!(s.progress_current, None);
        store
            .update_sync_state("jira", "ok", None, Some(None), None)
            .unwrap();
        assert_eq!(store.get_sync_state("jira").unwrap().cursor, None);
    }

    #[test]
    fn work_vector_search_is_l2_knn() {
        let store = temp_store();
        let items: Vec<WorkItem> = ["x", "y", "z"]
            .iter()
            .map(|id| item(id, "jira", id))
            .collect();
        store.upsert_items("jira", &items).unwrap();
        store
            .upsert_vector("x", &unit(VECTOR_DIM, &[(0, 1.0)]), "m", "h")
            .unwrap();
        store
            .upsert_vector("y", &unit(VECTOR_DIM, &[(0, 1.0), (1, 0.2)]), "m", "h")
            .unwrap();
        store
            .upsert_vector("z", &unit(VECTOR_DIM, &[(1, 1.0)]), "m", "h")
            .unwrap();
        store
            .upsert_vector("z", &unit(VECTOR_DIM, &[(2, 1.0)]), "m", "h2")
            .unwrap();
        let hits = store
            .vector_search(&unit(VECTOR_DIM, &[(0, 1.0)]), 2)
            .unwrap();
        assert_eq!(
            hits.iter().map(|h| h.item_id.as_str()).collect::<Vec<_>>(),
            ["x", "y"]
        );
        assert!(hits[0].distance < 1e-6);
        let z = store.get_embedding_by_item_id("z").unwrap().unwrap();
        assert!((z[2] - 1.0).abs() < 1e-6);
        assert_eq!(store.get_embedding_meta().unwrap()["z"].1, "h2");
        assert!(store.vector_search(&[1.0], 1).is_err());
        assert!(store.upsert_vector("x", &[1.0], "m", "h").is_err());
    }

    #[test]
    fn work_clusters_roundtrip() {
        let store = temp_store();
        let mut a = item("a", "jira", "A");
        a.metadata = serde_json::json!({"fields": {"status": {"name": "Done"}}});
        let b = item("b", "confluence", "B");
        store.upsert_items("jira", &[a]).unwrap();
        store.upsert_items("confluence", &[b]).unwrap();
        store
            .replace_clusters(&[
                NewCluster {
                    label: Some("L".into()),
                    label_source: "local".into(),
                    signature: Some("sig".into()),
                    item_ids: vec!["a".into(), "b".into()],
                },
                NewCluster {
                    label: None,
                    label_source: "local".into(),
                    signature: None,
                    item_ids: vec![],
                },
            ])
            .unwrap();
        let clusters = store.list_clusters().unwrap();
        assert_eq!(clusters.len(), 1);
        let c = &clusters[0];
        assert_eq!(c.item_count, 2);
        assert_eq!(c.status_counts["Done"], 1);
        assert_eq!(c.status_counts["unknown"], 1);
        assert_eq!(c.source_counts["jira"], 1);
        store.set_cluster_summary(c.id, Some("sum")).unwrap();
        store
            .set_cluster_label(c.id, Some("AI"), "ai", Some("sig"))
            .unwrap();
        let c = &store.list_clusters().unwrap()[0];
        assert_eq!(c.label.as_deref(), Some("AI"));
        assert_eq!(c.label_source, "ai");
        assert_eq!(c.summary.as_deref(), Some("sum"));
        assert_eq!(store.list_cluster_members(c.id).unwrap().len(), 2);
        assert_eq!(store.get_item_cluster_map().unwrap()["a"], c.id);
    }
}
