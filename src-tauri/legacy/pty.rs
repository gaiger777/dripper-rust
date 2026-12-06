use std::collections::HashMap;
use std::io::{Read, Write};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use serde::Deserialize;
use serde_json::json;
use tauri::{AppHandle, Emitter, Manager};

#[derive(Default)]
pub struct PtyState {
    sessions: Mutex<HashMap<String, Arc<Mutex<PtySession>>>>,
    shell_path: Mutex<Option<String>>,
}

struct PtySession {
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    child: Box<dyn Child + Send + Sync>,
}

#[derive(Deserialize)]
pub struct PtySpawnArgs {
    cwd: String,
    cmd: String,
    args: Vec<String>,
    cols: u16,
    rows: u16,
}

impl PtyState {
    pub fn kill_all(&self) {
        let ids = self
            .sessions
            .lock()
            .map(|sessions| sessions.keys().cloned().collect::<Vec<_>>())
            .unwrap_or_default();
        for id in ids {
            let _ = self.kill(&id);
        }
    }

    fn shell_path(&self) -> String {
        if let Ok(guard) = self.shell_path.lock() {
            if let Some(path) = guard.clone() {
                return path;
            }
        }
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
        let discovered = Command::new(&shell)
            .args(["-ilc", "command -p echo $PATH"])
            .output()
            .ok()
            .and_then(|out| String::from_utf8(out.stdout).ok())
            .and_then(|out| out.lines().last().map(|s| s.trim().to_string()))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                let home = dirs::home_dir()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default();
                [
                    format!("{home}/.bun/bin"),
                    format!("{home}/.local/bin"),
                    format!("{home}/.npm-global/bin"),
                    "/opt/homebrew/bin".into(),
                    "/opt/homebrew/sbin".into(),
                    "/usr/local/bin".into(),
                    "/usr/bin".into(),
                    "/bin".into(),
                    "/usr/sbin".into(),
                    "/sbin".into(),
                ]
                .join(":")
            });
        if let Ok(mut guard) = self.shell_path.lock() {
            *guard = Some(discovered.clone());
        }
        discovered
    }

    fn kill(&self, session_id: &str) -> Result<(), String> {
        let session = self
            .sessions
            .lock()
            .map_err(|_| "pty lock poisoned".to_string())?
            .remove(session_id);
        if let Some(session) = session {
            let mut session = session.lock().map_err(|_| "pty session lock poisoned".to_string())?;
            let _ = session.child.kill();
        }
        Ok(())
    }
}

fn shell_quote(value: &str) -> String {
    if value.is_empty() {
        return "''".into();
    }
    if value
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "_+,./:=@%^-".contains(c))
    {
        return value.into();
    }
    format!("'{}'", value.replace('\'', "'\\''"))
}

#[tauri::command]
pub fn pty_spawn(
    app: AppHandle,
    state: tauri::State<'_, crate::AppState>,
    args: PtySpawnArgs,
) -> Result<String, String> {
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
    let shell_path = state.pty.shell_path();
    let mut cmd_line = Vec::with_capacity(args.args.len() + 1);
    cmd_line.push(shell_quote(&args.cmd));
    cmd_line.extend(args.args.iter().map(|arg| shell_quote(arg)));
    let cmd_line = cmd_line.join(" ");

    let pty_system = native_pty_system();
    let pair = pty_system
        .openpty(PtySize {
            rows: args.rows,
            cols: args.cols,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|e| e.to_string())?;

    let mut command = CommandBuilder::new(shell);
    command.arg("-ilc");
    command.arg(cmd_line);
    command.cwd(args.cwd);
    command.env("TERM", "xterm-256color");
    if std::env::var("LANG").is_err() {
        command.env("LANG", "en_US.UTF-8");
    }
    let current_path = std::env::var("PATH").unwrap_or_default();
    command.env("PATH", format!("{shell_path}:{current_path}"));

    let child = pair.slave.spawn_command(command).map_err(|e| e.to_string())?;
    let mut reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
    let writer = pair.master.take_writer().map_err(|e| e.to_string())?;
    let session_id = format!("pty-{}", uuid::Uuid::new_v4().simple());
    let session = Arc::new(Mutex::new(PtySession {
        master: pair.master,
        writer,
        child,
    }));

    state
        .pty
        .sessions
        .lock()
        .map_err(|_| "pty lock poisoned".to_string())?
        .insert(session_id.clone(), session.clone());

    let data_event = format!("pty:{session_id}:data");
    let exit_event = format!("pty:{session_id}:exit");
    let app_for_reader = app.clone();
    let session_for_wait = session.clone();
    let session_id_for_wait = session_id.clone();
    thread::spawn(move || {
        let mut buf = [0u8; 8192];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    let data = String::from_utf8_lossy(&buf[..n]).into_owned();
                    let _ = app_for_reader.emit(&data_event, data);
                }
                Err(_) => break,
            }
        }
        let exit_code = session_for_wait
            .lock()
            .ok()
            .and_then(|mut s| s.child.wait().ok())
            .map(|status| status.exit_code() as i32)
            .unwrap_or(-1);
        let _ = app_for_reader.emit(&exit_event, json!({ "exitCode": exit_code }));
        if let Some(state) = app_for_reader.try_state::<crate::AppState>() {
            let _ = state.pty.sessions.lock().map(|mut sessions| {
                sessions.remove(&session_id_for_wait);
            });
        }
    });

    Ok(session_id)
}

#[tauri::command]
pub fn pty_write(
    state: tauri::State<'_, crate::AppState>,
    session_id: String,
    data: String,
) -> Result<(), String> {
    let session = state
        .pty
        .sessions
        .lock()
        .map_err(|_| "pty lock poisoned".to_string())?
        .get(&session_id)
        .cloned()
        .ok_or_else(|| "no such session".to_string())?;
    let mut session = session.lock().map_err(|_| "pty session lock poisoned".to_string())?;
    let bytes = data.as_bytes();
    let mut i = 0;
    let mut prev_was_del = false;
    while i < bytes.len() {
        let is_del = bytes[i] == 0x7f;
        let start = i;
        while i < bytes.len() && (bytes[i] == 0x7f) == is_del {
            i += 1;
        }
        if prev_was_del && !is_del {
            thread::sleep(Duration::from_millis(20));
        }
        session
            .writer
            .write_all(&bytes[start..i])
            .map_err(|e| e.to_string())?;
        session.writer.flush().map_err(|e| e.to_string())?;
        prev_was_del = is_del;
    }
    Ok(())
}

#[tauri::command]
pub fn pty_resize(
    state: tauri::State<'_, crate::AppState>,
    session_id: String,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    let session = state
        .pty
        .sessions
        .lock()
        .map_err(|_| "pty lock poisoned".to_string())?
        .get(&session_id)
        .cloned()
        .ok_or_else(|| "no such session".to_string())?;
    let session = session.lock().map_err(|_| "pty session lock poisoned".to_string())?;
    session
        .master
        .resize(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn pty_kill(state: tauri::State<'_, crate::AppState>, session_id: String) -> Result<(), String> {
    state.pty.kill(&session_id)
}
