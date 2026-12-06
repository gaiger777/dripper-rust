use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{json, Value};
use tauri::AppHandle;

use crate::core::{arg, emit, ok, Registry};
use crate::daemon::client::{self, AttachEvents, AttachHandle, SpawnArgs};
use crate::ipc::claude_status::claude_status_args;

type ProfileHandler = Arc<dyn Fn(&str) + Send + Sync>;

// When the PTY for `profile_id` stops emitting bytes for this long, treat the
// in-flight turn as visually done (faster than the JSONL-derived turn_ended
// for cursor-agent). The PTY lives in the daemon, so this timer runs off the
// daemon's OUTPUT frames instead of a local proc.onData.
const PTY_QUIET_MS: Duration = Duration::from_millis(12_000);


static PROFILE_EXIT: Mutex<Option<ProfileHandler>> = Mutex::new(None);
static PTY_QUIET: Mutex<Option<ProfileHandler>> = Mutex::new(None);
static NEXT_ID: AtomicU64 = AtomicU64::new(0);

// Routing id → local attachment. The PTY itself lives in the daemon; this map
// only tracks the per-Terminal socket attachment so we can route write/resize
// and tear it down. Detaching here does NOT kill the daemon session — that's
// the whole point of survival; explicit kill goes through the control channel.
static SESSIONS: LazyLock<Mutex<HashMap<String, LocalSession>>> = LazyLock::new(Default::default);

struct LocalSession {
    handle: AttachHandle,
    quiet: Arc<Quiet>,
}

#[derive(Default)]
struct Quiet {
    last: Mutex<Option<Instant>>,
    running: Mutex<bool>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn set_profile_exit_handler(f: Option<ProfileHandler>) {
    *lock(&PROFILE_EXIT) = f;
}

pub fn set_pty_quiet_handler(f: Option<ProfileHandler>) {
    *lock(&PTY_QUIET) = f;
}

fn schedule_quiet(q: &Arc<Quiet>, profile_id: &Option<String>) {
    let Some(pid) = profile_id.clone() else { return };
    if lock(&PTY_QUIET).is_none() {
        return;
    }
    *lock(&q.last) = Some(Instant::now());
    let mut running = lock(&q.running);
    if *running {
        return;
    }
    *running = true;
    let q = q.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            let Some(last) = *lock(&q.last) else {
                *lock(&q.running) = false;
                return;
            };
            let due = last + PTY_QUIET_MS;
            let now = Instant::now();
            if now < due {
                tokio::time::sleep(due - now).await;
                continue;
            }
            *lock(&q.last) = None;
            *lock(&q.running) = false;
            let h = lock(&PTY_QUIET).clone();
            if let Some(h) = h {
                h(&pid);
            }
            return;
        }
    });
}

fn clear_quiet(q: &Quiet) {
    *lock(&q.last) = None;
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PtySpawnArgs {
    #[serde(flatten)]
    spawn: SpawnArgs,
    #[serde(default)]
    claude_status: Option<bool>,
}

async fn spawn(app: AppHandle, a: PtySpawnArgs) -> Result<String, String> {
    let dc = client::local();
    dc.ensure_up().await?;
    let mut p = a.spawn;
    let key = format!("{}:{}", p.cwd, p.profile_id.as_deref().unwrap_or(""));
    if a.claude_status == Some(true) {
        p.args.extend(claude_status_args(&app, &p.cwd, &key));
    }
    let session_id = format!("pty-{}", NEXT_ID.fetch_add(1, Ordering::SeqCst));
    let quiet = Arc::new(Quiet::default());
    let profile_id = p.profile_id.clone();

    let ev = {
        let (a1, a2, a3, a4) = (app.clone(), app.clone(), app.clone(), app.clone());
        let (id1, id2, id3, id4) = (session_id.clone(), session_id.clone(), session_id.clone(), session_id.clone());
        let (q1, q4) = (quiet.clone(), quiet.clone());
        let (pid1, pid4) = (profile_id.clone(), profile_id.clone());
        AttachEvents {
            on_output: Box::new(move |buf| {
                let s = String::from_utf8_lossy(&buf).into_owned();
                emit(&a1, &format!("pty:{id1}:data"), Value::String(s));
                schedule_quiet(&q1, &pid1);
            }),
            // Fires on (re-)attach with a serialized clean screen frame. An
            // empty model (fresh spawn) sends none, so the renderer falls back
            // to its one-shot startup scrollback wipe instead.
            on_clean_frame: Box::new(move |snap| {
                emit(&a2, &format!("pty:{id2}:clean-frame"), Value::String(snap));
            }),
            on_size: Box::new(move |cols, rows| {
                emit(&a3, &format!("pty:{id3}:size"), json!({ "cols": cols, "rows": rows }));
            }),
            on_exit: Box::new(move |code| {
                emit(&a4, &format!("pty:{id4}:exit"), json!({ "exitCode": code }));
                clear_quiet(&q4);
                lock(&SESSIONS).remove(&id4);
                if let Some(pid) = &pid4 {
                    let h = lock(&PROFILE_EXIT).clone();
                    if let Some(h) = h {
                        h(pid);
                    }
                }
            }),
        }
    };
    let handle = dc.attach(&key, &p, ev).await?;
    lock(&SESSIONS).insert(session_id.clone(), LocalSession { handle, quiet });
    Ok(session_id)
}

// IME \x7f-splitting lives in the daemon's write path (spawn.rs), so this
// just forwards the raw bytes as an INPUT frame.
fn write(session_id: &str, data: &str) {
    if let Some(s) = lock(&SESSIONS).get(session_id) {
        s.handle.write(data.as_bytes());
    }
}

fn resize(session_id: &str, cols: u16, rows: u16) {
    if let Some(s) = lock(&SESSIONS).get(session_id) {
        s.handle.resize(cols, rows);
    }
}

// Detach the renderer's attachment; the daemon session survives in the
// background (re-attachable). Explicit kill is a control op, not this.
fn kill(session_id: &str) {
    let Some(s) = lock(&SESSIONS).remove(session_id) else { return };
    clear_quiet(&s.quiet);
    s.handle.detach();
}

// On app quit, detach every attachment (sessions survive in the daemon).
pub fn kill_all_sessions() {
    let ids: Vec<String> = lock(&SESSIONS).keys().cloned().collect();
    for id in ids {
        kill(&id);
    }
}

pub fn register(r: &mut Registry) {
    r.add("pty:spawn", |app, args| async move {
        crate::ipc::session::ensure_subscribed(&app);
        let a: PtySpawnArgs = arg(&args, 0)?;
        ok(spawn(app, a).await?)
    });
    r.add("pty:write", |_app, args| async move {
        let id: String = arg(&args, 0)?;
        let data: String = arg(&args, 1)?;
        write(&id, &data);
        ok(())
    });
    r.add("pty:resize", |_app, args| async move {
        let id: String = arg(&args, 0)?;
        let cols: u16 = arg(&args, 1)?;
        let rows: u16 = arg(&args, 2)?;
        resize(&id, cols, rows);
        ok(())
    });
    r.add("pty:kill", |_app, args| async move {
        let id: String = arg(&args, 0)?;
        kill(&id);
        ok(())
    });
}
