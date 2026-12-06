use std::sync::{Arc, Mutex};

use serde::Deserialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use crate::core::{arg, dripper_home, emit, home, ok, Registry};
use crate::work::agenda::compute_agenda;
use crate::work::clustering::rebuild_clusters;
use crate::work::connectors::{fetch_confluence_spaces, fetch_jira_projects};
use crate::work::embedding::{get_embedding_provider, EmbeddingProvider};
use crate::work::local_store::WorkLocalStore;
use crate::work::orchestrator::{
    backfill_embeddings, cancel_sync, set_cluster_labeled_emitter, sync_all, sync_source,
    SyncUpdateCallback,
};
use crate::work::relation::relation_search;
use crate::work::service_access::integration_capabilities;
use crate::work::summary::{summarize_clusters, LabelCallback, SummarizeOptions};
use crate::work::types::{
    RelationSearchArgs, SaveIntegrationConnectionArgs, SyncMode, WorkAgendaArgs, WorkSearchArgs,
    WorkSource,
};

static STORE: Mutex<Option<Arc<WorkLocalStore>>> = Mutex::new(None);

fn get_store() -> Result<Arc<WorkLocalStore>, String> {
    let mut slot = STORE.lock().unwrap_or_else(|e| e.into_inner());
    let store = slot
        .get_or_insert_with(|| Arc::new(WorkLocalStore::new(&dripper_home())))
        .clone();
    store.init()?;
    Ok(store)
}

pub fn init_integrations() {
    if let Err(e) = get_store() {
        eprintln!("[work] failed to open work.db: {e}");
    }
}

pub fn shutdown_integrations() {
    if let Some(store) = STORE.lock().unwrap_or_else(|e| e.into_inner()).take() {
        store.close();
    }
}

fn cluster_labeled_emitter(app: &AppHandle) -> LabelCallback {
    let app = app.clone();
    Arc::new(move |event| emit(&app, "work:cluster_labeled", event))
}

fn install_emitter(app: &AppHandle) {
    set_cluster_labeled_emitter(cluster_labeled_emitter(app));
}

fn connection_with_token(
    store: &WorkLocalStore,
    source: &str,
    label: &str,
) -> Result<(crate::work::types::IntegrationConnection, String), String> {
    let connection = store
        .find_connection(source)?
        .ok_or_else(|| format!("{label} connection is not configured"))?;
    let token = store
        .get_secret(&connection.id)?
        .ok_or_else(|| format!("{label} API token is not configured"))?;
    Ok((connection, token))
}

fn string_array(v: &Value, name: &str) -> Result<Vec<String>, String> {
    if !v.is_array() {
        return Err(format!("{name} must be an array"));
    }
    serde_json::from_value(v.clone()).map_err(|e| e.to_string())
}

fn open_url(url: &str) -> Result<(), String> {
    if url.starts_with("https://") {
        return open::that(url).map_err(|e| e.to_string());
    }
    if url.starts_with("file://") {
        let local = reqwest::Url::parse(url)
            .ok()
            .and_then(|u| u.to_file_path().ok())
            .ok_or_else(|| format!("Invalid file URL: {url}"))?;
        return open::that(&local).map_err(|e| format!("Failed to open {}: {e}", local.display()));
    }
    Err("only https:// or file:// URLs are allowed".to_string())
}

async fn pick_onedrive_folders(app: &AppHandle) -> Vec<String> {
    let cloud_storage = home().join("Library").join("CloudStorage");
    let default_path = if cloud_storage.exists() {
        cloud_storage
    } else {
        home()
    };
    let mut dialog = rfd::AsyncFileDialog::new()
        .set_title("Pick OneDrive folders")
        .set_directory(default_path)
        .set_can_create_directories(true);
    if let Some(win) = app.webview_windows().into_values().next() {
        dialog = dialog.set_parent(&win);
    }
    dialog
        .pick_folders()
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|f| f.path().to_string_lossy().into_owned())
        .collect()
}

#[derive(Deserialize, Default)]
struct SyncArgs {
    source: Option<String>,
    mode: Option<String>,
    days: Option<Value>,
}

// Number(args.days) || 30, floored and clamped to [1, 36500].
fn sync_days(days: Option<&Value>) -> i64 {
    let n = match days {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::String(s)) => s.trim().parse::<f64>().unwrap_or(0.0),
        Some(Value::Bool(true)) => 1.0,
        _ => 0.0,
    };
    let n = if n == 0.0 || n.is_nan() { 30.0 } else { n };
    n.floor().clamp(1.0, 36500.0) as i64
}

