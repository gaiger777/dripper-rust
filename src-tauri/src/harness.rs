use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::thread;
use std::time::Duration;

use serde_json::{json, Value};
use tauri::{AppHandle, Emitter};

#[derive(Default)]
pub struct HarnessState {
    subscriptions: Mutex<HashMap<String, Arc<SubscriptionControl>>>,
}

struct SubscriptionControl {
    stop: AtomicBool,
}

impl HarnessState {
    pub fn shutdown(&self) {
        if let Ok(subs) = self.subscriptions.lock() {
            for sub in subs.values() {
                sub.stop.store(true, Ordering::SeqCst);
            }
        }
    }
}

fn session_id_from_path(path: &Path) -> String {
    path.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn sanitize_cwd(project_root: &str, agent: &str) -> String {
    if agent == "claude" {
        project_root.replace(['/', '.'], "-")
    } else {
        project_root
            .trim_start_matches('/')
            .replace(['/', '.'], "-")
    }
}

fn transcript_dirs_for(agent: &str, project_root: Option<&str>) -> Vec<PathBuf> {
    let Some(project_root) = project_root else {
        return Vec::new();
    };
    let Some(home) = dirs::home_dir() else {
        return Vec::new();
    };
    if agent == "claude" {
        vec![home
            .join(".claude/projects")
            .join(sanitize_cwd(project_root, agent))]
    } else {
        vec![home
            .join(".cursor/projects")
            .join(sanitize_cwd(project_root, agent))
            .join("agent-transcripts")]
    }
}

fn find_jsonl_files(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for dir in dirs {
        let mut stack = vec![dir.clone()];
        while let Some(path) = stack.pop() {
            let Ok(entries) = fs::read_dir(&path) else {
                continue;
            };
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    stack.push(p);
                } else if p.extension().is_some_and(|ext| ext == "jsonl") {
                    out.push(p);
                }
            }
        }
    }
    out
}

#[tauri::command]
pub fn harness_list_sessions(agent: String, project_root: Option<String>) -> Vec<Value> {
    let dirs = transcript_dirs_for(&agent, project_root.as_deref());
    let mut sessions = Vec::new();
    for file in find_jsonl_files(&dirs) {
        if let Ok(meta) = fs::metadata(&file) {
            let updated = meta
                .modified()
                .ok()
                .map(jiff_iso)
                .unwrap_or_else(|| chrono::Utc::now().to_rfc3339());
            let started = meta.created().ok().map(jiff_iso).unwrap_or_else(|| updated.clone());
            sessions.push(json!({
                "agent": agent,
                "sessionId": session_id_from_path(&file),
                "jsonlPath": file.to_string_lossy(),
                "startedAt": started,
                "updatedAt": updated,
                "lineCount": 0
            }));
        }
    }
    sessions.sort_by(|a, b| b["updatedAt"].as_str().cmp(&a["updatedAt"].as_str()));
    sessions
}

fn jiff_iso(time: std::time::SystemTime) -> String {
    chrono::DateTime::<chrono::Utc>::from(time).to_rfc3339()
}

fn parse_slash_command(text: &str) -> Option<String> {
    let rest = text.trim_start().strip_prefix('/')?;
    let name: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ':'))
        .collect();
    (!name.is_empty()).then_some(name)
}

fn command_from_text(text: &str) -> Option<String> {
    parse_slash_command(text)
        .or_else(|| {
            text.find("<command-name>")
                .and_then(|idx| parse_slash_command(&text[idx + "<command-name>".len()..]))
        })
        .or_else(|| {
            text.find("<user_query>")
                .and_then(|idx| parse_slash_command(&text[idx + "<user_query>".len()..]))
        })
}

fn command_path_for(command: &str, agent: &str, project_root: Option<&str>, home: &Path) -> String {
    let dir = if agent == "claude" { ".claude" } else { ".cursor" };
    project_root
        .map(|r| PathBuf::from(r).join(dir).join("commands").join(format!("{command}.md")))
        .unwrap_or_else(|| home.join(dir).join("commands").join(format!("{command}.md")))
        .to_string_lossy()
        .into_owned()
}

