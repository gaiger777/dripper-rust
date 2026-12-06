use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::Serialize;
use serde_json::{Map, Value};

use crate::core::{arg, ok, Registry};
use crate::ipc::harness_parser::{agy_user_text, js_slice, js_trim, strip_user_query_wrap};
use crate::ipc::harness_paths::{agy_brain_transcript, codex_session_cwd, transcript_dirs_for};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistorySessionMeta {
    pub session_id: String,
    pub jsonl_path: String,
    pub mtime_ms: f64,
    pub size_bytes: u64,
    pub first_prompt_preview: Option<String>,
    pub first_prompt_at: Option<String>,
    pub git_branch: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct HistoryToolCall {
    pub name: String,
    pub input: Value,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryTurn {
    pub role: &'static str,
    pub text: String,
    pub at: String,
    // Electron leaves `model` off user turns entirely; assistant turns carry
    // it as string|null.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<HistoryToolCall>>,
}

impl HistoryTurn {
    fn user(text: String, at: String) -> Self {
        Self {
            role: "user",
            text,
            at,
            model: None,
            tool_calls: None,
        }
    }

    fn assistant(
        text: String,
        at: String,
        model: Option<String>,
        tool_calls: Vec<HistoryToolCall>,
    ) -> Self {
        Self {
            role: "assistant",
            text,
            at,
            model: Some(model),
            tool_calls: (!tool_calls.is_empty()).then_some(tool_calls),
        }
    }
}

#[derive(Debug, Default, PartialEq)]
struct Head {
    preview: Option<String>,
    at: Option<String>,
    git_branch: Option<String>,
}

type Obj = Map<String, Value>;

const FIRST_PROMPT_PREVIEW_BYTES: u64 = 32 * 1024;
const CODEX_PREVIEW_BYTES: u64 = 256 * 1024;

fn get_str<'a>(o: &'a Obj, k: &str) -> Option<&'a str> {
    o.get(k).and_then(Value::as_str)
}

fn parse_obj(line: &str) -> Option<Obj> {
    match serde_json::from_str(line) {
        Ok(Value::Object(o)) => Some(o),
        _ => None,
    }
}

fn as_content_string(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(parts)) => parts
            .iter()
            .filter_map(Value::as_object)
            .filter(|p| get_str(p, "type") == Some("text"))
            .filter_map(|p| get_str(p, "text"))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

// Slash commands and local-command output wrappers aren't prompts the user
// typed, so the session card preview skips them.
fn is_meaningful_user_text(text: &str) -> bool {
    let t = js_trim(text);
    !t.is_empty() && !t.starts_with("<command-name>") && !t.starts_with("<local-command-stdout>")
}

// Claude tags each line with `type`; cursor tags it with `role` at the same
// level. Normalize so the rest of this file can branch on a single role string.
fn outer_role(ev: &Obj) -> Option<&str> {
    get_str(ev, "role").or_else(|| get_str(ev, "type"))
}

// gemini stores user content as `[{text}]` parts (no `type:"text"` tag) and
// completed answers as a bare string.
fn gemini_content_text(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(parts)) => parts
            .iter()
            .filter_map(|p| p.as_object().and_then(|o| get_str(o, "text")))
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

fn preview_of(txt: &str) -> String {
    if txt.encode_utf16().count() > 240 {
        format!("{}…", js_slice(txt, 240))
    } else {
        txt.to_string()
    }
}

// JS `!gitBranch`: an empty branch string counts as unset.
fn unset(b: &Option<String>) -> bool {
    b.as_deref().map_or(true, str::is_empty)
}

