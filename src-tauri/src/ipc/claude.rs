use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::Value;

use super::fs::locale_cmp;
use crate::core::{arg, home, ok, Registry};

#[derive(Debug, Clone, Serialize)]
pub struct ClaudeFileRef {
    pub name: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaudePluginInfo {
    pub name: String,
    pub description: Option<String>,
    pub category: Option<String>,
    pub author: Option<String>,
    pub homepage: Option<String>,
    pub source: Value,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeMarketplace {
    pub key: String,
    pub name: String,
    pub description: Option<String>,
    pub source: Value,
    pub manifest_path: Option<String>,
    pub install_location: Option<String>,
    pub last_updated: Option<String>,
    pub plugins: Vec<ClaudePluginInfo>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeScopeInfo {
    pub scope: String,
    pub root: String,
    pub exists: bool,
    pub settings_path: Option<String>,
    pub settings_local_path: Option<String>,
    pub claude_md_path: Option<String>,
    pub agents: Vec<ClaudeFileRef>,
    pub commands: Vec<ClaudeFileRef>,
    pub skills: Vec<ClaudeFileRef>,
    pub marketplaces: Vec<ClaudeMarketplace>,
    pub enabled_plugins: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ClaudeConfig {
    pub global: ClaudeScopeInfo,
    pub project: Option<ClaudeScopeInfo>,
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn existing(p: PathBuf) -> Option<String> {
    p.exists().then(|| s(&p))
}

fn sort_refs(out: &mut [ClaudeFileRef]) {
    out.sort_by(|a, b| locale_cmp(&a.name.to_lowercase(), &b.name.to_lowercase()));
}

fn visible_entries(dir: &Path) -> Vec<std::fs::DirEntry> {
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter(|d| !d.file_name().to_string_lossy().starts_with('.'))
                .collect()
        })
        .unwrap_or_default()
}

fn list_dir_files(dir: &Path) -> Vec<ClaudeFileRef> {
    let mut out: Vec<ClaudeFileRef> = visible_entries(dir)
        .into_iter()
        .map(|d| ClaudeFileRef {
            name: d.file_name().to_string_lossy().into_owned(),
            path: s(&d.path()),
        })
        .collect();
    sort_refs(&mut out);
    out
}

fn list_skill_refs(dir: &Path) -> Vec<ClaudeFileRef> {
    let mut out: Vec<ClaudeFileRef> = visible_entries(dir)
        .into_iter()
        .map(|d| {
            let name = d.file_name().to_string_lossy().into_owned();
            let full = d.path();
            let skill_md = full.join("SKILL.md");
            let is_dir = d.file_type().is_ok_and(|t| t.is_dir());
            let path = if is_dir && skill_md.exists() { skill_md } else { full };
            ClaudeFileRef { name, path: s(&path) }
        })
        .collect();
    sort_refs(&mut out);
    out
}

fn read_json(p: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()
}

fn str_field(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(String::from)
}

fn plugin_info(p: &Value) -> ClaudePluginInfo {
    let author = match p.get("author") {
        Some(Value::String(a)) => Some(a.clone()),
        Some(a) => str_field(a, "name"),
        None => None,
    };
    ClaudePluginInfo {
        name: str_field(p, "name").unwrap_or_else(|| "(unnamed)".into()),
        description: str_field(p, "description"),
        category: str_field(p, "category"),
        author,
        homepage: str_field(p, "homepage"),
        source: p.get("source").cloned().unwrap_or(Value::Null),
    }
}

fn load_marketplaces(plugins_dir: &Path) -> Vec<ClaudeMarketplace> {
    let Some(Value::Object(known)) = read_json(&plugins_dir.join("known_marketplaces.json")) else {
        return vec![];
    };
    let mut out: Vec<ClaudeMarketplace> = known
        .iter()
        .map(|(key, entry)| {
            let install_location = str_field(entry, "installLocation");
            let manifest_path = install_location
                .as_ref()
                .map(|l| Path::new(l).join(".claude-plugin").join("marketplace.json"))
                .filter(|c| c.exists());
            let manifest = manifest_path.as_deref().and_then(read_json);
            let m = manifest.as_ref();
            let plugins = m
                .and_then(|m| m.get("plugins"))
                .and_then(Value::as_array)
                .map(|ps| ps.iter().map(plugin_info).collect())
                .unwrap_or_default();
            ClaudeMarketplace {
                key: key.clone(),
                name: m.and_then(|m| str_field(m, "name")).unwrap_or_else(|| key.clone()),
                description: m.and_then(|m| str_field(m, "description")),
                source: entry.get("source").cloned().unwrap_or(Value::Null),
                manifest_path: manifest_path.as_deref().map(s),
                install_location,
                last_updated: str_field(entry, "lastUpdated"),
                plugins,
            }
        })
        .collect();
    out.sort_by(|a, b| locale_cmp(&a.name.to_lowercase(), &b.name.to_lowercase()));
    out
}

fn read_enabled_plugins(settings_path: Option<&str>) -> Vec<String> {
    let Some(json) = settings_path.and_then(|p| read_json(Path::new(p))) else {
        return vec![];
    };
    let mut keys: Vec<String> = json
        .get("enabledPlugins")
        .and_then(Value::as_object)
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default();
    keys.sort();
    keys
}

fn inspect_scope(scope: &str, root: &Path) -> ClaudeScopeInfo {
    let settings_path = existing(root.join("settings.json"));
    // CLAUDE.md lives at project root (not inside .claude/) for projects;
    // for global it lives at ~/.claude/CLAUDE.md.
    let claude_md = if scope == "global" {
        root.join("CLAUDE.md")
    } else {
        root.parent().unwrap_or(root).join("CLAUDE.md")
    };
    ClaudeScopeInfo {
        scope: scope.into(),
        root: s(root),
        exists: root.exists(),
        settings_local_path: existing(root.join("settings.local.json")),
        claude_md_path: existing(claude_md),
        agents: list_dir_files(&root.join("agents")),
        commands: list_dir_files(&root.join("commands")),
        skills: list_skill_refs(&root.join("skills")),
        marketplaces: load_marketplaces(&root.join("plugins")),
        enabled_plugins: read_enabled_plugins(settings_path.as_deref()),
        settings_path,
    }
}

pub async fn get_config(project_root: Option<&str>) -> ClaudeConfig {
    ClaudeConfig {
        global: inspect_scope("global", &home().join(".claude")),
        project: project_root
            .filter(|r| !r.is_empty())
            .map(|r| inspect_scope("project", &Path::new(r).join(".claude"))),
    }
}

fn resolve_resource_path(agent: &str, kind: &str, name: &str) -> Option<String> {
    let (plugin, rest) = name.split_once(':')?;
    if plugin.is_empty() || rest.is_empty() {
        return None;
    }
    let dot = if agent == "claude" { ".claude" } else { ".cursor" };
    let plugins_root = home().join(dot).join("plugins").join("cache");
    for mkt in std::fs::read_dir(&plugins_root).ok()?.flatten() {
        if !mkt.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let plugin_dir = mkt.path().join(plugin);
        let Ok(versions) = std::fs::read_dir(&plugin_dir) else {
            continue;
        };
        for v in versions.flatten() {
            if !v.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let base = v.path();
            let candidates = match kind {
                "skill" => vec![
                    base.join("skills").join(rest).join("SKILL.md"),
                    base.join("skills").join(format!("{rest}.md")),
                ],
                "agent" => vec![base.join("agents").join(format!("{rest}.md"))],
                _ => vec![base.join("commands").join(format!("{rest}.md"))],
            };
            if let Some(c) = candidates.into_iter().find(|c| c.exists()) {
                return Some(s(&c));
            }
        }
    }
    None
}

pub fn register(r: &mut Registry) {
    r.add("claude:get_config", |_app, args| async move {
        let root: Option<String> = arg(&args, 0)?;
        ok(get_config(root.as_deref()).await)
    });
    r.add("claude:resolve_resource", |_app, args| async move {
        let agent: String = arg(&args, 0)?;
        let kind: String = arg(&args, 1)?;
        let name: String = arg(&args, 2)?;
        ok(tokio::task::spawn_blocking(move || resolve_resource_path(&agent, &kind, &name))
            .await
            .ok()
            .flatten())
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_scope_scan() {
        let d = std::env::temp_dir().join(format!("dripper-claude-{}", uuid::Uuid::new_v4()));
        let root = d.join(".claude");
        std::fs::create_dir_all(root.join("skills/b-skill")).unwrap();
        std::fs::write(root.join("skills/b-skill/SKILL.md"), "").unwrap();
        std::fs::write(root.join("skills/A.md"), "").unwrap();
        std::fs::create_dir_all(root.join("agents")).unwrap();
        std::fs::write(root.join("agents/.hidden"), "").unwrap();
        std::fs::write(root.join("agents/x.md"), "").unwrap();
        std::fs::write(d.join("CLAUDE.md"), "").unwrap();
        std::fs::write(root.join("settings.json"), r#"{"enabledPlugins":{"z@m":true,"a@m":true}}"#).unwrap();
        let mkt = d.join("mkt");
        std::fs::create_dir_all(mkt.join(".claude-plugin")).unwrap();
        std::fs::write(
            mkt.join(".claude-plugin/marketplace.json"),
            r#"{"name":"Market","plugins":[{"name":"p","author":{"name":"me"}},{"author":"you"}]}"#,
        )
        .unwrap();
        std::fs::create_dir_all(root.join("plugins")).unwrap();
        std::fs::write(
            root.join("plugins/known_marketplaces.json"),
            serde_json::json!({ "k": { "installLocation": mkt, "source": {"x":1} } }).to_string(),
        )
        .unwrap();

        let info = inspect_scope("project", &root);
        assert!(info.exists);
        assert_eq!(info.claude_md_path, Some(s(&d.join("CLAUDE.md"))));
        assert_eq!(info.agents.len(), 1);
        assert_eq!(info.skills[0].name, "A.md");
        assert!(info.skills[1].path.ends_with("b-skill/SKILL.md"));
        assert_eq!(info.enabled_plugins, vec!["a@m", "z@m"]);
        let m = &info.marketplaces[0];
        assert_eq!(m.name, "Market");
        assert_eq!(m.plugins[0].author.as_deref(), Some("me"));
        assert_eq!(m.plugins[1].name, "(unnamed)");
        assert_eq!(m.plugins[1].author.as_deref(), Some("you"));
        let v = serde_json::to_value(&info).unwrap();
        assert!(v.get("settingsLocalPath").unwrap().is_null());
        assert!(v["marketplaces"][0].get("manifestPath").is_some());
    }

    #[test]
    fn resolve_requires_plugin_prefix() {
        assert_eq!(resolve_resource_path("claude", "skill", "plain"), None);
        assert_eq!(resolve_resource_path("claude", "skill", ":x"), None);
    }
}
