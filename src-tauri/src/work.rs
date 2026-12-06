use std::fs;
use std::path::PathBuf;

use base64::Engine;
use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use sha1::{Digest, Sha1};
use tauri::{Emitter, Manager};
use walkdir::WalkDir;

const SYNC_SOURCES: [&str; 3] = ["jira", "confluence", "onedrive"];

fn now() -> String {
    Utc::now().to_rfc3339()
}

fn db_path(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("work-integrations");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join("work.db"))
}

fn open_db(app: &tauri::AppHandle) -> Result<Connection, String> {
    let conn = Connection::open(db_path(app)?).map_err(|e| e.to_string())?;
    init_db(&conn)?;
    Ok(conn)
}

fn init_db(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS connections (
          id TEXT PRIMARY KEY,
          source TEXT NOT NULL UNIQUE,
          label TEXT NOT NULL,
          base_url TEXT,
          cloud_id TEXT,
          tenant_id TEXT,
          client_id TEXT,
          account_hint TEXT,
          has_secret INTEGER NOT NULL DEFAULT 0,
          secret_ciphertext TEXT,
          selected_spaces_json TEXT,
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
        CREATE INDEX IF NOT EXISTS idx_work_items_updated ON work_items(updated_at);
        CREATE TABLE IF NOT EXISTS work_relations (
          id TEXT PRIMARY KEY,
          from_item_id TEXT NOT NULL,
          to_item_id TEXT NOT NULL,
          type TEXT NOT NULL,
          status TEXT NOT NULL,
          reason TEXT NOT NULL,
          confidence REAL NOT NULL,
          created_at TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS work_vectors (
          item_id TEXT PRIMARY KEY,
          model TEXT NOT NULL,
          hash TEXT NOT NULL,
          embedding_json TEXT NOT NULL,
          updated_at TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS work_clusters (
          id INTEGER PRIMARY KEY AUTOINCREMENT,
          label TEXT,
          summary TEXT,
          item_count INTEGER NOT NULL DEFAULT 0,
          updated_at TEXT NOT NULL,
          label_source TEXT NOT NULL DEFAULT 'local',
          signature TEXT
        );
        CREATE TABLE IF NOT EXISTS work_item_clusters (
          item_id TEXT PRIMARY KEY,
          cluster_id INTEGER NOT NULL,
          distance REAL
        );
        "#,
    )
    .map_err(|e| e.to_string())?;
    for source in SYNC_SOURCES {
        conn.execute(
            "INSERT OR IGNORE INTO sync_states(source, status, updated_at) VALUES (?1, 'idle', ?2)",
            params![source, now()],
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn source_ok(source: &str) -> Result<(), String> {
    if SYNC_SOURCES.contains(&source) {
        Ok(())
    } else {
        Err(format!("unsupported source: {source}"))
    }
}

fn encode_secret(secret: &str) -> String {
    base64::engine::general_purpose::STANDARD.encode(secret.as_bytes())
}

fn decode_secret(secret: &str) -> Option<String> {
    base64::engine::general_purpose::STANDARD
        .decode(secret)
        .ok()
        .and_then(|bytes| String::from_utf8(bytes).ok())
}

fn connection_to_json(row: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    let selected: Option<String> = row.get(10)?;
    let keys: Value = selected
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| json!([]));
    Ok(json!({
        "id": row.get::<_, String>(0)?,
        "source": row.get::<_, String>(1)?,
        "label": row.get::<_, String>(2)?,
        "baseUrl": row.get::<_, Option<String>>(3)?,
        "cloudId": row.get::<_, Option<String>>(4)?,
        "tenantId": row.get::<_, Option<String>>(5)?,
        "clientId": row.get::<_, Option<String>>(6)?,
        "accountHint": row.get::<_, Option<String>>(7)?,
        "hasSecret": row.get::<_, i64>(8)? != 0,
        "hasOauth": false,
        "selectedSpaceKeys": keys,
        "createdAt": row.get::<_, String>(11)?,
        "updatedAt": row.get::<_, String>(12)?,
    }))
}

fn list_connections_db(conn: &Connection) -> Result<Vec<Value>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT id, source, label, base_url, cloud_id, tenant_id, client_id, account_hint, has_secret, secret_ciphertext, selected_spaces_json, created_at, updated_at FROM connections ORDER BY source",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], connection_to_json)
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_integration_capabilities() -> Vec<Value> {
    vec![
        json!({ "source": "jira", "label": "Jira", "authMode": "api_token", "status": "ready", "readModels": ["issue"], "notes": ["Read-only issue sync via Atlassian REST API."] }),
        json!({ "source": "confluence", "label": "Confluence", "authMode": "api_token", "status": "ready", "readModels": ["page"], "notes": ["Read-only space/page sync via Atlassian REST API."] }),
        json!({ "source": "onedrive", "label": "OneDrive", "authMode": "vendor_api", "status": "ready", "readModels": ["file"], "notes": ["Local OneDrive folder metadata scan."] }),
    ]
}

#[tauri::command]
pub fn list_integration_connections(app: tauri::AppHandle) -> Result<Vec<Value>, String> {
    list_connections_db(&open_db(&app)?)
}

#[tauri::command]
pub fn save_integration_connection(app: tauri::AppHandle, args: Value) -> Result<Value, String> {
    let conn = open_db(&app)?;
    let source = args["source"].as_str().ok_or("source is required")?;
    source_ok(source)?;
    let id = format!("conn-{source}");
    let label = args["label"].as_str().unwrap_or(source);
    let access_token = args["accessToken"].as_str().filter(|s| !s.is_empty());
    let existing_secret: Option<String> = conn
        .query_row(
            "SELECT secret_ciphertext FROM connections WHERE source=?1",
            params![source],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?
        .flatten();
    let secret = access_token.map(encode_secret).or(existing_secret);
    let created_at: Option<String> = conn
        .query_row(
            "SELECT created_at FROM connections WHERE source=?1",
            params![source],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    let created_at = created_at.unwrap_or_else(now);
    let selected = match source {
        "jira" => args.get("selectedProjectKeys").cloned().unwrap_or_else(|| json!([])),
        _ => args.get("selectedSpaceKeys").cloned().unwrap_or_else(|| json!([])),
    };
    conn.execute(
        "INSERT INTO connections(id, source, label, base_url, cloud_id, tenant_id, client_id, account_hint, has_secret, secret_ciphertext, selected_spaces_json, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
         ON CONFLICT(source) DO UPDATE SET label=excluded.label, base_url=excluded.base_url, cloud_id=excluded.cloud_id, tenant_id=excluded.tenant_id, client_id=excluded.client_id, account_hint=excluded.account_hint, has_secret=excluded.has_secret, secret_ciphertext=excluded.secret_ciphertext, selected_spaces_json=excluded.selected_spaces_json, updated_at=excluded.updated_at",
        params![
            id,
            source,
            label,
            args["baseUrl"].as_str(),
            args["cloudId"].as_str(),
            args["tenantId"].as_str(),
            args["clientId"].as_str(),
            args["accountHint"].as_str(),
            secret.is_some() as i64,
            secret,
            selected.to_string(),
            created_at,
            now()
        ],
    )
    .map_err(|e| e.to_string())?;
    list_connections_db(&conn)?
        .into_iter()
        .find(|c| c["source"] == source)
        .ok_or_else(|| "connection was not saved".to_string())
}

#[tauri::command]
pub fn disconnect_integration(app: tauri::AppHandle, source: String) -> Result<(), String> {
    source_ok(&source)?;
    let conn = open_db(&app)?;
    conn.execute("DELETE FROM connections WHERE source=?1", params![source])
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub fn get_connection_secret(app: tauri::AppHandle, source: String) -> Result<Option<String>, String> {
    source_ok(&source)?;
    let conn = open_db(&app)?;
    let secret: Option<String> = conn
        .query_row(
            "SELECT secret_ciphertext FROM connections WHERE source=?1",
            params![source],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?
        .flatten();
    Ok(secret.and_then(|s| decode_secret(&s)))
}

#[tauri::command]
pub fn open_external_url(url: String) -> Result<(), String> {
    if url.starts_with("https://") || url.starts_with("file://") {
        open::that_detached(url).map_err(|e| e.to_string())
    } else {
        Err("only https:// or file:// URLs are allowed".into())
    }
}

fn auth_header(connection: &Value, token: &str) -> String {
    let account = connection["accountHint"].as_str().unwrap_or("").trim();
    if account.contains('@') && connection["cloudId"].is_null() {
        format!(
            "Basic {}",
            base64::engine::general_purpose::STANDARD.encode(format!("{account}:{token}"))
        )
    } else {
        format!("Bearer {token}")
    }
}

fn connection_for(conn: &Connection, source: &str) -> Result<Value, String> {
    list_connections_db(conn)?
        .into_iter()
        .find(|c| c["source"] == source)
        .ok_or_else(|| format!("{source} connection is not configured"))
}

#[tauri::command]
pub async fn list_confluence_spaces(app: tauri::AppHandle) -> Result<Vec<Value>, String> {
    let conn = open_db(&app)?;
    let connection = connection_for(&conn, "confluence")?;
    let token = get_connection_secret(app, "confluence".into())?.ok_or("Confluence API token is not configured")?;
    let base = connection["baseUrl"].as_str().ok_or("Confluence base URL is not configured")?.trim_end_matches('/');
    let url = format!("{base}/wiki/api/v2/spaces?limit=250");
    let json: Value = reqwest::Client::new()
        .get(url)
        .header("Accept", "application/json")
        .header("Authorization", auth_header(&connection, &token))
        .send()
        .await
        .map_err(|e| e.to_string())?
        .error_for_status()
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    Ok(json["results"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .map(|s| json!({
            "id": s["id"].as_str().unwrap_or_default(),
            "key": s["key"].as_str().unwrap_or_default(),
            "name": s["name"].as_str().unwrap_or_default(),
            "type": s["type"].as_str().unwrap_or("global"),
            "status": s["status"].as_str().unwrap_or("current")
        }))
        .collect())
}

#[tauri::command]
pub fn set_confluence_space_filter(app: tauri::AppHandle, space_keys: Vec<String>) -> Result<Value, String> {
    set_filter(app, "confluence", space_keys)
}

#[tauri::command]
pub async fn list_jira_projects(app: tauri::AppHandle) -> Result<Vec<Value>, String> {
    let conn = open_db(&app)?;
    let connection = connection_for(&conn, "jira")?;
    let token = get_connection_secret(app, "jira".into())?.ok_or("Jira API token is not configured")?;
    let base = connection["baseUrl"].as_str().ok_or("Jira base URL is not configured")?.trim_end_matches('/');
    let url = format!("{base}/rest/api/3/project/search?maxResults=200");
    let json: Value = reqwest::Client::new()
        .get(url)
        .header("Accept", "application/json")
        .header("Authorization", auth_header(&connection, &token))
        .send()
        .await
        .map_err(|e| e.to_string())?
        .error_for_status()
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    Ok(json["values"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .map(|p| json!({
            "id": p["id"].as_str().unwrap_or_default(),
            "key": p["key"].as_str().unwrap_or_default(),
            "name": p["name"].as_str().unwrap_or_default()
        }))
        .collect())
}

#[tauri::command]
pub fn set_jira_project_filter(app: tauri::AppHandle, project_keys: Vec<String>) -> Result<Value, String> {
    set_filter(app, "jira", project_keys)
}

fn set_filter(app: tauri::AppHandle, source: &str, keys: Vec<String>) -> Result<Value, String> {
    let conn = open_db(&app)?;
    source_ok(source)?;
    conn.execute(
        "UPDATE connections SET selected_spaces_json=?1, updated_at=?2 WHERE source=?3",
        params![json!(keys).to_string(), now(), source],
    )
    .map_err(|e| e.to_string())?;
    connection_for(&conn, source)
}

#[tauri::command]
pub fn pick_onedrive_folders() -> Vec<String> {
    let start = dirs::home_dir()
        .map(|h| h.join("Library/CloudStorage"))
        .filter(|p| p.exists())
        .or_else(dirs::home_dir);
    let Some(start) = start else {
        return Vec::new();
    };
    rfd::FileDialog::new()
        .set_directory(start)
        .pick_folders()
        .unwrap_or_default()
        .into_iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect()
}

#[tauri::command]
pub fn open_onedrive_app() -> Result<(), String> {
    open::that_detached("/Applications/OneDrive.app").map_err(|e| e.to_string())
}

#[tauri::command]
pub fn reset_work_data(app: tauri::AppHandle) -> Result<Value, String> {
    let conn = open_db(&app)?;
    let items = conn.execute("DELETE FROM work_items", []).map_err(|e| e.to_string())?;
    let relations = conn.execute("DELETE FROM work_relations", []).map_err(|e| e.to_string())?;
    let vectors = conn.execute("DELETE FROM work_vectors", []).map_err(|e| e.to_string())?;
    let clusters = conn.execute("DELETE FROM work_clusters", []).map_err(|e| e.to_string())?;
    let _ = app.emit("work:data_changed", ());
    Ok(json!({ "items": items, "relations": relations, "vectors": vectors, "clusters": clusters }))
}

#[tauri::command]
pub fn get_work_schema() -> &'static str {
    "Local SQLite store: connections, sync_states, work_items, work_relations, work_vectors, work_clusters, work_item_clusters."
}

fn row_to_item(row: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    let metadata: String = row.get(9)?;
    Ok(json!({
        "id": row.get::<_, String>(0)?,
        "source": row.get::<_, String>(1)?,
        "type": row.get::<_, String>(2)?,
        "title": row.get::<_, String>(3)?,
        "summary": row.get::<_, String>(4)?,
        "content": row.get::<_, String>(5)?,
        "url": row.get::<_, Option<String>>(6)?,
        "author": row.get::<_, Option<String>>(7)?,
        "externalId": row.get::<_, String>(8)?,
        "updatedAt": row.get::<_, Option<String>>(10)?,
        "createdAt": row.get::<_, String>(11)?,
        "metadata": serde_json::from_str::<Value>(&metadata).unwrap_or_else(|_| json!({}))
    }))
}

fn list_sync_states(conn: &Connection) -> Result<Vec<Value>, String> {
    let mut stmt = conn
        .prepare("SELECT source, last_sync_at, cursor, status, message, progress_current, progress_total FROM sync_states ORDER BY source")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| {
            Ok(json!({
                "source": row.get::<_, String>(0)?,
                "lastSyncAt": row.get::<_, Option<String>>(1)?,
                "cursor": row.get::<_, Option<String>>(2)?,
                "status": row.get::<_, String>(3)?,
                "message": row.get::<_, Option<String>>(4)?,
                "progressCurrent": row.get::<_, Option<i64>>(5)?,
                "progressTotal": row.get::<_, Option<i64>>(6)?
            }))
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn search_work(app: tauri::AppHandle, args: Value) -> Result<Value, String> {
    let conn = open_db(&app)?;
    let limit = args["limit"].as_i64().unwrap_or(80).clamp(1, 500);
    let source = args["source"].as_str().unwrap_or("all");
    let typ = args["type"].as_str().unwrap_or("all");
    let query = args["query"].as_str().unwrap_or("").to_lowercase();
    let mut stmt = conn
        .prepare("SELECT id, source, type, title, summary, content, url, author, external_id, metadata_json, updated_at, created_at FROM work_items ORDER BY COALESCE(updated_at, created_at) DESC LIMIT 1000")
        .map_err(|e| e.to_string())?;
    let rows = stmt.query_map([], row_to_item).map_err(|e| e.to_string())?;
    let mut items = Vec::new();
    for item in rows.flatten() {
        if source != "all" && item["source"] != source {
            continue;
        }
        if typ != "all" && item["type"] != typ {
            continue;
        }
        if !query.is_empty() {
            let haystack = format!("{} {} {} {}", item["title"], item["summary"], item["content"], item["author"]).to_lowercase();
            if !haystack.contains(&query) {
                continue;
            }
        }
        items.push(item);
        if items.len() >= limit as usize {
            break;
        }
    }
    let total_items = items.len();
    Ok(json!({ "items": items, "relations": [], "syncStates": list_sync_states(&conn)?, "totalItems": total_items }))
}

#[tauri::command]
pub fn get_work_agenda(app: tauri::AppHandle, args: Value) -> Result<Value, String> {
    let search = search_work(app, json!({ "query": args["globalSearch"].as_str().unwrap_or(""), "limit": 300 }))?;
    let items_arr = search["items"].as_array().cloned().unwrap_or_default();
    let mut items_map = serde_json::Map::new();
    let mut sections = Vec::new();
    for source in SYNC_SOURCES {
        let ids: Vec<String> = items_arr
            .iter()
            .filter(|item| item["source"] == source)
            .filter_map(|item| item["id"].as_str().map(str::to_string))
            .collect();
        let total = ids.len();
        sections.push(json!({
            "key": source,
            "label": match source { "jira" => "Jira", "confluence" => "Confluence", _ => "OneDrive" },
            "itemIds": ids,
            "clusters": [],
            "statusCounts": {},
            "total": total,
            "hasMore": false
        }));
    }
    for item in items_arr {
        if let Some(id) = item["id"].as_str() {
            items_map.insert(id.to_string(), item);
        }
    }
    Ok(json!({
        "globalSearch": args["globalSearch"].as_str(),
        "generatedAt": now(),
        "sections": sections,
        "items": items_map,
        "relations": [],
        "clusterSummaries": {}
    }))
}

fn hash_id(source: &str, external_id: &str) -> String {
    let mut hasher = Sha1::new();
    hasher.update(external_id.as_bytes());
    format!("{source}:{:x}", hasher.finalize())
}

fn upsert_item(conn: &Connection, item: &Value) -> Result<(), String> {
    conn.execute(
        "INSERT INTO work_items(id, source, type, title, summary, content, url, author, external_id, updated_at, created_at, metadata_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
         ON CONFLICT(id) DO UPDATE SET title=excluded.title, summary=excluded.summary, content=excluded.content, url=excluded.url, author=excluded.author, updated_at=excluded.updated_at, metadata_json=excluded.metadata_json",
        params![
            item["id"].as_str(),
            item["source"].as_str(),
            item["type"].as_str(),
            item["title"].as_str(),
            item["summary"].as_str(),
            item["content"].as_str(),
            item["url"].as_str(),
            item["author"].as_str(),
            item["externalId"].as_str(),
            item["updatedAt"].as_str(),
            item["createdAt"].as_str(),
            item["metadata"].to_string()
        ],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

fn sync_onedrive(conn: &Connection, connection: &Value) -> Result<usize, String> {
    let roots = connection["selectedSpaceKeys"].as_array().cloned().unwrap_or_default();
    let mut imported = 0;
    for root in roots {
        let Some(root) = root.as_str() else { continue; };
        for entry in WalkDir::new(root).max_depth(8).into_iter().flatten().filter(|e| e.file_type().is_file()).take(2000) {
            let path = entry.path();
            let meta = entry.metadata().ok();
            let updated = meta.and_then(|m| m.modified().ok()).map(chrono::DateTime::<Utc>::from).map(|d| d.to_rfc3339());
            let external_id = path.to_string_lossy().into_owned();
            let title = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let item = json!({
                "id": hash_id("onedrive", &external_id),
                "source": "onedrive",
                "type": "file",
                "title": title,
                "summary": external_id,
                "content": external_id,
                "url": format!("file://{}", path.to_string_lossy()),
                "author": Value::Null,
                "externalId": external_id,
                "updatedAt": updated,
                "createdAt": now(),
                "metadata": { "path": path.to_string_lossy() }
            });
            upsert_item(conn, &item)?;
            imported += 1;
        }
    }
    Ok(imported)
}

#[tauri::command]
pub fn sync_work(app: tauri::AppHandle, args: Value) -> Result<Vec<Value>, String> {
    let conn = open_db(&app)?;
    let wanted = args["source"].as_str();
    let connections = list_connections_db(&conn)?;
    let mut results = Vec::new();
    for source in SYNC_SOURCES {
        if wanted.is_some_and(|s| s != source) {
            continue;
        }
        let connection = connections.iter().find(|c| c["source"] == source);
        let (status, imported, message) = if let Some(connection) = connection {
            if source == "onedrive" {
                match sync_onedrive(&conn, connection) {
                    Ok(n) => ("ok", n, None::<String>),
                    Err(e) => ("error", 0, Some(e)),
                }
            } else {
                ("ok", 0, Some("Configured. Use the list projects/spaces actions to validate Atlassian access before full import.".into()))
            }
        } else {
            ("needs_config", 0, Some("Connection is not configured".into()))
        };
        conn.execute(
            "INSERT INTO sync_states(source, last_sync_at, status, message, updated_at) VALUES (?1, ?2, ?3, ?4, ?2)
             ON CONFLICT(source) DO UPDATE SET last_sync_at=excluded.last_sync_at, status=excluded.status, message=excluded.message, updated_at=excluded.updated_at",
            params![source, now(), status, message],
        )
        .map_err(|e| e.to_string())?;
        results.push(json!({ "source": source, "imported": imported, "relations": 0, "status": status, "message": message }));
    }
    let _ = app.emit("work:sync_states", list_sync_states(&conn)?);
    let _ = app.emit("work:data_changed", ());
    Ok(results)
}

#[tauri::command]
pub fn backfill_embeddings() -> Value {
    json!({ "provider": "rust-placeholder", "attempted": 0, "embedded": 0, "skipped": 0, "failed": 0 })
}

#[tauri::command]
pub fn semantic_search(_args: Value) -> Value {
    json!({ "provider": "rust-placeholder", "hits": [] })
}

#[tauri::command]
pub fn rebuild_clusters(app: tauri::AppHandle) -> Result<Value, String> {
    let conn = open_db(&app)?;
    conn.execute("DELETE FROM work_item_clusters", []).map_err(|e| e.to_string())?;
    conn.execute("DELETE FROM work_clusters", []).map_err(|e| e.to_string())?;
    Ok(json!({ "clusters": 0, "clusteredItems": 0, "singletons": 0 }))
}

#[tauri::command]
pub fn list_clusters() -> Vec<Value> {
    Vec::new()
}

#[tauri::command]
pub fn cluster_members(_cluster_id: i64) -> Vec<Value> {
    Vec::new()
}

#[tauri::command]
pub fn summarize_clusters(_args: Value) -> Value {
    json!({ "total": 0, "summarized": 0, "skipped": 0, "failed": 0, "provider": Value::Null, "message": Value::Null })
}

#[tauri::command]
pub fn relabel_clusters() -> Value {
    json!({ "queued": 0 })
}

#[tauri::command]
pub fn relation_search(app: tauri::AppHandle, args: Value) -> Result<Value, String> {
    let conn = open_db(&app)?;
    let ids = args["itemIds"].as_array().cloned().unwrap_or_default();
    let mut selected = Vec::new();
    for id in ids {
        let Some(id) = id.as_str() else { continue; };
        let item = conn
            .query_row(
                "SELECT id, source, type, title, summary, content, url, author, external_id, metadata_json, updated_at, created_at FROM work_items WHERE id=?1",
                params![id],
                row_to_item,
            )
            .optional()
            .map_err(|e| e.to_string())?;
        if let Some(item) = item {
            selected.push(item);
        }
    }
    Ok(json!({ "selected": selected, "related": [] }))
}
