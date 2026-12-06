use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::core::{arg, home, ok, Registry};
use crate::ipc::harness_paths::transcript_dirs_for;
use crate::ipc::headless::{log_headless_trace, run_headless, HeadlessOpts, StdinMode};

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct MemoryFileSection {
    pub heading: String,
    pub tokens: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryFileInfo {
    pub path: String,
    pub scope: &'static str,
    pub tokens: i64,
    pub sections: Vec<MemoryFileSection>,
    pub broken_refs: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct MemoryFinding {
    pub kind: String,
    pub section: String,
    pub original: String,
    pub replacement: String,
    pub reason: String,
    pub saved: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct MemoryOptimizeResult {
    pub ok: bool,
    pub original: String,
    pub findings: Vec<MemoryFinding>,
    pub dropped: usize,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReviewArgs {
    path: String,
    project_root: Option<String>,
    cmd: String,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    lang: String,
}

const KINDS: [&str; 5] = ["duplicate", "discoverable", "verbose", "stale", "conflict"];

static FENCE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*```").unwrap());
// JS `.` stops at \r, so a CRLF heading line doesn't match there either.
static HEADING: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^#{1,3}\s+([^\r\u{2028}\u{2029}]+)$").unwrap());
static INLINE_CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"`([^`\s]+)`").unwrap());
static MD_LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\]\(([^)\s]+)\)").unwrap());
static URL_SCHEME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^[a-z]+://").unwrap());
static NOT_A_PATH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"[*<>{}"'$|]"#).unwrap());
static LINE_COL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r":\d+(:\d+)?$").unwrap());
static ANCHOR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"#.*$").unwrap());

// Calibrated against `/context` on real files: Claude's tokenizer lands near
// 2.4 ASCII chars per token for Markdown-heavy text, and roughly one token per
// Hangul/CJK char. An estimate, not a count.
pub fn estimate_tokens(s: &str) -> i64 {
    let ascii = s.chars().filter(char::is_ascii).count() as f64;
    let other = s.chars().count() as f64 - ascii;
    (ascii / 2.4 + other + 0.5).floor() as i64
}

pub fn split_sections(content: &str) -> Vec<MemoryFileSection> {
    let mut out: Vec<(String, Vec<&str>)> = vec![(String::new(), vec![])];
    let mut in_fence = false;
    for line in content.split('\n') {
        if FENCE.is_match(line) {
            in_fence = !in_fence;
        }
        match HEADING.captures(line).filter(|_| !in_fence) {
            Some(m) => out.push((m[1].trim().to_string(), vec![line])),
            None => out.last_mut().unwrap().1.push(line),
        }
    }
    out.into_iter()
        .map(|(heading, body)| MemoryFileSection {
            heading,
            tokens: estimate_tokens(&body.join("\n")),
        })
        .filter(|s| !s.heading.is_empty() || s.tokens > 0)
        .collect()
}

