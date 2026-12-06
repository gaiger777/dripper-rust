use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::clustering::rebuild_clusters;
use super::connectors::{needs_config_result, run_connector, ConnectorContext};
use super::embedding::{embed_items, get_embedding_provider, EmbedResult};
use super::linker::build_relations;
use super::local_store::WorkLocalStore;
use super::summary::{summarize_clusters, LabelCallback, SummarizeOptions};
use super::types::{SyncMode, SyncState, WorkItem, WorkSource, WorkSyncResult};

pub const SYNC_SOURCES: [WorkSource; 3] = [
    WorkSource::Jira,
    WorkSource::Confluence,
    WorkSource::Onedrive,
];

pub type SyncUpdateCallback = Arc<dyn Fn(Vec<SyncState>) + Send + Sync>;

const CANCELLED: &str = "sync cancelled";

enum SyncErr {
    Cancelled,
    Fatal(String),
}

impl From<String> for SyncErr {
    fn from(e: String) -> Self {
        SyncErr::Fatal(e)
    }
}

type Signal = Arc<AtomicBool>;

static CURRENT_SYNC: Mutex<Option<Signal>> = Mutex::new(None);

fn current_sync() -> std::sync::MutexGuard<'static, Option<Signal>> {
    CURRENT_SYNC.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn cancel_sync() -> bool {
    match current_sync().as_ref() {
        Some(signal) => {
            signal.store(true, Ordering::SeqCst);
            true
        }
        None => false,
    }
}

fn begin_sync() -> Signal {
    let signal: Signal = Arc::new(AtomicBool::new(false));
    let mut current = current_sync();
    if let Some(prev) = current.as_ref() {
        prev.store(true, Ordering::SeqCst);
    }
    *current = Some(signal.clone());
    signal
}

fn end_sync(signal: &Signal) {
    let mut current = current_sync();
    if current.as_ref().is_some_and(|c| Arc::ptr_eq(c, signal)) {
        *current = None;
    }
}

fn throw_if_aborted(signal: &AtomicBool) -> Result<(), SyncErr> {
    if signal.load(Ordering::SeqCst) {
        Err(SyncErr::Cancelled)
    } else {
        Ok(())
    }
}

fn notify(store: &WorkLocalStore, on_update: Option<&SyncUpdateCallback>) {
    let Some(cb) = on_update else { return };
    match store.list_sync_states() {
        Ok(states) => cb(states),
        Err(e) => eprintln!("[work] sync onUpdate callback failed: {e}"),
    }
}

fn mark_cancelled(
    store: &WorkLocalStore,
    sources: &[WorkSource],
    on_update: Option<&SyncUpdateCallback>,
) {
    for source in sources {
        let syncing = store
            .get_sync_state(source.as_str())
            .is_ok_and(|s| s.status == "syncing");
        if syncing {
            let _ = store.update_sync_state(
                source.as_str(),
                "idle",
                Some("Cancelled by user"),
                None,
                Some((None, None)),
            );
        }
    }
    notify(store, on_update);
}

static CLUSTER_LABELED: OnceLock<LabelCallback> = OnceLock::new();

// Electron's globalThis.__emitClusterLabeled, installed by ipc/integrations.
pub fn set_cluster_labeled_emitter(cb: LabelCallback) {
    let _ = CLUSTER_LABELED.set(cb);
}

static BACKGROUND_LABEL_IN_FLIGHT: AtomicBool = AtomicBool::new(false);

fn spawn_background_labeling(store: Arc<WorkLocalStore>, on_update: Option<SyncUpdateCallback>) {
    if BACKGROUND_LABEL_IN_FLIGHT.swap(true, Ordering::SeqCst) {
        return;
    }
    tokio::spawn(async move {
        let label_store = store.clone();
        let on_label: LabelCallback = Arc::new(move |event| {
            notify(&label_store, on_update.as_ref());
            if let Some(emit) = CLUSTER_LABELED.get() {
                emit(event);
            }
        });
        let options = SummarizeOptions {
            on_label: Some(on_label),
            ..Default::default()
        };
        if let Err(e) = summarize_clusters(&store, options).await {
            eprintln!("[work] background labeling failed: {e}");
        }
        BACKGROUND_LABEL_IN_FLIGHT.store(false, Ordering::SeqCst);
    });
}

