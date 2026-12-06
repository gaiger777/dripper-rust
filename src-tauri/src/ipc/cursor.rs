use std::cmp::Ordering;
use std::path::{Path, PathBuf};

use serde::Serialize;

use super::fs::locale_cmp;
use crate::core::{arg, home, ok, Registry};

#[derive(Debug, Clone, Serialize)]
pub struct CursorFileRef {
    pub name: String,
    pub path: String,
    pub kind: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CursorScopeInfo {
    pub scope: String,
    pub root: String,
    pub exists: bool,
    pub config_path: Option<String>,
    pub agents_md_path: Option<String>,
    pub skills_root: Option<String>,
    pub rules_root: Option<String>,
    pub extensions_path: Option<String>,
    pub plugins_local_path: Option<String>,
    pub skills: Vec<CursorFileRef>,
    pub rules: Vec<CursorFileRef>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CursorConfig {
    pub global: CursorScopeInfo,
    pub project: Option<CursorScopeInfo>,
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn existing(p: PathBuf) -> Option<String> {
    p.exists().then(|| s(&p))
}

fn list_refs(root: Option<&str>, resolve_skill_folders: bool) -> Vec<CursorFileRef> {
    let Some(rd) = root.and_then(|r| std::fs::read_dir(r).ok()) else {
        return vec![];
    };
    let mut visible: Vec<(String, PathBuf, bool)> = rd
        .flatten()
        .map(|e| {
            let is_dir = e.file_type().is_ok_and(|t| t.is_dir());
            (e.file_name().to_string_lossy().into_owned(), e.path(), is_dir)
        })
        .filter(|(name, _, _)| !name.starts_with('.'))
        .collect();
    visible.sort_by(|a, b| match (a.2, b.2) {
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        _ => locale_cmp(&a.0, &b.0),
    });
    visible
        .into_iter()
        .map(|(name, full, is_dir)| {
            let skill_md = full.join("SKILL.md");
            if is_dir && resolve_skill_folders && skill_md.exists() {
                return CursorFileRef { name, path: s(&skill_md), kind: "file".into() };
            }
            let kind = if is_dir { "directory" } else { "file" };
            CursorFileRef { name, path: s(&full), kind: kind.into() }
        })
        .collect()
}

fn inspect_global_scope() -> CursorScopeInfo {
    let root = home().join(".cursor");
    let skills_root = existing(root.join("skills-cursor"));
    let rules_root = existing(root.join("rules"));
    CursorScopeInfo {
        scope: "global".into(),
        root: s(&root),
        exists: root.exists(),
        config_path: existing(root.join("cli-config.json")),
        agents_md_path: None,
        skills: list_refs(skills_root.as_deref(), true),
        rules: list_refs(rules_root.as_deref(), false),
        skills_root,
        rules_root,
        extensions_path: existing(root.join("extensions").join("extensions.json")),
        plugins_local_path: existing(root.join("plugins").join("local")),
    }
}

fn inspect_project_scope(project_root: &Path) -> CursorScopeInfo {
    let dot = project_root.join(".cursor");
    let skills_root = existing(dot.join("skills"));
    let rules_root = existing(dot.join("rules"));
    CursorScopeInfo {
        scope: "project".into(),
        root: s(&dot),
        exists: dot.exists(),
        config_path: existing(dot.join("settings.json")),
        agents_md_path: existing(project_root.join("AGENTS.md")),
        skills: list_refs(skills_root.as_deref(), true),
        rules: list_refs(rules_root.as_deref(), false),
        skills_root,
        rules_root,
        extensions_path: None,
        plugins_local_path: None,
    }
}

pub async fn get_config(project_root: Option<&str>) -> CursorConfig {
    CursorConfig {
        global: inspect_global_scope(),
        project: project_root
            .filter(|r| !r.is_empty())
            .map(|r| inspect_project_scope(Path::new(r))),
    }
}

pub fn register(r: &mut Registry) {
    r.add("cursor:get_config", |_app, args| async move {
        let root: Option<String> = arg(&args, 0)?;
        ok(get_config(root.as_deref()).await)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_scope_scan() {
        let d = std::env::temp_dir().join(format!("dripper-cursor-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(d.join(".cursor/skills/s1")).unwrap();
        std::fs::write(d.join(".cursor/skills/s1/SKILL.md"), "").unwrap();
        std::fs::create_dir_all(d.join(".cursor/skills/plain")).unwrap();
        std::fs::write(d.join(".cursor/skills/a.md"), "").unwrap();
        std::fs::write(d.join("AGENTS.md"), "").unwrap();
        let info = inspect_project_scope(&d);
        assert!(info.exists);
        assert!(info.rules_root.is_none());
        assert!(info.agents_md_path.is_some());
        let k: Vec<_> = info.skills.iter().map(|r| (r.name.as_str(), r.kind.as_str())).collect();
        assert_eq!(k, vec![("plain", "directory"), ("s1", "file"), ("a.md", "file")]);
        let v = serde_json::to_value(&info).unwrap();
        assert!(v["pluginsLocalPath"].is_null());
    }
}
