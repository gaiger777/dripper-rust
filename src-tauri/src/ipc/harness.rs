use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime};

use notify::{EventKind, RecursiveMode, Watcher};
use serde::Serialize;
use serde_json::{json, Value};

use crate::core::{arg, emit, home, ok, Registry};
use crate::ipc::harness_parser::{extract_events_from_line, ParseContext, SubagentCtx};
use crate::ipc::harness_paths::{
    agy_conversation_workspace, agy_session_id_from_path, all_transcript_dirs_for,
    codex_session_cwd, transcript_dirs_for,
};
use crate::ipc::headless::iso_now;

// In "all folders" mode the boot scan would otherwise prime every historical
// transcript across every project. The Pulse widgets only show a rolling
// 30-minute window, so skip reading transcripts older than this on the initial
// replay — they'd be filtered out anyway.
const ALL_FOLDERS_REPLAY_WINDOW: Duration = Duration::from_secs(30 * 60);
// Single-project replay: the widest consumer window is the Context Map's 24h
// "recent" flag, and a file untouched for longer can't hold an event inside it.
// A long-lived project dir holds thousands of transcripts (GBs), so reading
// them all on every subscribe made Pulse take ages to load.
const PROJECT_REPLAY_WINDOW: Duration = Duration::from_secs(24 * 60 * 60);
const REPLAY_TAIL_LINES: usize = 200;
const MAX_PRIME_BYTES: u64 = 50 * 1024 * 1024;
// chokidar's awaitWriteFinish (50ms stability) equivalent: a batch of change
// events is processed once the tree has been quiet this long (or MAX_BATCH
// elapsed, so a constantly-written transcript still streams).
const WRITE_SETTLE: Duration = Duration::from_millis(50);
const MAX_BATCH: Duration = Duration::from_millis(250);
// The renderer attaches its harness:event listener only after subscribe
// resolves; the shim (src/tauri/ipcRenderer.ts) replays recent harness:event
// payloads to a newly attached listener, so no delay is needed here.
const LISTEN_GRACE: Duration = Duration::ZERO;
// FSEvents reports a data write only when the writer closes its fd, so a CLI
// that keeps its transcript open (codex's rollout recorder) would go silent
// until exit. chokidar's per-file fs.watch (kqueue) saw every write; emulate
// that by stat-polling files touched within the replay window.
const HOT_POLL: Duration = Duration::from_millis(250);

// Cursor ends each turn by appending a `{"type":"turn_ended",...}` sentinel
// line, then deletes it when the next user prompt arrives — the new user
// entry is written over the sentinel's bytes. An offset that advanced past
// the sentinel lands mid-line in that user entry, the fragment fails to parse,
// and the prompt is silently dropped. Park the read offset *before* a trailing
// sentinel; re-reading an intact sentinel is harmless since it produces no events.
const CURSOR_TURN_SENTINEL: &str = r#"{"type":"turn_ended""#;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HarnessSession {
    pub agent: String,
    pub session_id: String,
    pub jsonl_path: String,
    pub started_at: String,
    pub updated_at: String,
    pub line_count: u64,
}

type Sink = Box<dyn Fn(Value) + Send>;

struct Sub {
    id: String,
    agent: String,
    project_root: Option<String>,
    all_folders: bool,
    stopped: Arc<AtomicBool>,
    sink: Sink,
    offsets: HashMap<PathBuf, u64>,
    session_ids: HashSet<String>,
    hot: HashMap<PathBuf, SystemTime>,
}

struct SubHandle {
    stopped: Arc<AtomicBool>,
    _watcher: Option<notify::RecommendedWatcher>,
}

static SUBSCRIPTIONS: LazyLock<Mutex<HashMap<String, SubHandle>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static NEXT_SUB_ID: AtomicU64 = AtomicU64::new(0);

#[derive(Default, Clone)]
struct SubagentMeta {
    agent_type: Option<String>,
    description: Option<String>,
}