fn scan_user_text(
    text: &str,
    agent: &str,
    session_id: &str,
    project_root: Option<&str>,
    home: &Path,
    at: &str,
    events: &mut Vec<Value>,
) {
    if let Some(cmd) = command_from_text(text) {
        let path = command_path_for(&cmd, agent, project_root, home);
        events.push(json!({ "kind": "live", "agent": agent, "sessionId": session_id, "resourceKind": "command", "name": cmd, "path": path, "at": at }));
    }

    if let Some((_, rest)) = text.split_once("Base directory for this skill:") {
        if let Some(base) = rest.split_whitespace().next().filter(|p| p.contains("/skills")) {
            if let Some(name) = Path::new(base).file_name().and_then(|n| n.to_str()) {
                let path = PathBuf::from(base).join("SKILL.md").to_string_lossy().into_owned();
                events.push(json!({ "kind": "live", "agent": agent, "sessionId": session_id, "resourceKind": "skill", "name": name, "path": path, "at": at }));
            }
        }
    }

    let mut seen_skills = HashSet::new();
    let mut pending_skill: Option<String> = None;
    let mut seen_commands = HashSet::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(name) = trimmed.strip_prefix("Skill Name:") {
            let name = name.trim();
            if !name.is_empty() {
                pending_skill = Some(name.to_string());
            }
            continue;
        }
        if let Some(path) = trimmed.strip_prefix("Path:") {
            if let Some(name) = pending_skill.take() {
                if seen_skills.insert(name.clone()) {
                    let path = path.trim();
                    events.push(json!({ "kind": "live", "agent": agent, "sessionId": session_id, "resourceKind": "skill", "name": name, "path": path, "at": at }));
                }
            }
            continue;
        }
        if let Some(name) = trimmed.strip_prefix("--- Cursor Command:") {
            let name = name.trim().trim_end_matches("---").trim();
            if !name.is_empty() && seen_commands.insert(name.to_string()) {
                let path = command_path_for(name, agent, project_root, home);
                events.push(json!({ "kind": "live", "agent": agent, "sessionId": session_id, "resourceKind": "command", "name": name, "path": path, "at": at }));
            }
        }
    }
}

fn extract_events_from_line(line: &str, agent: &str, session_id: &str, project_root: Option<&str>) -> Vec<Value> {
    let Ok(obj) = serde_json::from_str::<Value>(line) else {
        return Vec::new();
    };
    let role = obj.get("role").or_else(|| obj.get("type")).and_then(Value::as_str);
    let at = obj
        .get("timestamp")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| chrono::Utc::now().to_rfc3339());
    let Some(content) = obj.pointer("/message/content") else {
        return Vec::new();
    };
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from(""));
    let mut events = vec![json!({
        "kind": "session_active",
        "agent": agent,
        "sessionId": session_id,
        "at": at
    })];
    let Some(parts) = content.as_array() else {
        if role == Some("user") {
            if let Some(text) = content.as_str() {
                scan_user_text(text, agent, session_id, project_root, &home, &at, &mut events);
            }
        }
        return events;
    };
    for part in parts {
        if part.get("type").and_then(Value::as_str) == Some("tool_use") {
            let name = part.get("name").and_then(Value::as_str).unwrap_or("");
            let input = part.get("input").unwrap_or(&Value::Null);
            if name == "Skill" {
                if let Some(skill) = input.get("skill").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    let stem = skill.rsplit(':').next().unwrap_or(skill);
                    let p = if agent == "claude" {
                        project_root
                            .map(|r| PathBuf::from(r).join(".claude/skills").join(stem).join("SKILL.md"))
                            .unwrap_or_else(|| home.join(".claude/skills").join(stem).join("SKILL.md"))
                    } else {
                        project_root
                            .map(|r| PathBuf::from(r).join(".cursor/skills").join(stem).join("SKILL.md"))
                            .unwrap_or_else(|| home.join(".cursor/skills-cursor").join(stem).join("SKILL.md"))
                    };
                    events.push(json!({ "kind": "live", "agent": agent, "sessionId": session_id, "resourceKind": "skill", "name": skill, "path": p.to_string_lossy(), "at": at }));
                }
            } else if matches!(name, "Agent" | "Task" | "Subagent") {
                if let Some(agent_name) = input.get("subagent_type").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    let dir = if agent == "claude" { ".claude" } else { ".cursor" };
                    let p = project_root
                        .map(|r| PathBuf::from(r).join(dir).join("agents").join(format!("{agent_name}.md")))
                        .unwrap_or_else(|| home.join(dir).join("agents").join(format!("{agent_name}.md")));
                    events.push(json!({ "kind": "live", "agent": agent, "sessionId": session_id, "resourceKind": "agent", "name": agent_name, "path": p.to_string_lossy(), "at": at }));
                }
            } else if matches!(name, "Read" | "Edit" | "Write" | "ReadFile" | "WriteFile") {
                let file_path = input
                    .get("file_path")
                    .or_else(|| input.get("path"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if let Some(kind) = classify_touched_path(file_path) {
                    if matches!(name, "Read" | "ReadFile") && kind == "skill" {
                        if let Some(skill_name) = skill_name_from_path(file_path) {
                            events.push(json!({ "kind": "live", "agent": agent, "sessionId": session_id, "resourceKind": "skill", "name": skill_name, "path": file_path, "at": at }));
                            continue;
                        }
                    }
                    events.push(json!({ "kind": "touched", "agent": agent, "resourceKind": kind, "path": file_path, "at": at }));
                }
            }
        } else if role == Some("user") && part.get("type").and_then(Value::as_str) == Some("text") {
            if let Some(text) = part.get("text").and_then(Value::as_str) {
                scan_user_text(text, agent, session_id, project_root, &home, &at, &mut events);
            }
        }
    }
    events
}