struct SourceFetchOutcome {
    result: WorkSyncResult,
    imported_items: Vec<WorkItem>,
    cursor: Option<String>,
}

fn needs_config(
    store: &WorkLocalStore,
    source: WorkSource,
    message: &str,
    on_update: Option<&SyncUpdateCallback>,
) -> Result<SourceFetchOutcome, SyncErr> {
    let result = needs_config_result(source, message);
    store.update_sync_state(
        source.as_str(),
        &result.status,
        result.message.as_deref(),
        None,
        None,
    )?;
    notify(store, on_update);
    Ok(SourceFetchOutcome {
        result,
        imported_items: Vec::new(),
        cursor: None,
    })
}

async fn fetch_and_upsert_source(
    store: &WorkLocalStore,
    source: WorkSource,
    mode: SyncMode,
    days: Option<i64>,
    on_update: Option<&SyncUpdateCallback>,
    signal: &AtomicBool,
) -> Result<SourceFetchOutcome, SyncErr> {
    let src = source.as_str();
    let Some(connection) = store.find_connection(src)? else {
        return needs_config(store, source, "connection is not configured", on_update);
    };

    let mut token: Option<String> = None;
    if source == WorkSource::Onedrive {
        if connection
            .base_url
            .as_deref()
            .is_none_or(|b| b.trim().is_empty())
        {
            return needs_config(
                store,
                source,
                "OneDrive folder is not configured — pick a folder first",
                on_update,
            );
        }
    } else {
        token = store.get_secret(&connection.id)?;
        if token.is_none() {
            return needs_config(store, source, "access token is not configured", on_update);
        }
    }

    store.update_sync_state(
        src,
        "syncing",
        Some("Starting sync"),
        None,
        Some((Some(0), None)),
    )?;
    notify(store, on_update);
    let state = store.get_sync_state(src)?;

    let last_notify: Mutex<Option<Instant>> = Mutex::new(None);
    let on_progress = |current: i64, total: Option<i64>, message: &str| -> Result<(), String> {
        if signal.load(Ordering::SeqCst) {
            return Err(CANCELLED.to_string());
        }
        store.update_sync_state(
            src,
            "syncing",
            Some(message),
            None,
            Some((Some(current), total)),
        )?;
        let now = Instant::now();
        let mut last = last_notify.lock().unwrap_or_else(|e| e.into_inner());
        if last.is_none_or(|t| now - t >= Duration::from_millis(200)) {
            *last = Some(now);
            notify(store, on_update);
        }
        Ok(())
    };
    let context = ConnectorContext {
        connection: Some(connection),
        token,
        last_sync_at: if mode == SyncMode::All {
            None
        } else {
            state.last_sync_at
        },
        mode,
        days,
        on_progress: Some(&on_progress),
    };

    let attempt: Result<SourceFetchOutcome, String> = async {
        let output = run_connector(source, &context).await?;
        if signal.load(Ordering::SeqCst) {
            return Err(CANCELLED.to_string());
        }
        let imported = store.upsert_items(src, &output.items)?;
        tokio::task::yield_now().await;
        if output.items.is_empty() {
            store.update_sync_state(
                src,
                "ok",
                output.message.as_deref(),
                Some(output.cursor.as_deref()),
                Some((None, None)),
            )?;
        } else {
            let base = output
                .message
                .clone()
                .unwrap_or_else(|| format!("Imported {imported}"));
            store.update_sync_state(
                src,
                "syncing",
                Some(&format!("{base} — indexing…")),
                Some(output.cursor.as_deref()),
                Some((None, None)),
            )?;
        }
        notify(store, on_update);
        Ok(SourceFetchOutcome {
            result: WorkSyncResult {
                source: src.to_string(),
                imported,
                relations: 0,
                status: "ok".to_string(),
                message: output.message,
            },
            imported_items: output.items,
            cursor: output.cursor,
        })
    }
    .await;

    match attempt {
        Ok(outcome) => Ok(outcome),
        Err(e) if e == CANCELLED && signal.load(Ordering::SeqCst) => Err(SyncErr::Cancelled),
        Err(message) => {
            let status = if message.contains("not configured") || message.contains("needs") {
                "needs_config"
            } else {
                "error"
            };
            store.update_sync_state(src, status, Some(&message), None, Some((None, None)))?;
            notify(store, on_update);
            Ok(SourceFetchOutcome {
                result: WorkSyncResult {
                    source: src.to_string(),
                    imported: 0,
                    relations: 0,
                    status: status.to_string(),
                    message: Some(message),
                },
                imported_items: Vec::new(),
                cursor: None,
            })
        }
    }
}