static SUBAGENT_META_CACHE: LazyLock<Mutex<HashMap<PathBuf, SubagentMeta>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn iso(t: SystemTime) -> String {
    chrono::DateTime::<chrono::Utc>::from(t).to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn session_id_from_path(p: &Path) -> String {
    let name = file_name(p);
    name.strip_suffix(".jsonl").unwrap_or(&name).to_string()
}

// agy's transcript files are all named `transcript.jsonl`, so the session id is
// the parent conversation dir (the convId), not the basename. Every other agent
// names the file after its session id.
fn session_id_for(agent: &str, p: &Path) -> String {
    if agent == "agy" {
        agy_session_id_from_path(p)
    } else {
        session_id_from_path(p)
    }
}

// agy writes both `transcript.jsonl` (trimmed) and `transcript_full.jsonl` per
// conversation; we only consume the trimmed one. Other agents have one jsonl per
// session and accept all of them.
fn is_watchable_transcript(agent: &str, p: &Path) -> bool {
    let name = file_name(p);
    if !name.ends_with(".jsonl") {
        return false;
    }
    agent != "agy" || name == "transcript.jsonl"
}

// Both claude and cursor write subagent transcripts to
// `<…>/<parentSessionId>/subagents/<childId>.jsonl`. Detect that shape so the
// parser can attribute the child's progress to the parent dispatch instead of
// treating the child id as its own session.
fn is_subagent_file(p: &Path) -> bool {
    p.parent().map(file_name).as_deref() == Some("subagents")
}

// claude drops a sibling `<childId>.meta.json` with { agentType, description }.
// cursor has no sidecar — those fields stay None and the parser falls back to
// the child's first user message for a description.
fn subagent_ctx(file_path: &Path) -> SubagentCtx {
    let parent_session_id = file_path
        .parent()
        .and_then(Path::parent)
        .map(file_name)
        .unwrap_or_default();
    let mut cache = SUBAGENT_META_CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let meta = cache
        .entry(file_path.to_path_buf())
        .or_insert_with(|| read_subagent_meta(file_path))
        .clone();
    SubagentCtx {
        parent_session_id,
        agent_id: session_id_from_path(file_path),
        meta_agent_type: meta.agent_type,
        meta_description: meta.description,
    }
}

fn read_subagent_meta(file_path: &Path) -> SubagentMeta {
    let s = file_path.to_string_lossy();
    let meta_path = format!("{}.meta.json", s.strip_suffix(".jsonl").unwrap_or(&s));
    let Ok(text) = std::fs::read_to_string(meta_path) else {
        return SubagentMeta::default();
    };
    let Ok(raw) = serde_json::from_str::<Value>(&text) else {
        return SubagentMeta::default();
    };
    let s = |k: &str| raw.get(k).and_then(Value::as_str).map(String::from);
    SubagentMeta {
        agent_type: s("agentType"),
        description: s("description"),
    }
}

fn dirs_for(agent: &str, project_root: Option<&str>, all_folders: bool) -> Vec<PathBuf> {
    if all_folders {
        all_transcript_dirs_for(agent)
    } else {
        transcript_dirs_for(agent, project_root)
    }
}

fn find_jsonl_files(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = vec![];
    for dir in dirs {
        let mut stack = vec![dir.clone()];
        while let Some(d) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&d) else {
                continue;
            };
            for ent in entries.flatten() {
                let Ok(ft) = ent.file_type() else { continue };
                let full = ent.path();
                if ft.is_dir() {
                    stack.push(full);
                } else if ft.is_file() && file_name(&full).ends_with(".jsonl") {
                    out.push(full);
                }
            }
        }
    }
    out
}

fn list_sessions(
    agent: &str,
    project_root: Option<&str>,
    all_folders: bool,
) -> Vec<HarnessSession> {
    let files = find_jsonl_files(&dirs_for(agent, project_root, all_folders));
    let mut sessions: Vec<HarnessSession> = files
        .iter()
        .filter(|f| is_watchable_transcript(agent, f))
        .filter_map(|f| {
            let st = std::fs::metadata(f).ok()?;
            let mtime = st.modified().ok()?;
            Some(HarnessSession {
                agent: agent.to_string(),
                session_id: session_id_for(agent, f),
                jsonl_path: f.to_string_lossy().into_owned(),
                started_at: iso(st.created().unwrap_or(mtime)),
                updated_at: iso(mtime),
                line_count: 0,
            })
        })
        .collect();
    sessions.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    sessions
}