fn classify_touched_path(path: &str) -> Option<&'static str> {
    if path.is_empty() {
        return None;
    }
    if path.ends_with("/AGENTS.md") {
        return Some("agentsmd");
    }
    if path.ends_with("/CLAUDE.md") {
        return Some("claudemd");
    }
    if path.contains("/skills") && path.ends_with(".md") {
        return Some("skill");
    }
    if path.contains("/agents/") && path.ends_with(".md") {
        return Some("agent");
    }
    if path.contains("/commands/") && path.ends_with(".md") {
        return Some("command");
    }
    None
}

fn skill_name_from_path(path: &str) -> Option<String> {
    let path = Path::new(path);
    if path.file_name().and_then(|name| name.to_str()) == Some("SKILL.md") {
        return path
            .parent()
            .and_then(|parent| parent.file_name())
            .and_then(|name| name.to_str())
            .map(str::to_string);
    }
    path.file_stem()
        .and_then(|name| name.to_str())
        .map(str::to_string)
}

fn read_tail_events(file: &Path, agent: &str, project_root: Option<&str>) -> Vec<Value> {
    let Ok(body) = fs::read_to_string(file) else {
        return Vec::new();
    };
    let session_id = session_id_from_path(file);
    body.lines()
        .rev()
        .take(200)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .flat_map(|line| extract_events_from_line(line, agent, &session_id, project_root))
        .collect()
}

#[tauri::command]
pub fn harness_subscribe(
    app: AppHandle,
    state: tauri::State<'_, crate::AppState>,
    agent: String,
    project_root: Option<String>,
) -> Result<String, String> {
    let id = format!("sub-{}", uuid::Uuid::new_v4().simple());
    let control = Arc::new(SubscriptionControl {
        stop: AtomicBool::new(false),
    });
    state
        .harness
        .subscriptions
        .lock()
        .map_err(|_| "harness lock poisoned".to_string())?
        .insert(id.clone(), control.clone());
    let sub_id = id.clone();
    thread::spawn(move || {
        let dirs = transcript_dirs_for(&agent, project_root.as_deref());
        let mut offsets: HashMap<PathBuf, u64> = HashMap::new();
        let mut seen_sessions = HashSet::new();
        while !control.stop.load(Ordering::SeqCst) {
            for file in find_jsonl_files(&dirs) {
                let session_id = session_id_from_path(&file);
                if seen_sessions.insert(session_id.clone()) {
                    let at = fs::metadata(&file)
                        .and_then(|m| m.created())
                        .map(jiff_iso)
                        .unwrap_or_else(|_| chrono::Utc::now().to_rfc3339());
                    let _ = app.emit("harness:event", json!({ "subId": sub_id, "ev": { "kind": "session_started", "agent": agent, "sessionId": session_id, "at": at } }));
                    for ev in read_tail_events(&file, &agent, project_root.as_deref()) {
                        let _ = app.emit("harness:event", json!({ "subId": sub_id, "ev": ev }));
                    }
                }
                let size = fs::metadata(&file).map(|m| m.len()).unwrap_or(0);
                let start = offsets.get(&file).copied().unwrap_or(size);
                if size > start {
                    if let Ok(mut f) = File::open(&file) {
                        let _ = f.seek(SeekFrom::Start(start));
                        let reader = BufReader::new(f);
                        for line in reader.lines().map_while(Result::ok) {
                            for ev in extract_events_from_line(&line, &agent, &session_id, project_root.as_deref()) {
                                let _ = app.emit("harness:event", json!({ "subId": sub_id, "ev": ev }));
                            }
                        }
                    }
                }
                offsets.insert(file, size);
            }
            thread::sleep(Duration::from_millis(750));
        }
    });
    Ok(id)
}

