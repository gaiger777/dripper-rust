use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Map, Value};

use crate::ipc::headless::iso_now;

#[derive(Debug, Clone, Default)]
pub struct SubagentCtx {
    pub parent_session_id: String,
    pub agent_id: String,
    pub meta_agent_type: Option<String>,
    pub meta_description: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct ParseContext {
    pub agent: String,
    pub session_id: String,
    pub homedir: PathBuf,
    pub project_root: Option<String>,
    // Set when the line being parsed comes from a `<parentSession>/subagents/
    // <id>.jsonl` transcript. Routes the line through extract_subagent_events so
    // the child's tool calls don't pollute the parent dispatch's tape and don't
    // spawn a spurious TERMINAL job under the child file's id.
    pub subagent: Option<SubagentCtx>,
}

type Obj = Map<String, Value>;

fn re(p: &str) -> Regex {
    Regex::new(p).unwrap()
}

// JS regexes use ASCII \w and \b; spell both out so Unicode text after a
// command name doesn't change where the match ends.
static SLASH_CMD: LazyLock<Regex> = LazyLock::new(|| re(r"^/([a-zA-Z][A-Za-z0-9_:-]*)(?-u:\b)"));
static COMMAND_NAME_TAG: LazyLock<Regex> =
    LazyLock::new(|| re(r"<command-name>\s*/([a-zA-Z][A-Za-z0-9_:-]*)(?-u:\b)"));
static SKILL_BASE_DIR: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?m)Base directory for this skill:\s*(\S+?/skills(?:-cursor)?/([^\s/]+))(?:(?-u:\b)|$)")
});
// Claude Code logs each pasted attachment as its own synthetic `user`
// message containing only `[Image: source: <path>]`, separate from the
// real typed prompt. Surfacing those as user_prompt creates a duplicate
// TERMINAL job (since maestro starts a new job per user_prompt event in
// an active session). Detect marker-only messages and skip them.
static IMAGE_SOURCE_ONLY: LazyLock<Regex> =
    LazyLock::new(|| re(r"^(?:\[Image:\s*source:\s*[^\]]+\]\s*)+$"));
// Esc'd requests are logged as a `user` line whose content is just this
// marker. The "for tool use" variant (Esc during a tool/question) carries
// NO interruptedMessageId, so the field check alone misses the common case.
static INTERRUPT_MARKER: LazyLock<Regex> =
    LazyLock::new(|| re(r"^\[Request interrupted by user(?-u:\b)"));
// Local slash commands (/model, /clear, …) run inside the CLI without an API
// turn: the transcript logs only user lines (<command-name>…, then this
// output wrapper) and no assistant frame ever follows, so no stop_reason
// turn_ended will arrive. Treat the output line as the end of the turn —
// otherwise the job spawned by the <command-name> line hangs ACTIVE forever,
// and the output wrapper itself spawns a second phantom job.
static LOCAL_CMD_OUTPUT: LazyLock<Regex> = LazyLock::new(|| re(r"^<local-command-std(?:out|err)>"));
static COMMAND_ARGS_TAG: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?s)<command-args>(.*?)</command-args>"));
// Cursor inlines skills/commands into the user message rather than emitting
// tool_use frames, so we have to match those wrappers explicitly.
static CURSOR_SKILL_BLOCK: LazyLock<Regex> =
    LazyLock::new(|| re(r"Skill Name:\s*([a-zA-Z][A-Za-z0-9_-]*)\s*\n\s*Path:\s*(\S+)"));
static CURSOR_COMMAND_BLOCK: LazyLock<Regex> =
    LazyLock::new(|| re(r"---\s*Cursor Command:\s*([a-zA-Z][A-Za-z0-9_-]*)\s*---"));
static USER_QUERY_SLASH: LazyLock<Regex> =
    LazyLock::new(|| re(r"<user_query>\s*\n?\s*/([a-zA-Z][A-Za-z0-9_:-]*)(?-u:\b)"));
static USER_QUERY_WRAP: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?s)<user_query>\s*(.*?)\s*</user_query>"));
static AGY_USER_REQUEST: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?s)<USER_REQUEST>\s*(.*?)\s*</USER_REQUEST>"));
static AGY_SKILL_PATH: LazyLock<Regex> =
    LazyLock::new(|| re(r"/skills/(?:.*/)?([^/]+)/SKILL\.md$"));
// A codex skill invocation shows up as a shell command that reads the skill's
// SKILL.md (e.g. `sed -n '1,220p' ~/.codex/skills/.system/skill-creator/SKILL.md`).
// Pull the skill name (the dir directly containing SKILL.md, skipping the
// `.system` grouping dir) and the on-disk path from the command string.
static CODEX_SKILL_PATH: LazyLock<Regex> =
    LazyLock::new(|| re(r#"(/[^\s'"]*/skills/(?:[^\s'"/]+/)*([^\s'"/]+)/SKILL\.md)"#));
static TOUCHED_SKILL_MD: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)/skills(?:-cursor)?/([^/]+)/SKILL\.md$"));
static SKILL_PREFIX: LazyLock<Regex> = LazyLock::new(|| re(r"^.+?:"));

// Sub-agents shipped inside the Claude Code / Cursor binary itself rather
// than from a `.claude/agents/*.md` file on disk. Emitting a synthesized
// path for these would point at a file that doesn't exist, which then
// floods "Resources In Use" with stale rows and breaks click-to-open.
const BUILTIN_AGENT_NAMES: [&str; 6] = [
    "Explore",
    "Plan",
    "general-purpose",
    "statusline-setup",
    "claude-code-guide",
    "output-style-setup",
];

pub fn is_builtin_agent(name: &str) -> bool {
    BUILTIN_AGENT_NAMES.contains(&name)
}

fn is_js_ws(c: char) -> bool {
    c.is_whitespace() || c == '\u{feff}'
}

pub fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_ws)
}

// String.prototype.slice(0, n) counts UTF-16 units; never split a char.
pub fn js_slice(s: &str, n: usize) -> String {
    let mut units = 0;
    let mut end = 0;
    for (i, ch) in s.char_indices() {
        units += ch.len_utf16();
        if units > n {
            break;
        }
        end = i + ch.len_utf8();
    }
    s[..end].to_string()
}

fn js_number(f: f64) -> String {
    if f.fract() == 0.0 && f.abs() < 1e21 {
        format!("{}", f as i64)
    } else {
        f.to_string()
    }
}

// JS String(v) for JSON values.
fn js_string(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.as_f64().map(js_number).unwrap_or_else(|| n.to_string()),
        Value::Array(a) => a.iter().map(js_string).collect::<Vec<_>>().join(","),
        Value::Object(_) => "[object Object]".into(),
    }
}

fn num_value(f: f64) -> Value {
    if f.fract() == 0.0 && f.abs() < 9.0e15 {
        json!(f as i64)
    } else {
        json!(f)
    }
}

fn get_str<'a>(o: &'a Obj, k: &str) -> Option<&'a str> {
    o.get(k).and_then(Value::as_str)
}