// Read only the last `max_lines` lines instead of the whole (possibly 50MB)
// transcript. Returns the text and the byte offset it starts at; the cut is
// made right after a newline so no UTF-8 sequence or JSON line is split.
fn read_tail(path: &Path, size: u64, max_lines: usize) -> std::io::Result<(String, u64)> {
    const CHUNK: u64 = 1 << 20;
    let mut f = File::open(path)?;
    let mut all: Vec<u8> = vec![];
    let mut start = size;
    let mut newlines = 0;
    while start > 0 && newlines <= max_lines {
        let len = CHUNK.min(start);
        start -= len;
        let mut buf = vec![0u8; len as usize];
        f.seek(SeekFrom::Start(start))?;
        let n = read_fully(&mut f, &mut buf)?;
        buf.truncate(n);
        newlines += buf.iter().filter(|&&b| b == b'\n').count();
        buf.extend_from_slice(&all);
        all = buf;
    }
    if start > 0 {
        let cut = all.iter().position(|&b| b == b'\n').map_or(0, |i| i + 1);
        all.drain(..cut);
        start += cut as u64;
    }
    Ok((String::from_utf8_lossy(&all).into_owned(), start))
}

fn read_fully(f: &mut File, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match f.read(&mut buf[n..])? {
            0 => break,
            k => n += k,
        }
    }
    Ok(n)
}

fn age(mtime: SystemTime) -> Duration {
    SystemTime::now().duration_since(mtime).unwrap_or_default()
}

impl Sub {
    fn send(&self, ev: Value) {
        if self.stopped.load(Ordering::Relaxed) {
            return;
        }
        (self.sink)(json!({ "subId": self.id, "ev": ev }));
    }

    // One webview eval per event is what made a large project's boot replay
    // (~11k events per subscription) stall the UI, so replay goes out per file.
    fn send_batch(&self, evs: Vec<Value>) {
        if evs.is_empty() || self.stopped.load(Ordering::Relaxed) {
            return;
        }
        (self.sink)(json!({ "subId": self.id, "evs": evs }));
    }

    fn lifecycle(&self, kind: &str, sid: &str, at: String) {
        self.send(json!({ "kind": kind, "agent": self.agent, "sessionId": sid, "at": at }));
    }

    // codex rollouts and agy brain transcripts both share one global tree across
    // every project, so each file must be filtered by the workspace it belongs
    // to. codex records its cwd in the session_meta line; agy's workspace comes
    // from history.jsonl (unknown convId ⇒ keep, so the open project's
    // just-started conversation isn't hidden before its prompt is logged).
    fn project_scope_skip(&self, file_path: &Path) -> bool {
        let Some(root) = self.project_root.as_deref() else {
            return false;
        };
        match self.agent.as_str() {
            "codex" => codex_session_cwd(file_path).as_deref() != Some(root),
            "agy" => agy_conversation_workspace(&agy_session_id_from_path(file_path))
                .is_some_and(|ws| ws != root),
            _ => false,
        }
    }

    fn parse_ctx(&self, file_path: &Path) -> ParseContext {
        ParseContext {
            agent: self.agent.clone(),
            session_id: session_id_for(&self.agent, file_path),
            homedir: home(),
            project_root: self.project_root.clone(),
            subagent: is_subagent_file(file_path).then(|| subagent_ctx(file_path)),
        }
    }

    fn emit_line(&self, line: &str, ctx: &ParseContext) {
        for ev in extract_events_from_line(line, ctx) {
            self.send(ev);
        }
    }

    fn read_new_lines(&mut self, file_path: &Path) {
        let Ok(st) = std::fs::metadata(file_path) else {
            return;
        };
        let size = st.len();
        if self.project_scope_skip(file_path) {
            self.offsets.insert(file_path.to_path_buf(), size);
            return;
        }
        self.note_hot(file_path, &st);
        let start = self.offsets.get(file_path).copied().unwrap_or(0);
        if size <= start {
            self.offsets.insert(file_path.to_path_buf(), size);
            return;
        }
        let mut bytes = vec![];
        let read = File::open(file_path).and_then(|mut f| {
            f.seek(SeekFrom::Start(start))?;
            f.take(size - start).read_to_end(&mut bytes)
        });
        if let Err(e) = read {
            eprintln!("[harness] read stream error {} {e}", file_path.display());
            return;
        }
        let ctx = self.parse_ctx(file_path);
        // Track offsets from bytes actually consumed rather than stat size:
        // cursor rewrites the transcript in place, so the file can be shorter
        // than the stat taken at change-time — trusting it would push the offset
        // past EOF and swallow the head of whatever is written next.
        let mut consumed = 0usize;
        let mut last_line = String::new();
        let mut last_line_start = 0usize;
        let mut rest = &bytes[..];
        while let Some(nl) = rest.iter().position(|&b| b == b'\n') {
            if nl > 0 {
                let line = String::from_utf8_lossy(&rest[..nl]).into_owned();
                last_line_start = consumed;
                self.emit_line(&line, &ctx);
                last_line = line;
            }
            consumed += nl + 1;
            rest = &rest[nl + 1..];
        }
        // Cursor writes transcript entries with `\n` as a SEPARATOR rather than
        // a terminator — the final entry never gets a trailing newline. Without
        // this fallback the most recent assistant frame stays stuck forever, so
        // `turn_ended` never fires. A remainder that parses as JSON is complete;
        // anything else is a partial write left for the next change event.
        if !rest.is_empty() {
            let text = String::from_utf8_lossy(rest);
            let trimmed = text.trim_end();
            if !trimmed.is_empty() && serde_json::from_str::<Value>(trimmed).is_ok() {
                self.emit_line(trimmed, &ctx);
                last_line = trimmed.to_string();
                last_line_start = consumed;
                consumed += rest.len();
            }
        }
        let next = if last_line.starts_with(CURSOR_TURN_SENTINEL) {
            start + last_line_start as u64
        } else {
            start + consumed as u64
        };
        self.offsets.insert(file_path.to_path_buf(), next);
    }

