use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};

use serde_json::{json, Value};
use tauri::AppHandle;

use crate::core::{arg, emit, err, ok, Registry};
use crate::daemon::client::{AttachEvents, AttachHandle, SpawnArgs, UploadCancel};
use crate::ipc::settings::relay_url;
use crate::remote::manager as remote;

static RSESSIONS: LazyLock<Mutex<HashMap<String, AttachHandle>>> = LazyLock::new(Default::default);
static R_NEXT_ID: AtomicU64 = AtomicU64::new(1);
// In-flight uploads, so a renderer cancel can abort the matching transfer.
static UPLOADS: LazyLock<Mutex<HashMap<String, UploadCancel>>> = LazyLock::new(Default::default);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn detach_all() {
    let handles: Vec<_> = lock(&RSESSIONS).drain().map(|(_, h)| h).collect();
    for h in handles {
        h.detach();
    }
}

// App quit: Electron's before-quit runs stopShare() + disconnect().
pub fn stop_all() {
    remote::stop_share();
    remote::disconnect();
}

async fn connect(app: AppHandle, code: String) -> Result<(), String> {
    detach_all();
    let a1 = app.clone();
    let on_sessions = Arc::new(move |sessions: Vec<Value>| emit(&a1, "remote:session:changed", sessions));
    let on_state = Arc::new(move |state: &'static str| {
        // On a drop the old attach handles are dead (their relay channels were
        // destroyed); clear them so a reconnect re-attaches cleanly. The
        // renderer re-spawns its open remote terminal when it sees "connected".
        if state == "reconnecting" || state == "disconnected" {
            detach_all();
        }
        emit(&app, "remote:connect:state", json!({ "state": state }));
    });
    remote::connect(&relay_url(), &code, on_sessions, on_state).await
}

async fn pty_spawn(app: AppHandle, p: SpawnArgs) -> Result<String, String> {
    let c = remote::remote_client().ok_or("not connected")?;
    c.ensure_up().await?;
    let key = format!("{}:{}", p.cwd, p.profile_id.as_deref().unwrap_or(""));
    let id = format!("rpty-{}", R_NEXT_ID.fetch_add(1, Ordering::SeqCst));
    let send = {
        let id = id.clone();
        Arc::new(move |suffix: &str, payload: Value| emit(&app, &format!("remote-pty:{id}:{suffix}"), payload))
    };
    let (s1, s2, s3, s4) = (send.clone(), send.clone(), send.clone(), send);
    let ev = AttachEvents {
        on_output: Box::new(move |buf| s1("data", Value::String(String::from_utf8_lossy(&buf).into_owned()))),
        on_clean_frame: Box::new(move |snap| s2("clean-frame", Value::String(snap))),
        on_size: Box::new(move |cols, rows| s3("size", json!({ "cols": cols, "rows": rows }))),
        on_exit: Box::new(move |code| s4("exit", json!({ "exitCode": code }))),
    };
    let handle = c.attach(&key, &p, ev).await?;
    lock(&RSESSIONS).insert(id.clone(), handle);
    Ok(id)
}

// Stream a local attachment to the host, returning the host path it was
// materialized at. The renderer pastes that path into the remote PTY instead
// of the (host-unreadable) local one. The file is streamed — never buffered
// whole — and progress is pushed to the renderer keyed by the upload id.
async fn upload(app: AppHandle, local_path: String, upload_id: String) -> Result<String, String> {
    let c = remote::remote_client().ok_or("not connected")?;
    let file = tokio::fs::File::open(&local_path).await.map_err(err)?;
    let size = file.metadata().await.map_err(err)?.len();
    let name = Path::new(&local_path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let cancel = UploadCancel::new();
    lock(&UPLOADS).insert(upload_id.clone(), cancel.clone());
    let id = upload_id.clone();
    let on_progress = move |sent: u64, total: u64| {
        emit(&app, "remote:upload:progress", json!({ "uploadId": id, "sent": sent, "total": total }));
    };
    let r = c.upload(&name, size, file, on_progress, Some(cancel)).await;
    lock(&UPLOADS).remove(&upload_id);
    r
}

pub fn register(r: &mut Registry) {
    r.add("remote:share:start", |app, _args| async move {
        ok(remote::start_share(&relay_url(), move |live| {
            emit(&app, "remote:share:changed", json!({ "live": live }));
        })?)
    });
    r.add("remote:share:stop", |_app, _args| async move {
        remote::stop_share();
        ok(Value::Null)
    });
    r.add("remote:share:status", |_app, _args| async move {
        let (sharing, code, live) = remote::share_status();
        ok(json!({ "sharing": sharing, "code": code, "live": live }))
    });

    r.add("remote:connect", |app, args| async move {
        let code: String = arg(&args, 0)?;
        connect(app, code).await?;
        ok(Value::Null)
    });
    r.add("remote:disconnect", |_app, _args| async move {
        detach_all();
        remote::disconnect();
        ok(Value::Null)
    });
    r.add("remote:connect:status", |_app, _args| async move {
        ok(json!({ "connected": remote::connect_status() }))
    });
    // The renderer forwards the OS `online` event so both legs recover at once
    // rather than waiting out heartbeat/backoff after a network blip.
    r.add("remote:network:online", |_app, _args| async move {
        remote::network_online();
        ok(Value::Null)
    });

    r.add("remote:session:list", |_app, _args| async move {
        let Some(c) = remote::remote_client() else { return ok(Vec::<Value>::new()) };
        ok(c.control("list", None).await?.sessions.unwrap_or_default())
    });
    r.add("remote:session:kill", |_app, args| async move {
        let key: String = arg(&args, 0)?;
        if let Some(c) = remote::remote_client() {
            c.control("kill", Some(&key)).await?;
        }
        ok(Value::Null)
    });

    r.add("remote:pty:spawn", |app, args| async move {
        let p: SpawnArgs = arg(&args, 0)?;
        ok(pty_spawn(app, p).await?)
    });
    r.add("remote:pty:write", |_app, args| async move {
        let id: String = arg(&args, 0)?;
        let data: String = arg(&args, 1)?;
        if let Some(h) = lock(&RSESSIONS).get(&id) {
            h.write(data.as_bytes());
        }
        ok(Value::Null)
    });
    r.add("remote:pty:resize", |_app, args| async move {
        let id: String = arg(&args, 0)?;
        let cols: u16 = arg(&args, 1)?;
        let rows: u16 = arg(&args, 2)?;
        if let Some(h) = lock(&RSESSIONS).get(&id) {
            h.resize(cols, rows);
        }
        ok(Value::Null)
    });
    r.add("remote:pty:kill", |_app, args| async move {
        let id: String = arg(&args, 0)?;
        let h = lock(&RSESSIONS).remove(&id);
        if let Some(h) = h {
            h.detach();
        }
        ok(Value::Null)
    });

    r.add("remote:upload", |app, args| async move {
        let local_path: String = arg(&args, 0)?;
        let upload_id: String = arg(&args, 1)?;
        ok(upload(app, local_path, upload_id).await?)
    });
    r.add("remote:upload:cancel", |_app, args| async move {
        let upload_id: String = arg(&args, 0)?;
        if let Some(c) = lock(&UPLOADS).get(&upload_id) {
            c.cancel();
        }
        ok(Value::Null)
    });
}
