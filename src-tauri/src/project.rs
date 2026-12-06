use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use serde_json::{json, Value};

const PROJECT_MD_TEMPLATE: &str = r#"---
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
"#;

const ARCHITECT_AGENT_TEMPLATE: &str = r#"---
name: architect
description: PROJECT.md를 읽고 그 안의 목표에 맞는 에이전트·스킬·커맨드 골격을 자동으로 만든다.
tools: Read, Write, Glob, Bash
---

PROJECT.md를 읽고 필요한 Claude Code 자원 골격을 생성합니다.
"#;

const BOOTSTRAP_COMMAND_TEMPLATE: &str = r#"---
description: PROJECT.md 기반으로 에이전트/스킬/커맨드 골격을 자동 생성합니다.
---

Read `PROJECT.md`, then invoke the `architect` subagent with the contents of PROJECT.md as input.
"#;

const CURSOR_ARCHITECT_RULE_TEMPLATE: &str = r#"---
description: PROJECT.md 를 읽고 그 안의 목표에 맞는 .cursor/rules 와 AGENTS.md 골격을 자동으로 만든다.
alwaysApply: false
---

PROJECT.md를 읽고 Cursor 환경의 골격(.cursor/rules/*.mdc 와 AGENTS.md)을 생성합니다.
"#;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateResourceArgs {
    agent: String,
    scope: String,
    kind: String,
    name: String,
    description: Option<String>,
    body: String,
}

fn spec_path(project_root: &str) -> PathBuf {
    Path::new(project_root).join("PROJECT.md")
}

fn path_value(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn read_spec(project_root: &str) -> Result<Value, String> {
    let path = spec_path(project_root);
    if !path.exists() {
        return Ok(json!({ "path": path_value(&path), "exists": false, "body": Value::Null }));
    }
    let body = fs::read_to_string(&path).map_err(|e| e.to_string())?;
    Ok(json!({ "path": path_value(&path), "exists": true, "body": body }))
}

#[tauri::command]
pub fn project_read_spec(project_root: String) -> Result<Value, String> {
    read_spec(&project_root)
}

#[tauri::command]
pub fn project_write_spec(project_root: String, body: String) -> Result<Value, String> {
    let path = spec_path(&project_root);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(&path, &body).map_err(|e| e.to_string())?;
    Ok(json!({ "path": path_value(&path), "exists": true, "body": body }))
}

#[tauri::command]
pub fn project_init(project_root: String) -> Result<Value, String> {
    let path = spec_path(&project_root);
    if path.exists() {
        return read_spec(&project_root);
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(&path, PROJECT_MD_TEMPLATE).map_err(|e| e.to_string())?;
    Ok(json!({ "path": path_value(&path), "exists": true, "body": PROJECT_MD_TEMPLATE }))
}

fn seed_if_missing(path: &Path, body: &str) -> Result<bool, String> {
    if path.exists() {
        return Ok(false);
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(path, body).map_err(|e| e.to_string())?;
    Ok(true)
}

#[tauri::command]
pub fn project_bootstrap_seed(project_root: String, agent: String) -> Result<Value, String> {
    let spec = spec_path(&project_root);
    let mut files = Vec::new();
    if agent == "claude" {
        let agent_path = Path::new(&project_root).join(".claude/agents/architect.md");
        let command_path = Path::new(&project_root).join(".claude/commands/bootstrap.md");
        files.push(json!({
            "path": path_value(&agent_path),
            "kind": "agent",
            "name": "architect",
            "created": seed_if_missing(&agent_path, ARCHITECT_AGENT_TEMPLATE)?
        }));
        files.push(json!({
            "path": path_value(&command_path),
            "kind": "command",
            "name": "bootstrap",
            "created": seed_if_missing(&command_path, BOOTSTRAP_COMMAND_TEMPLATE)?
        }));
    } else {
        let rule_path = Path::new(&project_root).join(".cursor/rules/architect.mdc");
        files.push(json!({
            "path": path_value(&rule_path),
            "kind": "rule",
            "name": "architect",
            "created": seed_if_missing(&rule_path, CURSOR_ARCHITECT_RULE_TEMPLATE)?
        }));
    }
    Ok(json!({
        "specPath": path_value(&spec),
        "specExists": spec.exists(),
        "files": files
    }))
}

fn read_description(path: &Path) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    for line in text.lines().take(30) {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("description:") {
            return Some(rest.trim().trim_matches('"').to_string());
        }
    }
    None
}

fn collect_nodes(root: &Path, scope: &str, agent: &str) -> Vec<Value> {
    let mut nodes = Vec::new();
    let specs: Vec<(&str, PathBuf)> = if agent == "claude" {
        vec![
            ("agent", root.join(".claude/agents")),
            ("skill", root.join(".claude/skills")),
            ("command", root.join(".claude/commands")),
        ]
    } else {
        vec![("rule", root.join(".cursor/rules"))]
    };
    for (kind, dir) in specs {
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = if path.is_dir() {
                entry.file_name().to_string_lossy().into_owned()
            } else {
                path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
            };
            let file_path = if kind == "skill" && path.is_dir() {
                path.join("SKILL.md")
            } else {
                path
            };
            if file_path.is_file() {
                nodes.push(json!({
                    "id": format!("{agent}:{scope}:{kind}:{name}"),
                    "kind": kind,
                    "scope": scope,
                    "name": name,
                    "path": path_value(&file_path),
                    "description": read_description(&file_path)
                }));
            }
        }
    }
    nodes
}

fn extract_links(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("[[") {
        rest = &rest[start + 2..];
        if let Some(end) = rest.find("]]") {
            let link = rest[..end].trim();
            if !link.is_empty() {
                out.push(link.to_string());
            }
            rest = &rest[end + 2..];
        } else {
            break;
        }
    }
    out
}

#[tauri::command]
pub fn project_scan_graph(project_root: Option<String>, agent: String) -> Result<Value, String> {
    let root = project_root.clone().map(PathBuf::from).unwrap_or(std::env::current_dir().map_err(|e| e.to_string())?);
    let mut nodes = collect_nodes(&root, "project", &agent);
    if let Some(home) = dirs::home_dir() {
        nodes.extend(collect_nodes(&home, "global", &agent));
    }
    let by_name: HashMap<String, String> = nodes
        .iter()
        .filter_map(|n| Some((n["name"].as_str()?.to_string(), n["id"].as_str()?.to_string())))
        .collect();
    let mut edges = Vec::new();
    let mut unresolved = Vec::new();
    let mut seen = HashSet::new();
    for node in &nodes {
        let source = node["id"].as_str().unwrap_or_default();
        let path = PathBuf::from(node["path"].as_str().unwrap_or_default());
        let Ok(text) = fs::read_to_string(&path) else { continue; };
        for link in extract_links(&text) {
            if let Some(target) = by_name.get(&link) {
                let id = format!("{source}->{target}");
                if seen.insert(id.clone()) {
                    edges.push(json!({ "id": id, "source": source, "target": target, "kind": "link" }));
                }
            } else {
                unresolved.push(json!({ "from": source, "to": link }));
            }
        }
    }
    Ok(json!({
        "agent": agent,
        "projectRoot": project_root,
        "generatedAt": chrono::Utc::now().to_rfc3339(),
        "nodes": nodes,
        "edges": edges,
        "unresolvedLinks": unresolved
    }))
}

fn sanitize_name(name: &str) -> String {
    name.chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c.to_ascii_lowercase() } else { '-' })
        .collect::<String>()
        .trim_matches('-')
        .to_string()
}

#[tauri::command]
pub fn create_resource(
    state: tauri::State<'_, crate::AppState>,
    args: CreateResourceArgs,
) -> Result<Value, String> {
    let project_root = state
        .project_root
        .lock()
        .map_err(|_| "project root lock poisoned".to_string())?
        .clone();
    let base = match args.scope.as_str() {
        "global" => dirs::home_dir().ok_or_else(|| "home directory not found".to_string())?,
        _ => PathBuf::from(project_root.ok_or_else(|| "project root is not set".to_string())?),
    };
    let safe_name = sanitize_name(&args.name);
    let path = match (args.agent.as_str(), args.kind.as_str()) {
        ("claude", "agent") => base.join(".claude/agents").join(format!("{safe_name}.md")),
        ("claude", "command") => base.join(".claude/commands").join(format!("{safe_name}.md")),
        ("claude", "skill") => base.join(".claude/skills").join(&safe_name).join("SKILL.md"),
        ("claude", "claudemd") => base.join("CLAUDE.md"),
        ("cursor", "skill") if args.scope == "global" => {
            base.join(".cursor/skills-cursor").join(&safe_name).join("SKILL.md")
        }
        ("cursor", "skill") => base.join(".cursor/skills").join(&safe_name).join("SKILL.md"),
        ("cursor", "rule") => base.join(".cursor/rules").join(format!("{safe_name}.mdc")),
        ("cursor", "agentsmd") => base.join("AGENTS.md"),
        _ => return Err("unsupported resource kind".into()),
    };
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let body = if args.body.trim().is_empty() && args.description.is_some() {
        format!("---\ndescription: {}\n---\n\n", args.description.unwrap())
    } else {
        args.body
    };
    fs::write(&path, body).map_err(|e| e.to_string())?;
    Ok(json!({ "path": path_value(&path) }))
}

#[tauri::command]
pub fn save_clipboard_image(data: Vec<u8>, ext: String) -> Result<String, String> {
    let safe_ext = ext
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(8)
        .collect::<String>()
        .to_lowercase();
    let safe_ext = if safe_ext.is_empty() { "png".to_string() } else { safe_ext };
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_millis();
    let filename = format!("prompt-{stamp}-{}.{}", uuid::Uuid::new_v4().simple(), safe_ext);
    let dir = std::env::temp_dir().join("dripper-prompts");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(filename);
    fs::write(&path, data).map_err(|e| e.to_string())?;
    Ok(path_value(&path))
}