    fn prime_file(&mut self, file_path: &Path, is_replay: bool) {
        if let Err(e) = self.try_prime(file_path, is_replay) {
            eprintln!("[harness] primeFile failed {} {e}", file_path.display());
        }
    }

    fn try_prime(&mut self, file_path: &Path, is_replay: bool) -> std::io::Result<()> {
        let st = std::fs::metadata(file_path)?;
        let size = st.len();
        let mtime = st.modified()?;
        if self.project_scope_skip(file_path) {
            self.offsets.insert(file_path.to_path_buf(), size);
            return Ok(());
        }
        self.note_hot(file_path, &st);
        // All-folders boot scan: a transcript untouched for longer than the Pulse
        // window has nothing the renderer would display. Mark its offset consumed
        // and skip the read so we don't carpet I/O across every project.
        if is_replay && self.all_folders && age(mtime) > ALL_FOLDERS_REPLAY_WINDOW {
            self.offsets.insert(file_path.to_path_buf(), size);
            return Ok(());
        }
        let sid = session_id_for(&self.agent, file_path);
        // Subagent files aren't sessions of their own — don't register the child
        // id as a live session (it would inflate liveSessions / the activity chart).
        if !is_subagent_file(file_path) && self.session_ids.insert(sid.clone()) {
            self.lifecycle("session_started", &sid, iso(st.created().unwrap_or(mtime)));
        }
        if size > MAX_PRIME_BYTES || (is_replay && age(mtime) > PROJECT_REPLAY_WINDOW) {
            self.offsets.insert(file_path.to_path_buf(), size);
            return Ok(());
        }
        // Cursor jsonl lacks a top-level `timestamp`, so its parser falls back to
        // now. During replay that would mark every line as "just happened" and
        // inflate liveSessions to the file count, so override `at` with the file
        // mtime for cursor. claude/agy/codex carry a real per-line timestamp —
        // preserve it so an old call in the tail isn't resurrected as "recent"
        // just because the file's mtime moved.
        let mtime_iso = iso(mtime);
        let override_at = self.agent == "cursor";
        let (content, content_start) = read_tail(file_path, size, REPLAY_TAIL_LINES)?;
        let lines: Vec<&str> = content.split('\n').filter(|l| !l.is_empty()).collect();
        let tail = &lines[lines.len().saturating_sub(REPLAY_TAIL_LINES)..];
        let ctx = self.parse_ctx(file_path);
        let mut batch = vec![];
        for line in tail {
            for mut ev in extract_events_from_line(line, &ctx) {
                // Boot-time replay: mark replay:true so maestro drops them. Live
                // new files (created after the initial scan) bypass replay so
                // cursor-agent's first user prompt — which arrives in the file's
                // creation rather than a later change — actually creates a job.
                if is_replay {
                    if override_at {
                        ev["at"] = json!(mtime_iso);
                    }
                    ev["replay"] = json!(true);
                }
                batch.push(ev);
            }
        }
        self.send_batch(batch);
        let next = match lines.last() {
            Some(last) if last.starts_with(CURSOR_TURN_SENTINEL) => {
                content_start + content.rfind(last).unwrap_or(0) as u64
            }
            _ => size,
        };
        self.offsets.insert(file_path.to_path_buf(), next);
        Ok(())
    }

