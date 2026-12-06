use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use serde::Serialize;
use serde_json::{json, Value};
use sha1::{Digest, Sha1};
use tauri::AppHandle;

use crate::core::{arg, emit, home, ok, user_data, Registry};

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeStatus {
    session_id: Option<String>,
    tokens: f64,
    window_size: f64,
    used_pct: Option<f64>,
}

static WATCHER: OnceLock<Option<RecommendedWatcher>> = OnceLock::new();

fn status_dir(app: &AppHandle) -> PathBuf {
    user_data(app).join("claude-status")
}

fn hash_of(key: &str) -> String {
    hex::encode(Sha1::digest(key.as_bytes()))
}

fn file_for(app: &AppHandle, key: &str) -> PathBuf {
    status_dir(app).join(format!("{}.json", hash_of(key)))
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn num(v: &Value) -> f64 {
    v.as_f64().filter(|n| n.is_finite()).unwrap_or(0.0)
}

fn read_status(file: &Path) -> Option<ClaudeStatus> {
    let j: Value = serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()?;
    let cw = &j["context_window"];
    let u = &cw["current_usage"];
    Some(ClaudeStatus {
        session_id: j["session_id"].as_str().map(str::to_string),
        tokens: num(&u["input_tokens"]) + num(&u["cache_creation_input_tokens"]) + num(&u["cache_read_input_tokens"]),
        window_size: num(&cw["context_window_size"]),
        used_pct: cw["used_percentage"].as_f64(),
    })
}

struct UserStatusLine {
    command: String,
    padding: Option<Value>,
}

fn user_status_line(cwd: &str) -> Option<UserStatusLine> {
    let files = [
        Path::new(cwd).join(".claude").join("settings.local.json"),
        Path::new(cwd).join(".claude").join("settings.json"),
        home().join(".claude").join("settings.json"),
    ];
    files.iter().find_map(|f| {
        let j: Value = serde_json::from_str(&std::fs::read_to_string(f).ok()?).ok()?;
        let s = &j["statusLine"];
        if s["type"] != "command" {
            return None;
        }
        let command = s["command"].as_str()?.to_string();
        let padding = s["padding"].is_number().then(|| s["padding"].clone());
        Some(UserStatusLine { command, padding })
    })
}

#[derive(Serialize)]
struct StatusLine {
    #[serde(rename = "type")]
    kind: &'static str,
    command: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    padding: Option<Value>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct StatusSettings {
    status_line: StatusLine,
}

// Claude Code only exposes the context-window size and the session id of a
// running TUI to its statusLine command. Override statusLine for terminals we
// spawn: save the JSON to a per-terminal file, then pipe it to the user's own
// statusLine so the bar they see is unchanged. Follows /clear and /resume.
pub fn claude_status_args(app: &AppHandle, cwd: &str, key: &str) -> Vec<String> {
    ensure_watcher(app);
    let file = shell_quote(&file_for(app, key).to_string_lossy());
    let user = user_status_line(cwd);
    let save = format!("cat > {file}.tmp && mv {file}.tmp {file}");
    let (command, padding) = match user {
        Some(u) => (format!("{save}; ({}) < {file}", u.command), u.padding),
        None => (save, None),
    };
    let settings = StatusSettings { status_line: StatusLine { kind: "command", command, padding } };
    vec!["--settings".into(), serde_json::to_string(&settings).unwrap_or_default()]
}

fn ensure_watcher(app: &AppHandle) {
    WATCHER.get_or_init(|| {
        let dir = status_dir(app);
        let _ = std::fs::create_dir_all(&dir);
        let app = app.clone();
        let mut w = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            let Ok(ev) = res else { return };
            for p in ev.paths {
                let Some(name) = p.file_name().and_then(|n| n.to_str()) else { continue };
                let Some(stem) = name.strip_suffix(".json") else { continue };
                if let Some(status) = read_status(&p) {
                    emit(&app, &format!("claude-status:{stem}"), status);
                }
            }
        })
        .ok()?;
        w.watch(&dir, RecursiveMode::NonRecursive).ok()?;
        Some(w)
    });
}

pub fn register(r: &mut Registry) {
    r.add("claude-status:get", |app, args| async move {
        ensure_watcher(&app);
        let key: String = arg(&args, 0)?;
        ok(json!({
            "channel": format!("claude-status:{}", hash_of(&key)),
            "status": read_status(&file_for(&app, &key)),
        }))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_status_hash_and_read() {
        assert_eq!(hash_of("abc"), "a9993e364706816aba3e25717850c26c9cd0d89d");
        let dir = std::env::temp_dir().join(format!("dripper-tauri-cs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("x.json");
        std::fs::write(
            &f,
            r#"{"session_id":"s","context_window":{"context_window_size":200000,"used_percentage":12.5,
               "current_usage":{"input_tokens":10,"cache_creation_input_tokens":5,"cache_read_input_tokens":1}}}"#,
        )
        .unwrap();
        let s = serde_json::to_value(read_status(&f).unwrap()).unwrap();
        assert_eq!(s, json!({ "sessionId": "s", "tokens": 16.0, "windowSize": 200000.0, "usedPct": 12.5 }));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn claude_status_settings_json_key_order() {
        let s = StatusSettings { status_line: StatusLine { kind: "command", command: "x".into(), padding: None } };
        assert_eq!(serde_json::to_string(&s).unwrap(), r#"{"statusLine":{"type":"command","command":"x"}}"#);
    }
}