fn final_message(message: Option<&str>, summary: Option<&str>) -> Option<String> {
    match summary {
        Some(s) => Some(format!("{} {s}", message.unwrap_or("")).trim().to_string()),
        None => message.map(str::to_string),
    }
}

fn cancelled_result(source: WorkSource) -> WorkSyncResult {
    WorkSyncResult {
        source: source.as_str().to_string(),
        imported: 0,
        relations: 0,
        status: "idle".to_string(),
        message: Some("Cancelled by user".to_string()),
    }
}

pub async fn sync_source(
    store: &Arc<WorkLocalStore>,
    source: WorkSource,
    mode: SyncMode,
    days: Option<i64>,
    on_update: Option<SyncUpdateCallback>,
) -> Result<WorkSyncResult, String> {
    let signal = begin_sync();
    let outcome = sync_source_inner(store, source, mode, days, on_update.as_ref(), &signal).await;
    end_sync(&signal);
    match outcome {
        Ok(result) => Ok(result),
        Err(SyncErr::Cancelled) => {
            mark_cancelled(store, &[source], on_update.as_ref());
            Ok(cancelled_result(source))
        }
        Err(SyncErr::Fatal(e)) => Err(e),
    }
}

async fn sync_source_inner(
    store: &Arc<WorkLocalStore>,
    source: WorkSource,
    mode: SyncMode,
    days: Option<i64>,
    on_update: Option<&SyncUpdateCallback>,
    signal: &AtomicBool,
) -> Result<WorkSyncResult, SyncErr> {
    let outcome = fetch_and_upsert_source(store, source, mode, days, on_update, signal).await?;
    let mut result = outcome.result;
    if result.status != "ok" || outcome.imported_items.is_empty() {
        return Ok(result);
    }
    let (relations, summary) =
        run_postprocess(store, &outcome.imported_items, &[source], on_update, signal).await?;
    result.relations = relations;
    let message = final_message(result.message.as_deref(), summary.as_deref());
    store.update_sync_state(
        source.as_str(),
        "ok",
        message.as_deref(),
        Some(outcome.cursor.as_deref()),
        Some((None, None)),
    )?;
    notify(store, on_update);
    result.message = message;
    Ok(result)
}

pub async fn sync_all(
    store: &Arc<WorkLocalStore>,
    mode: SyncMode,
    days: Option<i64>,
    on_update: Option<SyncUpdateCallback>,
) -> Result<Vec<WorkSyncResult>, String> {
    let signal = begin_sync();
    let mut results = Vec::new();
    let outcome =
        sync_all_inner(store, mode, days, on_update.as_ref(), &signal, &mut results).await;
    end_sync(&signal);
    match outcome {
        Ok(()) => Ok(results),
        Err(SyncErr::Cancelled) => {
            mark_cancelled(store, &SYNC_SOURCES, on_update.as_ref());
            for source in SYNC_SOURCES {
                if !results.iter().any(|r| r.source == source.as_str()) {
                    results.push(cancelled_result(source));
                }
            }
            Ok(results)
        }
        Err(SyncErr::Fatal(e)) => Err(e),
    }
}

