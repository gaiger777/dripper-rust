use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, OnceLock};

use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager};

pub type IpcResult = Result<Value, String>;
type BoxFut = Pin<Box<dyn Future<Output = IpcResult> + Send>>;
type Handler = Arc<dyn Fn(AppHandle, Vec<Value>) -> BoxFut + Send + Sync>;

// Electron channel name → handler. The renderer's api.ts (a verbatim copy of
// electron/preload.ts) calls ipcRenderer.invoke(channel, ...args); the shim
// forwards that to the single `ipc` command, which dispatches here.
#[derive(Default)]
pub struct Registry {
    handlers: HashMap<&'static str, Handler>,
}

impl Registry {
    pub fn add<F, Fut>(&mut self, channel: &'static str, f: F)
    where
        F: Fn(AppHandle, Vec<Value>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = IpcResult> + Send + 'static,
    {
        let prev = self
            .handlers
            .insert(channel, Arc::new(move |app, args| Box::pin(f(app, args))));
        assert!(prev.is_none(), "duplicate ipc channel {channel}");
    }

    pub fn channels(&self) -> Vec<&'static str> {
        self.handlers.keys().copied().collect()
    }
}

static REGISTRY: OnceLock<Registry> = OnceLock::new();
static APP: OnceLock<AppHandle> = OnceLock::new();

pub fn set_app(app: AppHandle) {
    let _ = APP.set(app);
}

// For background work that must reach the renderer outside a handler.
pub fn app() -> Option<&'static AppHandle> {
    APP.get()
}

pub fn install(r: Registry) {
    let _ = REGISTRY.set(r);
}

#[tauri::command]
pub async fn ipc(app: AppHandle, channel: String, args: Vec<Value>) -> IpcResult {
    let h = REGISTRY
        .get()
        .and_then(|r| r.handlers.get(channel.as_str()).cloned())
        .ok_or_else(|| format!("Error: no handler for {channel}"))?;
    h(app, args).await.map_err(|e| {
        if e.starts_with("Error:") {
            e
        } else {
            format!("Error: {e}")
        }
    })
}

// Positional argument `i`, deserialized. Missing → JSON null, so Option<T>
// parameters behave like an omitted JS argument.
pub fn arg<T: DeserializeOwned>(args: &[Value], i: usize) -> Result<T, String> {
    let v = args.get(i).cloned().unwrap_or(Value::Null);
    serde_json::from_value(v).map_err(|e| format!("bad argument {i}: {e}"))
}

pub fn ok<T: Serialize>(v: T) -> IpcResult {
    serde_json::to_value(v).map_err(|e| e.to_string())
}

// Every push rides one Tauri event so the renderer shim sees them in emit
// order and can hold a terminal's first frames until its listener exists
// (Electron's ordered IPC guaranteed that; Tauri's command replies and events
// travel separately). See src/tauri/ipcRenderer.ts.
pub fn emit<T: Serialize + Clone>(app: &AppHandle, channel: &str, payload: T) {
    let _ = app.emit(
        "ipc-event",
        serde_json::json!({ "channel": channel, "payload": payload }),
    );
}

pub fn home() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"))
}

// Electron's ~/.dripper, isolated so both apps can run side by side without
// sharing a daemon socket or racing on jobs.json. See import_from_electron().
pub fn dripper_home() -> PathBuf {
    home().join(".dripper-tauri")
}

// Electron's app.getPath("userData").
pub fn user_data(app: &AppHandle) -> PathBuf {
    app.path()
        .app_data_dir()
        .unwrap_or_else(|_| dripper_home().join("userData"))
}

pub fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