    fn unlink(&mut self, file_path: &Path) {
        let sid = session_id_for(&self.agent, file_path);
        if self.session_ids.remove(&sid) {
            self.lifecycle("session_ended", &sid, iso_now());
        }
        self.offsets.remove(file_path);
        self.hot.remove(file_path);
    }

    fn note_hot(&mut self, file_path: &Path, st: &std::fs::Metadata) {
        if let Ok(m) = st.modified() {
            if age(m) < PROJECT_REPLAY_WINDOW {
                self.hot.insert(file_path.to_path_buf(), m);
            }
        }
    }

    fn poll_hot(&mut self) {
        let hot: Vec<(PathBuf, SystemTime)> =
            self.hot.iter().map(|(p, m)| (p.clone(), *m)).collect();
        for (p, seen) in hot {
            if self.stopped() {
                return;
            }
            match std::fs::metadata(&p).and_then(|m| m.modified()) {
                Ok(m) if m != seen => self.read_new_lines(&p),
                Ok(m) if age(m) < PROJECT_REPLAY_WINDOW => {}
                _ => {
                    self.hot.remove(&p);
                }
            }
        }
    }

    // chokidar's add/change/unlink, reconstructed from a raw fs event path.
    fn on_path(&mut self, p: &Path) {
        if !p.is_file() {
            self.unlink(p);
        } else if self.offsets.contains_key(p) {
            self.read_new_lines(p);
        } else {
            self.prime_file(p, false);
        }
    }

    fn stopped(&self) -> bool {
        self.stopped.load(Ordering::Relaxed)
    }
}

// FSEvents reports real paths (/private/var/… for /var/…). Resolve the watched
// dirs the same way so scan paths and event paths key the same offsets entry;
// a not-yet-created tail is appended to its nearest existing ancestor.
fn canonical_dir(d: &Path) -> PathBuf {
    let mut missing = vec![];
    let mut cur = d;
    loop {
        if let Ok(c) = cur.canonicalize() {
            return missing.iter().rev().fold(c, |acc: PathBuf, m| acc.join(m));
        }
        match (cur.parent(), cur.file_name()) {
            (Some(parent), Some(name)) => {
                missing.push(name.to_os_string());
                cur = parent;
            }
            _ => return d.to_path_buf(),
        }
    }
}

// chokidar picked up a transcript dir created after watch-start; notify can't
// watch a missing path, so watch its nearest existing ancestor (never $HOME
// itself) and filter events back down to the dir.
fn watch_root(d: &Path) -> Option<PathBuf> {
    if d.exists() {
        return Some(d.to_path_buf());
    }
    let home = canonical_dir(&home());
    d.ancestors()
        .find(|a| a.exists())
        .filter(|a| *a != home && a.starts_with(&home))
        .map(Path::to_path_buf)
}

fn start_watcher(
    agent: &str,
    dirs: &[PathBuf],
) -> (Option<notify::RecommendedWatcher>, mpsc::Receiver<PathBuf>) {
    let (tx, rx) = mpsc::channel();
    let agent_cb = agent.to_string();
    let dirs_cb = dirs.to_vec();
    let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        let ev = match res {
            Ok(ev) => ev,
            // Keep watching on error, like the chokidar 'error' listener.
            Err(e) => return eprintln!("[harness] watcher error: {e}"),
        };
        if matches!(ev.kind, EventKind::Access(_)) {
            return;
        }
        for p in ev.paths {
            if is_watchable_transcript(&agent_cb, &p) && dirs_cb.iter().any(|d| p.starts_with(d)) {
                let _ = tx.send(p);
            }
        }
    });
    let mut watcher = match watcher {
        Ok(w) => w,
        Err(e) => {
            eprintln!("[harness] watcher error: {e}");
            return (None, rx);
        }
    };
    let mut roots: Vec<PathBuf> = dirs.iter().filter_map(|d| watch_root(d)).collect();
    roots.dedup();
    for root in roots {
        if let Err(e) = watcher.watch(&root, RecursiveMode::Recursive) {
            eprintln!("[harness] watcher error: {} {e}", root.display());
        }
    }
    (Some(watcher), rx)
}