async fn sync_all_inner(
    store: &Arc<WorkLocalStore>,
    mode: SyncMode,
    days: Option<i64>,
    on_update: Option<&SyncUpdateCallback>,
    signal: &AtomicBool,
    results: &mut Vec<WorkSyncResult>,
) -> Result<(), SyncErr> {
    let mut all_imported: Vec<WorkItem> = Vec::new();
    let mut cursors: HashMap<String, Option<String>> = HashMap::new();
    for source in SYNC_SOURCES {
        throw_if_aborted(signal)?;
        let outcome = fetch_and_upsert_source(store, source, mode, days, on_update, signal).await?;
        cursors.insert(source.as_str().to_string(), outcome.cursor);
        all_imported.extend(outcome.imported_items);
        results.push(outcome.result);
        tokio::task::yield_now().await;
    }

    let ok_sources: Vec<WorkSource> = results
        .iter()
        .filter(|r| r.status == "ok" && r.imported > 0)
        .filter_map(|r| WorkSource::parse(&r.source).ok())
        .collect();

    let post = if all_imported.is_empty() {
        None
    } else {
        Some(run_postprocess(store, &all_imported, &ok_sources, on_update, signal).await?)
    };
    for result in results.iter_mut() {
        if result.status != "ok" {
            continue;
        }
        if let Some((relations, summary)) = &post {
            result.relations = *relations;
            result.message = final_message(result.message.as_deref(), summary.as_deref());
        }
        let cursor = cursors.get(&result.source).cloned().flatten();
        store.update_sync_state(
            &result.source,
            "ok",
            result.message.as_deref(),
            Some(cursor.as_deref()),
            Some((None, None)),
        )?;
    }
    notify(store, on_update);
    Ok(())
}

fn set_phase(
    store: &WorkLocalStore,
    sources: &[WorkSource],
    message: &str,
    on_update: Option<&SyncUpdateCallback>,
) {
    for source in sources {
        let _ = store.update_sync_state(
            source.as_str(),
            "syncing",
            Some(message),
            None,
            Some((None, None)),
        );
    }
    notify(store, on_update);
}

async fn run_postprocess(
    store: &Arc<WorkLocalStore>,
    imported_items: &[WorkItem],
    phase_sources: &[WorkSource],
    on_update: Option<&SyncUpdateCallback>,
    signal: &AtomicBool,
) -> Result<(usize, Option<String>), SyncErr> {
    throw_if_aborted(signal)?;
    set_phase(store, phase_sources, "Indexing relations…", on_update);
    let all_items = store.get_all_items()?;
    tokio::task::yield_now().await;
    throw_if_aborted(signal)?;
    let relation_count = store.upsert_relations(&build_relations(&all_items))?;
    tokio::task::yield_now().await;
    throw_if_aborted(signal)?;

    set_phase(
        store,
        phase_sources,
        &format!("Embedding {} items…", imported_items.len()),
        on_update,
    );
    let summary =
        embed_synced_items(store, imported_items, phase_sources, on_update, signal).await?;
    throw_if_aborted(signal)?;
    Ok((relation_count, summary))
}

async fn embed_synced_items(
    store: &Arc<WorkLocalStore>,
    items: &[WorkItem],
    phase_sources: &[WorkSource],
    on_update: Option<&SyncUpdateCallback>,
    signal: &AtomicBool,
) -> Result<Option<String>, SyncErr> {
    if items.is_empty() {
        return Ok(None);
    }
    let provider = get_embedding_provider();
    let last_notify: Mutex<Option<Instant>> = Mutex::new(None);
    let on_progress = |embedded: usize, total: usize| {
        if phase_sources.is_empty() {
            return;
        }
        let now = Instant::now();
        let mut last = last_notify.lock().unwrap_or_else(|e| e.into_inner());
        if last.is_some_and(|t| now - t < Duration::from_millis(250)) && embedded < total {
            return;
        }
        *last = Some(now);
        set_phase(
            store,
            phase_sources,
            &format!("Embedding {embedded}/{total} items…"),
            on_update,
        );
    };
    let result = match embed_items(&provider, store, items, Some(&on_progress), Some(signal)).await
    {
        Ok(r) => r,
        Err(e) => {
            eprintln!("[work] embedding pass failed: {e}");
            let short: String = e.chars().take(120).collect();
            return Ok(Some(format!("embed failed: {short}")));
        }
    };
    throw_if_aborted(signal)?;
    if result.attempted == 0 {
        return Ok(None);
    }
    tokio::task::yield_now().await;
    let counts = format!(
        "embeds: {}/{} ({} failed)",
        result.embedded, result.attempted, result.failed
    );
    if result.embedded == 0 {
        return Ok(Some(counts));
    }
    if !phase_sources.is_empty() {
        set_phase(store, phase_sources, "Rebuilding clusters…", on_update);
    }
    match rebuild_clusters(store) {
        Ok(summary) => {
            spawn_background_labeling(store.clone(), on_update.cloned());
            Ok(Some(format!(
                "{counts}; clusters: {} ({} grouped)",
                summary.clusters, summary.clustered_items
            )))
        }
        Err(e) => {
            eprintln!("[work] cluster rebuild failed: {e}");
            Ok(Some(format!("{counts}; cluster rebuild failed")))
        }
    }
}

