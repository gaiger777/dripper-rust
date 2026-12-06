use std::io::ErrorKind;

use serde::Serialize;
use tokio::io::AsyncWriteExt;

use super::harness_paths::{resolve_resource_target, validate_resource_name, CreateResourceArgs};
use crate::core::{arg, err, ok, Registry};

#[derive(Debug, Clone, Serialize)]
pub struct CreatedResource {
    pub path: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModifiedResource {
    pub path: String,
    pub backup_path: String,
}

fn escape_yaml(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_default()
}

fn build_body(args: &CreateResourceArgs) -> String {
    let body = if args.body.ends_with('\n') {
        args.body.clone()
    } else {
        format!("{}\n", args.body)
    };
    let desc = escape_yaml(args.description.as_deref().unwrap_or(""));
    match args.kind.as_str() {
        "claudemd" | "agentsmd" => body,
        "rule" => format!("---\ndescription: {desc}\nglobs: \nalwaysApply: false\n---\n\n{body}"),
        _ => format!("---\nname: {}\ndescription: {desc}\n---\n\n{body}", args.name),
    }
}

pub async fn create_resource(
    args: &CreateResourceArgs,
    project_root: Option<&str>,
) -> Result<CreatedResource, String> {
    validate_resource_name(&args.name, &args.kind)?;
    let t = resolve_resource_target(args, project_root)?;
    tokio::fs::create_dir_all(&t.parent_dir).await.map_err(err)?;
    let path = t.file_path.to_string_lossy().into_owned();
    let file = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&t.file_path)
        .await;
    let mut file = match file {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {
            return Err(format!("이미 존재하는 경로입니다: {path}"))
        }
        Err(e) => return Err(err(e)),
    };
    file.write_all(build_body(args).as_bytes()).await.map_err(err)?;
    Ok(CreatedResource { path })
}

// Modify an existing resource in place. Always writes a sibling backup
// (<file>.bak.<ISO-ts>) before overwriting so the brownfield change planner
// can never silently destroy hand-edited content. Errors if the file does
// not exist — callers should use create_resource for new files.
pub async fn modify_resource(
    args: &CreateResourceArgs,
    project_root: Option<&str>,
) -> Result<ModifiedResource, String> {
    validate_resource_name(&args.name, &args.kind)?;
    let t = resolve_resource_target(args, project_root)?;
    let path = t.file_path.to_string_lossy().into_owned();
    if !t.file_path.exists() {
        return Err(format!("수정 대상이 존재하지 않습니다: {path}"));
    }
    let stamp = super::headless::iso_now().replace([':', '.'], "-");
    let backup_path = format!("{path}.bak.{stamp}");
    let prev = tokio::fs::read_to_string(&t.file_path).await.map_err(err)?;
    tokio::fs::create_dir_all(&t.parent_dir).await.map_err(err)?;
    tokio::fs::write(&backup_path, prev).await.map_err(err)?;
    tokio::fs::write(&t.file_path, build_body(args)).await.map_err(err)?;
    Ok(ModifiedResource { path, backup_path })
}

pub fn register(r: &mut Registry) {
    r.add("writer:create_resource", |_app, args| async move {
        let a: CreateResourceArgs = arg(&args, 0)?;
        ok(create_resource(&a, super::app::project_root().as_deref()).await?)
    });
    r.add("writer:modify_resource", |_app, args| async move {
        let a: CreateResourceArgs = arg(&args, 0)?;
        ok(modify_resource(&a, super::app::project_root().as_deref()).await?)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(kind: &str, name: &str, body: &str) -> CreateResourceArgs {
        CreateResourceArgs {
            agent: if kind == "rule" { "cursor" } else { "claude" }.into(),
            scope: "project".into(),
            kind: kind.into(),
            name: name.into(),
            description: Some("say \"hi\"".into()),
            body: body.into(),
        }
    }

    #[test]
    fn bodies() {
        assert_eq!(
            build_body(&a("agent", "rev", "x")),
            "---\nname: rev\ndescription: \"say \\\"hi\\\"\"\n---\n\nx\n"
        );
        assert!(build_body(&a("rule", "r", "x\n")).starts_with("---\ndescription: \"say"));
        assert_eq!(build_body(&a("claudemd", "", "x")), "x\n");
    }

    #[tokio::test]
    async fn create_then_modify() {
        let d = std::env::temp_dir().join(format!("dripper-writer-{}", uuid::Uuid::new_v4()));
        let root = d.to_str().unwrap();
        let args = a("skill", "my-skill", "v1");
        assert!(modify_resource(&args, Some(root)).await.unwrap_err().starts_with("수정 대상이"));
        let c = create_resource(&args, Some(root)).await.unwrap();
        assert!(c.path.ends_with(".claude/skills/my-skill/SKILL.md"));
        assert!(create_resource(&args, Some(root)).await.unwrap_err().starts_with("이미 존재하는"));
        let m = modify_resource(&a("skill", "my-skill", "v2"), Some(root)).await.unwrap();
        assert!(std::fs::read_to_string(&m.backup_path).unwrap().ends_with("v1\n"));
        assert!(std::fs::read_to_string(&m.path).unwrap().ends_with("v2\n"));
        assert!(create_resource(&a("agent", "Bad Name", ""), Some(root)).await.is_err());
    }
}
