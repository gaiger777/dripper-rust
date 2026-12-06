use std::path::PathBuf;
use std::sync::OnceLock;

use serde_json::{Map, Value};
use tauri::AppHandle;

use crate::core::{arg, dripper_home, emit, ok, Registry};
use crate::daemon::client::{self, Subscription};
use crate::ipc::pty::kill_all_sessions;

static SUBSCRIPTION: OnceLock<Subscription> = OnceLock::new();

fn settings_file() -> PathBuf {
    dripper_home().join("settings.json")
}

// Stored in dripper_home()/settings.json (separate from the renderer's
// userData AppSettings) so the daemon-survival lifecycle reads the same file
// the rest of the daemon state uses.
pub fn get_keep_alive() -> bool {
    std::fs::read_to_string(settings_file())
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .map_or(true, |j| j.get("keepSessionsOnQuit") != Some(&Value::Bool(false)))
}

fn set_keep_alive(v: bool) -> Result<(), String> {
    let mut j = std::fs::read_to_string(settings_file())
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_else(Map::new);
    j.insert("keepSessionsOnQuit".into(), Value::Bool(v));
    std::fs::create_dir_all(dripper_home()).map_err(|e| e.to_string())?;
    let body = serde_json::to_string_pretty(&j).map_err(|e| e.to_string())?;
    std::fs::write(settings_file(), body).map_err(|e| e.to_string())
}

// Forward daemon registry changes to the renderer as session:changed. Electron
// wires this at startup; here it starts the first time a session/pty handler
// runs, since register() has no AppHandle.
pub(crate) fn ensure_subscribed(app: &AppHandle) {
    SUBSCRIPTION.get_or_init(|| {
        let app = app.clone();
        client::local().subscribe(move |sessions| emit(&app, "session:changed", sessions))
    });
}

// On quit/close: keepAlive ON → detach only (daemon sessions survive for the
// next launch); OFF → kill the daemon process, which takes all its PTYs down.
pub fn teardown_sessions() {
    if get_keep_alive() {
        kill_all_sessions();
    } else {
        client::local().kill_daemon();
    }
}

pub fn register(r: &mut Registry) {
    r.add("session:list", |app, _args| async move {
        ensure_subscribed(&app);
        let resp = client::local().control("list", None).await?;
        ok(resp.sessions.unwrap_or_default())
    });
    r.add("session:kill", |app, args| async move {
        ensure_subscribed(&app);
        let key: String = arg(&args, 0)?;
        client::local().control("kill", Some(&key)).await?;
        ok(())
    });
    r.add("session:killAll", |app, _args| async move {
        ensure_subscribed(&app);
        client::local().control("killAll", None).await?;
        ok(())
    });
    r.add("session:getKeepAlive", |app, _args| async move {
        ensure_subscribed(&app);
        ok(get_keep_alive())
    });
    r.add("session:setKeepAlive", |app, args| async move {
        ensure_subscribed(&app);
        let v: bool = arg(&args, 0)?;
        set_keep_alive(v)?;
        ok(())
    });
}