fn candidate_refs(content: &str) -> Vec<(String, bool)> {
    let mut refs = vec![];
    let mut in_fence = false;
    for line in content.split('\n') {
        if FENCE.is_match(line) {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        refs.extend(
            INLINE_CODE
                .captures_iter(line)
                .map(|m| (m[1].to_string(), false)),
        );
        refs.extend(
            MD_LINK
                .captures_iter(line)
                .map(|m| (m[1].to_string(), true)),
        );
    }
    refs
}

// path.resolve: lexical, no symlink resolution.
fn resolve(base: &Path, rel: &str) -> PathBuf {
    let mut out = PathBuf::new();
    for c in base.join(rel).components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

fn broken_refs(file_path: &str, content: &str, project_root: Option<&str>) -> Vec<String> {
    let home = home();
    let in_user_claude = file_path.starts_with(&*home.join(".claude").to_string_lossy());
    let mut seen = HashSet::new();
    let mut broken = vec![];
    for (raw, link) in candidate_refs(content) {
        if URL_SCHEME.is_match(&raw) || NOT_A_PATH.is_match(&raw) {
            continue;
        }
        let r = LINE_COL.replace(&raw, "");
        let r = ANCHOR.replace(&r, "").into_owned();
        if r.is_empty() {
            continue;
        }
        let abs = if let Some(rest) = r.strip_prefix("~/") {
            Some(resolve(&home, rest))
        } else if r.starts_with('/') {
            (r.split('/').filter(|s| !s.is_empty()).count() >= 2).then(|| PathBuf::from(&r))
        } else if link {
            let dir = Path::new(file_path).parent().unwrap_or(Path::new("/"));
            Some(resolve(dir, &r))
        } else {
            match project_root.filter(|p| !p.is_empty()) {
                // Inline code like `@xterm/xterm` or `async/await` isn't a path.
                // Only check refs whose first segment is a real top-level entry.
                Some(root) if r.contains('/') && !in_user_claude => {
                    let first = r
                        .strip_prefix("./")
                        .unwrap_or(&r)
                        .split('/')
                        .next()
                        .unwrap_or("");
                    Path::new(root)
                        .join(first)
                        .exists()
                        .then(|| resolve(Path::new(root), &r))
                }
                _ => None,
            }
        };
        if let Some(abs) = abs {
            if !abs.exists() && seen.insert(raw.clone()) {
                broken.push(raw);
            }
        }
    }
    broken
}

fn candidates(project_root: Option<&str>) -> Vec<(PathBuf, &'static str)> {
    let mut list = vec![(home().join(".claude").join("CLAUDE.md"), "user")];
    if let Some(root) = project_root.filter(|r| !r.is_empty()) {
        let root_p = Path::new(root);
        list.push((root_p.join("CLAUDE.md"), "project"));
        list.push((root_p.join(".claude").join("CLAUDE.md"), "project"));
        list.push((root_p.join("CLAUDE.local.md"), "local"));
        if let Some(dir) = transcript_dirs_for("claude", Some(root)).into_iter().next() {
            list.push((dir.join("memory").join("MEMORY.md"), "automem"));
        }
    }
    list
}

fn analyze(project_root: Option<&str>) -> Vec<MemoryFileInfo> {
    let mut out = vec![];
    for (path, scope) in candidates(project_root) {
        let Ok(content) = std::fs::read_to_string(&path) else {
            continue;
        };
        let path = path.to_string_lossy().into_owned();
        out.push(MemoryFileInfo {
            scope,
            tokens: estimate_tokens(&content),
            sections: split_sections(&content),
            broken_refs: broken_refs(&path, &content, project_root),
            path,
        });
    }
    out
}

// Asks for a list of targeted edits instead of a full rewrite: a rewrite gives
// no reasons, and re-running it on an already-lean file always paraphrases
// something, so the user saw a fresh diff every time with nothing to decide on.
const REVIEW_PROMPT: &str = r#"You are reviewing a Claude Code memory file (CLAUDE.md / MEMORY.md). It is loaded into the context of EVERY session, so every token is paid on every turn.

Find the specific passages worth changing. Each finding is one exact passage plus what to put in its place.
Kinds:
- "duplicate": says the same thing as another passage in the file.
- "discoverable": Claude can learn it by reading the repo (directory trees, file listings, stack details obvious from package.json).
- "verbose": a rule or fact stated with far more words than needed.
- "stale": refers to files, commands or features that no longer exist or no longer apply.
- "conflict": contradicts another passage.

Rules:
- "original" MUST be copied verbatim from the file (same whitespace and punctuation), long enough to occur exactly once, and must not overlap another finding.
- "replacement" is the new text, or "" to delete the passage. Keep every rule, constraint, warning, exact command, path and identifier — never drop a rule.
- Report a finding only if it saves at least ~15 tokens or fixes a stale/conflicting statement. No cosmetic rewording.
- If the file is already lean, return an empty list. That is a normal, good answer.
- Write "reason" as one short sentence in {lang}. "section" is the nearest Markdown heading text ("" if none).

Output ONLY JSON, no code fences:
{"findings":[{"kind":"...","section":"...","original":"...","replacement":"...","reason":"..."}]}

--- FILE: {path} ---
{content}"#;

fn build_prompt(lang: &str, path: &str, content: &str) -> String {
    let lang = if lang == "ko" { "Korean" } else { "English" };
    REVIEW_PROMPT
        .replacen("{lang}", lang, 1)
        .replacen("{path}", path, 1)
        .replacen("{content}", content, 1)
}

fn parse_findings(stdout: &str) -> Option<Vec<Value>> {
    let a = stdout.find('{')?;
    let b = stdout.rfind('}')?;
    if b <= a {
        return None;
    }
    let j: Value = serde_json::from_str(&stdout[a..=b]).ok()?;
    j.get("findings")?.as_array().cloned()
}

// Keep only findings that can be applied deterministically: the quoted text
// occurs exactly once, spans don't overlap, and the edit doesn't grow the file.
fn validate(content: &str, raw: &[Value]) -> (Vec<MemoryFinding>, usize) {
    let mut taken: Vec<(usize, usize)> = vec![];
    let mut findings = vec![];
    for r in raw {
        let s = |k: &str| r.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let (original, replacement) = (s("original"), s("replacement"));
        let kind = s("kind");
        if original.trim().is_empty() || !KINDS.contains(&kind.as_str()) {
            continue;
        }
        let Some(at) = content.find(&original) else {
            continue;
        };
        let next = at + content[at..].chars().next().map_or(1, char::len_utf8);
        if content[next..].contains(&original) {
            continue;
        }
        let end = at + original.len();
        if taken.iter().any(|&(s, e)| at < e && s < end) {
            continue;
        }
        let saved = estimate_tokens(&original) - estimate_tokens(&replacement);
        if saved < 0 {
            continue;
        }
        taken.push((at, end));
        findings.push(MemoryFinding {
            kind,
            section: s("section"),
            original,
            replacement,
            reason: s("reason"),
            saved,
        });
    }
    let dropped = raw.len() - findings.len();
    (findings, dropped)
}

async fn review(a: ReviewArgs) -> Result<MemoryOptimizeResult, String> {
    let content = tokio::fs::read_to_string(&a.path)
        .await
        .map_err(|e| e.to_string())?;
    let cwd = a
        .project_root
        .clone()
        .unwrap_or_else(|| home().to_string_lossy().into_owned());
    let result = run_headless(HeadlessOpts {
        cmd: a.cmd.clone(),
        args: a.args.clone(),
        prompt: build_prompt(&a.lang, &a.path, &content),
        cwd,
        timeout_ms: Some(180_000),
        stdin_mode: Some(StdinMode::Stdin),
    })
    .await;
    log_headless_trace("claude-md-optimize", &result, json!({ "path": a.path })).await;
    let fail = |error: String| MemoryOptimizeResult {
        ok: false,
        original: content.clone(),
        findings: vec![],
        dropped: 0,
        error: Some(error),
    };
    if !result.ok || result.stdout.trim().is_empty() {
        let why = if result.timed_out {
            "timed out".to_string()
        } else if !result.stderr.trim().is_empty() {
            result.stderr.trim().to_string()
        } else {
            let code = result.exit_code.map_or("null".into(), |c| c.to_string());
            format!("exit {code}")
        };
        return Ok(fail(why));
    }
    let Some(raw) = parse_findings(&result.stdout) else {
        return Ok(fail("could not parse the review as JSON".into()));
    };
    let (findings, dropped) = validate(&content, &raw);
    Ok(MemoryOptimizeResult {
        ok: true,
        original: content,
        findings,
        dropped,
        error: None,
    })
}

pub fn register(r: &mut Registry) {
    r.add("claudemd:analyze", |_app, args| async move {
        let root: Option<String> = arg(&args, 0)?;
        let out = tokio::task::spawn_blocking(move || analyze(root.as_deref()))
            .await
            .map_err(|e| e.to_string())?;
        ok(out)
    });
    r.add("claudemd:optimize", |_app, args| async move {
        let a: ReviewArgs = arg(&args, 0)?;
        ok(review(a).await?)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_estimate() {
        assert_eq!(estimate_tokens(""), 0);
        assert_eq!(estimate_tokens("abcdef"), 3);
        assert_eq!(estimate_tokens("한글"), 2);
        assert_eq!(estimate_tokens("ab"), 1);
        assert_eq!(estimate_tokens("😀"), 1);
    }

    #[test]
    fn sections_ignore_fenced_headings() {
        let s = split_sections("intro text\n# A\nbody\n```\n# not\n```\n## B\n");
        let heads: Vec<_> = s.iter().map(|x| x.heading.as_str()).collect();
        assert_eq!(heads, ["", "A", "B"]);
        assert!(split_sections("# Only").iter().all(|x| x.heading == "Only"));
        assert_eq!(split_sections("").len(), 0);
    }

    #[test]
    fn refs_and_broken_detection() {
        let dir = std::env::temp_dir().join(format!("cmd-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/a.ts"), "").unwrap();
        let root = dir.to_string_lossy().into_owned();
        let file = dir.join("CLAUDE.md").to_string_lossy().into_owned();
        let content = "`src/a.ts:12` `src/missing.ts` `async/await` `https://x/y`\n\
                       [l](docs/none.md#x) `/nope/deep/file` `/one`\n```\n`src/fenced.ts`\n```\n`src/missing.ts`";
        let broken = broken_refs(&file, content, Some(&root));
        assert_eq!(
            broken,
            ["src/missing.ts", "/nope/deep/file", "docs/none.md#x"]
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn findings_parse_and_validate() {
        assert!(parse_findings("nope").is_none());
        assert!(parse_findings("} {").is_none());
        assert!(parse_findings("{\"x\":1}").is_none());
        let raw = parse_findings(
            "Here:\n{\"findings\":[\
             {\"kind\":\"verbose\",\"section\":\"S\",\"original\":\"alpha beta gamma\",\"replacement\":\"ab\",\"reason\":\"r\"},\
             {\"kind\":\"verbose\",\"original\":\"beta\",\"replacement\":\"\"},\
             {\"kind\":\"stale\",\"original\":\"dup\",\"replacement\":\"\"},\
             {\"kind\":\"bogus\",\"original\":\"delta\",\"replacement\":\"\"},\
             {\"kind\":\"verbose\",\"original\":\"delta\",\"replacement\":\"much longer text here\"},\
             {\"kind\":\"duplicate\",\"original\":\"epsilon\",\"replacement\":\"\"},\
             {\"kind\":\"verbose\",\"original\":\"   \",\"replacement\":\"\"}\
             ]}\ntrailing",
        )
        .unwrap();
        let content = "alpha beta gamma\ndup dup\ndelta\nepsilon\n";
        let (f, dropped) = validate(content, &raw);
        assert_eq!(f.len(), 2);
        assert_eq!(dropped, 5);
        assert_eq!(f[0].section, "S");
        assert_eq!(f[0].saved, estimate_tokens("alpha beta gamma") - 1);
        assert_eq!(f[1].original, "epsilon");
        assert_eq!(f[1].section, "");
        // Overlapping self-occurrences ("aa" in "aaa") count as two.
        let raw = vec![json!({ "kind": "verbose", "original": "aa", "replacement": "" })];
        assert_eq!(validate("aaa", &raw).0.len(), 0);
    }

    #[test]
    fn prompt_substitution() {
        let p = build_prompt("ko", "/p/CLAUDE.md", "BODY");
        assert!(p.contains("one short sentence in Korean."));
        assert!(p.ends_with("--- FILE: /p/CLAUDE.md ---\nBODY"));
        assert!(build_prompt("en", "x", "y").contains("in English."));
    }
}