fn read_head(path: &Path, max: u64) -> Option<String> {
    let mut buf = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(max)
        .read_to_end(&mut buf)
        .ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

fn first_user_prompt_preview(text: &str) -> Head {
    let mut git_branch: Option<String> = None;
    for ln in text.split('\n').filter(|l| !l.is_empty()) {
        let Some(ev) = parse_obj(ln) else { continue };
        if let Some(b) = get_str(&ev, "gitBranch").filter(|_| unset(&git_branch)) {
            git_branch = Some(b.to_string());
        }
        if outer_role(&ev) != Some("user") {
            continue;
        }
        let Some(msg) = ev.get("message").filter(|m| truthy(m)) else {
            continue;
        };
        let txt = strip_user_query_wrap(&as_content_string(msg.get("content")));
        if is_meaningful_user_text(&txt) {
            return Head {
                preview: Some(preview_of(&txt)),
                at: get_str(&ev, "timestamp").map(String::from),
                git_branch,
            };
        }
    }
    Head {
        git_branch,
        ..Head::default()
    }
}

// codex buries the first typed prompt behind a large preamble (session_meta
// embeds the full base-instructions, ~22KB), so it reads a wider window and
// pulls the preview + git branch from the codex line shapes instead.
fn codex_first_prompt(text: &str) -> Head {
    let mut git_branch: Option<String> = None;
    for ln in text.split('\n').filter(|l| !l.is_empty()) {
        let Some(ev) = parse_obj(ln) else { continue };
        let payload = ev.get("payload").and_then(Value::as_object);
        let ty = get_str(&ev, "type");
        let branch = payload
            .and_then(|p| p.get("git"))
            .and_then(|g| g.get("branch"))
            .and_then(Value::as_str);
        if let Some(b) = branch.filter(|_| ty == Some("session_meta") && unset(&git_branch)) {
            git_branch = Some(b.to_string());
        }
        let Some(p) = payload.filter(|_| ty == Some("event_msg")) else {
            continue;
        };
        if get_str(p, "type") == Some("user_message") {
            let txt = js_trim(get_str(p, "message").unwrap_or(""));
            if !txt.is_empty() {
                return Head {
                    preview: Some(preview_of(txt)),
                    at: get_str(&ev, "timestamp").map(String::from),
                    git_branch,
                };
            }
        }
    }
    Head {
        git_branch,
        ..Head::default()
    }
}

// Claude writes session transcripts flat under <projectDir>/*.jsonl, but cursor
// nests each session in its own folder (and subagents one level deeper). Walk
// recursively so resolution doesn't depend on any one agent's layout.
fn collect_jsonl_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = vec![];
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for ent in entries.flatten() {
        let Ok(ft) = ent.file_type() else { continue };
        let full = ent.path();
        if ft.is_dir() {
            out.extend(collect_jsonl_files(&full));
        } else if ft.is_file() && ent.file_name().to_string_lossy().ends_with(".jsonl") {
            out.push(full);
        }
    }
    out
}

fn basename_jsonl(p: &Path) -> String {
    let name = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    name.strip_suffix(".jsonl").unwrap_or(&name).to_string()
}

// A codex rollout file (vs claude/cursor) — its line shape is entirely
// different, so the reader/preview must branch on this.
fn is_codex_rollout(p: &str) -> bool {
    p.contains("/.codex/sessions/")
}

fn is_agy_brain_transcript(p: &str) -> bool {
    p.contains("/antigravity-cli/brain/")
}

fn session_meta(full: PathBuf) -> Option<HistorySessionMeta> {
    let st = std::fs::metadata(&full).ok()?;
    let path = full.to_string_lossy().into_owned();
    let head = if is_codex_rollout(&path) {
        read_head(&full, CODEX_PREVIEW_BYTES)
            .map(|t| codex_first_prompt(&t))
            .unwrap_or_default()
    } else {
        read_head(&full, FIRST_PROMPT_PREVIEW_BYTES)
            .map(|t| first_user_prompt_preview(&t))
            .unwrap_or_default()
    };
    let mtime_ms = st
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs_f64() * 1000.0)
        .unwrap_or(0.0);
    Some(HistorySessionMeta {
        session_id: basename_jsonl(&full),
        jsonl_path: path,
        mtime_ms,
        size_bytes: st.len(),
        first_prompt_preview: head.preview,
        first_prompt_at: head.at,
        git_branch: head.git_branch,
    })
}

fn list_history_sessions(project_root: Option<&str>) -> Vec<HistorySessionMeta> {
    let Some(root) = project_root.filter(|r| !r.is_empty()) else {
        return vec![];
    };
    let mut files: Vec<PathBuf> = transcript_dirs_for("claude", Some(root))
        .into_iter()
        .chain(transcript_dirs_for("cursor", Some(root)))
        .flat_map(|d| collect_jsonl_files(&d))
        .collect();
    // codex rollouts share one global date-tree, so scope them by each session's
    // recorded cwd (claude/cursor are already project-scoped by their dir layout).
    files.extend(
        transcript_dirs_for("codex", Some(root))
            .into_iter()
            .flat_map(|d| collect_jsonl_files(&d))
            .filter(|f| codex_session_cwd(f).as_deref() == Some(root)),
    );
    let mut out: Vec<_> = files.into_iter().filter_map(session_meta).collect();
    out.sort_by(|a, b| b.mtime_ms.total_cmp(&a.mtime_ms));
    out
}

