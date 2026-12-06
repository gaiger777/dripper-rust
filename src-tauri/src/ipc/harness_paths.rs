use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::SystemTime;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::core::{home, Registry};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateResourceArgs {
    pub agent: String,
    pub scope: String,
    pub kind: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedTarget {
    pub file_path: PathBuf,
    pub parent_dir: PathBuf,
}

pub fn resolve_resource_target(
    args: &CreateResourceArgs,
    project_root: Option<&str>,
) -> Result<ResolvedTarget, String> {
    let root = scope_root(&args.agent, &args.scope, project_root)?;
    let in_dir = |parent_dir: PathBuf, file: String| ResolvedTarget {
        file_path: parent_dir.join(file),
        parent_dir,
    };
    match args.kind.as_str() {
        "skill" => {
            let sub = if args.agent == "cursor" && args.scope == "global" {
                "skills-cursor"
            } else {
                "skills"
            };
            Ok(in_dir(root.join(sub).join(&args.name), "SKILL.md".into()))
        }
        "agent" => Ok(in_dir(root.join("agents"), format!("{}.md", args.name))),
        "command" => Ok(in_dir(root.join("commands"), format!("{}.md", args.name))),
        "claudemd" => {
            let parent = if args.scope == "global" {
                root
            } else {
                PathBuf::from(ensure_project_root(project_root)?)
            };
            Ok(in_dir(parent, "CLAUDE.md".into()))
        }
        "agentsmd" => {
            if args.scope == "global" {
                return Err("AGENTS.md is project-scope only".into());
            }
            let parent = PathBuf::from(ensure_project_root(project_root)?);
            Ok(in_dir(parent, "AGENTS.md".into()))
        }
        "rule" => {
            if args.agent != "cursor" {
                return Err("Rules are a Cursor-only resource".into());
            }
            Ok(in_dir(root.join("rules"), format!("{}.mdc", args.name)))
        }
        other => Err(format!("unknown resource kind: {other}")),
    }
}

pub fn transcript_dirs_for(agent: &str, project_root: Option<&str>) -> Vec<PathBuf> {
    let Some(project_root) = project_root.filter(|r| !r.is_empty()) else {
        return vec![];
    };
    let home = home();
    match agent {
        "claude" => vec![home
            .join(".claude")
            .join("projects")
            .join(sanitize_cwd(project_root, "claude"))],
        // agy's live trajectory is the per-conversation brain transcript, not the
        // (now-stale) tmp/<slug>/chats files. The brain dir is global across every
        // workspace — like codex — so single-folder scoping is done by the watcher
        // via agy_conversation_workspace, not by the dir path.
        "agy" => vec![agy_brain_dir()],
        // codex rollouts all land in one global date-tree regardless of project, so
        // there's no per-project dir to point at — return the shared sessions root
        // and let the watcher scope by each session's recorded cwd (codex_session_cwd).
        "codex" => vec![home.join(".codex").join("sessions")],
        _ => vec![home
            .join(".cursor")
            .join("projects")
            .join(sanitize_cwd(project_root, "cursor"))
            .join("agent-transcripts")],
    }
}

// agy's full live trajectory (prompts + responses + tool calls) is a plain
// per-conversation JSONL step log under this dir:
//   brain/<convId>/.system_generated/logs/transcript.jsonl
pub fn agy_brain_dir() -> PathBuf {
    home().join(".gemini").join("antigravity-cli").join("brain")
}

pub fn agy_brain_transcript(conv_id: &str) -> PathBuf {
    agy_brain_dir()
        .join(conv_id)
        .join(".system_generated")
        .join("logs")
        .join("transcript.jsonl")
}

// brain/<convId>/.system_generated/logs/transcript.jsonl → <convId>. The convId
// (not the constant "transcript" basename) is the agy session/dispatch id.
pub fn agy_session_id_from_path(file_path: &Path) -> String {
    file_path
        .ancestors()
        .nth(3)
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

pub fn agy_history_file() -> PathBuf {
    home()
        .join(".gemini")
        .join("antigravity-cli")
        .join("history.jsonl")
}

static AGY_WORKSPACE_CACHE: LazyLock<Mutex<Option<(SystemTime, HashMap<String, String>)>>> =
    LazyLock::new(|| Mutex::new(None));

// The brain transcript carries no workspace, but history.jsonl logs every
// submitted prompt as { display, timestamp(ms), workspace, conversationId? }.
// A convId not yet in the map resolves to None — the watcher treats unknown as
// "don't skip", erring toward showing the open project's just-started
// conversation rather than hiding it.
pub fn agy_conversation_workspace(conv_id: &str) -> Option<String> {
    let file = agy_history_file();
    let mtime = std::fs::metadata(&file).and_then(|m| m.modified()).ok()?;
    let mut cache = AGY_WORKSPACE_CACHE.lock().ok()?;
    if cache.as_ref().map(|(t, _)| *t) != Some(mtime) {
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        *cache = Some((mtime, parse_agy_history(&text)));
    }
    cache.as_ref()?.1.get(conv_id).cloned()
}

fn parse_agy_history(text: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in text.split('\n').filter(|l| !l.is_empty()) {
        let Ok(o) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if let (Some(c), Some(w)) = (
            o.get("conversationId").and_then(Value::as_str),
            o.get("workspace").and_then(Value::as_str),
        ) {
            map.insert(c.to_string(), w.to_string());
        }
    }
    map
}

// "All folders" scope: the projects parent dir, watched/walked recursively to
// pick up every project's transcripts.
pub fn all_transcript_dirs_for(agent: &str) -> Vec<PathBuf> {
    let home = home();
    match agent {
        "agy" => vec![agy_brain_dir()],
        "codex" => vec![home.join(".codex").join("sessions")],
        "claude" => vec![home.join(".claude").join("projects")],
        _ => vec![home.join(".cursor").join("projects")],
    }
}

static CODEX_CWD_CACHE: LazyLock<Mutex<HashMap<PathBuf, String>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

// Codex rollout files live in a single global date-tree, so the project a
// session belongs to is only knowable from the `cwd` on its first line (a
// `session_meta` entry). The read is capped: session_meta embeds the full
// base-instructions prompt and runs tens of KB. Only a successful resolve is
// cached — a partial first line on a just-created file is retried next event.
pub fn codex_session_cwd(file_path: &Path) -> Option<String> {
    if let Some(c) = CODEX_CWD_CACHE.lock().ok()?.get(file_path) {
        return Some(c.clone());
    }
    let mut buf = Vec::new();
    std::fs::File::open(file_path)
        .ok()?
        .take(256 * 1024)
        .read_to_end(&mut buf)
        .ok()?;
    let cwd = codex_cwd_from_head(&String::from_utf8_lossy(&buf))?;
    CODEX_CWD_CACHE
        .lock()
        .ok()?
        .insert(file_path.to_path_buf(), cwd.clone());
    Some(cwd)
}

fn codex_cwd_from_head(text: &str) -> Option<String> {
    let first = text.split('\n').next().unwrap_or("");
    let o: Value = serde_json::from_str(first).ok()?;
    if o.get("type").and_then(Value::as_str) != Some("session_meta") {
        return None;
    }
    o.get("payload")?.get("cwd")?.as_str().map(String::from)
}

static NAME_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-z][a-z0-9]*(-[a-z0-9]+)*$").unwrap());

pub fn validate_resource_name(name: &str, kind: &str) -> Result<(), String> {
    if kind == "claudemd" || kind == "agentsmd" {
        return Ok(());
    }
    if !NAME_RE.is_match(name) {
        return Err(format!(
            "Invalid name \"{name}\": use kebab-case (a–z, 0–9, single hyphens between alphanumerics; must start with a letter)"
        ));
    }
    if name.len() > 64 {
        return Err("Name too long (max 64 chars)".into());
    }
    Ok(())
}

fn scope_root(agent: &str, scope: &str, project_root: Option<&str>) -> Result<PathBuf, String> {
    let dot = if agent == "claude" { ".claude" } else { ".cursor" };
    if scope == "global" {
        return Ok(home().join(dot));
    }
    Ok(Path::new(ensure_project_root(project_root)?).join(dot))
}

fn ensure_project_root(project_root: Option<&str>) -> Result<&str, String> {
    project_root
        .filter(|r| !r.is_empty())
        .ok_or_else(|| "No project folder open".to_string())
}

// claude/cursor encode the cwd into the projects-dir name by replacing every
// non-alphanumeric char with "-" — not just "/" and ".". Underscores count
// too, so a username like "mw_kim" lands in `-Users-mw-kim-…`. JS replaces per
// UTF-16 unit, so an astral char becomes two dashes.
pub fn sanitize_cwd(project_root: &str, agent: &str) -> String {
    let src = if agent == "claude" {
        project_root
    } else {
        project_root.strip_prefix('/').unwrap_or(project_root)
    };
    let mut out = String::with_capacity(src.len());
    for ch in src.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
        } else {
            out.extend(std::iter::repeat('-').take(ch.len_utf16()));
        }
    }
    out
}