// `a ?? b ?? …` over object keys.
fn coalesce<'a>(o: &'a Obj, keys: &[&str]) -> Option<&'a Value> {
    keys.iter().filter_map(|k| o.get(*k)).find(|v| !v.is_null())
}

fn str_only(v: Option<&Value>) -> String {
    v.and_then(Value::as_str).unwrap_or("").to_string()
}

pub fn strip_user_query_wrap(text: &str) -> String {
    match USER_QUERY_WRAP.captures(text) {
        Some(c) => c[1].to_string(),
        None => text.to_string(),
    }
}

fn line_at(o: &Obj, key: &str) -> String {
    get_str(o, key).map(String::from).unwrap_or_else(iso_now)
}

pub fn extract_events_from_line(line: &str, ctx: &ParseContext) -> Vec<Value> {
    let Ok(Value::Object(o)) = serde_json::from_str::<Value>(line) else {
        return vec![];
    };
    // gemini's transcript is shaped nothing like claude/cursor: each entry is a
    // top-level `{type, content, tokens, ...}` object (no `message` wrapper), and
    // it uses `$set` snapshot lines for state. Route it through its own extractor.
    match ctx.agent.as_str() {
        "agy" => return extract_agy_events(&o, ctx),
        "codex" => return extract_codex_events(&o, ctx),
        _ => {}
    }

    let role = coalesce(&o, &["role", "type"]).and_then(Value::as_str);
    let Some(msg) = o.get("message").and_then(Value::as_object) else {
        return vec![];
    };
    let content = match msg.get("content") {
        Some(c @ (Value::String(_) | Value::Array(_))) => c,
        _ => return vec![],
    };

    if let Some(sub) = &ctx.subagent {
        return extract_subagent_events(&o, msg, content, role, ctx, sub);
    }
    ClaudeLine::new(&o, msg, content, role, ctx).run()
}

fn ev(kind: &str, ctx: &ParseContext, at: &str) -> Value {
    json!({ "kind": kind, "agent": ctx.agent, "sessionId": ctx.session_id, "at": at })
}

fn live(ctx: &ParseContext, kind: &str, name: &str, path: Option<String>, at: &str) -> Value {
    json!({
        "kind": "live",
        "agent": ctx.agent,
        "sessionId": ctx.session_id,
        "resourceKind": kind,
        "name": name,
        "path": path,
        "at": at,
    })
}

fn tool_call(ctx: &ParseContext, at: &str, name: &str, input: &Obj) -> Value {
    let mut v = json!({
        "kind": "tool_call",
        "agent": ctx.agent,
        "sessionId": ctx.session_id,
        "at": at,
        "name": name,
        "summary": summarize_tool_input(name, input),
    });
    if let Some(d) = build_tool_detail(name, input) {
        v["detail"] = d;
    }
    v
}

fn input_of(part: &Obj) -> Obj {
    part.get("input")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

// Assistant frames are "final" either by claude's stop_reason or, for cursor
// (no stop_reason), by carrying non-blank text and no tool_use.
fn text_only_frame(content: &Value) -> bool {
    let Some(parts) = content.as_array() else {
        return false;
    };
    let mut has_text = false;
    let mut has_tool_use = false;
    for p in parts.iter().filter_map(Value::as_object) {
        match get_str(p, "type") {
            Some("tool_use") => has_tool_use = true,
            Some("text") => {
                if get_str(p, "text").is_some_and(|t| !js_trim(t).is_empty()) {
                    has_text = true;
                }
            }
            _ => {}
        }
    }
    has_text && !has_tool_use
}

struct Usage {
    model: Option<String>,
    input: f64,
    output: f64,
    cache_create: f64,
    cache_read: f64,
}

fn usage_of(msg: &Obj) -> Option<Usage> {
    let u = msg.get("usage")?.as_object()?;
    let num = |k: &str| u.get(k).and_then(Value::as_f64).unwrap_or(0.0);
    let usage = Usage {
        model: get_str(msg, "model").map(String::from),
        input: num("input_tokens"),
        output: num("output_tokens"),
        cache_create: num("cache_creation_input_tokens"),
        cache_read: num("cache_read_input_tokens"),
    };
    let any = usage.input > 0.0
        || usage.output > 0.0
        || usage.cache_create > 0.0
        || usage.cache_read > 0.0;
    any.then_some(usage)
}

fn usage_fields(u: &Usage) -> Obj {
    let mut m = Obj::new();
    m.insert("model".into(), json!(u.model));
    m.insert("inputTokens".into(), num_value(u.input));
    m.insert("outputTokens".into(), num_value(u.output));
    m.insert("cacheCreateTokens".into(), num_value(u.cache_create));
    m.insert("cacheReadTokens".into(), num_value(u.cache_read));
    m
}

fn stop_reason(msg: &Obj) -> Option<&str> {
    get_str(msg, "stop_reason")
}

struct ClaudeLine<'a> {
    content: &'a Value,
    msg: &'a Obj,
    role: Option<&'a str>,
    ctx: &'a ParseContext,
    at: String,
    // Claude Code injects skill bodies, system reminders, and other synthetic
    // user content as `type:"user"` lines tagged `isMeta:true`. Treating those
    // as real user_prompt events makes maestro spawn a duplicate TERMINAL job
    // for every skill invocation. Gate the user-text scan on this flag so
    // synthetic lines don't materialize as jobs.
    is_meta: bool,
    is_interrupt: bool,
    is_local_cmd_output: bool,
    events: Vec<Value>,
}

impl<'a> ClaudeLine<'a> {
    fn new(
        o: &'a Obj,
        msg: &'a Obj,
        content: &'a Value,
        role: Option<&'a str>,
        ctx: &'a ParseContext,
    ) -> Self {
        let first_user_text = match content {
            Value::String(s) => s.as_str(),
            Value::Array(parts) => parts
                .iter()
                .filter_map(Value::as_object)
                .find(|p| get_str(p, "type") == Some("text"))
                .and_then(|p| get_str(p, "text"))
                .unwrap_or(""),
            _ => "",
        };
        let first = first_user_text.trim_start_matches(is_js_ws);
        let is_user = role == Some("user");
        // A request the user interrupted mid-tool-use (Esc) is logged as a
        // `user` line — not a real prompt. The "[Request interrupted by user]"
        // variant carries interruptedMessageId; the far more common "...for
        // tool use" variant does NOT, so we also match the marker text itself.
        let is_interrupt = o.get("interruptedMessageId").is_some_and(|v| !v.is_null())
            || (is_user && INTERRUPT_MARKER.is_match(first));
        Self {
            content,
            msg,
            role,
            ctx,
            at: line_at(o, "timestamp"),
            is_meta: o.get("isMeta") == Some(&Value::Bool(true)),
            is_interrupt,
            is_local_cmd_output: is_user && LOCAL_CMD_OUTPUT.is_match(first),
            events: vec![],
        }
    }