fn resolve_jsonl_path_by_session_id(
    project_root: Option<&str>,
    session_id: &str,
) -> Option<PathBuf> {
    let root = project_root.filter(|r| !r.is_empty())?;
    // Path traversal guard — sessionId is supposed to be a uuid.
    if session_id.is_empty() || session_id.contains(['/', '\\']) {
        return None;
    }
    // agy's transcript is at a fixed path keyed by the conversation id (the
    // filename itself is the constant "transcript.jsonl").
    let agy = agy_brain_transcript(session_id);
    if agy.exists() {
        return Some(agy);
    }
    // SessionIDs are unique across agents and layouts: match by basename so
    // flat claude sessions, nested cursor sessions, subagent dispatches and
    // codex rollouts all resolve the same way.
    let target = format!("{session_id}.jsonl");
    ["claude", "cursor", "codex"]
        .iter()
        .flat_map(|a| transcript_dirs_for(a, Some(root)))
        .find_map(|d| {
            collect_jsonl_files(&d)
                .into_iter()
                .find(|f| f.file_name().is_some_and(|n| n.to_string_lossy() == target))
        })
}

// codex JobDetail turns come from the event_msg stream: user_message is the
// typed prompt and agent_message is the model's answer.
fn read_codex_history_turns(text: &str) -> Vec<HistoryTurn> {
    let mut turns = vec![];
    for ln in text.split('\n').filter(|l| !l.is_empty()) {
        let Some(ev) = parse_obj(ln) else { continue };
        if get_str(&ev, "type") != Some("event_msg") {
            continue;
        }
        let Some(p) = ev.get("payload").and_then(Value::as_object) else {
            continue;
        };
        let at = get_str(&ev, "timestamp").unwrap_or("").to_string();
        let msg = get_str(p, "message").unwrap_or("");
        match get_str(p, "type") {
            Some("user_message") => {
                let txt = js_trim(msg);
                if is_meaningful_user_text(txt) {
                    turns.push(HistoryTurn::user(txt.to_string(), at));
                }
            }
            Some("agent_message") if !msg.is_empty() => {
                turns.push(HistoryTurn::assistant(msg.to_string(), at, None, vec![]));
            }
            _ => {}
        }
    }
    turns
}

// agy JobDetail turns come from the brain step log: USER_INPUT is the typed
// prompt, each MODEL/PLANNER_RESPONSE is an assistant turn (`content` is the
// prose, `tool_calls` the tools it ran that step).
fn read_agy_brain_turns(text: &str) -> Vec<HistoryTurn> {
    let mut turns = vec![];
    for ln in text.split('\n').filter(|l| !l.is_empty()) {
        let Some(ev) = parse_obj(ln) else { continue };
        let at = get_str(&ev, "created_at").unwrap_or("").to_string();
        let ty = get_str(&ev, "type");
        if ty == Some("USER_INPUT") {
            let txt = agy_user_text(ev.get("content"));
            if is_meaningful_user_text(&txt) {
                turns.push(HistoryTurn::user(txt, at));
            }
        } else if get_str(&ev, "source") == Some("MODEL") && ty == Some("PLANNER_RESPONSE") {
            let txt = get_str(&ev, "content").unwrap_or("").to_string();
            let calls: Vec<HistoryToolCall> = ev
                .get("tool_calls")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_object)
                        .filter_map(agy_tool_call)
                        .collect()
                })
                .unwrap_or_default();
            if !txt.is_empty() || !calls.is_empty() {
                turns.push(HistoryTurn::assistant(txt, at, None, calls));
            }
        }
    }
    turns
}