pub fn register(_r: &mut Registry) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(agent: &str, scope: &str, kind: &str, name: &str) -> CreateResourceArgs {
        CreateResourceArgs {
            agent: agent.into(),
            scope: scope.into(),
            kind: kind.into(),
            name: name.into(),
            description: None,
            body: String::new(),
        }
    }

    #[test]
    fn sanitize_cwd_matches_cli_encoding() {
        assert_eq!(
            sanitize_cwd("/Users/mw_kim/a.b", "claude"),
            "-Users-mw-kim-a-b"
        );
        assert_eq!(sanitize_cwd("/Users/mw_kim/a.b", "cursor"), "Users-mw-kim-a-b");
        assert_eq!(sanitize_cwd("/x/한😀", "claude"), "-x----");
    }

    #[test]
    fn resolve_targets() {
        let h = home();
        let t = resolve_resource_target(&args("cursor", "global", "skill", "s"), None).unwrap();
        assert_eq!(t.file_path, h.join(".cursor/skills-cursor/s/SKILL.md"));
        let t = resolve_resource_target(&args("claude", "project", "agent", "a"), Some("/p"))
            .unwrap();
        assert_eq!(t.file_path, PathBuf::from("/p/.claude/agents/a.md"));
        assert_eq!(t.parent_dir, PathBuf::from("/p/.claude/agents"));
        let t = resolve_resource_target(&args("claude", "project", "claudemd", ""), Some("/p"))
            .unwrap();
        assert_eq!(t.file_path, PathBuf::from("/p/CLAUDE.md"));
        assert!(resolve_resource_target(&args("claude", "global", "agentsmd", ""), None).is_err());
        assert!(resolve_resource_target(&args("claude", "project", "rule", "r"), Some("/p")).is_err());
        assert_eq!(
            resolve_resource_target(&args("claude", "project", "agent", "a"), None).unwrap_err(),
            "No project folder open"
        );
    }

    #[test]
    fn transcript_dirs() {
        let h = home();
        assert!(transcript_dirs_for("claude", None).is_empty());
        assert_eq!(
            transcript_dirs_for("claude", Some("/a/b")),
            vec![h.join(".claude/projects/-a-b")]
        );
        assert_eq!(
            transcript_dirs_for("cursor", Some("/a/b")),
            vec![h.join(".cursor/projects/a-b/agent-transcripts")]
        );
        assert_eq!(transcript_dirs_for("codex", Some("/a")), vec![h.join(".codex/sessions")]);
        assert_eq!(all_transcript_dirs_for("cursor"), vec![h.join(".cursor/projects")]);
    }

    #[test]
    fn agy_paths_roundtrip() {
        let p = agy_brain_transcript("conv-1");
        assert_eq!(agy_session_id_from_path(&p), "conv-1");
        let m = parse_agy_history(
            "{\"conversationId\":\"c\",\"workspace\":\"/w\"}\nbad\n{\"workspace\":\"/x\"}\n",
        );
        assert_eq!(m.len(), 1);
        assert_eq!(m["c"], "/w");
    }

    #[test]
    fn codex_head_parse() {
        assert_eq!(
            codex_cwd_from_head("{\"type\":\"session_meta\",\"payload\":{\"cwd\":\"/w\"}}\n{}"),
            Some("/w".into())
        );
        assert_eq!(codex_cwd_from_head("{\"type\":\"other\"}"), None);
        assert_eq!(codex_cwd_from_head("{\"type\":\"sess"), None);
    }

    #[test]
    fn name_validation() {
        assert!(validate_resource_name("code-reviewer2", "agent").is_ok());
        assert!(validate_resource_name("Bad", "agent").is_err());
        assert!(validate_resource_name("a--b", "skill").is_err());
        assert!(validate_resource_name("1a", "skill").is_err());
        assert!(validate_resource_name(&"a".repeat(65), "skill").is_err());
        assert!(validate_resource_name("", "claudemd").is_ok());
    }
}