    fn run(mut self) -> Vec<Value> {
        let (ctx, at) = (self.ctx, self.at.clone());
        self.events.push(ev("session_active", ctx, &at));
        let is_assistant = self.role == Some("assistant");
        let is_user = self.role == Some("user");

        // "end_turn" / "stop_sequence" mean the model returned a final text
        // answer and is waiting for the next prompt; "tool_use" means mid-stream.
        // Cursor carries no stop_reason, so fall back to the content shape —
        // the consumer's 30s debounce cancels it if another tool_use follows.
        if is_assistant {
            let sr = stop_reason(self.msg);
            let claude_ended = matches!(sr, Some("end_turn" | "stop_sequence"));
            let cursor_ended = sr.is_none() && text_only_frame(self.content);
            if claude_ended || cursor_ended {
                self.events.push(ev("turn_ended", ctx, &at));
            }
        }

        // An interrupted request — or a local slash command's output line — ends
        // the turn without a stop_reason frame. Settle the running dispatch the
        // same way turn_ended does so it doesn't hang ACTIVE; scan_user_text
        // skips both markers so no phantom job spawns.
        if is_user && (self.is_interrupt || self.is_local_cmd_output) {
            self.events.push(ev("turn_ended", ctx, &at));
        }

        // Token usage rides on assistant frames. Cursor transcripts don't carry
        // this block, so the cost meter will only ever see Claude sessions.
        if is_assistant {
            if let Some(u) = usage_of(self.msg) {
                let mut e = ev("usage", ctx, &at);
                e.as_object_mut().unwrap().extend(usage_fields(&u));
                self.events.push(e);
            }
        }

        let parts = match self.content {
            Value::String(s) => {
                if is_user {
                    self.scan_user_text(s);
                }
                return self.events;
            }
            Value::Array(parts) => parts,
            _ => return self.events,
        };

        let mut user_text_parts: Vec<&str> = vec![];
        for part in parts.iter().filter_map(Value::as_object) {
            match get_str(part, "type") {
                Some("tool_use") => self.tool_use(part),
                Some("text") if is_user => {
                    if let Some(t) = get_str(part, "text").filter(|t| !t.is_empty()) {
                        user_text_parts.push(t);
                    }
                }
                _ => {}
            }
        }

        // Claude Code logs user prompts with image attachments as separate text
        // parts: a synthesized "[Image: source: …]" marker followed by the real
        // typed text. Join the parts so the stored job request keeps both the
        // attachment marker and the user text instead of the marker claiming
        // the dispatch and the real text being dropped.
        if !user_text_parts.is_empty() {
            let joined = user_text_parts.join("\n");
            self.scan_user_text(&joined);
        }
        self.events
    }

    fn tool_use(&mut self, part: &Obj) {
        let (ctx, at) = (self.ctx, self.at.clone());
        let name = get_str(part, "name").unwrap_or("");
        let input = input_of(part);
        if !name.is_empty() {
            self.events.push(tool_call(ctx, &at, name, &input));
        }
        match name {
            "Skill" => {
                let skill = js_string(input.get("skill").unwrap_or(&Value::Null));
                let skill = js_trim(&skill);
                if !skill.is_empty() {
                    let path = skill_path_for(skill, ctx);
                    self.events.push(live(ctx, "skill", skill, path, &at));
                }
            }
            "Agent" | "Task" | "Subagent" => {
                let agent = js_string(input.get("subagent_type").unwrap_or(&Value::Null));
                let agent = js_trim(&agent);
                if !agent.is_empty() {
                    let path = agent_path_for(agent, ctx);
                    self.events.push(live(ctx, "agent", agent, path, &at));
                }
            }
            "Read" | "Edit" | "Write" | "ReadFile" | "WriteFile" => {
                let file_path =
                    js_string(coalesce(&input, &["file_path", "path"]).unwrap_or(&Value::Null));
                let Some(touched) = classify_touched_path(&file_path) else {
                    return;
                };
                self.events.push(json!({
                    "kind": "touched",
                    "agent": ctx.agent,
                    "resourceKind": touched,
                    "path": file_path,
                    "at": at,
                }));
                if touched == "skill" {
                    if let Some(m) = TOUCHED_SKILL_MD.captures(&file_path) {
                        let path = Some(file_path.clone());
                        self.events.push(live(ctx, "skill", &m[1], path, &at));
                    }
                }
            }
            _ => {}
        }
    }

    fn scan_user_text(&mut self, text: &str) {
        if self.is_meta || self.is_interrupt || self.is_local_cmd_output {
            return;
        }
        let (ctx, at) = (self.ctx, self.at.clone());
        let stripped = strip_user_query_wrap(text);
        let trimmed = js_trim(&stripped);
        if !trimmed.is_empty() && !IMAGE_SOURCE_ONLY.is_match(trimmed) {
            // A slash-command invocation is logged as raw <command-name>/<command-
            // args> tags. Reconstruct "/name args" so the job title reads like what
            // the user typed instead of the tag soup.
            let cmd_name = trimmed
                .starts_with("<command-name>")
                .then(|| COMMAND_NAME_TAG.captures(trimmed))
                .flatten()
                .map(|c| c[1].to_string());
            let prompt_text = match &cmd_name {
                Some(name) => {
                    let args = COMMAND_ARGS_TAG
                        .captures(trimmed)
                        .map(|c| js_trim(&c[1]).to_string())
                        .unwrap_or_default();
                    if args.is_empty() {
                        format!("/{name}")
                    } else {
                        format!("/{name} {args}")
                    }
                }
                None => trimmed.to_string(),
            };
            let mut e = ev("user_prompt", ctx, &at);
            e["text"] = json!(js_slice(&prompt_text, 4000));
            self.events.push(e);
        }
        let slash = SLASH_CMD
            .captures(trimmed)
            .or_else(|| COMMAND_NAME_TAG.captures(trimmed))
            .or_else(|| USER_QUERY_SLASH.captures(text))
            .map(|c| c[1].to_string());
        if let Some(slash) = slash {
            let path = command_path_for(&slash, ctx);
            self.events.push(live(ctx, "command", &slash, path, &at));
        }
        if let Some(m) = SKILL_BASE_DIR.captures(text) {
            let path = Some(format!("{}/SKILL.md", &m[1]));
            self.events.push(live(ctx, "skill", &m[2], path, &at));
        }
        let mut seen_skill = HashSet::new();
        for m in CURSOR_SKILL_BLOCK.captures_iter(text) {
            if !seen_skill.insert(m[1].to_string()) {
                continue;
            }
            self.events
                .push(live(ctx, "skill", &m[1], Some(m[2].to_string()), &at));
            // Cursor inlines the skill body into the user message instead of
            // wrapping the invocation in a Skill tool_use the way claude does, so
            // the assistant never emits a tool_use frame we can pick up. Synthesize
            // the matching tool_call so the skill shows up in JobDetail's Activity
            // timeline alongside other tool calls.
            let mut e = ev("tool_call", ctx, &at);
            e["name"] = json!("Skill");
            e["summary"] = json!(&m[1]);
            self.events.push(e);
        }
        let mut seen_cmd = HashSet::new();
        for m in CURSOR_COMMAND_BLOCK.captures_iter(text) {
            if !seen_cmd.insert(m[1].to_string()) {
                continue;
            }
            let path = command_path_for(&m[1], ctx);
            self.events.push(live(ctx, "command", &m[1], path, &at));
        }
    }
}