fn agy_tool_call(tc: &Obj) -> Option<HistoryToolCall> {
    Some(HistoryToolCall {
        name: get_str(tc, "name")?.to_string(),
        input: tc.get("args").cloned().unwrap_or(Value::Null),
    })
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

fn read_turns_from_text(path: &str, text: &str) -> Vec<HistoryTurn> {
    if is_codex_rollout(path) {
        return read_codex_history_turns(text);
    }
    if is_agy_brain_transcript(path) {
        return read_agy_brain_turns(text);
    }
    let mut turns = vec![];
    for ln in text.split('\n').filter(|l| !l.is_empty()) {
        let Some(ev) = parse_obj(ln) else { continue };
        let role = outer_role(&ev);
        let message = ev.get("message").filter(|m| truthy(m));
        let at = get_str(&ev, "timestamp").unwrap_or("").to_string();

        // gemini has no `message` wrapper: user (`type:"user"`) and answer
        // (`type:"gemini"`) content sit at the top level.
        if message.is_none() && matches!(role, Some("user" | "gemini")) {
            let txt = gemini_content_text(ev.get("content"));
            if role == Some("user") {
                if is_meaningful_user_text(&txt) {
                    turns.push(HistoryTurn::user(txt, at));
                }
            } else if !txt.is_empty() {
                let model = get_str(&ev, "model").map(String::from);
                turns.push(HistoryTurn::assistant(txt, at, model, vec![]));
            }
            continue;
        }

        let Some(message) = message else { continue };
        match role {
            Some("user") => {
                // Harness-injected synthetic user messages (skill base-dir
                // notices, slash-command expansions) carry isMeta. JobDetail
                // delimits a dispatch's reply by the next user turn, so a stray
                // meta turn would truncate the collected narration to nothing.
                if ev.get("isMeta") == Some(&Value::Bool(true)) {
                    continue;
                }
                let txt = strip_user_query_wrap(&as_content_string(message.get("content")));
                if is_meaningful_user_text(&txt) {
                    turns.push(HistoryTurn::user(txt, at));
                }
            }
            Some("assistant") => {
                if let Some(t) = assistant_turn(message, at) {
                    turns.push(t);
                }
            }
            _ => {}
        }
    }
    turns
}

fn assistant_turn(message: &Value, at: String) -> Option<HistoryTurn> {
    let mut text_parts: Vec<&str> = vec![];
    let mut calls = vec![];
    match message.get("content") {
        Some(Value::String(s)) if !s.is_empty() => text_parts.push(s),
        Some(Value::Array(parts)) => {
            for p in parts.iter().filter_map(Value::as_object) {
                match get_str(p, "type") {
                    Some("text") => text_parts.extend(get_str(p, "text")),
                    Some("tool_use") => {
                        if let Some(name) = get_str(p, "name") {
                            calls.push(HistoryToolCall {
                                name: name.to_string(),
                                input: p.get("input").cloned().unwrap_or(Value::Null),
                            });
                        }
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
    let text = text_parts.join("\n");
    if text.is_empty() && calls.is_empty() {
        return None;
    }
    let model = message
        .get("model")
        .and_then(Value::as_str)
        .map(String::from);
    Some(HistoryTurn::assistant(text, at, model, calls))
}

async fn read_history_turns(path: PathBuf) -> Result<Vec<HistoryTurn>, String> {
    let bytes = tokio::fs::read(&path).await.map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&bytes);
    Ok(read_turns_from_text(&path.to_string_lossy(), &text))
}

pub fn register(r: &mut Registry) {
    r.add("history:list_sessions", |_app, args| async move {
        let root: Option<String> = arg(&args, 0)?;
        let out = tokio::task::spawn_blocking(move || list_history_sessions(root.as_deref()))
            .await
            .map_err(|e| e.to_string())?;
        ok(out)
    });
    r.add("history:read_session", |_app, args| async move {
        let path: String = arg(&args, 0)?;
        ok(read_history_turns(PathBuf::from(path)).await?)
    });
    r.add("history:read_session_by_id", |_app, args| async move {
        let root: Option<String> = arg(&args, 0)?;
        let sid: Option<String> = arg(&args, 1)?;
        let sid = sid.unwrap_or_default();
        let found = tokio::task::spawn_blocking(move || {
            resolve_jsonl_path_by_session_id(root.as_deref(), &sid)
        })
        .await
        .map_err(|e| e.to_string())?;
        let Some(p) = found else {
            return ok(Vec::<HistoryTurn>::new());
        };
        ok(read_history_turns(p).await.unwrap_or_default())
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn lines(v: &[Value]) -> String {
        v.iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn claude_and_cursor_turns() {
        let text = lines(&[
            json!({ "type": "user", "timestamp": "T1", "message": { "content": "hello" } }),
            json!({ "type": "user", "isMeta": true, "message": { "content": "skill body" } }),
            json!({ "type": "user", "message": { "content": "<command-name>/x</command-name>" } }),
            json!({ "type": "assistant", "timestamp": "T2", "message": { "model": "m", "content": [
                { "type": "text", "text": "a" },
                { "type": "tool_use", "name": "Bash", "input": { "command": "ls" } }
            ] } }),
            json!({ "role": "user", "message": { "content": [{ "type": "text", "text": "<user_query>\nq\n</user_query>" }] } }),
            json!({ "role": "assistant", "message": { "content": [] } }),
        ]);
        let turns = read_turns_from_text("/x/a.jsonl", &format!("{text}\nbad"));
        let v = serde_json::to_value(&turns).unwrap();
        assert_eq!(
            v,
            json!([
                { "role": "user", "text": "hello", "at": "T1" },
                { "role": "assistant", "text": "a", "at": "T2", "model": "m",
                  "toolCalls": [{ "name": "Bash", "input": { "command": "ls" } }] },
                { "role": "user", "text": "q", "at": "" }
            ])
        );
    }

    #[test]
    fn gemini_codex_agy_turns() {
        let text = lines(&[
            json!({ "type": "user", "content": [{ "text": "hi" }] }),
            json!({ "type": "gemini", "content": "yo", "model": "g" }),
        ]);
        let v = serde_json::to_value(read_turns_from_text("/a.jsonl", &text)).unwrap();
        assert_eq!(
            v[1],
            json!({ "role": "assistant", "text": "yo", "at": "", "model": "g" })
        );

        let text = lines(&[
            json!({ "type": "event_msg", "timestamp": "T", "payload": { "type": "user_message", "message": " p " } }),
            json!({ "type": "event_msg", "payload": { "type": "agent_message", "message": "r" } }),
        ]);
        let v = serde_json::to_value(read_turns_from_text("/h/.codex/sessions/x.jsonl", &text))
            .unwrap();
        assert_eq!(
            v,
            json!([
                { "role": "user", "text": "p", "at": "T" },
                { "role": "assistant", "text": "r", "at": "", "model": null }
            ])
        );

        let text = lines(&[
            json!({ "type": "USER_INPUT", "created_at": "T", "content": "<USER_REQUEST>go</USER_REQUEST>" }),
            json!({ "source": "MODEL", "type": "PLANNER_RESPONSE", "tool_calls": [{ "name": "view_file", "args": { "a": 1 } }] }),
        ]);
        let v = serde_json::to_value(read_turns_from_text(
            "/h/.gemini/antigravity-cli/brain/c/.system_generated/logs/transcript.jsonl",
            &text,
        ))
        .unwrap();
        assert_eq!(v[0]["text"], "go");
        assert_eq!(
            v[1]["toolCalls"][0],
            json!({ "name": "view_file", "input": { "a": 1 } })
        );
    }

    #[test]
    fn previews() {
        let long = "x".repeat(300);
        let text = lines(&[
            json!({ "type": "summary", "gitBranch": "main" }),
            json!({ "type": "user", "message": { "content": "<command-name>/c</command-name>" } }),
            json!({ "type": "user", "timestamp": "T", "message": { "content": long } }),
        ]);
        let h = first_user_prompt_preview(&text);
        assert_eq!(h.git_branch.as_deref(), Some("main"));
        assert_eq!(h.at.as_deref(), Some("T"));
        assert_eq!(h.preview.unwrap(), format!("{}…", "x".repeat(240)));

        let text = lines(&[
            json!({ "type": "session_meta", "payload": { "git": { "branch": "dev" } } }),
            json!({ "type": "event_msg", "timestamp": "T", "payload": { "type": "user_message", "message": "hey" } }),
        ]);
        assert_eq!(
            codex_first_prompt(&text),
            Head {
                preview: Some("hey".into()),
                at: Some("T".into()),
                git_branch: Some("dev".into())
            }
        );
    }

    #[test]
    fn session_id_guard() {
        assert!(resolve_jsonl_path_by_session_id(Some("/p"), "../x").is_none());
        assert!(resolve_jsonl_path_by_session_id(None, "abc").is_none());
        assert!(resolve_jsonl_path_by_session_id(Some("/p"), "").is_none());
    }
}