fn run_worker(mut sub: Sub, dirs: Vec<PathBuf>, rx: mpsc::Receiver<PathBuf>, grace: Duration) {
    std::thread::sleep(grace);
    for f in find_jsonl_files(&dirs) {
        if sub.stopped() {
            return;
        }
        if is_watchable_transcript(&sub.agent, &f) {
            sub.prime_file(&f, true);
        }
    }
    loop {
        let first = match rx.recv_timeout(HOT_POLL) {
            Ok(p) => p,
            Err(RecvTimeoutError::Timeout) => {
                sub.poll_hot();
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => return,
        };
        let mut pending = vec![first];
        let deadline = Instant::now() + MAX_BATCH;
        loop {
            let wait = WRITE_SETTLE.min(deadline.saturating_duration_since(Instant::now()));
            match rx.recv_timeout(wait) {
                Ok(p) => {
                    if !pending.contains(&p) {
                        pending.push(p);
                    }
                }
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
        for p in pending {
            if sub.stopped() {
                return;
            }
            sub.on_path(&p);
        }
        sub.poll_hot();
    }
}

fn start_subscription(
    agent: String,
    project_root: Option<String>,
    all_folders: bool,
    sink: Sink,
    grace: Duration,
) -> String {
    let id = format!("sub-{}", NEXT_SUB_ID.fetch_add(1, Ordering::Relaxed));
    let dirs = dirs_for(&agent, project_root.as_deref(), all_folders);
    // agy's brain dir may not exist yet if agy has never run. Pre-create it
    // (idempotent) so a first-ever agy conversation's transcript is picked up live.
    if agent == "agy" {
        for d in &dirs {
            let _ = std::fs::create_dir_all(d);
        }
    }
    let stopped = Arc::new(AtomicBool::new(false));
    let mut handle = SubHandle {
        stopped: stopped.clone(),
        _watcher: None,
    };
    // No transcript dirs (e.g. cursor with null projectRoot) → keep a stub sub
    // so unsubscribe is a no-op.
    if !dirs.is_empty() {
        let dirs: Vec<PathBuf> = dirs.iter().map(|d| canonical_dir(d)).collect();
        let (watcher, rx) = start_watcher(&agent, &dirs);
        handle._watcher = watcher;
        let sub = Sub {
            id: id.clone(),
            agent,
            // In all-folders mode transcripts come from many projects, so a single
            // projectRoot can't resolve project-local skill/command paths — leave
            // it None so the parser only probes global (~/.claude) candidates.
            project_root: if all_folders { None } else { project_root },
            all_folders,
            stopped,
            sink,
            offsets: HashMap::new(),
            session_ids: HashSet::new(),
            hot: HashMap::new(),
        };
        std::thread::spawn(move || run_worker(sub, dirs, rx, grace));
    }
    SUBSCRIPTIONS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(id.clone(), handle);
    id
}

fn stop_subscription(id: &str) {
    let removed = SUBSCRIPTIONS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(id);
    if let Some(h) = removed {
        h.stopped.store(true, Ordering::Relaxed);
    }
}

pub fn shutdown_harness() {
    let all: Vec<SubHandle> = SUBSCRIPTIONS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .drain()
        .map(|(_, h)| h)
        .collect();
    for h in all {
        h.stopped.store(true, Ordering::Relaxed);
    }
}

pub fn register(r: &mut Registry) {
    r.add("harness:list_sessions", |_app, args| async move {
        let agent: String = arg(&args, 0)?;
        let root: Option<String> = arg(&args, 1)?;
        let all: Option<bool> = arg(&args, 2)?;
        let out = tokio::task::spawn_blocking(move || {
            list_sessions(&agent, root.as_deref(), all.unwrap_or(false))
        })
        .await
        .map_err(|e| e.to_string())?;
        ok(out)
    });
    r.add("harness:subscribe", |app, args| async move {
        let agent: String = arg(&args, 0)?;
        let root: Option<String> = arg(&args, 1)?;
        let all: Option<bool> = arg(&args, 2)?;
        let sink: Sink = Box::new(move |payload| emit(&app, "harness:event", payload));
        let id = tokio::task::spawn_blocking(move || {
            start_subscription(agent, root, all.unwrap_or(false), sink, LISTEN_GRACE)
        })
        .await
        .map_err(|e| e.to_string())?;
        ok(id)
    });
    r.add("harness:unsubscribe", |_app, args| async move {
        let id: Option<String> = arg(&args, 0)?;
        if let Some(id) = id {
            stop_subscription(&id);
        }
        ok(())
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("harness-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        canonical_dir(&d)
    }

    fn test_sub(agent: &str) -> (Sub, Arc<Mutex<Vec<Value>>>) {
        let got = Arc::new(Mutex::new(vec![]));
        let g = got.clone();
        let sub = Sub {
            id: "sub-t".into(),
            agent: agent.into(),
            project_root: None,
            all_folders: false,
            stopped: Arc::new(AtomicBool::new(false)),
            sink: Box::new(move |v| {
                let mut g = g.lock().unwrap();
                match v["evs"].as_array() {
                    Some(evs) => g.extend(evs.iter().cloned()),
                    None => g.push(v["ev"].clone()),
                }
            }),
            offsets: HashMap::new(),
            session_ids: HashSet::new(),
            hot: HashMap::new(),
        };
        (sub, got)
    }

    fn kinds(got: &Arc<Mutex<Vec<Value>>>) -> Vec<String> {
        got.lock()
            .unwrap()
            .iter()
            .map(|e| e["kind"].as_str().unwrap().to_string())
            .collect()
    }

    fn user(text: &str) -> String {
        json!({ "type": "user", "timestamp": "T", "message": { "content": text } }).to_string()
    }

    #[test]
    fn read_tail_returns_last_lines_from_line_boundary() {
        let d = tmp("tail");
        let f = d.join("a.jsonl");
        let body: String = (0..5000)
            .map(|i| format!("line-{i}-{}\n", "x".repeat(300)))
            .collect();
        std::fs::write(&f, &body).unwrap();
        let size = body.len() as u64;
        let (text, start) = read_tail(&f, size, 200).unwrap();
        assert_eq!(&body[start as usize..], text);
        assert!(text.starts_with("line-"));
        assert!(text.lines().count() > 200);
        let (text, start) = read_tail(&f, 30, 200).unwrap();
        assert_eq!((text.as_str(), start), (&body[..30], 0));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn prime_replays_tail_and_tracks_offsets() {
        let d = tmp("prime");
        let f = d.join("s1.jsonl");
        let lines: Vec<String> = (0..250).map(|i| user(&format!("p{i}"))).collect();
        std::fs::write(&f, lines.join("\n") + "\n").unwrap();
        let (mut sub, got) = test_sub("claude");
        sub.prime_file(&f, true);
        let evs = got.lock().unwrap().clone();
        assert_eq!(evs[0]["kind"], "session_started");
        assert!(evs[0].get("replay").is_none());
        let prompts: Vec<_> = evs.iter().filter(|e| e["kind"] == "user_prompt").collect();
        assert_eq!(prompts.len(), 200);
        assert_eq!(prompts[0]["text"], "p50");
        assert_eq!(prompts[0]["replay"], true);
        assert_eq!(prompts[0]["at"], "T");
        let size = std::fs::metadata(&f).unwrap().len();
        assert_eq!(sub.offsets[&f], size);

        got.lock().unwrap().clear();
        let mut fh = std::fs::OpenOptions::new().append(true).open(&f).unwrap();
        write!(fh, "{}\n{}", user("new"), "{\"type\":\"user\",\"mess").unwrap();
        sub.read_new_lines(&f);
        assert_eq!(kinds(&got), ["session_active", "user_prompt"]);
        assert!(got.lock().unwrap()[1].get("replay").is_none());
        // The partial tail stays unread until it completes.
        assert_eq!(sub.offsets[&f], size + user("new").len() as u64 + 1);

        sub.unlink(&f);
        std::fs::remove_file(&f).unwrap();
        assert_eq!(kinds(&got).last().unwrap(), "session_ended");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn prime_sends_replay_as_one_batch_per_file() {
        let d = tmp("batch");
        let f = d.join("s1.jsonl");
        let lines: Vec<String> = (0..250).map(|i| user(&format!("p{i}"))).collect();
        std::fs::write(&f, lines.join("\n") + "\n").unwrap();
        let calls = Arc::new(Mutex::new(vec![]));
        let c = calls.clone();
        let (mut sub, _) = test_sub("claude");
        sub.sink = Box::new(move |v| c.lock().unwrap().push(v));
        sub.prime_file(&f, true);
        let calls = calls.lock().unwrap();
        // session_started on its own, then the whole replayed tail in one payload.
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0]["ev"]["kind"], "session_started");
        assert_eq!(calls[1]["subId"], "sub-t");
        assert!(calls[1]["evs"].as_array().unwrap().len() >= 200);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn cursor_sentinel_parks_offset_and_unterminated_line_is_read() {
        let d = tmp("cursor");
        let f = d.join("c.jsonl");
        let a = json!({ "role": "assistant", "message": { "content": [{ "type": "text", "text": "done" }] } }).to_string();
        let sentinel = r#"{"type":"turn_ended","x":1}"#;
        std::fs::write(&f, format!("{a}\n{sentinel}")).unwrap();
        let (mut sub, got) = test_sub("cursor");
        sub.prime_file(&f, true);
        assert_eq!(sub.offsets[&f], a.len() as u64 + 1);
        let evs = got.lock().unwrap().clone();
        assert_eq!(evs[1]["replay"], true);
        assert_ne!(evs[1]["at"], "T");

        // The next prompt overwrites the sentinel's bytes.
        got.lock().unwrap().clear();
        let u = json!({ "role": "user", "message": { "content": [{ "type": "text", "text": "<user_query>next</user_query>" }] } }).to_string();
        std::fs::write(&f, format!("{a}\n{u}")).unwrap();
        sub.read_new_lines(&f);
        let evs = got.lock().unwrap().clone();
        assert_eq!(evs[1]["text"], "next");
        assert_eq!(sub.offsets[&f], std::fs::metadata(&f).unwrap().len());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn subagent_files_attribute_to_parent_without_session() {
        let d = tmp("subagent");
        let sd = d.join("parent-1").join("subagents");
        std::fs::create_dir_all(&sd).unwrap();
        let f = sd.join("agent-x.jsonl");
        std::fs::write(
            sd.join("agent-x.meta.json"),
            r#"{"agentType":"reviewer","description":"desc"}"#,
        )
        .unwrap();
        let a = json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "name": "Bash", "input": { "command": "ls" } }] } });
        std::fs::write(&f, a.to_string() + "\n").unwrap();
        let (mut sub, got) = test_sub("claude");
        sub.prime_file(&f, false);
        assert_eq!(kinds(&got), ["subagent_activity", "tool_call"]);
        let evs = got.lock().unwrap().clone();
        assert_eq!(evs[0]["parentSessionId"], "parent-1");
        assert_eq!(evs[0]["agentType"], "reviewer");
        assert_eq!(evs[0]["description"], "desc");
        assert!(sub.session_ids.is_empty());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn list_sessions_and_watchable() {
        assert!(is_watchable_transcript(
            "agy",
            Path::new("/b/c/transcript.jsonl")
        ));
        assert!(!is_watchable_transcript(
            "agy",
            Path::new("/b/c/transcript_full.jsonl")
        ));
        assert!(!is_watchable_transcript(
            "claude",
            Path::new("/b/x.meta.json")
        ));
        assert!(is_subagent_file(Path::new("/p/s/subagents/a.jsonl")));
        assert!(list_sessions("cursor", None, false).is_empty());
    }

    #[test]
    fn watcher_streams_new_files_and_appends() {
        let d = tmp("watch");
        let old = d.join("old.jsonl");
        std::fs::write(&old, user("before") + "\n").unwrap();
        let (sub, got) = test_sub("claude");
        let (watcher, rx) = start_watcher("claude", &[d.clone()]);
        assert!(watcher.is_some());
        let dirs = vec![d.clone()];
        let handle = std::thread::spawn(move || run_worker(sub, dirs, rx, Duration::ZERO));
        let wait_for = |n: usize| {
            let t = Instant::now();
            while got.lock().unwrap().len() < n && t.elapsed() < Duration::from_secs(10) {
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        wait_for(3);
        assert_eq!(
            kinds(&got),
            ["session_started", "session_active", "user_prompt"]
        );
        std::thread::sleep(Duration::from_millis(300));
        std::fs::write(d.join("new.jsonl"), user("fresh") + "\n").unwrap();
        wait_for(6);
        let evs = got.lock().unwrap().clone();
        assert_eq!(evs[3]["kind"], "session_started");
        assert_eq!(evs[5]["text"], "fresh");
        assert!(evs[5].get("replay").is_none());
        let mut fh = std::fs::OpenOptions::new().append(true).open(&old).unwrap();
        writeln!(fh, "{}", user("after")).unwrap();
        wait_for(8);
        assert_eq!(got.lock().unwrap()[7]["text"], "after");
        drop(watcher);
        handle.join().unwrap();
        std::fs::remove_dir_all(&d).unwrap();
    }
}
