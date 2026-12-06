use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

fn home_dir() -> Result<PathBuf, String> {
    dirs::home_dir().ok_or_else(|| "home directory not found".to_string())
}

fn exists(path: &Path) -> bool {
    path.exists()
}

fn path_value(path: &Path) -> Value {
    Value::String(path.to_string_lossy().into_owned())
}

fn optional_path(path: PathBuf) -> Value {
    if exists(&path) {
        path_value(&path)
    } else {
        Value::Null
    }
}

fn list_file_refs(dir: &Path, resolve_skill_folders: bool) -> Vec<Value> {
    let mut out = Vec::new();
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(_) => return out,
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        if resolve_skill_folders && path.is_dir() {
            let skill_md = path.join("SKILL.md");
            if skill_md.exists() {
                out.push(json!({ "name": name, "path": skill_md.to_string_lossy(), "kind": "file" }));
                continue;
            }
        }
        let kind = if path.is_dir() { "directory" } else { "file" };
        out.push(json!({ "name": name, "path": path.to_string_lossy(), "kind": kind }));
    }
    out.sort_by(|a, b| {
        let an = a["name"].as_str().unwrap_or_default().to_lowercase();
        let bn = b["name"].as_str().unwrap_or_default().to_lowercase();
        an.cmp(&bn)
    });
    out
}

fn list_claude_refs(dir: &Path, resolve_skill_folders: bool) -> Vec<Value> {
    list_file_refs(dir, resolve_skill_folders)
        .into_iter()
        .map(|v| json!({ "name": v["name"], "path": v["path"] }))
        .collect()
}

fn read_json(path: &Path) -> Option<Value> {
    fs::read_to_string(path)
        .ok()
        .and_then(|body| serde_json::from_str(&body).ok())
}

fn claude_scope(scope: &str, root: PathBuf) -> Value {
    let settings = root.join("settings.json");
    let settings_local = root.join("settings.local.json");
    let claude_md = if scope == "global" {
        root.join("CLAUDE.md")
    } else {
        root.parent().unwrap_or(&root).join("CLAUDE.md")
    };
    let enabled_plugins = read_json(&settings)
        .and_then(|v| v.get("enabledPlugins").and_then(|p| p.as_object()).cloned())
        .map(|m| {
            let mut keys: Vec<_> = m.keys().cloned().collect();
            keys.sort();
            keys
        })
        .unwrap_or_default();
    json!({
        "scope": scope,
        "root": root.to_string_lossy(),
        "exists": root.exists(),
        "settingsPath": optional_path(settings),
        "settingsLocalPath": optional_path(settings_local),
        "claudeMdPath": optional_path(claude_md),
        "agents": list_claude_refs(&root.join("agents"), false),
        "commands": list_claude_refs(&root.join("commands"), false),
        "skills": list_claude_refs(&root.join("skills"), true),
        "marketplaces": [],
        "enabledPlugins": enabled_plugins
    })
}

#[tauri::command]
pub fn get_claude_config(project_root: Option<String>) -> Result<Value, String> {
    let home = home_dir()?;
    let global = claude_scope("global", home.join(".claude"));
    let project = project_root.map(|root| claude_scope("project", PathBuf::from(root).join(".claude")));
    Ok(json!({ "global": global, "project": project }))
}

fn cursor_scope(scope: &str, root: PathBuf) -> Value {
    if scope == "global" {
        let skills = root.join("skills-cursor");
        let rules = root.join("rules");
        json!({
            "scope": "global",
            "root": root.to_string_lossy(),
            "exists": root.exists(),
            "configPath": optional_path(root.join("cli-config.json")),
            "agentsMdPath": Value::Null,
            "skillsRoot": if skills.exists() { path_value(&skills) } else { Value::Null },
            "rulesRoot": if rules.exists() { path_value(&rules) } else { Value::Null },
            "extensionsPath": optional_path(root.join("extensions").join("extensions.json")),
            "pluginsLocalPath": optional_path(root.join("plugins").join("local")),
            "skills": list_file_refs(&skills, true),
            "rules": list_file_refs(&rules, false)
        })
    } else {
        let dot_cursor = root.join(".cursor");
        let skills = dot_cursor.join("skills");
        let rules = dot_cursor.join("rules");
        json!({
            "scope": "project",
            "root": dot_cursor.to_string_lossy(),
            "exists": dot_cursor.exists(),
            "configPath": optional_path(dot_cursor.join("settings.json")),
            "agentsMdPath": optional_path(root.join("AGENTS.md")),
            "skillsRoot": if skills.exists() { path_value(&skills) } else { Value::Null },
            "rulesRoot": if rules.exists() { path_value(&rules) } else { Value::Null },
            "extensionsPath": Value::Null,
            "pluginsLocalPath": Value::Null,
            "skills": list_file_refs(&skills, true),
            "rules": list_file_refs(&rules, false)
        })
    }
}

#[tauri::command]
pub fn get_cursor_config(project_root: Option<String>) -> Result<Value, String> {
    let home = home_dir()?;
    let global = cursor_scope("global", home.join(".cursor"));
    let project = project_root.map(|root| cursor_scope("project", PathBuf::from(root)));
    Ok(json!({ "global": global, "project": project }))
}