#[derive(Deserialize, Default)]
struct SemanticSearchArgs {
    query: String,
    limit: Option<f64>,
}

#[derive(Deserialize, Default)]
struct SummarizeArgs {
    force: Option<bool>,
}

pub fn register(r: &mut Registry) {
    r.add("integrations:get_capabilities", |_app, _args| async move {
        ok(integration_capabilities())
    });

    r.add("integrations:list_connections", |_app, _args| async move {
        ok(get_store()?.list_connections()?)
    });

    r.add("integrations:save_connection", |_app, args| async move {
        let a: SaveIntegrationConnectionArgs = arg(&args, 0)?;
        WorkSource::parse(&a.source)?;
        ok(get_store()?.save_connection(&a)?)
    });

    r.add("integrations:get_secret", |_app, args| async move {
        let source: String = arg(&args, 0)?;
        WorkSource::parse(&source)?;
        let store = get_store()?;
        let Some(connection) = store.find_connection(&source)? else {
            return ok(Value::Null);
        };
        ok(store.get_secret(&connection.id)?)
    });

    r.add("integrations:disconnect", |_app, args| async move {
        let source: String = arg(&args, 0)?;
        WorkSource::parse(&source)?;
        cancel_sync();
        get_store()?.delete_connection(&source)?;
        ok(Value::Null)
    });

    r.add("integrations:open_url", |_app, args| async move {
        let url: String = arg(&args, 0)?;
        open_url(&url)?;
        ok(Value::Null)
    });

    r.add("confluence:list_spaces", |_app, _args| async move {
        let (connection, token) =
            connection_with_token(&*get_store()?, "confluence", "Confluence")?;
        ok(fetch_confluence_spaces(&connection, &token).await?)
    });

    r.add("confluence:set_space_filter", |_app, args| async move {
        let keys = string_array(&arg::<Value>(&args, 0)?, "spaceKeys")?;
        ok(get_store()?.set_space_filter("confluence", &keys)?)
    });

    r.add("jira:list_projects", |_app, _args| async move {
        let (connection, token) = connection_with_token(&*get_store()?, "jira", "Jira")?;
        ok(fetch_jira_projects(&connection, &token).await?)
    });

    r.add("onedrive:pick_folders", |app, _args| async move {
        ok(pick_onedrive_folders(&app).await)
    });

    r.add("onedrive:open_app", |_app, _args| async move {
        open::that("/Applications/OneDrive.app").map_err(|e| e.to_string())?;
        ok(Value::Null)
    });

    r.add("jira:set_project_filter", |_app, args| async move {
        let keys = string_array(&arg::<Value>(&args, 0)?, "projectKeys")?;
        ok(get_store()?.set_space_filter("jira", &keys)?)
    });

    r.add("work:reset_data", |app, _args| async move {
        let counts = get_store()?.purge_all_data()?;
        emit(&app, "work:data_changed", Value::Null);
        ok(counts)
    });

    r.add("work:reset_source_data", |app, args| async move {
        let source: String = arg(&args, 0)?;
        WorkSource::parse(&source)?;
        let counts = get_store()?.purge_source_data(&source)?;
        emit(&app, "work:data_changed", Value::Null);
        ok(counts)
    });

    r.add("work:get_schema", |_app, _args| async move {
        ok(get_store()?.get_schema())
    });

    r.add("work:search", |_app, args| async move {
        let a: Option<WorkSearchArgs> = arg(&args, 0)?;
        ok(get_store()?.search(&a.unwrap_or_default())?)
    });

    r.add("work:get_agenda", |_app, args| async move {
        let a: Option<WorkAgendaArgs> = arg(&args, 0)?;
        ok(compute_agenda(&*get_store()?, &a.unwrap_or_default())?)
    });

    r.add("work:sync", |app, args| async move {
        install_emitter(&app);
        let a: SyncArgs = arg::<Option<SyncArgs>>(&args, 0)?.unwrap_or_default();
        let mode = match a.mode.as_deref() {
            Some("all") => SyncMode::All,
            Some("days") => SyncMode::Days,
            _ => SyncMode::Latest,
        };
        let days = (mode == SyncMode::Days).then(|| sync_days(a.days.as_ref()));
        let emitter = app.clone();
        let on_update: SyncUpdateCallback =
            Arc::new(move |states| emit(&emitter, "work:sync_states", states));
        let store = get_store()?;
        let results = match a.source.as_deref().filter(|s| !s.is_empty()) {
            None => sync_all(&store, mode, days, Some(on_update)).await?,
            Some(source) => {
                let source = WorkSource::parse(source)?;
                vec![sync_source(&store, source, mode, days, Some(on_update)).await?]
            }
        };
        emit(&app, "work:data_changed", Value::Null);
        ok(results)
    });

    r.add("work:embed_response", |_app, args| async move {
        let req_id: u64 = arg(&args, 0)?;
        let vectors: Option<Vec<Vec<f32>>> = arg(&args, 1)?;
        let error: Option<String> = arg(&args, 2)?;
        crate::work::embedding::resolve(
            req_id,
            vectors.ok_or_else(|| error.unwrap_or_else(|| "embedding failed".into())),
        );
        ok(serde_json::Value::Null)
    });
    r.add("work:backfill_embeddings", |_app, _args| async move {
        let provider = get_embedding_provider();
        let result = backfill_embeddings(&*get_store()?).await?;
        ok(json!({
            "provider": provider.model(),
            "attempted": result.attempted,
            "embedded": result.embedded,
            "skipped": result.skipped,
            "failed": result.failed,
        }))
    });

    r.add("work:semantic_search", |_app, args| async move {
        let a: SemanticSearchArgs = arg(&args, 0)?;
        let provider = get_embedding_provider();
        let limit = a.limit.unwrap_or(20.0).min(100.0).max(1.0) as usize;
        let embedding = provider.embed(vec![a.query]).await?.into_iter().next();
        let hits = match embedding {
            Some(e) => get_store()?.vector_search(&e, limit)?,
            None => Vec::new(),
        };
        ok(json!({ "provider": provider.model(), "hits": hits }))
    });

    r.add("work:rebuild_clusters", |_app, _args| async move {
        ok(rebuild_clusters(&*get_store()?)?)
    });

    r.add("work:list_clusters", |_app, _args| async move {
        ok(get_store()?.list_clusters()?)
    });

    r.add("work:cluster_members", |_app, args| async move {
        let v: Value = arg(&args, 0)?;
        let cluster_id = v
            .as_i64()
            .or_else(|| v.as_f64().filter(|f| f.fract() == 0.0).map(|f| f as i64))
            .ok_or("clusterId must be an integer")?;
        ok(get_store()?.list_cluster_members(cluster_id)?)
    });

    r.add("work:summarize_clusters", |_app, args| async move {
        let a: Option<SummarizeArgs> = arg(&args, 0)?;
        let options = SummarizeOptions {
            force: a.and_then(|a| a.force).unwrap_or(false),
            ..Default::default()
        };
        ok(summarize_clusters(&*get_store()?, options).await?)
    });

    r.add("work:relabel_clusters", |app, _args| async move {
        let options = SummarizeOptions {
            force: true,
            on_label: Some(cluster_labeled_emitter(&app)),
            ..Default::default()
        };
        let result = summarize_clusters(&*get_store()?, options).await?;
        ok(json!({ "queued": result.summarized + result.failed }))
    });

    r.add("work:relation_search", |_app, args| async move {
        let v: Value = arg(&args, 0)?;
        if !v.get("itemIds").is_some_and(Value::is_array) {
            return Err("itemIds must be an array".to_string());
        }
        let a: RelationSearchArgs = serde_json::from_value(v).map_err(|e| e.to_string())?;
        ok(relation_search(&*get_store()?, &a)?)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_sync_days_matches_js_number_coercion() {
        assert_eq!(sync_days(None), 30);
        assert_eq!(sync_days(Some(&json!(0))), 30);
        assert_eq!(sync_days(Some(&json!(7.9))), 7);
        assert_eq!(sync_days(Some(&json!(-5))), 1);
        assert_eq!(sync_days(Some(&json!("14"))), 14);
        assert_eq!(sync_days(Some(&json!(99999999))), 36500);
    }

    #[test]
    fn work_open_url_rejects_other_schemes() {
        assert_eq!(
            open_url("http://x").unwrap_err(),
            "only https:// or file:// URLs are allowed"
        );
    }

    #[test]
    fn work_string_array_validation() {
        assert_eq!(
            string_array(&json!("x"), "spaceKeys").unwrap_err(),
            "spaceKeys must be an array"
        );
        assert_eq!(string_array(&json!(["a"]), "k").unwrap(), vec!["a"]);
    }
}
