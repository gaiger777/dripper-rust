use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use rand::Rng;
use regex::Regex;
use serde::{Deserialize, Serialize, Serializer};
use serde_json::{json, Map, Value};
use tauri::async_runtime::JoinHandle;
use tauri::AppHandle;

use super::cli::{list_profiles, CliProfile};
use super::harness_paths::transcript_dirs_for;
use super::headless::{iso_now, log_headless_trace, run_headless, HeadlessOpts, StdinMode};
use crate::core::{arg, dripper_home, emit, err, ok, Registry};
use crate::daemon::client;

// Token counts arrive as JSON numbers that may be floats; keep integral
// values integral on disk like JSON.stringify does.
#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(transparent)]
pub struct Num(pub f64);

impl Serialize for Num {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if self.0.fract() == 0.0 && self.0.abs() < 9.0e15 {
            s.serialize_i64(self.0 as i64)
        } else {
            s.serialize_f64(self.0)
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct JobMdEvent {
    pub name: String,
    pub kind: String,
    pub path: Option<String>,
    pub at: String,
    pub session_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SubagentRef {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct JobToolCall {
    pub name: String,
    pub summary: String,
    pub at: String,
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent: Option<SubagentRef>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DispatchUsage {
    pub input_tokens: Num,
    pub output_tokens: Num,
    pub cache_create_tokens: Num,
    pub cache_read_tokens: Num,
    pub events: Num,
    pub model: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct JobSubagent {
    pub agent_id: String,
    pub agent_type: String,
    pub description: String,
    pub status: String,
    pub started_at: String,
    #[serde(default)]
    pub ended_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_activity: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<DispatchUsage>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RouterDecision {
    pub dispatch: Vec<String>,
    pub reason: String,
    pub instructions: BTreeMap<String, String>,
    pub mode: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct JobRouter {
    pub profile_id: String,
    pub decision_raw: String,
    pub decision: Option<RouterDecision>,
    pub error: Option<String>,
    pub ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct JobDispatch {
    pub profile_id: String,
    pub instruction: String,
    pub status: String,
    #[serde(default)]
    pub started_at: Option<String>,
    #[serde(default)]
    pub ended_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub md_events: Option<Vec<JobMdEvent>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<JobToolCall>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<DispatchUsage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagents: Option<Vec<JobSubagent>>,
    // update_dispatch is Object.assign in Electron: keep any field the
    // renderer patches in, even ones this struct doesn't model.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    pub id: String,
    pub created_at: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub request: String,
    pub mode: String,
    pub router: Option<JobRouter>,
    pub dispatches: Vec<JobDispatch>,
    // Needed by the boot sweep to locate the session's transcript on disk.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_root: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateJobArgs {
    #[serde(rename = "type")]
    kind: String,
    request: String,
    mode: String,
    #[serde(default)]
    manual_targets: Option<Vec<String>>,
    #[serde(default)]
    router_profile_id: Option<String>,
    project_root: String,
    #[serde(default)]
    lang_directive: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct SubagentUsage {
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    input_tokens: Num,
    #[serde(default)]
    output_tokens: Num,
    #[serde(default)]
    cache_create_tokens: Num,
    #[serde(default)]
    cache_read_tokens: Num,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case", rename_all_fields = "camelCase")]
enum HarnessEvent {
    Live {
        agent: String,
        session_id: String,
        #[serde(default)]
        resource_kind: String,
        #[serde(default)]
        name: String,
        #[serde(default)]
        path: Option<String>,
        at: String,
    },
    UserPrompt {
        agent: String,
        session_id: String,
        #[serde(default)]
        text: String,
        at: String,
    },
    SessionEnded {
        agent: String,
        session_id: String,
        at: String,
    },
    TurnEnded {
        agent: String,
        session_id: String,
    },
    Usage {
        agent: String,
        session_id: String,
        #[serde(default)]
        model: Option<String>,
        #[serde(default)]
        input_tokens: Num,
        #[serde(default)]
        output_tokens: Num,
        #[serde(default)]
        cache_create_tokens: Num,
        #[serde(default)]
        cache_read_tokens: Num,
    },
    ToolCall {
        agent: String,
        session_id: String,
        at: String,
        #[serde(default)]
        name: String,
        #[serde(default)]
        summary: String,
        #[serde(default)]
        detail: Option<Value>,
        #[serde(default)]
        parent_session_id: Option<String>,
        #[serde(default)]
        subagent: Option<SubagentRef>,
    },
    SubagentActivity {
        agent: String,
        parent_session_id: String,
        agent_id: String,
        #[serde(default)]
        agent_type: String,
        #[serde(default)]
        description: String,
        status: String,
        #[serde(default)]
        last_activity: String,
        at: String,
        #[serde(default)]
        usage: Option<SubagentUsage>,
    },
    #[serde(other)]
    Other,
}

impl HarnessEvent {
    fn agent(&self) -> &str {
        match self {
            Self::Live { agent, .. }
            | Self::UserPrompt { agent, .. }
            | Self::SessionEnded { agent, .. }
            | Self::TurnEnded { agent, .. }
            | Self::Usage { agent, .. }
            | Self::ToolCall { agent, .. }
            | Self::SubagentActivity { agent, .. } => agent,
            Self::Other => "",
        }
    }
}

const ROUTER_PROMPT_TEMPLATE: &str = r#"You are a dispatcher choosing which AI CLI should handle a user task.

Available CLIs (id · label · format hint):
{CLI_LIST}

User task type: {TYPE}
User request:
{REQUEST}

Decide which CLIs to dispatch this task to (1 or more from the list).

CRITICAL: write "reason" and every "instructions" value in the SAME language
as the "User request" above. If the user wrote in Korean, write them in Korean
— do NOT translate the request into English. The CLI answers in the language of
the instruction it receives.

Reply with STRICT JSON only — no prose, no markdown fences:
{
  "dispatch": ["<id from the list>", ...],
  "reason": "<one short sentence, in the user's language>",
  "instructions": {"<id>": "<what to tell that CLI, in the user's language>"},
  "mode": "sequential" | "parallel"
}"#;

const PENDING_BIND_WINDOW_MS: i64 = 30_000;
const MD_DEDUPE_WINDOW_MS: i64 = 5_000;
const TOOL_CALL_CAP: usize = 200;
const TAIL_BYTES: u64 = 256 * 1024;

// After an assistant message with stop_reason=end_turn, wait this long for
// any follow-up activity on the same session before declaring the dispatch
// done. Without the delay, a model that immediately starts a new tool_use
// after a brief end_turn would prematurely flip status to done. Kept short
// because the PTY-quiet timer in pty.rs is the primary fast path now; this
// is a fallback for sessions without a live PTY (replays, headless).
const TURN_END_DEBOUNCE: Duration = Duration::from_millis(10_000);

// stop_reason values from claude's JSONL that mean "this assistant turn is
// complete and the conversation is waiting for the next user input". Anything
// else (most commonly "tool_use") means the model is mid-stream.
fn is_terminal_stop(reason: &str) -> bool {
    reason == "end_turn" || reason == "stop_sequence"
}

static APP: OnceLock<AppHandle> = OnceLock::new();

// extractEventsFromLine can emit user_prompt + live(command) for a single
// JSONL line, which arrive as back-to-back IPC invocations. Without a queue
// they race on read_jobs/write_jobs: the live invocation reads jobs.json
// before user_prompt has written the new TERMINAL job and silently drops
// the md event. Every read-modify-write of jobs.json goes through this lock.
static STORE: LazyLock<tokio::sync::Mutex<()>> = LazyLock::new(|| tokio::sync::Mutex::new(()));
static BOOT: tokio::sync::OnceCell<()> = tokio::sync::OnceCell::const_new();
static TIMERS: LazyLock<Mutex<HashMap<String, (u64, JoinHandle<()>)>>> =
    LazyLock::new(Default::default);
static TIMER_GEN: AtomicU64 = AtomicU64::new(0);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn emit_changed() {
    if let Some(app) = APP.get() {
        emit(app, "maestro:jobs_changed", Value::Null);
    }
}

fn nonempty(s: &Option<String>) -> Option<&str> {
    s.as_deref().filter(|s| !s.is_empty())
}

fn parse_ms(s: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|d| d.timestamp_millis())
}

fn format_of<'a>(profiles: &'a [CliProfile], id: &str) -> Option<&'a str> {
    profiles
        .iter()
        .find(|p| p.id == id)
        .map(|p| p.format.as_str())
}

// ---------- transcript tail ----------

#[derive(Debug, Clone, PartialEq)]
struct TurnTail {
    stop_reason: String,
    at: String,
}

fn user_text(message: &Value) -> &str {
    match message.get("content") {
        Some(Value::String(s)) => s,
        Some(Value::Array(parts)) => parts
            .iter()
            .find(|p| p.get("type").and_then(Value::as_str) == Some("text"))
            .and_then(|p| p.get("text"))
            .and_then(Value::as_str)
            .unwrap_or(""),
        _ => "",
    }
}

fn is_turn_closing_user_text(text: &str) -> bool {
    let t = text.trim_start();
    if let Some(rest) = t.strip_prefix("[Request interrupted by user") {
        let next = rest.chars().next();
        if !next.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_') {
            return true;
        }
    }
    t.starts_with("<local-command-stdout>") || t.starts_with("<local-command-stderr>")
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

fn last_turn_from_text(raw: &str) -> Option<TurnTail> {
    for line in raw.split('\n').filter(|l| !l.is_empty()).rev() {
        let Ok(o) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let at = || {
            o.get("timestamp")
                .and_then(Value::as_str)
                .map(String::from)
                .unwrap_or_else(iso_now)
        };
        let end_turn = |at: String| TurnTail {
            stop_reason: "end_turn".into(),
            at,
        };
        // An Esc'd request logs a trailing `user` line whose content is just the
        // interrupt marker; a local slash command (/model, /clear, …) logs a
        // trailing <local-command-stdout>/<local-command-stderr> line. Scanning
        // newest-first, if we hit either before any assistant frame the turn is
        // genuinely over (no stop_reason frame will ever follow), so report it
        // terminal — otherwise the last assistant frame is the parked
        // tool_use/AskUserQuestion and the sweep hangs it ACTIVE forever.
        let is_user = o["type"] == "user" || o["role"] == "user";
        if is_user && is_turn_closing_user_text(user_text(&o["message"])) {
            return Some(end_turn(at()));
        }
        // Claude wraps assistant lines with `type:"assistant"`; cursor uses
        // `role:"assistant"`. Accept either so the boot sweep can recover
        // both formats.
        let is_assistant = o["type"] == "assistant" || o["role"] == "assistant";
        if !is_assistant {
            continue;
        }
        let m = &o["message"];
        if !truthy(m) {
            continue;
        }
        if let Some(sr) = m.get("stop_reason").and_then(Value::as_str) {
            return Some(TurnTail {
                stop_reason: sr.into(),
                at: at(),
            });
        }
        // Cursor: stop_reason absent. Synthesize end_turn iff the last assistant
        // frame had text parts but no tool_use — same heuristic the live parser
        // uses (see harness_parser.rs).
        if let Some(parts) = m.get("content").and_then(Value::as_array) {
            let mut has_text = false;
            let mut has_tool_use = false;
            for p in parts.iter().filter(|p| p.is_object()) {
                match p.get("type").and_then(Value::as_str) {
                    Some("tool_use") => has_tool_use = true,
                    Some("text") => {
                        if p["text"].as_str().is_some_and(|t| !t.trim().is_empty()) {
                            has_text = true;
                        }
                    }
                    _ => {}
                }
            }
            if has_text && !has_tool_use {
                return Some(end_turn(at()));
            }
        }
        // Assistant frame found but not terminal — stop scanning so we don't
        // pick up an older end_turn from a previous turn in the same session.
        return None;
    }
    None
}

fn read_tail(path: &Path) -> Option<String> {
    let mut f = std::fs::File::open(path).ok()?;
    let size = f.metadata().ok()?.len();
    let n = size.min(TAIL_BYTES);
    f.seek(SeekFrom::Start(size - n)).ok()?;
    let mut buf = Vec::with_capacity(n as usize);
    f.take(n).read_to_end(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

// Read the tail of a session's transcript and return the last assistant
// message's stop_reason. Used at boot to upgrade left-over "running" dispatches
// from the previous app session: if the transcript shows a clean turn end,
// mark "done" instead of the blanket "stopped".
async fn read_last_assistant_turn(agent: &str, project_root: &str, session_id: &str) -> Option<TurnTail> {
    let path = transcript_dirs_for(agent, Some(project_root))
        .into_iter()
        .map(|d| d.join(format!("{session_id}.jsonl")))
        .find(|p| p.exists())?;
    let raw = tokio::task::spawn_blocking(move || read_tail(&path))
        .await
        .ok()??;
    last_turn_from_text(&raw)
}

// ---------- store ----------

fn store_path() -> std::path::PathBuf {
    dripper_home().join("jobs.json")
}

// No silent catch on a parse failure: it means we caught a writer
// mid-truncate. Letting it fail lets the renderer's useJobs.refresh() keep
// its existing jobs array instead of replacing it with [].
async fn read_jobs_at(p: &Path) -> Result<Vec<Job>, String> {
    let raw = match tokio::fs::read_to_string(p).await {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(err(e)),
    };
    if raw.trim().is_empty() {
        return Ok(vec![]);
    }
    let v: Value = serde_json::from_str(&raw).map_err(err)?;
    if !v.is_array() {
        return Ok(vec![]);
    }
    serde_json::from_value(v).map_err(err)
}

// Atomic: stage in .tmp and rename — rename(2) is atomic on the same
// filesystem, so readers see either the old or new content, never partial JSON.
async fn write_jobs_at(p: &Path, jobs: &[Job], cap: usize) -> Result<(), String> {
    if let Some(dir) = p.parent() {
        tokio::fs::create_dir_all(dir).await.map_err(err)?;
    }
    let trimmed = &jobs[..jobs.len().min(cap)];
    let text = serde_json::to_string_pretty(trimmed).map_err(err)?;
    let tmp = format!("{}.tmp", p.to_string_lossy());
    tokio::fs::write(&tmp, text).await.map_err(err)?;
    tokio::fs::rename(&tmp, p).await.map_err(err)
}

fn cap() -> usize {
    super::settings::max_jobs().max(0) as usize
}

async fn read_jobs() -> Result<Vec<Job>, String> {
    read_jobs_at(&store_path()).await
}

async fn write_jobs(jobs: &[Job]) -> Result<(), String> {
    write_jobs_at(&store_path(), jobs, cap()).await
}

// Apply the current maxJobs cap to the persisted store immediately (e.g. right
// after the user lowers it in settings) and tell the renderer to reload.
pub async fn retrim_jobs() {
    let _g = STORE.lock().await;
    let Ok(jobs) = read_jobs().await else { return };
    if jobs.len() <= cap() {
        return;
    }
    if write_jobs(&jobs).await.is_ok() {
        emit_changed();
    }
}

// ---------- lookups ----------

type Hit = (usize, usize);

fn find_dispatch_by_session(jobs: &[Job], session_id: &str) -> Option<Hit> {
    jobs.iter().enumerate().find_map(|(ji, j)| {
        j.dispatches
            .iter()
            .position(|d| d.session_id.as_deref() == Some(session_id))
            .map(|di| (ji, di))
    })
}

// Subagent events attribute to their PARENT session, but claude reuses one
// sessionId for the whole terminal conversation, so many jobs can share it. A
// backgrounded subagent that outlives its turn has its "running" recorded on
// the job that was newest when it spawned, but its later "done" would land on
// a newer job created meanwhile — orphaning a "running" subagent on the old,
// already-settled dispatch that pins the row ACTIVE forever. Bind to the
// dispatch that already owns this agentId; fall back to newest.
fn find_dispatch_for_subagent(jobs: &[Job], parent_session_id: &str, agent_id: &str) -> Option<Hit> {
    for (ji, j) in jobs.iter().enumerate() {
        for (di, d) in j.dispatches.iter().enumerate() {
            if d.session_id.as_deref() != Some(parent_session_id) {
                continue;
            }
            if d.subagents.iter().flatten().any(|s| s.agent_id == agent_id) {
                return Some((ji, di));
            }
        }
    }
    find_dispatch_by_session(jobs, parent_session_id)
}

fn find_pending_dispatch_for_agent(jobs: &[Job], profiles: &[CliProfile], agent: &str, now: i64) -> Option<Hit> {
    let mut best: Option<(Hit, i64)> = None;
    for (ji, j) in jobs.iter().enumerate() {
        let Some(created) = parse_ms(&j.created_at) else {
            continue;
        };
        if now - created > PENDING_BIND_WINDOW_MS {
            continue;
        }
        for (di, d) in j.dispatches.iter().enumerate() {
            if nonempty(&d.session_id).is_some() {
                continue;
            }
            if d.status != "queued" && d.status != "running" {
                continue;
            }
            if format_of(profiles, &d.profile_id) != Some(agent) {
                continue;
            }
            if best.map_or(true, |(_, ts)| created > ts) {
                best = Some(((ji, di), created));
            }
        }
    }
    best.map(|(h, _)| h)
}

// ---------- dispatch mutations ----------

fn append_md_event(d: &mut JobDispatch, ev: JobMdEvent) -> bool {
    let cutoff = parse_ms(&ev.at).map(|t| t - MD_DEDUPE_WINDOW_MS);
    for prev in d.md_events.iter().flatten().rev() {
        if let (Some(p), Some(c)) = (parse_ms(&prev.at), cutoff) {
            if p < c {
                break;
            }
        }
        if prev.path == ev.path && prev.kind == ev.kind && prev.name == ev.name {
            return false;
        }
    }
    d.md_events.get_or_insert_with(Vec::new).push(ev);
    true
}

fn append_tool_call(d: &mut JobDispatch, ev: JobToolCall) {
    let list = d.tool_calls.get_or_insert_with(Vec::new);
    list.push(ev);
    if list.len() > TOOL_CALL_CAP {
        let excess = list.len() - TOOL_CALL_CAP;
        list.drain(..excess);
    }
}

// An autonomous /auto-style run ends turns (stop_reason: end_turn) mid-loop, so
// the turn-end debouncer flips the dispatch to "done" while the agent is still
// working. Fresh activity (tool_call / live) on the same session means it isn't
// done after all — revive it so HISTORY shows ACTIVE.
fn revive_dispatch(d: &mut JobDispatch) -> bool {
    if d.status == "done" {
        d.status = "running".into();
        d.ended_at = None;
        return true;
    }
    false
}

fn has_running_subagent(d: &JobDispatch) -> bool {
    d.subagents.iter().flatten().any(|s| s.status == "running")
}

fn add_usage(prev: Option<&DispatchUsage>, model: &Option<String>, toks: [Num; 4]) -> DispatchUsage {
    let p = prev.cloned().unwrap_or_default();
    DispatchUsage {
        input_tokens: Num(p.input_tokens.0 + toks[0].0),
        output_tokens: Num(p.output_tokens.0 + toks[1].0),
        cache_create_tokens: Num(p.cache_create_tokens.0 + toks[2].0),
        cache_read_tokens: Num(p.cache_read_tokens.0 + toks[3].0),
        events: Num(p.events.0 + 1.0),
        model: model.clone().or(p.model),
    }
}

struct SubagentUpdate<'a> {
    agent_id: &'a str,
    agent_type: &'a str,
    description: &'a str,
    status: &'a str,
    last_activity: &'a str,
    at: &'a str,
    usage: Option<&'a SubagentUsage>,
}

fn upsert_subagent(d: &mut JobDispatch, ev: &SubagentUpdate) {
    let ended = |status: &str| (status == "done").then(|| ev.at.to_string());
    let list = d.subagents.get_or_insert_with(Vec::new);
    let idx = match list.iter().position(|x| x.agent_id == ev.agent_id) {
        Some(i) => {
            let s = &mut list[i];
            // Keep the first description we learned (cursor only carries it on
            // the child's opening user frame); upgrade a generic type once a
            // real one arrives (claude meta.json).
            if !ev.description.is_empty() && s.description.is_empty() {
                s.description = ev.description.into();
            }
            if !ev.agent_type.is_empty() && ev.agent_type != "subagent" {
                s.agent_type = ev.agent_type.into();
            }
            if !ev.last_activity.is_empty() {
                s.last_activity = Some(ev.last_activity.into());
            }
            s.status = ev.status.into();
            s.ended_at = ended(ev.status);
            i
        }
        None => {
            list.push(JobSubagent {
                agent_id: ev.agent_id.into(),
                agent_type: ev.agent_type.into(),
                description: ev.description.into(),
                status: ev.status.into(),
                started_at: ev.at.into(),
                ended_at: ended(ev.status),
                last_activity: Some(ev.last_activity.to_string()).filter(|s| !s.is_empty()),
                usage: None,
            });
            list.len() - 1
        }
    };
    if let Some(u) = ev.usage {
        let s = &mut list[idx];
        let toks = [u.input_tokens, u.output_tokens, u.cache_create_tokens, u.cache_read_tokens];
        s.usage = Some(add_usage(s.usage.as_ref(), &u.model, toks));
    }
}

fn new_job_id() -> String {
    const ALPHA: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut rng = rand::thread_rng();
    let tail: String = (0..4)
        .map(|_| ALPHA[rng.gen_range(0..ALPHA.len())] as char)
        .collect();
    format!("job-{}-{tail}", chrono::Utc::now().timestamp_millis())
}

fn queued_dispatch(profile_id: &str, instruction: String) -> JobDispatch {
    JobDispatch {
        profile_id: profile_id.into(),
        instruction,
        status: "queued".into(),
        started_at: None,
        ended_at: None,
        session_id: None,
        md_events: None,
        tool_calls: None,
        usage: None,
        subagents: None,
        extra: Map::new(),
    }
}

fn terminal_job(profile_id: &str, text: &str, at: &str, session_id: &str, project_root: Option<&str>) -> Job {
    let text = if text.is_empty() { "(terminal prompt)" } else { text };
    let mut d = queued_dispatch(profile_id, text.into());
    d.status = "running".into();
    d.started_at = Some(at.into());
    d.session_id = Some(session_id.into());
    d.md_events = Some(vec![]);
    Job {
        id: new_job_id(),
        created_at: at.into(),
        kind: "terminal".into(),
        request: text.into(),
        mode: "manual".into(),
        router: None,
        dispatches: vec![d],
        project_root: project_root.map(String::from),
    }
}

// ---------- harness event state machine ----------

#[derive(Debug, Default, PartialEq)]
struct Applied {
    mutated: bool,
    clear_timer: Option<String>,
    arm_timer: Option<String>,
}

fn apply_event(
    all: &mut Vec<Job>,
    profiles: &[CliProfile],
    ev: &HarnessEvent,
    caller_profile_id: &str,
    project_root: Option<&str>,
    now: i64,
) -> Applied {
    let mut out = Applied::default();
    match ev {
        HarnessEvent::Live { session_id, resource_kind, name, path, at, .. } => {
            if let Some((ji, di)) = find_dispatch_by_session(all, session_id) {
                let d = &mut all[ji].dispatches[di];
                out.mutated |= revive_dispatch(d);
                out.mutated |= append_md_event(
                    d,
                    JobMdEvent {
                        name: name.clone(),
                        kind: resource_kind.clone(),
                        path: path.clone(),
                        at: at.clone(),
                        session_id: session_id.clone(),
                    },
                );
            }
        }
        HarnessEvent::ToolCall { session_id, at, name, summary, detail, parent_session_id, subagent, .. } => {
            // Subagent calls carry parentSessionId so they attribute to the
            // parent dispatch rather than the (jobless) child session. Bind by
            // agentId (like subagent_activity) so a child's tape stays on the
            // one dispatch that owns it even when jobs share a sessionId.
            let owner = parent_session_id.as_deref().unwrap_or(session_id);
            let hit = match subagent {
                Some(s) => find_dispatch_for_subagent(all, owner, &s.id),
                None => find_dispatch_by_session(all, owner),
            };
            if let Some((ji, di)) = hit {
                let d = &mut all[ji].dispatches[di];
                revive_dispatch(d);
                append_tool_call(
                    d,
                    JobToolCall {
                        name: name.clone(),
                        summary: summary.clone(),
                        at: at.clone(),
                        session_id: session_id.clone(),
                        detail: detail.clone().filter(truthy),
                        subagent: subagent.clone(),
                    },
                );
                out.mutated = true;
            }
        }
        HarnessEvent::Usage { session_id, model, input_tokens, output_tokens, cache_create_tokens, cache_read_tokens, .. } => {
            if let Some((ji, di)) = find_dispatch_by_session(all, session_id) {
                let d = &mut all[ji].dispatches[di];
                let toks = [*input_tokens, *output_tokens, *cache_create_tokens, *cache_read_tokens];
                d.usage = Some(add_usage(d.usage.as_ref(), model, toks));
                out.mutated = true;
            }
        }
        HarnessEvent::SubagentActivity {
            parent_session_id, agent_id, agent_type, description, status, last_activity, at, usage, ..
        } => {
            if let Some((ji, di)) = find_dispatch_for_subagent(all, parent_session_id, agent_id) {
                let d = &mut all[ji].dispatches[di];
                let mut upd = SubagentUpdate {
                    agent_id,
                    agent_type,
                    description,
                    status,
                    last_activity,
                    at,
                    usage: usage.as_ref(),
                };
                // A user-stopped dispatch is sealed. A manual Ctrl-C kills the
                // whole process tree, but the harness keeps tailing the dead
                // child's transcript and re-emits its last "running" state.
                // Record the child as done so it stays in Used resources, but
                // never revive it.
                if d.status == "stopped" {
                    upd.status = "done";
                    upsert_subagent(d, &upd);
                } else {
                    if status == "running" {
                        revive_dispatch(d);
                        out.clear_timer = Some(parent_session_id.clone());
                    }
                    upsert_subagent(d, &upd);
                    // Last subagent finished: re-arm the settle so the parent can
                    // transition to done even if the main session never resumes.
                    if status == "done" && !has_running_subagent(d) {
                        out.arm_timer = Some(parent_session_id.clone());
                    }
                }
                out.mutated = true;
            }
        }
        HarnessEvent::SessionEnded { session_id, at, .. } => {
            if let Some((ji, di)) = find_dispatch_by_session(all, session_id) {
                let d = &mut all[ji].dispatches[di];
                if d.status == "running" {
                    d.status = "done".into();
                    d.ended_at = Some(at.clone());
                    out.mutated = true;
                }
            }
        }
        HarnessEvent::UserPrompt { agent, session_id, text, at } => {
            out.mutated = apply_user_prompt(all, profiles, agent, session_id, text, at, caller_profile_id, project_root, now);
        }
        HarnessEvent::TurnEnded { .. } | HarnessEvent::Other => {}
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn apply_user_prompt(
    all: &mut Vec<Job>,
    profiles: &[CliProfile],
    agent: &str,
    session_id: &str,
    text: &str,
    at: &str,
    caller_profile_id: &str,
    project_root: Option<&str>,
    now: i64,
) -> bool {
    if let Some((ji, di)) = find_dispatch_by_session(all, session_id) {
        // Follow-up turn in an existing terminal session. Claude reuses one
        // sessionId for the whole conversation, so without creating a new job
        // each prompt would silently squash onto the first dispatch. Close out
        // the previous turn and emit a fresh TERMINAL job; newer jobs go to the
        // front, so subsequent live MD events attach to the new dispatch.
        let d = &mut all[ji].dispatches[di];
        if d.status == "running" {
            d.status = "done".into();
            d.ended_at = Some(at.into());
        }
        let prev_profile = d.profile_id.clone();
        let profile = profiles
            .iter()
            .find(|p| p.id == prev_profile)
            .or_else(|| profiles.iter().find(|p| p.format == agent));
        let Some(profile) = profile else { return false };
        all.insert(0, terminal_job(&profile.id, text, at, session_id, project_root));
        return true;
    }
    if let Some((ji, di)) = find_pending_dispatch_for_agent(all, profiles, agent, now) {
        let d = &mut all[ji].dispatches[di];
        d.session_id = Some(session_id.into());
        if d.status == "queued" {
            d.status = "running".into();
            if d.started_at.is_none() {
                d.started_at = Some(at.into());
            }
        }
        return true;
    }
    let profile = profiles
        .iter()
        .find(|p| p.id == caller_profile_id && p.format == agent)
        .or_else(|| profiles.iter().find(|p| p.format == agent));
    let Some(profile) = profile else { return false };
    all.insert(0, terminal_job(&profile.id, text, at, session_id, project_root));
    true
}

// ---------- turn-end settle ----------

fn clear_turn_end_timer(session_id: &str) {
    if let Some((_, h)) = lock(&TIMERS).remove(session_id) {
        h.abort();
    }
}

// Debounced "the model stopped" settle. Marks the dispatch done unless a
// backgrounded subagent is still working — an /auto run that launches an
// agent ends its own turn while it waits, so settling here would flip the job
// to DONE mid-flight. The parent emits turn_ended again once it resumes, and
// a finishing subagent re-arms this timer, so the job still settles either way.
fn arm_turn_end_settle(session_id: &str) {
    clear_turn_end_timer(session_id);
    let gen = TIMER_GEN.fetch_add(1, Ordering::Relaxed);
    let sid = session_id.to_string();
    let mut timers = lock(&TIMERS);
    let task = tauri::async_runtime::spawn({
        let sid = sid.clone();
        async move {
            tokio::time::sleep(TURN_END_DEBOUNCE).await;
            {
                let mut t = lock(&TIMERS);
                if t.get(&sid).map(|(g, _)| *g) != Some(gen) {
                    return;
                }
                t.remove(&sid);
            }
            settle_turn_end(&sid).await;
        }
    });
    timers.insert(sid, (gen, task));
}

// This fires both from a live end_turn AND from a finishing subagent. The
// subagent path has no turn-end signal of its own, so before settling we
// re-confirm the parent actually ended its turn via the transcript tail. A
// claude parent parked on an unanswered AskUserQuestion (or still mid-tool)
// carries a non-terminal stop_reason and must stay running.
async fn settle_turn_end(sid: &str) {
    let _g = STORE.lock().await;
    let Ok(mut all) = read_jobs().await else { return };
    let Some((ji, di)) = find_dispatch_by_session(&all, sid) else { return };
    let d = &all[ji].dispatches[di];
    if d.status != "running" || has_running_subagent(d) {
        return;
    }
    let profiles = list_profiles().await;
    // claude carries stop_reason, so the transcript is authoritative. Cursor
    // has no stop_reason — the debounce expiring is itself the turn-end signal.
    // If the transcript can't be read, don't strand the row: settle.
    if format_of(&profiles, &d.profile_id) == Some("claude") {
        if let (Some(s), Some(root)) = (nonempty(&d.session_id), nonempty(&all[ji].project_root)) {
            let tail = read_last_assistant_turn("claude", root, s).await;
            if tail.is_some_and(|t| !is_terminal_stop(&t.stop_reason)) {
                return;
            }
        }
    }
    let d = &mut all[ji].dispatches[di];
    d.status = "done".into();
    d.ended_at = Some(iso_now());
    if write_jobs(&all).await.is_ok() {
        emit_changed();
    }
}

// ---------- PTY close / quiet ----------

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CloseReason {
    Exit,
    Quiet,
}

// Called from the PTY layer for `profile_id`. Two reasons:
//
//   Exit  — the PTY process actually exited; the CLI is gone, so any dispatch
//           still `running` against this profile can never complete on its
//           own. Mark them all stopped unconditionally.
//
//   Quiet — the PTY just went silent for a while. Silence is NOT death: the
//           agent is commonly parked on an unanswered AskUserQuestion or
//           mid-tool with nothing to print. Consult the transcript tail before
//           touching status: leave it running if the turn is still in
//           progress, mark done on a clean end_turn.
pub async fn close_running_dispatches_for_profile(profile_id: &str, reason: CloseReason) {
    let _g = STORE.lock().await;
    let Ok(mut all) = read_jobs().await else { return };
    let profiles = match reason {
        CloseReason::Quiet => list_profiles().await,
        CloseReason::Exit => vec![],
    };
    let now = iso_now();
    let mut mutated = false;
    for j in all.iter_mut() {
        let root = j.project_root.clone();
        for d in j.dispatches.iter_mut() {
            if d.profile_id != profile_id || d.status != "running" {
                continue;
            }
            if reason == CloseReason::Exit {
                d.status = "stopped".into();
                d.ended_at = d.ended_at.take().or(Some(now.clone()));
                mutated = true;
                continue;
            }
            // Cursor, agy and codex transcripts aren't consulted here, so 12s
            // of PTY silence is the turn-end signal available; settle those.
            match format_of(&profiles, &d.profile_id) {
                Some("claude") => {
                    let (Some(s), Some(r)) = (nonempty(&d.session_id), nonempty(&root)) else {
                        continue;
                    };
                    let tail = read_last_assistant_turn("claude", r, s).await;
                    if let Some(t) = tail.filter(|t| is_terminal_stop(&t.stop_reason)) {
                        d.status = "done".into();
                        d.ended_at = d.ended_at.take().or(Some(t.at));
                        mutated = true;
                    }
                }
                Some("cursor" | "agy" | "codex") => {
                    d.status = "done".into();
                    d.ended_at = d.ended_at.take().or(Some(now.clone()));
                    mutated = true;
                }
                _ => {}
            }
        }
    }
    if mutated && write_jobs(&all).await.is_ok() {
        emit_changed();
    }
}

// ---------- boot sweep ----------

async fn live_daemon_keys() -> HashSet<String> {
    let Ok(r) = client::local().control("list", None).await else {
        return HashSet::new();
    };
    r.sessions
        .unwrap_or_default()
        .iter()
        .filter(|s| s["status"] == "running")
        .filter_map(|s| s["key"].as_str().map(String::from))
        .collect()
}

fn settle_subagents(d: &mut JobDispatch, fallback: &str) -> bool {
    let ended = d.ended_at.clone().unwrap_or_else(|| fallback.to_string());
    let mut changed = false;
    for s in d.subagents.iter_mut().flatten() {
        if s.status == "running" {
            s.status = "done".into();
            if s.ended_at.is_none() {
                s.ended_at = Some(ended.clone());
            }
            changed = true;
        }
    }
    changed
}

// Reconcile "running"/"queued" dispatches left in jobs.json from the previous
// run. With keepSessionsOnQuit OFF the PTY daemon is killed on quit, so those
// dispatches are no longer executing: peek at the transcript and settle to
// "done" (clean end_turn) or "stopped". With keepSessionsOnQuit ON the daemon —
// and the agent process — survive the window closing, so we ask the daemon
// which session keys are live and leave a still-working turn "running" for the
// live turn_ended watcher to settle. control() fails when the daemon is down,
// so the keepAlive-OFF path keeps its blanket settle behavior.
async fn boot_sweep() {
    if read_jobs().await.map_or(true, |j| j.is_empty()) {
        return;
    }
    let profiles = list_profiles().await;
    let live = live_daemon_keys().await;
    let _g = STORE.lock().await;
    let Ok(mut all) = read_jobs().await else { return };
    let now = iso_now();
    let mut mutated = false;
    for j in all.iter_mut() {
        let root = j.project_root.clone();
        for d in j.dispatches.iter_mut() {
            // Repair orphaned "running" subagents stranded on an already-settled
            // dispatch: one such record keeps the whole row ACTIVE.
            if d.status == "done" || d.status == "stopped" {
                mutated |= settle_subagents(d, &now);
                continue;
            }
            if d.status != "running" && d.status != "queued" {
                continue;
            }
            // Daemon session key is `${cwd}:${profileId}` (see pty.rs).
            let daemon_alive = d.status == "running"
                && nonempty(&root).is_some_and(|r| live.contains(&format!("{r}:{}", d.profile_id)));
            let mut next = "stopped";
            let mut ended_at = now.clone();
            let mut clean_end = false;
            if let (Some(s), Some(r)) = (nonempty(&d.session_id), nonempty(&root)) {
                let agent = match format_of(&profiles, &d.profile_id) {
                    Some("claude") => Some("claude"),
                    Some("cursor") => Some("cursor"),
                    _ => None,
                };
                if let Some(agent) = agent {
                    let tail = read_last_assistant_turn(agent, r, s).await;
                    if let Some(t) = tail.filter(|t| is_terminal_stop(&t.stop_reason)) {
                        next = "done";
                        ended_at = t.at;
                        clean_end = true;
                    }
                }
            }
            // Still-alive daemon session with no clean turn end → genuinely
            // working. Leave it "running"; turn_ended settles it when done.
            if daemon_alive && !clean_end {
                continue;
            }
            d.status = next.into();
            if d.ended_at.is_none() {
                d.ended_at = Some(ended_at);
            }
            settle_subagents(d, &now);
            mutated = true;
        }
    }
    if mutated {
        let _ = write_jobs(&all).await;
    }
}

// ---------- router ----------

fn profile_cli_list(profiles: &[CliProfile]) -> String {
    profiles
        .iter()
        .map(|p| {
            let hint = match p.format.as_str() {
                "claude" => "Claude Code (general code, multi-file, subagents)".to_string(),
                "cursor" => "Cursor agent (in-editor edits via rules)".to_string(),
                "agy" => "AGY CLI (single GEMINI.md context)".to_string(),
                "codex" => "Codex CLI (OpenAI, single AGENTS.md context)".to_string(),
                "single-file" => format!(
                    "single-file workflow ({})",
                    p.md_root.as_deref().unwrap_or("AGENTS.md")
                ),
                _ => "terminal only".to_string(),
            };
            format!("- {} · {} · {hint}", p.id, p.label)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn build_router_prompt(profiles: &[CliProfile], kind: &str, request: &str) -> String {
    ROUTER_PROMPT_TEMPLATE
        .replacen("{CLI_LIST}", &profile_cli_list(profiles), 1)
        .replacen("{TYPE}", kind, 1)
        .replacen("{REQUEST}", request, 1)
}

// JS String(v) for the values a router reply can carry.
fn js_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "null".into(),
        Value::Array(a) => a
            .iter()
            .map(|x| if x.is_null() { String::new() } else { js_string(x) })
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => "[object Object]".into(),
        other => other.to_string(),
    }
}

static FENCE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)```(?:json)?\s*(.*?)```").unwrap());

// Strip markdown fences and any leading/trailing prose by trying the fenced
// body, then the outermost {...}, then the whole text.
pub(crate) fn json_candidates(text: &str) -> Vec<&str> {
    let trimmed = text.trim();
    let mut out = Vec::new();
    if let Some(c) = FENCE_RE.captures(trimmed) {
        out.push(c.get(1).map_or("", |m| m.as_str()));
    }
    if let (Some(s), Some(e)) = (trimmed.find('{'), trimmed.rfind('}')) {
        if e > s {
            out.push(&trimmed[s..=e]);
        }
    }
    out.push(trimmed);
    out
}

fn try_parse_router_json(text: &str) -> Option<RouterDecision> {
    if text.is_empty() {
        return None;
    }
    for c in json_candidates(text) {
        let Ok(obj) = serde_json::from_str::<Value>(c) else {
            continue;
        };
        let Some(list) = obj.get("dispatch").and_then(Value::as_array) else {
            continue;
        };
        let Some(dispatch) = list.iter().map(|x| x.as_str().map(String::from)).collect::<Option<Vec<_>>>() else {
            continue;
        };
        let reason = match obj.get("reason") {
            None | Some(Value::Null) => String::new(),
            Some(v) => js_string(v),
        };
        let instructions = match obj.get("instructions") {
            Some(Value::Object(m)) => m.iter().map(|(k, v)| (k.clone(), js_string(v))).collect(),
            Some(Value::Array(a)) => a
                .iter()
                .enumerate()
                .map(|(i, v)| (i.to_string(), js_string(v)))
                .collect(),
            _ => BTreeMap::new(),
        };
        let mode = if obj["mode"] == "sequential" { "sequential" } else { "parallel" };
        return Some(RouterDecision {
            dispatch,
            reason,
            instructions,
            mode: mode.into(),
        });
    }
    None
}

fn has_hangul(s: &str) -> bool {
    s.chars().any(|c| ('가'..='힣').contains(&c))
}

// The router is asked to write each instruction in the user's language, but it
// often rewrites a Korean request into English anyway — and the CLI then answers
// in the language of the instruction it receives. Deterministic backstop: if the
// original request is Korean but the routed instruction lost it, pin the answer
// language back. (This string is sent to the CLI, not shown in the UI.)
fn preserve_request_language(instruction: &str, request: &str) -> String {
    if !instruction.is_empty() && has_hangul(request) && !has_hangul(instruction) {
        return format!("{instruction}\n\n(원래 사용자 요청은 한국어입니다. 한국어로 답변하세요.)");
    }
    instruction.into()
}

fn resolve_dispatch_ids(decision: &RouterDecision, profiles: &[CliProfile]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for key in &decision.dispatch {
        let p = profiles
            .iter()
            .find(|x| &x.id == key)
            .or_else(|| profiles.iter().find(|x| &x.label == key))
            .or_else(|| profiles.iter().find(|x| &x.format == key));
        let Some(p) = p else { continue };
        let ins = &decision.instructions;
        let instruction = ins
            .get(key)
            .or_else(|| ins.get(&p.id))
            .or_else(|| ins.get(&p.label))
            .cloned()
            .unwrap_or_default();
        out.push((p.id.clone(), instruction));
    }
    out
}

fn clip(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

async fn call_router(profile: &CliProfile, project_root: &str, prompt: String) -> JobRouter {
    let mut router = JobRouter {
        profile_id: profile.id.clone(),
        decision_raw: String::new(),
        decision: None,
        error: None,
        ms: 0,
    };
    if profile.headless_args.is_empty() {
        router.error = Some(format!(
            "Profile \"{}\" has no headlessArgs configured. Open its dialog and set e.g. --print.",
            profile.label
        ));
        return router;
    }
    let result = run_headless(HeadlessOpts {
        cmd: profile.cmd.clone(),
        args: [profile.args.clone(), profile.headless_args.clone()].concat(),
        prompt: prompt.clone(),
        cwd: project_root.into(),
        timeout_ms: Some(90_000),
        stdin_mode: Some(StdinMode::Stdin),
    })
    .await;
    log_headless_trace(
        &format!("router-{}", profile.id),
        &result,
        json!({ "profile": profile.label, "prompt": prompt }),
    )
    .await;
    router.ms = result.ms;
    if !result.ok && result.stdout.is_empty() {
        router.decision_raw = result.stderr.clone();
        router.error = Some(if result.timed_out {
            "Router timed out".into()
        } else {
            let code = result.exit_code.map_or("null".into(), |c| c.to_string());
            format!("Router exit {code}: {}", clip(&result.stderr, 400))
        });
        return router;
    }
    router.decision = try_parse_router_json(&result.stdout);
    router.decision_raw = result.stdout;
    if router.decision.is_none() {
        router.error = Some("Could not parse router JSON".into());
    }
    router
}

// ---------- handlers ----------

async fn create_job(args: CreateJobArgs) -> Result<Job, String> {
    let profiles = list_profiles().await;
    let mut job = Job {
        id: new_job_id(),
        created_at: iso_now(),
        kind: args.kind.clone(),
        request: args.request.clone(),
        mode: args.mode.clone(),
        router: None,
        dispatches: vec![],
        project_root: Some(args.project_root.clone()),
    };
    // Explicit response-language directive from the prompt editor toggle. It
    // governs over preserve_request_language's heuristic backstop, so skip that
    // when set and append our directive as the final word on every dispatch.
    let dir = args.lang_directive.unwrap_or_default();
    match args.mode.as_str() {
        "auto" => {
            let router_profile = profiles
                .iter()
                .find(|p| Some(&p.id) == args.router_profile_id.as_ref())
                .or(profiles.first())
                .ok_or("No CLI profile registered")?;
            let prompt = build_router_prompt(&profiles, &args.kind, &args.request);
            let router = call_router(router_profile, &args.project_root, prompt).await;
            if let Some(decision) = &router.decision {
                job.dispatches = resolve_dispatch_ids(decision, &profiles)
                    .into_iter()
                    .map(|(id, ins)| {
                        let base = if ins.is_empty() {
                            args.request.clone()
                        } else if dir.is_empty() {
                            preserve_request_language(&ins, &args.request)
                        } else {
                            ins
                        };
                        queued_dispatch(&id, base + &dir)
                    })
                    .collect();
            }
            if job.dispatches.is_empty() {
                let fallback: Vec<&CliProfile> = profiles
                    .iter()
                    .filter(|p| p.id != router_profile.id || profiles.len() == 1)
                    .collect();
                let targets = if fallback.is_empty() { profiles.iter().collect() } else { fallback };
                job.dispatches = targets
                    .into_iter()
                    .map(|p| queued_dispatch(&p.id, args.request.clone() + &dir))
                    .collect();
            }
            job.router = Some(router);
        }
        "manual" | "parallel" | "sequential" => {
            let targets: Vec<&CliProfile> = args
                .manual_targets
                .iter()
                .flatten()
                .filter_map(|id| profiles.iter().find(|p| &p.id == id))
                .collect();
            if targets.is_empty() {
                return Err("No targets selected".into());
            }
            job.dispatches = targets
                .into_iter()
                .map(|p| queued_dispatch(&p.id, args.request.clone() + &dir))
                .collect();
        }
        _ => {}
    }
    let _g = STORE.lock().await;
    let mut all = read_jobs().await?;
    all.insert(0, job.clone());
    write_jobs(&all).await?;
    emit_changed();
    Ok(job)
}

fn merge_patch(d: &JobDispatch, patch: &Value) -> Result<JobDispatch, String> {
    let mut v = serde_json::to_value(d).map_err(err)?;
    if let (Some(obj), Some(p)) = (v.as_object_mut(), patch.as_object()) {
        for (k, val) in p {
            obj.insert(k.clone(), val.clone());
        }
    }
    serde_json::from_value(v).map_err(err)
}

async fn update_dispatch(job_id: String, profile_id: String, patch: Value) -> Result<Option<Job>, String> {
    let _g = STORE.lock().await;
    let mut all = read_jobs().await?;
    let Some(j) = all.iter_mut().find(|x| x.id == job_id) else {
        return Ok(None);
    };
    let Some(d) = j.dispatches.iter_mut().find(|x| x.profile_id == profile_id) else {
        return Ok(Some(j.clone()));
    };
    *d = merge_patch(d, &patch)?;
    let out = j.clone();
    write_jobs(&all).await?;
    emit_changed();
    Ok(Some(out))
}

async fn rewrite(f: impl FnOnce(Vec<Job>) -> Vec<Job>) -> Result<bool, String> {
    let _g = STORE.lock().await;
    let all = read_jobs().await?;
    write_jobs(&f(all)).await?;
    emit_changed();
    Ok(true)
}

async fn on_harness_event(raw: Value, caller_profile_id: Option<String>, project_root: Option<String>) -> Result<(), String> {
    // Drop historical events from harness primeFile (transcripts read on boot).
    let replay = raw.get("replay").is_some_and(truthy);
    let ev: HarnessEvent = serde_json::from_value(raw).map_err(err)?;
    if ev == HarnessEvent::Other {
        return Ok(());
    }
    if !matches!(ev.agent(), "claude" | "cursor" | "agy" | "codex") || replay {
        return Ok(());
    }
    let now = chrono::Utc::now().timestamp_millis();
    // A new tool_use / user prompt on this session means the model is not
    // actually done — cancel any pending turn-end debouncer before we
    // serialize so a race doesn't flip status under us.
    match &ev {
        HarnessEvent::Live { session_id, .. }
        | HarnessEvent::UserPrompt { session_id, .. }
        | HarnessEvent::SessionEnded { session_id, .. }
        | HarnessEvent::ToolCall { session_id, .. } => clear_turn_end_timer(session_id),
        // turn_ended defers the mutation to the debounced timer, outside the
        // store lock so the queue doesn't block on the wait.
        HarnessEvent::TurnEnded { session_id, .. } => {
            arm_turn_end_settle(session_id);
            return Ok(());
        }
        _ => {}
    }
    let _g = STORE.lock().await;
    let mut all = read_jobs().await?;
    let profiles = list_profiles().await;
    let caller = caller_profile_id.unwrap_or_default();
    let applied = apply_event(&mut all, &profiles, &ev, &caller, project_root.as_deref(), now);
    if let Some(s) = &applied.clear_timer {
        clear_turn_end_timer(s);
    }
    if let Some(s) = &applied.arm_timer {
        arm_turn_end_settle(s);
    }
    if applied.mutated {
        write_jobs(&all).await?;
        emit_changed();
    }
    Ok(())
}

// Call once from lib.rs setup: wires the PTY exit/quiet hooks and the
// settings-change retrim, and starts the boot sweep.
pub fn init(app: &AppHandle) {
    let _ = APP.set(app.clone());
    super::pty::set_profile_exit_handler(Some(Arc::new(|pid: &str| {
        let pid = pid.to_string();
        tauri::async_runtime::spawn(async move {
            close_running_dispatches_for_profile(&pid, CloseReason::Exit).await;
        });
    })));
    super::pty::set_pty_quiet_handler(Some(Arc::new(|pid: &str| {
        let pid = pid.to_string();
        tauri::async_runtime::spawn(async move {
            close_running_dispatches_for_profile(&pid, CloseReason::Quiet).await;
        });
    })));
    super::settings::set_change_handler(|_| {
        tauri::async_runtime::spawn(retrim_jobs());
    });
    tauri::async_runtime::spawn(async {
        BOOT.get_or_init(boot_sweep).await;
    });
}

pub fn register(r: &mut Registry) {
    r.add("maestro:list_jobs", |app, _args| async move {
        let _ = APP.set(app);
        BOOT.get_or_init(boot_sweep).await;
        ok(read_jobs().await?)
    });
    r.add("maestro:clear_jobs", |app, _args| async move {
        let _ = APP.set(app);
        ok(rewrite(|_| vec![]).await?)
    });
    r.add("maestro:create_job", |app, args| async move {
        let _ = APP.set(app);
        ok(create_job(arg(&args, 0)?).await?)
    });
    r.add("maestro:update_dispatch", |app, args| async move {
        let _ = APP.set(app);
        let job_id: String = arg(&args, 0)?;
        let profile_id: String = arg(&args, 1)?;
        let patch: Value = arg(&args, 2)?;
        ok(update_dispatch(job_id, profile_id, patch).await?)
    });
    r.add("maestro:delete_job", |app, args| async move {
        let _ = APP.set(app);
        let job_id: String = arg(&args, 0)?;
        ok(rewrite(|all| all.into_iter().filter(|j| j.id != job_id).collect()).await?)
    });
    r.add("maestro:delete_jobs", |app, args| async move {
        let _ = APP.set(app);
        let drop: HashSet<String> = arg::<Vec<String>>(&args, 0)?.into_iter().collect();
        ok(rewrite(|all| all.into_iter().filter(|j| !drop.contains(&j.id)).collect()).await?)
    });
    r.add("maestro:on_harness_event", |app, args| async move {
        let _ = APP.set(app);
        let ev: Value = arg(&args, 0)?;
        let caller: Option<String> = arg(&args, 1)?;
        let root: Option<String> = arg(&args, 2)?;
        ok(on_harness_event(ev, caller, root).await?)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(id: &str, format: &str) -> CliProfile {
        CliProfile {
            id: id.into(),
            label: format!("{id}-label"),
            cmd: id.into(),
            args: vec![],
            md_root: None,
            format: format.into(),
            builtin: false,
            order: 0.0,
            headless_args: vec![],
        }
    }

    fn ev(v: Value) -> HarnessEvent {
        serde_json::from_value(v).unwrap()
    }

    fn running_job(id: &str, profile_id: &str, session: &str) -> Job {
        let mut j = terminal_job(profile_id, "hi", "2026-01-01T00:00:00.000Z", session, Some("/p"));
        j.id = id.into();
        j
    }

    #[test]
    fn tail_reports_claude_stop_reason_and_stops_at_non_terminal() {
        let raw = [
            r#"{"type":"assistant","timestamp":"t1","message":{"stop_reason":"end_turn"}}"#,
            r#"{"type":"assistant","timestamp":"t2","message":{"stop_reason":"tool_use"}}"#,
            "",
        ]
        .join("\n");
        let t = last_turn_from_text(&raw).unwrap();
        assert_eq!(t.stop_reason, "tool_use");
        assert_eq!(t.at, "t2");
    }

    #[test]
    fn tail_treats_interrupt_and_local_command_as_turn_end() {
        let raw = concat!(
            r#"{"type":"assistant","message":{"stop_reason":"tool_use"}}"#,
            "\n",
            r#"{"type":"user","timestamp":"t3","message":{"content":[{"type":"text","text":"[Request interrupted by user for tool use]"}]}}"#
        );
        assert_eq!(
            last_turn_from_text(raw),
            Some(TurnTail { stop_reason: "end_turn".into(), at: "t3".into() })
        );
        let raw = r#"{"type":"user","timestamp":"t4","message":{"content":"  <local-command-stdout>ok</local-command-stdout>"}}"#;
        assert_eq!(last_turn_from_text(raw).unwrap().at, "t4");
        let raw = r#"{"type":"user","message":{"content":"[Request interrupted by users"}}"#;
        assert_eq!(last_turn_from_text(raw), None);
    }

    #[test]
    fn tail_synthesizes_end_turn_for_cursor_text_only_frame() {
        let text = r#"{"role":"assistant","message":{"content":[{"type":"text","text":"done"}]}}"#;
        assert_eq!(last_turn_from_text(text).unwrap().stop_reason, "end_turn");
        let tool = r#"{"role":"assistant","message":{"content":[{"type":"text","text":"x"},{"type":"tool_use"}]}}"#;
        assert_eq!(last_turn_from_text(tool), None);
    }

    #[test]
    fn router_json_parses_fenced_and_prose_wrapped() {
        let d = try_parse_router_json(
            "Sure!\n```json\n{\"dispatch\":[\"a\"],\"reason\":1,\"instructions\":{\"a\":\"do\"},\"mode\":\"sequential\"}\n```",
        )
        .unwrap();
        assert_eq!(d.dispatch, vec!["a"]);
        assert_eq!(d.reason, "1");
        assert_eq!(d.instructions["a"], "do");
        assert_eq!(d.mode, "sequential");
        let d = try_parse_router_json("x {\"dispatch\":[]} y").unwrap();
        assert_eq!(d.mode, "parallel");
        assert!(try_parse_router_json("{\"dispatch\":[1]}").is_none());
        assert!(try_parse_router_json("").is_none());
    }

    #[test]
    fn resolve_by_id_label_or_format_and_preserve_korean() {
        let profiles = vec![profile("c1", "claude"), profile("k1", "cursor")];
        let d = RouterDecision {
            dispatch: vec!["claude".into(), "k1-label".into(), "nope".into()],
            reason: String::new(),
            instructions: [("c1".to_string(), "fix".to_string())].into(),
            mode: "parallel".into(),
        };
        assert_eq!(
            resolve_dispatch_ids(&d, &profiles),
            vec![("c1".into(), "fix".into()), ("k1".into(), String::new())]
        );
        assert!(preserve_request_language("fix it", "고쳐줘").ends_with("한국어로 답변하세요.)"));
        assert_eq!(preserve_request_language("고쳐", "고쳐줘"), "고쳐");
    }

    #[test]
    fn md_events_dedupe_within_window() {
        let mut d = queued_dispatch("p", String::new());
        let md = |at: &str| JobMdEvent {
            name: "n".into(),
            kind: "skill".into(),
            path: Some("/x".into()),
            at: at.into(),
            session_id: "s".into(),
        };
        assert!(append_md_event(&mut d, md("2026-01-01T00:00:00.000Z")));
        assert!(!append_md_event(&mut d, md("2026-01-01T00:00:04.000Z")));
        assert!(append_md_event(&mut d, md("2026-01-01T00:00:10.000Z")));
        assert_eq!(d.md_events.unwrap().len(), 2);
    }

    #[test]
    fn tool_calls_are_capped() {
        let mut d = queued_dispatch("p", String::new());
        for i in 0..205 {
            append_tool_call(
                &mut d,
                JobToolCall {
                    name: i.to_string(),
                    summary: String::new(),
                    at: String::new(),
                    session_id: String::new(),
                    detail: None,
                    subagent: None,
                },
            );
        }
        let calls = d.tool_calls.unwrap();
        assert_eq!(calls.len(), TOOL_CALL_CAP);
        assert_eq!(calls[0].name, "5");
    }

    #[test]
    fn user_prompt_creates_terminal_job_then_follow_up_closes_previous() {
        let profiles = vec![profile("c1", "claude")];
        let mut all = vec![];
        let up = |text: &str, at: &str| {
            ev(json!({"kind":"user_prompt","agent":"claude","sessionId":"s1","text":text,"at":at}))
        };
        let a = apply_event(&mut all, &profiles, &up("first", "2026-01-01T00:00:00Z"), "c1", Some("/p"), 0);
        assert!(a.mutated);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].kind, "terminal");
        assert_eq!(all[0].dispatches[0].status, "running");
        apply_event(&mut all, &profiles, &up("", "2026-01-01T00:01:00Z"), "c1", Some("/p"), 0);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].request, "(terminal prompt)");
        assert_eq!(all[1].dispatches[0].status, "done");
        assert_eq!(all[1].dispatches[0].ended_at.as_deref(), Some("2026-01-01T00:01:00Z"));
    }

    #[test]
    fn user_prompt_binds_pending_dispatch() {
        let profiles = vec![profile("c1", "claude")];
        let created = "2026-01-01T00:00:00.000Z";
        let now = parse_ms(created).unwrap() + 1000;
        let mut job = running_job("j", "c1", "x");
        job.created_at = created.into();
        job.dispatches[0] = queued_dispatch("c1", "do".into());
        let mut all = vec![job];
        let e = ev(json!({"kind":"user_prompt","agent":"claude","sessionId":"s9","text":"do","at":"A"}));
        assert!(apply_event(&mut all, &profiles, &e, "", None, now).mutated);
        assert_eq!(all.len(), 1);
        let d = &all[0].dispatches[0];
        assert_eq!(d.session_id.as_deref(), Some("s9"));
        assert_eq!(d.status, "running");
        assert_eq!(d.started_at.as_deref(), Some("A"));
    }

    #[test]
    fn subagent_lifecycle_binds_to_owner_and_arms_settle() {
        let profiles = vec![profile("c1", "claude")];
        let mut all = vec![running_job("old", "c1", "s1")];
        let sub = |status: &str| {
            ev(json!({"kind":"subagent_activity","agent":"claude","parentSessionId":"s1","agentId":"a1",
                "agentType":"explorer","description":"d","status":status,"lastActivity":"","at":"T",
                "usage":{"model":"m","inputTokens":2,"outputTokens":3,"cacheCreateTokens":0,"cacheReadTokens":1}}))
        };
        let a = apply_event(&mut all, &profiles, &sub("running"), "", None, 0);
        assert_eq!(a.clear_timer.as_deref(), Some("s1"));
        all.insert(0, running_job("new", "c1", "s1"));
        let a = apply_event(&mut all, &profiles, &sub("done"), "", None, 0);
        assert_eq!(a.arm_timer.as_deref(), Some("s1"));
        assert!(all[0].dispatches[0].subagents.is_none());
        let s = &all[1].dispatches[0].subagents.as_ref().unwrap()[0];
        assert_eq!(s.status, "done");
        assert_eq!(s.ended_at.as_deref(), Some("T"));
        assert_eq!(s.usage.as_ref().unwrap().events, Num(2.0));
        assert_eq!(s.usage.as_ref().unwrap().input_tokens, Num(4.0));
    }

    #[test]
    fn stopped_dispatch_never_revives_subagent() {
        let profiles = vec![profile("c1", "claude")];
        let mut all = vec![running_job("j", "c1", "s1")];
        all[0].dispatches[0].status = "stopped".into();
        let e = ev(json!({"kind":"subagent_activity","agent":"claude","parentSessionId":"s1","agentId":"a1",
            "agentType":"x","description":"","status":"running","lastActivity":"","at":"T"}));
        let a = apply_event(&mut all, &profiles, &e, "", None, 0);
        assert!(a.mutated && a.clear_timer.is_none());
        assert_eq!(all[0].dispatches[0].status, "stopped");
        assert_eq!(all[0].dispatches[0].subagents.as_ref().unwrap()[0].status, "done");
    }

    #[test]
    fn tool_call_revives_done_dispatch_and_usage_accumulates() {
        let profiles = vec![profile("c1", "claude")];
        let mut all = vec![running_job("j", "c1", "s1")];
        all[0].dispatches[0].status = "done".into();
        all[0].dispatches[0].ended_at = Some("E".into());
        let e = ev(json!({"kind":"tool_call","agent":"claude","sessionId":"s1","at":"T","name":"Bash","summary":"ls","detail":{"kind":"bash","command":"ls"}}));
        assert!(apply_event(&mut all, &profiles, &e, "", None, 0).mutated);
        let d = &all[0].dispatches[0];
        assert_eq!(d.status, "running");
        assert_eq!(d.ended_at, None);
        assert!(d.tool_calls.as_ref().unwrap()[0].detail.is_some());
        let u = ev(json!({"kind":"usage","agent":"claude","sessionId":"s1","at":"T","model":null,
            "inputTokens":1.5,"outputTokens":2,"cacheCreateTokens":0,"cacheReadTokens":0}));
        apply_event(&mut all, &profiles, &u, "", None, 0);
        let v = serde_json::to_value(all[0].dispatches[0].usage.as_ref().unwrap()).unwrap();
        assert_eq!(v, json!({"inputTokens":1.5,"outputTokens":2,"cacheCreateTokens":0,"cacheReadTokens":0,"events":1,"model":null}));
    }

    #[test]
    fn unknown_kinds_parse_as_other() {
        let e = ev(json!({"kind":"touched","agent":"claude","resourceKind":"skill","path":"/x","at":"T"}));
        assert_eq!(e, HarnessEvent::Other);
    }

    #[test]
    fn merge_patch_keeps_unknown_fields() {
        let d = queued_dispatch("p", "i".into());
        let d = merge_patch(&d, &json!({"status":"running","startedAt":"S","custom":1})).unwrap();
        assert_eq!(d.status, "running");
        assert_eq!(d.started_at.as_deref(), Some("S"));
        assert_eq!(serde_json::to_value(&d).unwrap()["custom"], 1);
    }

    #[tokio::test]
    async fn store_roundtrip_trims_and_tolerates_missing() {
        let dir = std::env::temp_dir().join(format!("maestro-test-{}", new_job_id()));
        let p = dir.join("jobs.json");
        assert!(read_jobs_at(&p).await.unwrap().is_empty());
        let jobs = vec![running_job("a", "c1", "s"), running_job("b", "c1", "s")];
        write_jobs_at(&p, &jobs, 1).await.unwrap();
        let back = read_jobs_at(&p).await.unwrap();
        assert_eq!(back.len(), 1);
        assert_eq!(back[0], jobs[0]);
        std::fs::write(&p, "{\"x\":1}").unwrap();
        assert!(read_jobs_at(&p).await.unwrap().is_empty());
        std::fs::write(&p, "[{").unwrap();
        assert!(read_jobs_at(&p).await.is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn router_prompt_lists_profiles() {
        let mut sf = profile("s", "single-file");
        sf.md_root = Some("X.md".into());
        let p = build_router_prompt(&[profile("c1", "claude"), sf], "bug", "req");
        assert!(p.contains("- c1 · c1-label · Claude Code (general code, multi-file, subagents)"));
        assert!(p.contains("- s · s-label · single-file workflow (X.md)"));
        assert!(p.contains("User task type: bug\nUser request:\nreq\n"));
    }
}