// Parse one line of a subagent transcript (`<parentSession>/subagents/<id>.jsonl`).
// Emits a `subagent_activity` event attributing the child's progress to its
// parent dispatch, plus a `tool_call` per tool_use tagged with `subagent` (UI
// badge) and `parentSessionId` so they attribute to the parent dispatch rather
// than spawning their own job.
fn extract_subagent_events(
    o: &Obj,
    msg: &Obj,
    content: &Value,
    role: Option<&str>,
    ctx: &ParseContext,
    sub: &SubagentCtx,
) -> Vec<Value> {
    let at = line_at(o, "timestamp");
    let agent_type = sub
        .meta_agent_type
        .as_deref()
        .map(js_trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("subagent")
        .to_string();
    let mut frame_text = String::new();
    let mut frame_tool = String::new();
    let mut user_text = String::new();
    let mut tool_calls = vec![];

    match content {
        Value::String(s) if role == Some("user") => user_text = s.clone(),
        Value::Array(parts) => {
            for p in parts.iter().filter_map(Value::as_object) {
                match get_str(p, "type") {
                    Some("tool_use") => {
                        let name = get_str(p, "name").unwrap_or("");
                        let input = input_of(p);
                        frame_tool = summarize_tool_input(name, &input);
                        if !name.is_empty() {
                            let mut tc = tool_call(ctx, &at, name, &input);
                            tc["parentSessionId"] = json!(sub.parent_session_id);
                            tc["subagent"] = json!({ "id": sub.agent_id, "type": agent_type });
                            tool_calls.push(tc);
                        }
                    }
                    Some("text") => {
                        let Some(t) = get_str(p, "text") else {
                            continue;
                        };
                        let txt = js_trim(t);
                        if txt.is_empty() {
                            continue;
                        }
                        if role == Some("assistant") && frame_text.is_empty() {
                            frame_text = txt.split('\n').next().unwrap_or("").to_string();
                        } else if role == Some("user") && user_text.is_empty() {
                            user_text = txt.to_string();
                        }
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }

    // Prefer the assistant's prose ("Updating X…") over a tool summary when a
    // frame carries both — it reads like the status line claude prints in-TUI.
    let last_activity = if frame_text.is_empty() {
        frame_tool
    } else {
        frame_text
    };

    let sr = stop_reason(msg);
    let mut ended = matches!(sr, Some("end_turn" | "stop_sequence"));
    if !ended && sr.is_none() && role == Some("assistant") {
        ended = text_only_frame(content);
    }

    let description = match sub.meta_description.as_deref().map(js_trim) {
        Some(d) if !d.is_empty() => d.to_string(),
        _ if role == Some("user") => js_slice(js_trim(&strip_user_query_wrap(&user_text)), 200),
        _ => String::new(),
    };

    let mut activity = json!({
        "kind": "subagent_activity",
        "agent": ctx.agent,
        "parentSessionId": sub.parent_session_id,
        "agentId": sub.agent_id,
        "agentType": agent_type,
        "description": description,
        "status": if ended { "done" } else { "running" },
        "lastActivity": last_activity,
        "at": at,
    });
    if role == Some("assistant") {
        if let Some(u) = usage_of(msg) {
            activity["usage"] = Value::Object(usage_fields(&u));
        }
    }
    let mut out = vec![activity];
    out.extend(tool_calls);
    out
}

// The Antigravity (agy) CLI's live trajectory is a per-conversation plain-JSONL
// step log at ~/.gemini/antigravity-cli/brain/<convId>/.system_generated/logs/
// transcript.jsonl. Each line is one step: { source, type, status, created_at,
// content, tool_calls? }.
//   source USER_EXPLICIT / type USER_INPUT   → the typed prompt (wrapped in
//                                               <USER_REQUEST>…</USER_REQUEST>)
//   source MODEL / type PLANNER_RESPONSE      → an assistant turn; carries
//                                               `tool_calls` mid-turn, none on the
//                                               final answer (so that ends the turn)
//   type VIEW_FILE / LIST_DIRECTORY / …       → tool *outputs* — nothing for the tape
// agy carries no token usage in this log, so no `usage` event is emitted.
fn extract_agy_events(o: &Obj, ctx: &ParseContext) -> Vec<Value> {
    let (Some(source), Some(ty)) = (get_str(o, "source"), get_str(o, "type")) else {
        return vec![];
    };
    let at = line_at(o, "created_at");
    let mut events = vec![ev("session_active", ctx, &at)];

    if ty == "USER_INPUT" {
        let text = agy_user_text(o.get("content"));
        if !text.is_empty() {
            let mut e = ev("user_prompt", ctx, &at);
            e["text"] = json!(js_slice(&text, 4000));
            events.push(e);
        }
        return events;
    }

    if source == "MODEL" && ty == "PLANNER_RESPONSE" {
        let empty = vec![];
        let calls = o
            .get("tool_calls")
            .and_then(Value::as_array)
            .unwrap_or(&empty);
        for tc in calls.iter().filter_map(Value::as_object) {
            events.extend(agy_tool_call_events(tc, ctx, &at));
        }
        // A planner response with no tool calls is the model's final answer for
        // the turn — agy carries no stop_reason, so this is the turn-end signal.
        if calls.is_empty() {
            events.push(ev("turn_ended", ctx, &at));
        }
    }
    events
}

// agy logs each tool_call as `{ name, args }` where every arg *value* is itself a
// JSON-encoded string (e.g. AbsolutePath: "\"/x\""). args carry a human-readable
// `toolSummary`/`toolAction` we surface verbatim, plus the target path used for
// skill detection. The model-facing name is mapped to a claude-canonical one for
// the icon; unknown tools pass through.
fn agy_tool_call_events(tc: &Obj, ctx: &ParseContext, at: &str) -> Vec<Value> {
    let raw_name = get_str(tc, "name").unwrap_or("");
    if raw_name.is_empty() {
        return vec![];
    }
    let empty = Obj::new();
    let args = tc.get("args").and_then(Value::as_object).unwrap_or(&empty);
    let name = agy_tool_alias(raw_name).unwrap_or(raw_name);
    let file_path = unwrap_agy_arg(coalesce(args, &["AbsolutePath", "DirectoryPath"]));
    let summary = [
        unwrap_agy_arg(args.get("toolSummary")),
        unwrap_agy_arg(args.get("toolAction")),
    ]
    .into_iter()
    .find(|s| !s.is_empty())
    .unwrap_or_else(|| file_path.clone());
    let mut call = ev("tool_call", ctx, at);
    call["name"] = json!(name);
    call["summary"] = json!(js_slice(&summary, 200));
    let mut events = vec![call];
    // A skill read is a view_file on `<…>/skills/<name>/SKILL.md`. Surface it as
    // a live skill resource the way claude's Skill tool_use does.
    if let Some(m) = AGY_SKILL_PATH.captures(&file_path) {
        events.push(live(ctx, "skill", &m[1], Some(file_path.clone()), at));
    }
    events
}

// Strip agy's per-value JSON wrapping. Path/summary args arrive double-encoded
// ("\"/x\"" → "/x"); flags like IsSkillFile arrive bare ("true"), which
// JSON.parse turns into a non-string — keep the raw text in that case.
fn unwrap_agy_arg(v: Option<&Value>) -> String {
    let Some(s) = v.and_then(Value::as_str) else {
        return String::new();
    };
    match serde_json::from_str::<Value>(s) {
        Ok(Value::String(p)) => p,
        _ => s.to_string(),
    }
}

// agy wraps the typed prompt in <USER_REQUEST>…</USER_REQUEST> followed by
// <ADDITIONAL_METADATA>/<USER_SETTINGS_CHANGE> blocks. Pull just the request.
pub fn agy_user_text(content: Option<&Value>) -> String {
    let Some(s) = content.and_then(Value::as_str) else {
        return String::new();
    };
    match AGY_USER_REQUEST.captures(s) {
        Some(c) => js_trim(&c[1]).to_string(),
        None => js_trim(s).to_string(),
    }
}

// agy's tool names → claude-canonical for the cross-agent tool icon/widget.
fn agy_tool_alias(name: &str) -> Option<&'static str> {
    Some(match name {
        "view_file" | "list_dir" | "read_file" => "Read",
        "write_to_file" | "create_file" => "Write",
        "edit_file" | "replace_file_content" => "Edit",
        "run_command" | "run_terminal_command" => "Bash",
        "grep_search" | "search_in_file" | "codebase_search" => "Grep",
        "find_by_name" => "Glob",
        _ => return None,
    })
}

// codex writes one rollout jsonl per session under ~/.codex/sessions/<date>/.
// Each line is either a raw `response_item` or a higher-level `event_msg`.
// The event_msg stream is the clean signal: `user_message` carries the exact
// typed prompt, `task_complete` is an explicit turn-end marker and
// `token_count` carries usage. Tool calls ride on `response_item/function_call`
// lines (the only place codex records them), so those are parsed for the tape.
fn extract_codex_events(o: &Obj, ctx: &ParseContext) -> Vec<Value> {
    let at = line_at(o, "timestamp");
    let empty = Obj::new();
    let payload = o.get("payload").and_then(Value::as_object);

    if get_str(o, "type") == Some("response_item") {
        let Some(payload) = payload.filter(|p| get_str(p, "type") == Some("function_call")) else {
            return vec![];
        };
        let raw_name = get_str(payload, "name").unwrap_or("");
        if raw_name.is_empty() {
            return vec![];
        }
        let args = parse_codex_args(payload.get("arguments"));
        let (name, input) = normalize_codex_tool(raw_name, args);
        let mut events = vec![
            ev("session_active", ctx, &at),
            tool_call(ctx, &at, name, &input),
        ];
        // codex has no Skill tool — a skill is surfaced as a shell command that
        // reads ~/.codex/skills/[.system/]<name>/SKILL.md.
        if let Some((name, path)) = detect_codex_skill(&input) {
            events.push(live(ctx, "skill", &name, Some(path), &at));
        }
        return events;
    }

    if get_str(o, "type") != Some("event_msg") {
        return vec![];
    }
    let Some(payload) = payload else {
        return vec![];
    };
    let mut events = vec![ev("session_active", ctx, &at)];
    match get_str(payload, "type") {
        Some("user_message") => {
            let text = js_trim(get_str(payload, "message").unwrap_or(""));
            if !text.is_empty() {
                let mut e = ev("user_prompt", ctx, &at);
                e["text"] = json!(js_slice(text, 4000));
                events.push(e);
            }
        }
        Some("task_complete") => events.push(ev("turn_ended", ctx, &at)),
        Some("token_count") => {
            let last = payload
                .get("info")
                .and_then(Value::as_object)
                .unwrap_or(&empty)
                .get("last_token_usage")
                .and_then(Value::as_object);
            if let Some(last) = last {
                let num = |k: &str| last.get(k).and_then(Value::as_f64).unwrap_or(0.0);
                // codex's input_tokens INCLUDES the cached portion. claude accounts
                // input as the fresh, non-cached count with cache reads tracked
                // separately, so split codex's figure the same way to keep the
                // cost meter from double-counting cached tokens.
                let cache_read = num("cached_input_tokens");
                let input = (num("input_tokens") - cache_read).max(0.0);
                let output = num("output_tokens") + num("reasoning_output_tokens");
                if input > 0.0 || output > 0.0 || cache_read > 0.0 {
                    let u = Usage {
                        model: None,
                        input,
                        output,
                        cache_create: 0.0,
                        cache_read,
                    };
                    let mut e = ev("usage", ctx, &at);
                    e.as_object_mut().unwrap().extend(usage_fields(&u));
                    events.push(e);
                }
            }
        }
        _ => {}
    }
    events
}

// codex records function_call.arguments as a JSON *string*; a malformed/empty
// blob degrades to {} so the call still surfaces (sans args).
fn parse_codex_args(raw: Option<&Value>) -> Obj {
    raw.and_then(Value::as_str)
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
}

// Map codex's tool names + arg keys onto the claude-canonical pair the shared
// summarizer/detail builders key off. codex's shell tool is `exec_command` with
// the command under `cmd` (not `command`), so the key is remapped too.
fn normalize_codex_tool(raw_name: &str, mut args: Obj) -> (&str, Obj) {
    match raw_name {
        "exec_command" | "shell" | "local_shell" => {
            let cmd = coalesce(&args, &["cmd", "command"]).cloned();
            let command = match cmd {
                Some(Value::Array(a)) => {
                    Value::String(a.iter().map(js_string).collect::<Vec<_>>().join(" "))
                }
                Some(v) => v,
                None => Value::Null,
            };
            args.insert("command".into(), command);
            ("Bash", args)
        }
        "apply_patch" => ("Edit", args),
        "read_file" => ("Read", args),
        "update_plan" => ("TaskUpdate", args),
        _ => (raw_name, args),
    }
}

fn detect_codex_skill(input: &Obj) -> Option<(String, String)> {
    let command = get_str(input, "command")?;
    let m = CODEX_SKILL_PATH.captures(command)?;
    Some((m[2].to_string(), m[1].to_string()))
}

// Capture the substantive payload of a tool_use so the Job detail view can
// show "what changed" — Edit's old/new, Bash's full command, Write's content.
// Returns None for tools where a one-line summary already says it all.
fn build_tool_detail(name: &str, input: &Obj) -> Option<Value> {
    let s = |k: &str| str_only(input.get(k));
    match name {
        "Edit" | "NotebookEdit" => {
            let (old_text, new_text) = (s("old_string"), s("new_string"));
            if old_text.is_empty() && new_text.is_empty() {
                return None;
            }
            let replace_all = input.get("replace_all") == Some(&Value::Bool(true));
            Some(
                json!({ "kind": "edit", "oldText": old_text, "newText": new_text, "replaceAll": replace_all }),
            )
        }
        "Bash" => {
            let command = s("command");
            (!command.is_empty()).then(|| json!({ "kind": "bash", "command": command }))
        }
        "Write" | "WriteFile" => {
            let content = s("content");
            (!content.is_empty()).then(|| json!({ "kind": "write", "content": content }))
        }
        "TaskCreate" => {
            let subject = s("subject");
            (!subject.is_empty()).then(|| json!({ "kind": "task_create", "subject": subject }))
        }
        "TaskUpdate" => {
            let task_id = s("taskId");
            if task_id.is_empty() {
                return None;
            }
            let mut d = json!({ "kind": "task_update", "taskId": task_id });
            let status = s("status");
            if !status.is_empty() {
                d["status"] = json!(status);
            }
            Some(d)
        }
        _ => None,
    }
}

// Distill a tool_use input into a one-line preview for the live tape.
// Chosen per tool to surface the most actionable field; falls back to the
// first stringy value so unknown tools still show something.
fn summarize_tool_input(name: &str, input: &Obj) -> String {
    let s = |keys: &[&str]| js_string(coalesce(input, keys).unwrap_or(&Value::Null));
    let s1 = |k: &str| js_string(input.get(k).unwrap_or(&Value::Null));
    match name {
        "Bash" | "Shell" => js_slice(&s1("command"), 200),
        "Read" | "Write" | "ReadFile" | "WriteFile" | "Edit" | "NotebookEdit" => {
            s(&["file_path", "path"])
        }
        "Grep" => s1("pattern"),
        "Glob" => s(&["pattern", "glob_pattern"]),
        "WebFetch" | "WebSearch" => s(&["url", "query"]),
        "Skill" => s1("skill"),
        "Agent" | "Task" | "Subagent" => s(&["subagent_type", "description"]),
        "TaskCreate" => s1("subject"),
        "TaskUpdate" => {
            let (id, status) = (s1("taskId"), s1("status"));
            match (id.is_empty(), status.is_empty()) {
                (false, false) => format!("#{id} → {status}"),
                (false, true) => format!("#{id}"),
                _ => status,
            }
        }
        _ => input
            .values()
            .filter_map(Value::as_str)
            .find(|v| !js_trim(v).is_empty())
            .map(|v| js_slice(v, 200))
            .unwrap_or_default(),
    }
}

fn first_existing(candidates: Vec<PathBuf>) -> Option<String> {
    candidates
        .into_iter()
        .find(|c| c.exists())
        .map(|c| c.to_string_lossy().into_owned())
}

fn project_root(ctx: &ParseContext) -> Option<&Path> {
    ctx.project_root
        .as_deref()
        .filter(|r| !r.is_empty())
        .map(Path::new)
}

// Claude Code's `Skill` tool surfaces both `.claude/skills/<n>/SKILL.md` AND
// `.claude/commands/<n>.md` under one list, so a harness "skill" invocation may
// actually point at a slash-command file on disk. Probe candidates in order and
// return the first that exists; None makes the renderer hide the row instead of
// opening a broken path.
fn skill_path_for(name: &str, ctx: &ParseContext) -> Option<String> {
    let stem = SKILL_PREFIX.replace(name, "").into_owned();
    let (dot, home_skills) = if ctx.agent == "claude" {
        (".claude", "skills")
    } else {
        (".cursor", "skills-cursor")
    };
    let mut c = vec![];
    if let Some(root) = project_root(ctx) {
        c.push(root.join(dot).join("skills").join(&stem).join("SKILL.md"));
        c.push(root.join(dot).join("commands").join(format!("{stem}.md")));
    }
    c.push(
        ctx.homedir
            .join(dot)
            .join(home_skills)
            .join(&stem)
            .join("SKILL.md"),
    );
    c.push(
        ctx.homedir
            .join(dot)
            .join("commands")
            .join(format!("{stem}.md")),
    );
    first_existing(c)
}

// Probe project- then home-level agent files; None renders a missing `.md` as
// plain text instead of a link that opens nothing. Built-in agents have no
// file on disk and are filtered out up front.
fn agent_path_for(name: &str, ctx: &ParseContext) -> Option<String> {
    if is_builtin_agent(name) {
        return None;
    }
    resource_md(ctx, "agents", name)
}

// Built-in / plugin slash commands (e.g. `/auto`) have no `.md` on disk and
// must stay non-clickable.
fn command_path_for(name: &str, ctx: &ParseContext) -> Option<String> {
    resource_md(ctx, "commands", name)
}

fn resource_md(ctx: &ParseContext, sub: &str, name: &str) -> Option<String> {
    let dot = if ctx.agent == "claude" {
        ".claude"
    } else {
        ".cursor"
    };
    let file = format!("{name}.md");
    let mut c = vec![];
    if let Some(root) = project_root(ctx) {
        c.push(root.join(dot).join(sub).join(&file));
    }
    c.push(ctx.homedir.join(dot).join(sub).join(&file));
    first_existing(c)
}

fn classify_touched_path(file_path: &str) -> Option<&'static str> {
    if file_path.is_empty() {
        return None;
    }
    let is_agent_scope = file_path.contains("/.claude/") || file_path.contains("/.cursor/");
    let md = file_path.ends_with(".md");
    if !is_agent_scope {
        if file_path.ends_with("/AGENTS.md") {
            return Some("agentsmd");
        }
        if file_path.ends_with("/CLAUDE.md") {
            return Some("claudemd");
        }
        return None;
    }
    if (file_path.contains("/skills/") || file_path.contains("/skills-cursor/")) && md {
        return Some("skill");
    }
    if file_path.contains("/agents/") && md {
        return Some("agent");
    }
    if file_path.contains("/commands/") && md {
        return Some("command");
    }
    if file_path.ends_with("/CLAUDE.md") {
        return Some("claudemd");
    }
    if file_path.ends_with("/AGENTS.md") {
        return Some("agentsmd");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(agent: &str) -> ParseContext {
        ParseContext {
            agent: agent.into(),
            session_id: "s1".into(),
            homedir: PathBuf::from("/nonexistent-home"),
            project_root: None,
            subagent: None,
        }
    }

    fn kinds(evs: &[Value]) -> Vec<&str> {
        evs.iter().map(|e| e["kind"].as_str().unwrap()).collect()
    }

    fn parse(agent: &str, v: Value) -> Vec<Value> {
        extract_events_from_line(&v.to_string(), &ctx(agent))
    }

    #[test]
    fn invalid_and_wrapperless_lines_yield_nothing() {
        assert!(extract_events_from_line("not json", &ctx("claude")).is_empty());
        assert!(extract_events_from_line("42", &ctx("claude")).is_empty());
        assert!(parse("claude", json!({ "type": "user" })).is_empty());
        assert!(parse(
            "claude",
            json!({ "type": "user", "message": { "content": 3 } })
        )
        .is_empty());
    }

    #[test]
    fn claude_user_prompt_and_slash_command() {
        let evs = parse(
            "claude",
            json!({ "type": "user", "timestamp": "T", "message": { "content": "/review now" } }),
        );
        assert_eq!(kinds(&evs), ["session_active", "user_prompt", "live"]);
        assert_eq!(evs[1]["text"], "/review now");
        assert_eq!(evs[1]["at"], "T");
        assert_eq!(evs[2]["resourceKind"], "command");
        assert_eq!(evs[2]["name"], "review");
        assert_eq!(evs[2]["path"], Value::Null);
    }

    #[test]
    fn command_name_tags_are_reconstructed() {
        let text = "<command-name>/dripper-dev</command-name>\n<command-args> x y </command-args>";
        let evs = parse(
            "claude",
            json!({ "type": "user", "message": { "content": text } }),
        );
        assert_eq!(evs[1]["text"], "/dripper-dev x y");
        assert_eq!(evs[2]["name"], "dripper-dev");
        let evs = parse(
            "claude",
            json!({ "type": "user", "message": { "content": "<command-name>/clear</command-name>" } }),
        );
        assert_eq!(evs[1]["text"], "/clear");
    }

    #[test]
    fn meta_interrupt_and_local_output_skip_prompt() {
        let evs = parse(
            "claude",
            json!({ "type": "user", "isMeta": true, "message": { "content": "Base directory for this skill: /h/.claude/skills/foo\nbody" } }),
        );
        assert_eq!(kinds(&evs), ["session_active"]);
        let evs = parse(
            "claude",
            json!({ "type": "user", "message": { "content": [{ "type": "text", "text": "[Request interrupted by user for tool use]" }] } }),
        );
        assert_eq!(kinds(&evs), ["session_active", "turn_ended"]);
        let evs = parse(
            "claude",
            json!({ "type": "user", "interruptedMessageId": "m", "message": { "content": "hi" } }),
        );
        assert_eq!(kinds(&evs), ["session_active", "turn_ended"]);
        let evs = parse(
            "claude",
            json!({ "type": "user", "message": { "content": "<local-command-stdout>ok</local-command-stdout>" } }),
        );
        assert_eq!(kinds(&evs), ["session_active", "turn_ended"]);
    }

    #[test]
    fn skill_base_dir_and_image_only() {
        let evs = parse(
            "claude",
            json!({ "type": "user", "message": { "content": "Base directory for this skill: /h/.claude/skills/my-skill\nRun it" } }),
        );
        let live = evs.iter().find(|e| e["kind"] == "live").unwrap();
        assert_eq!(live["name"], "my-skill");
        assert_eq!(live["path"], "/h/.claude/skills/my-skill/SKILL.md");
        let evs = parse(
            "claude",
            json!({ "type": "user", "message": { "content": [{ "type": "text", "text": "[Image: source: /tmp/a.png]" }] } }),
        );
        assert_eq!(kinds(&evs), ["session_active"]);
        let evs = parse(
            "claude",
            json!({ "type": "user", "message": { "content": [
                { "type": "text", "text": "[Image: source: /tmp/a.png]" },
                { "type": "text", "text": "look" }
            ] } }),
        );
        assert_eq!(evs[1]["text"], "[Image: source: /tmp/a.png]\nlook");
    }

    #[test]
    fn assistant_turn_end_usage_and_tools() {
        let evs = parse(
            "claude",
            json!({ "type": "assistant", "timestamp": "T", "message": {
                "stop_reason": "end_turn", "model": "m",
                "usage": { "input_tokens": 3, "output_tokens": 4, "cache_read_input_tokens": 5 },
                "content": [{ "type": "text", "text": "done" }]
            } }),
        );
        assert_eq!(kinds(&evs), ["session_active", "turn_ended", "usage"]);
        assert_eq!(evs[2]["inputTokens"], 3);
        assert_eq!(evs[2]["cacheCreateTokens"], 0);
        assert_eq!(evs[2]["model"], "m");

        let evs = parse(
            "claude",
            json!({ "type": "assistant", "message": { "stop_reason": "tool_use", "content": [
                { "type": "tool_use", "name": "Bash", "input": { "command": "ls -la" } },
                { "type": "tool_use", "name": "Edit", "input": { "file_path": "/p/.claude/skills/x/SKILL.md", "old_string": "a", "new_string": "b" } },
                { "type": "tool_use", "name": "Task", "input": { "subagent_type": "Explore" } },
                { "type": "tool_use", "name": "Skill", "input": { "skill": "plug:foo" } },
                { "type": "tool_use", "name": "TaskUpdate", "input": { "taskId": "3", "status": "done" } }
            ] } }),
        );
        assert_eq!(
            kinds(&evs),
            [
                "session_active",
                "tool_call",
                "tool_call",
                "touched",
                "live",
                "tool_call",
                "live",
                "tool_call",
                "live",
                "tool_call"
            ]
        );
        assert_eq!(
            evs[1]["detail"],
            json!({ "kind": "bash", "command": "ls -la" })
        );
        assert_eq!(evs[2]["summary"], "/p/.claude/skills/x/SKILL.md");
        assert_eq!(evs[2]["detail"]["replaceAll"], false);
        assert_eq!(evs[3]["resourceKind"], "skill");
        assert_eq!(evs[4]["name"], "x");
        assert_eq!(evs[6]["resourceKind"], "agent");
        assert_eq!(evs[6]["path"], Value::Null);
        assert_eq!(evs[8]["name"], "plug:foo");
        assert_eq!(evs[9]["summary"], "#3 → done");
        assert_eq!(
            evs[9]["detail"],
            json!({ "kind": "task_update", "taskId": "3", "status": "done" })
        );
    }

    #[test]
    fn cursor_text_only_frame_ends_turn_and_inline_blocks() {
        let evs = parse(
            "cursor",
            json!({ "role": "assistant", "message": { "content": [{ "type": "text", "text": "answer" }] } }),
        );
        assert_eq!(kinds(&evs), ["session_active", "turn_ended"]);
        let evs = parse(
            "cursor",
            json!({ "role": "assistant", "message": { "content": [{ "type": "text", "text": "  " }] } }),
        );
        assert_eq!(kinds(&evs), ["session_active"]);
        let text = "<user_query>\n/deploy prod\n</user_query>\nSkill Name: foo\nPath: /h/.cursor/skills-cursor/foo/SKILL.md\nSkill Name: foo\nPath: /x\n--- Cursor Command: bar ---";
        let evs = parse(
            "cursor",
            json!({ "role": "user", "message": { "content": [{ "type": "text", "text": text }] } }),
        );
        assert_eq!(
            kinds(&evs),
            [
                "session_active",
                "user_prompt",
                "live",
                "live",
                "tool_call",
                "live"
            ]
        );
        assert_eq!(evs[1]["text"], "/deploy prod");
        assert_eq!(evs[2]["name"], "deploy");
        assert_eq!(evs[3]["path"], "/h/.cursor/skills-cursor/foo/SKILL.md");
        assert_eq!(evs[4]["summary"], "foo");
        assert_eq!(evs[5]["name"], "bar");
    }

    #[test]
    fn subagent_lines_attribute_to_parent() {
        let mut c = ctx("claude");
        c.subagent = Some(SubagentCtx {
            parent_session_id: "parent".into(),
            agent_id: "agent-1".into(),
            meta_agent_type: Some(" code-reviewer ".into()),
            meta_description: None,
        });
        let line = json!({ "type": "assistant", "timestamp": "T", "message": {
            "usage": { "output_tokens": 2 },
            "content": [
                { "type": "text", "text": "Updating X\nmore" },
                { "type": "tool_use", "name": "Read", "input": { "file_path": "/a" } }
            ] } });
        let evs = extract_events_from_line(&line.to_string(), &c);
        assert_eq!(kinds(&evs), ["subagent_activity", "tool_call"]);
        assert_eq!(evs[0]["agentType"], "code-reviewer");
        assert_eq!(evs[0]["status"], "running");
        assert_eq!(evs[0]["lastActivity"], "Updating X");
        assert_eq!(evs[0]["usage"]["outputTokens"], 2);
        assert_eq!(evs[0]["description"], "");
        assert_eq!(evs[1]["parentSessionId"], "parent");
        assert_eq!(
            evs[1]["subagent"],
            json!({ "id": "agent-1", "type": "code-reviewer" })
        );

        let line = json!({ "type": "user", "message": { "content": "<user_query>do the thing</user_query>" } });
        let evs = extract_events_from_line(&line.to_string(), &c);
        assert_eq!(evs[0]["description"], "do the thing");
        let line =
            json!({ "type": "assistant", "message": { "stop_reason": "end_turn", "content": [] } });
        let evs = extract_events_from_line(&line.to_string(), &c);
        assert_eq!(evs[0]["status"], "done");
        assert_eq!(evs[0]["lastActivity"], "");
    }

    #[test]
    fn agy_steps() {
        let evs = parse(
            "agy",
            json!({ "source": "USER_EXPLICIT", "type": "USER_INPUT", "created_at": "T",
                    "content": "<USER_REQUEST>\n fix it \n</USER_REQUEST><ADDITIONAL_METADATA>x</ADDITIONAL_METADATA>" }),
        );
        assert_eq!(kinds(&evs), ["session_active", "user_prompt"]);
        assert_eq!(evs[1]["text"], "fix it");
        assert_eq!(evs[1]["at"], "T");
        let evs = parse(
            "agy",
            json!({ "source": "MODEL", "type": "PLANNER_RESPONSE", "tool_calls": [
                { "name": "view_file", "args": { "AbsolutePath": "\"/h/.gemini/skills/s1/SKILL.md\"", "IsSkillFile": "true" } },
                { "name": "mystery", "args": { "toolSummary": "\"Doing it\"" } }
            ] }),
        );
        assert_eq!(
            kinds(&evs),
            ["session_active", "tool_call", "live", "tool_call"]
        );
        assert_eq!(evs[1]["name"], "Read");
        assert_eq!(evs[1]["summary"], "/h/.gemini/skills/s1/SKILL.md");
        assert_eq!(evs[2]["name"], "s1");
        assert_eq!(evs[3]["name"], "mystery");
        assert_eq!(evs[3]["summary"], "Doing it");
        let evs = parse(
            "agy",
            json!({ "source": "MODEL", "type": "PLANNER_RESPONSE", "content": "ok" }),
        );
        assert_eq!(kinds(&evs), ["session_active", "turn_ended"]);
        assert!(parse("agy", json!({ "type": "X" })).is_empty());
    }

    #[test]
    fn codex_lines() {
        let evs = parse(
            "codex",
            json!({ "type": "response_item", "timestamp": "T", "payload": {
                "type": "function_call", "name": "exec_command",
                "arguments": "{\"cmd\":[\"sed\",\"-n\",\"1,5p\",\"/u/.codex/skills/.system/skill-creator/SKILL.md\"]}"
            } }),
        );
        assert_eq!(kinds(&evs), ["session_active", "tool_call", "live"]);
        assert_eq!(evs[1]["name"], "Bash");
        assert_eq!(
            evs[1]["summary"],
            "sed -n 1,5p /u/.codex/skills/.system/skill-creator/SKILL.md"
        );
        assert_eq!(evs[2]["name"], "skill-creator");
        assert_eq!(
            evs[2]["path"],
            "/u/.codex/skills/.system/skill-creator/SKILL.md"
        );

        let evs = parse(
            "codex",
            json!({ "type": "event_msg", "payload": { "type": "user_message", "message": " hi " } }),
        );
        assert_eq!(evs[1]["text"], "hi");
        let evs = parse(
            "codex",
            json!({ "type": "event_msg", "payload": { "type": "task_complete" } }),
        );
        assert_eq!(kinds(&evs), ["session_active", "turn_ended"]);
        let evs = parse(
            "codex",
            json!({ "type": "event_msg", "payload": { "type": "token_count", "info": { "last_token_usage": {
                "input_tokens": 100, "cached_input_tokens": 40, "output_tokens": 7, "reasoning_output_tokens": 3
            } } } }),
        );
        assert_eq!(evs[1]["inputTokens"], 60);
        assert_eq!(evs[1]["outputTokens"], 10);
        assert_eq!(evs[1]["cacheReadTokens"], 40);
        assert_eq!(evs[1]["model"], Value::Null);
        assert!(parse(
            "codex",
            json!({ "type": "response_item", "payload": { "type": "message" } })
        )
        .is_empty());
        assert!(parse("codex", json!({ "type": "session_meta" })).is_empty());
    }

    #[test]
    fn helpers() {
        assert_eq!(js_slice("a😀b", 2), "a");
        assert_eq!(js_slice("a😀b", 3), "a😀");
        assert_eq!(js_string(&json!([1, null, "x"])), "1,,x");
        assert_eq!(js_string(&json!(2.0)), "2");
        assert_eq!(classify_touched_path("/p/CLAUDE.md"), Some("claudemd"));
        assert_eq!(
            classify_touched_path("/p/.claude/agents/a.md"),
            Some("agent")
        );
        assert_eq!(classify_touched_path("/p/.cursor/rules/a.mdc"), None);
        assert_eq!(SKILL_PREFIX.replace("a:b:c", ""), "b:c");
        assert!(is_builtin_agent("Explore"));
    }

    #[test]
    fn path_probing_finds_existing_files() {
        let dir = std::env::temp_dir().join(format!("hp-{}", std::process::id()));
        let cmd = dir.join(".claude/commands");
        std::fs::create_dir_all(&cmd).unwrap();
        std::fs::write(cmd.join("foo.md"), "x").unwrap();
        let mut c = ctx("claude");
        c.project_root = Some(dir.to_string_lossy().into_owned());
        let want = cmd.join("foo.md").to_string_lossy().into_owned();
        assert_eq!(skill_path_for("plugin:foo", &c), Some(want.clone()));
        assert_eq!(command_path_for("foo", &c), Some(want));
        assert_eq!(command_path_for("bar", &c), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