pub async fn backfill_embeddings(store: &WorkLocalStore) -> Result<EmbedResult, String> {
    let provider = get_embedding_provider();
    let result = embed_items(&provider, store, &store.get_all_items()?, None, None).await?;
    if result.embedded > 0 {
        if let Err(e) = rebuild_clusters(store) {
            eprintln!("[work] cluster rebuild failed during backfill: {e}");
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::work::test_util::{temp_dir, temp_store};
    use crate::work::types::SaveIntegrationConnectionArgs;

    fn save(store: &WorkLocalStore, source: &str, base_url: Option<String>) {
        store
            .save_connection(&SaveIntegrationConnectionArgs {
                source: source.into(),
                label: source.into(),
                base_url,
                ..Default::default()
            })
            .unwrap();
    }

    // One test owns the process-wide sync slot so parallel tests can't cancel each other.
    #[tokio::test]
    async fn work_sync_all_without_network() {
        let store = Arc::new(temp_store());
        let root = temp_dir();
        std::fs::write(root.join("PAY-1 notes.txt"), b"x").unwrap();
        std::fs::write(root.join("other.txt"), b"y").unwrap();
        save(
            &store,
            "onedrive",
            Some(root.to_string_lossy().into_owned()),
        );
        save(&store, "jira", Some("https://example.invalid".into()));

        let updates = Arc::new(Mutex::new(0usize));
        let counter = updates.clone();
        let cb: SyncUpdateCallback = Arc::new(move |_| *counter.lock().unwrap() += 1);
        let results = sync_all(&store, SyncMode::Latest, None, Some(cb))
            .await
            .unwrap();
        assert_eq!(results.len(), 3);
        assert_eq!(results[0].status, "needs_config");
        assert_eq!(
            results[0].message.as_deref(),
            Some("access token is not configured")
        );
        assert_eq!(
            results[1].message.as_deref(),
            Some("connection is not configured")
        );
        let od = &results[2];
        assert_eq!(od.status, "ok");
        assert_eq!(od.imported, 2);
        assert_eq!(
            od.message.as_deref(),
            Some("Imported 2 OneDrive files from 1 folder. embeds: 0/2 (2 failed)")
        );
        let state = store.get_sync_state("onedrive").unwrap();
        assert_eq!(state.status, "ok");
        assert_eq!(state.message, od.message);
        assert!(*updates.lock().unwrap() > 3);
        assert!(current_sync().is_none());
        assert!(!cancel_sync());

        let again = sync_source(&store, WorkSource::Onedrive, SyncMode::All, None, None)
            .await
            .unwrap();
        assert_eq!(again.imported, 0);
        assert_eq!(store.get_all_items().unwrap().len(), 2);

        let r = backfill_embeddings(&store).await.unwrap();
        assert_eq!((r.attempted, r.embedded, r.failed), (2, 0, 2));
    }

    #[test]
    fn work_final_message_joins_summary() {
        assert_eq!(final_message(Some("a"), Some("b")).as_deref(), Some("a b"));
        assert_eq!(final_message(None, Some("b")).as_deref(), Some("b"));
        assert_eq!(final_message(Some("a"), None).as_deref(), Some("a"));
    }
}