#[tauri::command]
pub fn harness_unsubscribe(state: tauri::State<'_, crate::AppState>, id: String) -> Result<(), String> {
    if let Ok(mut subs) = state.harness.subscriptions.lock() {
        if let Some(control) = subs.remove(&id) {
            control.stop.store(true, Ordering::SeqCst);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parsed_transcript_line_emits_session_active_event() {
        let line = r#"{"role":"assistant","message":{"content":[{"type":"text","text":"working"}]},"timestamp":"2026-05-18T13:09:00Z"}"#;

        let events = extract_events_from_line(line, "claude", "session-1", Some("/tmp/project"));

        assert_eq!(events.len(), 1);
        assert_eq!(events[0]["kind"], "session_active");
        assert_eq!(events[0]["agent"], "claude");
        assert_eq!(events[0]["sessionId"], "session-1");
        assert_eq!(events[0]["at"], "2026-05-18T13:09:00Z");
    }

    #[test]
    fn string_user_content_emits_session_active_and_slash_command() {
        let line = r#"{"role":"user","message":{"content":"<user_query>\n/bootstrap"},"timestamp":"2026-05-18T13:09:00Z"}"#;

        let events = extract_events_from_line(line, "claude", "session-1", Some("/tmp/project"));

        assert_eq!(events.len(), 2);
        assert_eq!(events[0]["kind"], "session_active");
        assert_eq!(events[1]["kind"], "live");
        assert_eq!(events[1]["resourceKind"], "command");
        assert_eq!(events[1]["name"], "bootstrap");
        assert_eq!(events[1]["path"], "/tmp/project/.claude/commands/bootstrap.md");
    }

    #[test]
    fn cursor_inline_skill_block_emits_live_skill_event() {
        let line = r#"{"role":"user","message":{"content":"Skill Name: security-review\nPath: /Users/mskim/.cursor/skills-cursor/security-review/SKILL.md"},"timestamp":"2026-05-18T13:09:00Z"}"#;

        let events = extract_events_from_line(line, "cursor", "session-1", Some("/tmp/project"));

        assert_eq!(events.len(), 2);
        assert_eq!(events[0]["kind"], "session_active");
        assert_eq!(events[1]["kind"], "live");
        assert_eq!(events[1]["resourceKind"], "skill");
        assert_eq!(events[1]["name"], "security-review");
        assert_eq!(
            events[1]["path"],
            "/Users/mskim/.cursor/skills-cursor/security-review/SKILL.md"
        );
    }

    #[test]
    fn readfile_skill_md_emits_live_skill_event() {
        let line = r#"{"role":"assistant","message":{"content":[{"type":"tool_use","name":"ReadFile","input":{"path":"/Users/mskim/.claude/skills/security-review/SKILL.md"}}]},"timestamp":"2026-05-18T13:09:00Z"}"#;

        let events = extract_events_from_line(line, "claude", "session-1", Some("/tmp/project"));

        assert_eq!(events.len(), 2);
        assert_eq!(events[0]["kind"], "session_active");
        assert_eq!(events[1]["kind"], "live");
        assert_eq!(events[1]["resourceKind"], "skill");
        assert_eq!(events[1]["name"], "security-review");
        assert_eq!(
            events[1]["path"],
            "/Users/mskim/.claude/skills/security-review/SKILL.md"
        );
        assert_eq!(events[1]["sessionId"], "session-1");
    }
}
