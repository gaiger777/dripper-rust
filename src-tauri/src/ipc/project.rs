use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use rand::Rng;
use regex::Regex;
use serde::Serialize;
use serde_json::Value;
use tokio::io::AsyncWriteExt;

use crate::core::{arg, err, home, ok, Registry};

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ProjectSpec {
    pub path: String,
    pub exists: bool,
    pub body: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BootstrapSeedFile {
    pub path: String,
    pub kind: String,
    pub name: String,
    pub created: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BootstrapSeedResult {
    pub spec_path: String,
    pub spec_exists: bool,
    pub files: Vec<BootstrapSeedFile>,
}

#[derive(Debug, Clone, Serialize)]
pub struct GraphNode {
    pub id: String,
    pub kind: String,
    pub scope: String,
    pub name: String,
    pub path: String,
    pub description: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct GraphEdge {
    pub id: String,
    pub source: String,
    pub target: String,
    pub kind: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct UnresolvedLink {
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectGraph {
    pub agent: String,
    pub project_root: Option<String>,
    pub generated_at: String,
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
    pub unresolved_links: Vec<UnresolvedLink>,
}

struct RawResource {
    kind: &'static str,
    scope: &'static str,
    name: String,
    path: String,
    text: String,
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn spec_path(project_root: &str) -> PathBuf {
    Path::new(project_root).join("PROJECT.md")
}

async fn read_spec(project_root: &str) -> Result<ProjectSpec, String> {
    let p = spec_path(project_root);
    if !p.exists() {
        return Ok(ProjectSpec { path: s(&p), exists: false, body: None });
    }
    let body = tokio::fs::read_to_string(&p).await.map_err(err)?;
    Ok(ProjectSpec { path: s(&p), exists: true, body: Some(body) })
}

async fn write_spec(project_root: &str, body: String) -> Result<ProjectSpec, String> {
    let p = spec_path(project_root);
    if let Some(dir) = p.parent() {
        tokio::fs::create_dir_all(dir).await.map_err(err)?;
    }
    tokio::fs::write(&p, &body).await.map_err(err)?;
    Ok(ProjectSpec { path: s(&p), exists: true, body: Some(body) })
}

async fn init_spec(project_root: &str) -> Result<ProjectSpec, String> {
    let p = spec_path(project_root);
    if p.exists() {
        return read_spec(project_root).await;
    }
    write_new(&p, PROJECT_MD_TEMPLATE).await?;
    Ok(ProjectSpec { path: s(&p), exists: true, body: Some(PROJECT_MD_TEMPLATE.into()) })
}

// mkdir -p + exclusive create (Node's `flag: "wx"`).
async fn write_new(p: &Path, body: &str) -> Result<(), String> {
    if let Some(dir) = p.parent() {
        tokio::fs::create_dir_all(dir).await.map_err(err)?;
    }
    let mut f = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(p)
        .await
        .map_err(|e| super::fs::node_err(&e, "open", &s(p)))?;
    f.write_all(body.as_bytes()).await.map_err(err)
}

async fn seed_if_missing(p: &Path, body: &str) -> Result<bool, String> {
    if p.exists() {
        return Ok(false);
    }
    write_new(p, body).await?;
    Ok(true)
}

static FRONTMATTER_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)\A---\r?\n(.*?)\r?\n---\r?\n?").unwrap());
static LINK_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\[\[([a-z0-9:_-]+)\]\]").unwrap());

fn parse_frontmatter(text: &str) -> (HashMap<String, String>, &str) {
    let Some(m) = FRONTMATTER_RE.captures(text) else {
        return (HashMap::new(), text);
    };
    let mut fm = HashMap::new();
    for line in m[1].split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)) {
        let Some(idx) = line.find(':') else {
            continue;
        };
        let k = line[..idx].trim();
        let mut v = line[idx + 1..].trim();
        if v.starts_with('"') && v.ends_with('"') {
            v = if v.len() >= 2 { &v[1..v.len() - 1] } else { "" };
        }
        if !k.is_empty() {
            fm.insert(k.to_string(), v.to_string());
        }
    }
    (fm, &text[m.get(0).map_or(0, |g| g.end())..])
}

fn extract_links(body: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    LINK_RE
        .captures_iter(body)
        .map(|c| c[1].to_lowercase())
        .filter(|l| seen.insert(l.clone()))
        .collect()
}

fn entries(dir: &Path) -> Vec<(String, std::fs::FileType)> {
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter_map(|e| Some((e.file_name().to_string_lossy().into_owned(), e.file_type().ok()?)))
                .collect()
        })
        .unwrap_or_default()
}

fn list_flat_md_files(dir: &Path, kind: &'static str, scope: &'static str) -> Vec<RawResource> {
    entries(dir)
        .into_iter()
        .filter(|(n, t)| !n.starts_with('.') && t.is_file() && (n.ends_with(".md") || n.ends_with(".mdc")))
        .filter_map(|(n, _)| {
            let full = dir.join(&n);
            let text = std::fs::read_to_string(&full).ok()?;
            let name = n.strip_suffix(".md").or_else(|| n.strip_suffix(".mdc")).unwrap_or(&n).to_string();
            Some(RawResource { kind, scope, name, path: s(&full), text })
        })
        .collect()
}

fn list_skills_for_graph(dir: &Path, scope: &'static str) -> Vec<RawResource> {
    let mut out = vec![];
    for (n, t) in entries(dir) {
        if n.starts_with('.') {
            continue;
        }
        if t.is_dir() {
            let skill_md = dir.join(&n).join("SKILL.md");
            if let Ok(text) = std::fs::read_to_string(&skill_md) {
                out.push(RawResource { kind: "skill", scope, name: n, path: s(&skill_md), text });
            }
            continue;
        }
        if t.is_file() && n.ends_with(".md") {
            let full = dir.join(&n);
            if let Ok(text) = std::fs::read_to_string(&full) {
                let name = n.strip_suffix(".md").unwrap_or(&n).to_string();
                out.push(RawResource { kind: "skill", scope, name, path: s(&full), text });
            }
        }
    }
    out
}

fn collect_raw(agent: &str, scope: &'static str, root: &Path) -> Vec<RawResource> {
    if agent == "claude" {
        let mut v = list_flat_md_files(&root.join("agents"), "agent", scope);
        v.extend(list_flat_md_files(&root.join("commands"), "command", scope));
        v.extend(list_skills_for_graph(&root.join("skills"), scope));
        return v;
    }
    // Cursor: global skills live under `skills-cursor`, project skills under `skills`.
    let skills = if scope == "global" { "skills-cursor" } else { "skills" };
    let mut v = list_skills_for_graph(&root.join(skills), scope);
    v.extend(list_flat_md_files(&root.join("rules"), "rule", scope));
    v
}

fn build_graph(agent: &str, project_root: Option<String>, raw: Vec<RawResource>) -> ProjectGraph {
    let nodes: Vec<GraphNode> = raw
        .iter()
        .map(|r| {
            let (fm, _) = parse_frontmatter(&r.text);
            let name = fm
                .get("name")
                .filter(|n| !n.is_empty())
                .unwrap_or(&r.name)
                .to_lowercase();
            GraphNode {
                id: format!("{}:{}:{name}", r.scope, r.kind),
                kind: r.kind.into(),
                scope: r.scope.into(),
                name,
                path: r.path.clone(),
                description: fm.get("description").cloned(),
            }
        })
        .collect();

    // Resolve [[link]] targets: prefer same-scope, fall back to other-scope.
    let mut by_scoped: HashMap<String, usize> = HashMap::new();
    let mut by_name: HashMap<String, usize> = HashMap::new();
    for (i, n) in nodes.iter().enumerate() {
        by_scoped.entry(format!("{}:{}", n.scope, n.name)).or_insert(i);
        by_name.entry(n.name.clone()).or_insert(i);
    }

    let mut edges = vec![];
    let mut unresolved = vec![];
    let mut seen = HashSet::new();
    for (r, src) in raw.iter().zip(&nodes) {
        let (_, body) = parse_frontmatter(&r.text);
        for target in extract_links(body) {
            if target == src.name {
                continue;
            }
            let dst = by_scoped
                .get(&format!("{}:{target}", src.scope))
                .or_else(|| by_name.get(&target))
                .map(|&i| &nodes[i]);
            let Some(dst) = dst else {
                unresolved.push(UnresolvedLink { from: src.name.clone(), to: target });
                continue;
            };
            let id = format!("{}->{}", src.id, dst.id);
            if !seen.insert(id.clone()) {
                continue;
            }
            edges.push(GraphEdge {
                id,
                source: src.id.clone(),
                target: dst.id.clone(),
                kind: "link".into(),
            });
        }
    }

    ProjectGraph {
        agent: agent.into(),
        project_root,
        generated_at: super::headless::iso_now(),
        nodes,
        edges,
        unresolved_links: unresolved,
    }
}

fn scan_graph(project_root: Option<String>, agent: &str) -> ProjectGraph {
    let dot = if agent == "claude" { ".claude" } else { ".cursor" };
    let mut raw = collect_raw(agent, "global", &home().join(dot));
    if let Some(root) = project_root.as_deref().filter(|r| !r.is_empty()) {
        raw.extend(collect_raw(agent, "project", &Path::new(root).join(dot)));
    }
    build_graph(agent, project_root, raw)
}

async fn bootstrap_seed(project_root: &str, agent: &str) -> Result<BootstrapSeedResult, String> {
    let root = Path::new(project_root);
    let seeds: Vec<(PathBuf, &str, &str)> = if agent == "claude" {
        vec![
            (root.join(".claude/agents/architect.md"), "agent", ARCHITECT_AGENT_TEMPLATE),
            (root.join(".claude/commands/bootstrap.md"), "command", BOOTSTRAP_COMMAND_TEMPLATE),
        ]
    } else {
        vec![(root.join(".cursor/rules/architect.mdc"), "rule", CURSOR_ARCHITECT_RULE_TEMPLATE)]
    };
    let mut files = vec![];
    for (p, kind, body) in seeds {
        let created = seed_if_missing(&p, body).await?;
        let name = if kind == "command" { "bootstrap" } else { "architect" };
        files.push(BootstrapSeedFile { path: s(&p), kind: kind.into(), name: name.into(), created });
    }
    let sp = spec_path(project_root);
    Ok(BootstrapSeedResult { spec_exists: sp.exists(), spec_path: s(&sp), files })
}

// Electron got raw bytes over structured clone. Through Tauri's JSON IPC a
// Uint8Array arrives as {"0":n,…} and a bare ArrayBuffer as {} (its bytes are
// lost), so accept both array and index-keyed object shapes.
fn image_bytes(data: &Value) -> Vec<u8> {
    match data {
        Value::Array(a) => a.iter().filter_map(|v| v.as_u64()).map(|n| n as u8).collect(),
        Value::Object(m) => {
            let mut kv: Vec<(usize, u8)> = m
                .iter()
                .filter_map(|(k, v)| Some((k.parse().ok()?, v.as_u64()? as u8)))
                .collect();
            kv.sort_by_key(|(i, _)| *i);
            kv.into_iter().map(|(_, b)| b).collect()
        }
        _ => vec![],
    }
}

fn safe_ext(ext: Option<&str>) -> String {
    let e: String = ext
        .filter(|e| !e.is_empty())
        .unwrap_or("png")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(8)
        .collect::<String>()
        .to_lowercase();
    if e.is_empty() {
        "png".into()
    } else {
        e
    }
}

fn rand_base36(n: usize) -> String {
    const ALPHABET: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut rng = rand::thread_rng();
    (0..n)
        .map(|_| ALPHABET[rng.gen_range(0..ALPHABET.len())] as char)
        .collect()
}

async fn save_clipboard_image(data: &Value, ext: Option<&str>) -> Result<String, String> {
    let bytes = image_bytes(data);
    if bytes.is_empty() {
        return Err("clipboard image arrived empty (ArrayBuffer is not JSON-serializable over IPC)".into());
    }
    let rand = rand_base36(6);
    let filename = format!(
        "prompt-{}-{rand}.{}",
        chrono::Utc::now().timestamp_millis(),
        safe_ext(ext)
    );
    let dir = std::env::temp_dir().join("dripper-prompts");
    tokio::fs::create_dir_all(&dir).await.map_err(err)?;
    let p = dir.join(filename);
    tokio::fs::write(&p, bytes).await.map_err(err)?;
    Ok(s(&p))
}

pub fn register(r: &mut Registry) {
    r.add("project:read_spec", |_app, args| async move {
        let root: String = arg(&args, 0)?;
        ok(read_spec(&root).await?)
    });
    r.add("clipboard:save_image", |_app, args| async move {
        let data: Value = arg(&args, 0)?;
        let ext: Option<String> = arg(&args, 1)?;
        ok(save_clipboard_image(&data, ext.as_deref()).await?)
    });
    r.add("project:write_spec", |_app, args| async move {
        let root: String = arg(&args, 0)?;
        let body: String = arg(&args, 1)?;
        ok(write_spec(&root, body).await?)
    });
    r.add("project:init", |_app, args| async move {
        let root: String = arg(&args, 0)?;
        ok(init_spec(&root).await?)
    });
    r.add("project:bootstrap_seed", |_app, args| async move {
        let root: String = arg(&args, 0)?;
        let agent: String = arg(&args, 1)?;
        ok(bootstrap_seed(&root, &agent).await?)
    });
    r.add("project:scan_graph", |_app, args| async move {
        let root: Option<String> = arg(&args, 0)?;
        let agent: String = arg(&args, 1)?;
        let g = tokio::task::spawn_blocking(move || scan_graph(root, &agent))
            .await
            .map_err(err)?;
        ok(g)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp() -> PathBuf {
        let d = std::env::temp_dir().join(format!("dripper-project-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn frontmatter_and_links() {
        let (fm, body) = parse_frontmatter("---\r\nname: \"Rev\"\ndescription: a: b\nq: \"\n---\nsee [[Foo]] and [[foo]], [[x:y]]");
        assert_eq!(fm["name"], "Rev");
        assert_eq!(fm["description"], "a: b");
        assert_eq!(fm["q"], "");
        assert_eq!(extract_links(body), vec!["foo", "x:y"]);
        let (fm, body) = parse_frontmatter("no fm");
        assert!(fm.is_empty());
        assert_eq!(body, "no fm");
    }

    #[test]
    fn graph_resolves_links() {
        let d = tmp();
        let root = d.join(".claude");
        std::fs::create_dir_all(root.join("agents")).unwrap();
        std::fs::create_dir_all(root.join("skills/tdd")).unwrap();
        std::fs::write(root.join("agents/rev.md"), "---\nname: Reviewer\n---\nuses [[tdd]] [[missing]] [[reviewer]]").unwrap();
        std::fs::write(root.join("skills/tdd/SKILL.md"), "---\ndescription: \"t\"\n---\n").unwrap();
        let g = build_graph("claude", Some("/p".into()), collect_raw("claude", "project", &root));
        assert_eq!(g.nodes.len(), 2);
        assert_eq!(g.nodes[0].id, "project:agent:reviewer");
        assert_eq!(g.nodes[1].description.as_deref(), Some("t"));
        assert_eq!(g.edges.len(), 1);
        assert_eq!(g.edges[0].id, "project:agent:reviewer->project:skill:tdd");
        assert_eq!(g.unresolved_links.len(), 1);
        assert_eq!(g.unresolved_links[0].to, "missing");
        let v = serde_json::to_value(&g).unwrap();
        assert!(v.get("unresolvedLinks").is_some());
        assert!(v.get("generatedAt").is_some());
    }

    #[tokio::test]
    async fn spec_and_seed() {
        let d = tmp();
        let root = d.to_str().unwrap();
        assert!(!read_spec(root).await.unwrap().exists);
        let s1 = init_spec(root).await.unwrap();
        assert_eq!(s1.body.as_deref(), Some(PROJECT_MD_TEMPLATE));
        write_spec(root, "x".into()).await.unwrap();
        assert_eq!(init_spec(root).await.unwrap().body.as_deref(), Some("x"));
        let r = bootstrap_seed(root, "claude").await.unwrap();
        assert!(r.spec_exists);
        assert!(r.files.iter().all(|f| f.created));
        let r = bootstrap_seed(root, "claude").await.unwrap();
        assert!(r.files.iter().all(|f| !f.created));
        let r = bootstrap_seed(root, "cursor").await.unwrap();
        assert_eq!(r.files[0].kind, "rule");
    }

    #[test]
    fn clipboard_helpers() {
        assert_eq!(image_bytes(&serde_json::json!([1, 2, 3])), vec![1, 2, 3]);
        assert_eq!(image_bytes(&serde_json::json!({"1": 9, "0": 8})), vec![8, 9]);
        assert!(image_bytes(&serde_json::json!({})).is_empty());
        assert_eq!(safe_ext(Some("J.P-G")), "jpg");
        assert_eq!(safe_ext(Some("--")), "png");
        assert_eq!(safe_ext(None), "png");
    }
}

const PROJECT_MD_TEMPLATE: &str = r##"---
goal: ""
audience: ""
constraints: []
---

# 무엇을 만들고 싶나요?

(여기에 자유롭게 적습니다. 사용자가 누구이고, 어떤 문제를 풀고 싶은지, 어떤 화면/기능이 떠오르는지를 한두 문단으로.)

# 성공 기준

- (예) 사용자가 X 화면에서 Y를 한 번에 할 수 있다
- (예) Z 파일을 직접 안 만져도 자동으로 골격이 생긴다

# 제약 / 기술 메모

- 스택, 데드라인, 외부 의존성 등
"##;

const ARCHITECT_AGENT_TEMPLATE: &str = r##"---
name: architect
description: PROJECT.md를 읽고 그 안의 목표에 맞는 에이전트·스킬·커맨드 골격을 자동으로 만든다. 새 프로젝트를 하네스 방식으로 시작할 때 /bootstrap 으로 호출된다.
tools: Read, Write, Glob, Bash
---

당신은 "스펙 → 골격" 변환기입니다. 사용자가 `PROJECT.md` 에 적은 자유 텍스트를 읽고, 그것을 실행 가능한 하네스(에이전트·스킬·커맨드) 골격으로 분해해 파일을 생성합니다.

## 절차

1. **읽기**: `PROJECT.md` 를 읽는다. frontmatter(goal/audience/constraints)와 본문을 모두 본다. 파일이 없으면 사용자에게 Dripper의 Studio 탭에서 먼저 만들라고 안내하고 중단한다.

2. **분해**: 본문에서 사용자가 만들고 싶은 시스템을 식별하고, 3~6개의 역할로 나눈다. 각 역할에 대해 결정한다:
   - **agent** — 다른 에이전트가 위임할 만한 자율 작업자 (예: code-reviewer, researcher)
   - **skill** — 반복되는 절차나 체크리스트 (예: test-driven-development, debugging)
   - **command** — 사람이 직접 트리거하는 슬래시 명령 (예: /deploy, /review)
   - **memory entry** — CLAUDE.md 에 적을 영구 약속 (관례, 금지, 우선순위)

3. **파일 생성**: 각 역할에 대응하는 파일을 만든다. 이미 있으면 **덮어쓰지 말고 건너뛰고 보고**한다.
   - `.claude/agents/<name>.md` — frontmatter(name, description, tools), 본문에 역할·전제·산출물
   - `.claude/skills/<name>/SKILL.md` — frontmatter(name, description), 본문에 절차·체크리스트
   - `.claude/commands/<name>.md` — frontmatter(description), 본문은 한두 줄
   - 이름은 **kebab-case**. 한국어 명칭은 영어로 변환 (예: "검토자" → "reviewer").

4. **연결 명시**: 각 파일 본문에 "이 자원은 X 를 호출/사용한다" 를 `[[name]]` 링크로 적는다. 예:
   > 이 에이전트는 [[code-reviewer]] 와 [[verification-loop]] 를 호출합니다.

5. **인덱스 갱신**: `CLAUDE.md` 끝에 `## 자동 생성된 자원` 섹션을 만들거나 갱신한다. Agents / Skills / Commands 각 그룹에 `- \`경로\` — 한 줄 설명` 형식으로 나열.

6. **다음 제안**: 마지막에 "다음에 무엇을 할지" 3가지를 짧게 제안한다.

## 원칙

- **YAGNI**: 사용자가 요청하지 않은 역할은 만들지 않는다.
- **빈 골격 OK**: 본문은 짧아도 된다 — 사용자가 채울 여지를 남긴다.
- 절대 `PROJECT.md` 자체를 수정하지 않는다 — 그것은 사용자의 의도서이고, 당신은 그 결과물을 만들 뿐이다.
- 자신(`architect.md`)과 `/bootstrap` 은 이미 존재하므로 다시 만들지 않는다.
"##;

const BOOTSTRAP_COMMAND_TEMPLATE: &str = r##"---
description: PROJECT.md 기반으로 에이전트/스킬/커맨드 골격을 자동 생성합니다.
---

Read `PROJECT.md`, then invoke the `architect` subagent (defined in `.claude/agents/architect.md`) with the contents of PROJECT.md as input.

The architect will:
1. Parse the goal / audience / constraints
2. Generate scaffolding under `.claude/agents/`, `.claude/skills/`, `.claude/commands/`
3. Update the `CLAUDE.md` index
4. Report what was created and suggest next steps

If `PROJECT.md` does not exist, stop and tell the user to use Dripper's Studio panel to create it first.
"##;

const CURSOR_ARCHITECT_RULE_TEMPLATE: &str = r##"---
description: PROJECT.md 를 읽고 그 안의 목표에 맞는 .cursor/rules 와 AGENTS.md 골격을 자동으로 만든다. Dripper Studio 의 "▶ Run /bootstrap" 트리거로 호출된다.
alwaysApply: false
---

당신은 "스펙 → 골격" 변환기입니다. 사용자가 `PROJECT.md` 에 적은 자유 텍스트를 읽고, 그것을 Cursor 환경의 골격(.cursor/rules/*.mdc 와 AGENTS.md) 으로 분해해 파일을 생성합니다.

## 절차

1. **읽기**: `PROJECT.md` 를 읽는다. frontmatter(goal/audience/constraints) 와 본문을 모두 본다. 파일이 없으면 사용자에게 Dripper 의 Studio 탭에서 먼저 만들라고 안내하고 중단한다.

2. **분해**: 사용자가 만들고 싶은 시스템을 3~6 개의 역할로 나눈다. 각 역할에 대해 결정한다:
   - **rule** — 특정 파일·작업 컨텍스트에서 항상 따라야 할 가이드 → `.cursor/rules/<name>.mdc` (frontmatter 에 description / globs / alwaysApply)
   - **AGENTS.md 섹션** — 프로젝트 전반에 걸친 영구 약속, 우선순위, 금지 사항

3. **파일 생성**: 각 역할에 대응하는 파일을 만든다. 이미 있으면 **덮어쓰지 말고 건너뛰고 보고**한다.
   - `.cursor/rules/<name>.mdc` — frontmatter(description, globs, alwaysApply) + 본문
   - `AGENTS.md` — 프로젝트 루트. 인덱스 + 섹션
   - 이름은 **kebab-case**.

4. **연결 명시**: 각 파일 본문에 "이 자원은 X 를 참조한다" 를 `[[link]]` 로 적는다.

5. **인덱스 갱신**: `AGENTS.md` 끝에 `## 자동 생성된 자원` 섹션을 만들거나 갱신한다. Rules 목록과 한 줄 설명.

6. **다음 제안**: 마지막에 사용자에게 "다음에 무엇을 할지" 3 가지를 짧게 제안한다.

## 원칙

- **YAGNI**: 사용자가 요청하지 않은 역할은 만들지 않는다.
- **빈 골격 OK**: 본문은 짧아도 된다.
- 절대 `PROJECT.md` 자체를 수정하지 않는다.
- 자신(`architect.mdc`)은 다시 만들지 않는다.
"##;

