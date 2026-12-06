use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use rand::Rng;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::Mutex;

use crate::core::{arg, dripper_home, err, home, ok, Registry};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CliProfile {
    pub id: String,
    pub label: String,
    pub cmd: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub md_root: Option<String>,
    pub format: String,
    #[serde(default)]
    pub builtin: bool,
    #[serde(default)]
    pub order: f64,
    /// Args to append for one-shot/headless invocation (e.g. ["--print"]).
    /// Empty = this CLI cannot be used as the LLM router.
    #[serde(default)]
    pub headless_args: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProfilePatch {
    id: Option<String>,
    label: Option<String>,
    cmd: Option<String>,
    args: Option<Value>,
    md_root: Option<String>,
    format: Option<String>,
    order: Option<Value>,
    headless_args: Option<Value>,
}

#[derive(Debug, Deserialize)]
struct OrderEntry {
    id: String,
    order: f64,
}

const FORMATS: [&str; 6] = ["claude", "cursor", "agy", "codex", "single-file", "none"];

static STORE_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

fn store_path() -> PathBuf {
    dripper_home().join("cli-profiles.json")
}

// The Electron app's store; read (never written) once to seed a fresh install.
fn legacy_store_path() -> PathBuf {
    home().join(".dripper").join("cli-profiles.json")
}

fn builtin(id: &str, cmd: &str, md_root: &str, format: &str, order: f64, headless: &[&str]) -> CliProfile {
    CliProfile {
        id: format!("builtin-{id}"),
        label: id.into(),
        cmd: cmd.into(),
        args: vec![],
        md_root: Some(md_root.into()),
        format: format.into(),
        builtin: true,
        order,
        headless_args: headless.iter().map(|s| s.to_string()).collect(),
    }
}

// Seeded only on a fresh install (no store file yet). Exactly the four tracked
// harness CLIs, in display order: CLAUDE · CURSOR · AGY · CODEX.
fn builtin_profiles() -> Vec<CliProfile> {
    vec![
        builtin("claude", "d_claude", ".claude", "claude", 0.0, &["--print"]),
        builtin("cursor", "cursor-agent", ".cursor", "cursor", 1.0, &[]),
        builtin("agy", "agy", "GEMINI.md", "agy", 2.0, &[]),
        builtin("codex", "codex", "AGENTS.md", "codex", 3.0, &[]),
    ]
}

async fn read_store_at(store: &Path, legacy: &Path) -> Vec<CliProfile> {
    if !store.exists() {
        // First-time setup only — seed from the Electron store if present, else
        // builtins. After that, the JSON file is authoritative; if the user
        // deletes a builtin, it stays deleted.
        if let Some(dir) = store.parent() {
            let _ = tokio::fs::create_dir_all(dir).await;
        }
        if !(legacy.exists() && tokio::fs::copy(legacy, store).await.is_ok()) {
            let _ = write_store_at(store, &builtin_profiles()).await;
            return builtin_profiles();
        }
    }
    let Ok(raw) = tokio::fs::read_to_string(store).await else {
        return builtin_profiles();
    };
    let Ok(mut parsed) = serde_json::from_str::<Vec<CliProfile>>(&raw) else {
        return builtin_profiles();
    };
    if migrate_profiles(&mut parsed) {
        let _ = write_store_at(store, &parsed).await;
    }
    sort_by_order(&mut parsed);
    parsed
}

fn sort_by_order(p: &mut [CliProfile]) {
    p.sort_by(|a, b| a.order.partial_cmp(&b.order).unwrap_or(std::cmp::Ordering::Equal));
}

// In-place store migrations applied on read so existing profiles pick up new
// Studio identities without the user re-editing them.
//   1. Gemini CLI → `agy` (Antigravity): old `format:"gemini"` (and the
//      `gemini` command/id on older installs) rewrite to the new identity.
//   2. codex: a codex profile registered before the "codex" Studio format
//      existed was saved as `format:"none"`. Promote it so Pulse/history track it.
fn migrate_profiles(profiles: &mut [CliProfile]) -> bool {
    let mut changed = false;
    for p in profiles.iter_mut() {
        if p.format == "gemini" {
            p.format = "agy".into();
            changed = true;
        }
        if p.id == "builtin-gemini" {
            p.id = "builtin-agy".into();
            changed = true;
        }
        if p.cmd == "gemini" {
            p.cmd = "agy".into();
            changed = true;
        }
        if p.cmd == "codex" && p.format == "none" {
            p.format = "codex".into();
            p.md_root.get_or_insert_with(|| "AGENTS.md".into());
            changed = true;
        }
    }
    changed
}

async fn write_store_at(store: &Path, profiles: &[CliProfile]) -> Result<(), String> {
    if let Some(dir) = store.parent() {
        tokio::fs::create_dir_all(dir).await.map_err(err)?;
    }
    let text = serde_json::to_string_pretty(profiles).map_err(err)?;
    tokio::fs::write(store, text).await.map_err(err)
}

fn string_list(v: &Option<Value>) -> Option<Vec<String>> {
    let arr = v.as_ref()?.as_array()?;
    Some(
        arr.iter()
            .map(|x| match x {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            })
            .collect(),
    )
}

fn new_profile_id() -> String {
    const ALPHABET: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut rng = rand::thread_rng();
    let suffix: String = (0..6)
        .map(|_| ALPHABET[rng.gen_range(0..ALPHABET.len())] as char)
        .collect();
    format!("profile-{}-{suffix}", chrono::Utc::now().timestamp_millis())
}

fn sanitize_incoming(p: ProfilePatch, existing: Option<&CliProfile>) -> Result<CliProfile, String> {
    let id = p
        .id
        .or_else(|| existing.map(|e| e.id.clone()))
        .unwrap_or_else(new_profile_id);
    let label = p
        .label
        .or_else(|| existing.map(|e| e.label.clone()))
        .unwrap_or_default()
        .trim()
        .to_string();
    if label.is_empty() {
        return Err("label is required".into());
    }
    let cmd = p
        .cmd
        .or_else(|| existing.map(|e| e.cmd.clone()))
        .unwrap_or_default()
        .trim()
        .to_string();
    if cmd.is_empty() {
        return Err("cmd is required".into());
    }
    let args = string_list(&p.args)
        .or_else(|| existing.map(|e| e.args.clone()))
        .unwrap_or_default();
    let format = p
        .format
        .or_else(|| existing.map(|e| e.format.clone()))
        .unwrap_or_else(|| "none".into());
    if !FORMATS.contains(&format.as_str()) {
        return Err(format!("invalid format: {format}"));
    }
    let mut md_root = p.md_root.or_else(|| existing.and_then(|e| e.md_root.clone()));
    if format == "none" {
        md_root = None;
    } else if md_root.as_deref().map_or(true, |m| m.trim().is_empty()) {
        md_root = Some(
            match format.as_str() {
                "claude" => ".claude",
                "cursor" => ".cursor",
                "agy" => "GEMINI.md",
                _ => "AGENTS.md",
            }
            .into(),
        );
    }
    let md_root = md_root.map(|m| m.trim().to_string());
    let order = p
        .order
        .and_then(|v| v.as_f64())
        .or_else(|| existing.map(|e| e.order))
        .unwrap_or_else(|| chrono::Utc::now().timestamp_millis() as f64);
    let headless_args = string_list(&p.headless_args)
        .or_else(|| existing.map(|e| e.headless_args.clone()))
        .unwrap_or_default();
    Ok(CliProfile {
        id,
        label,
        cmd,
        args,
        md_root,
        format,
        builtin: existing.is_some_and(|e| e.builtin),
        order,
        headless_args,
    })
}

async fn save_profile_at(store: &Path, legacy: &Path, payload: ProfilePatch) -> Result<CliProfile, String> {
    let mut profiles = read_store_at(store, legacy).await;
    let existing = payload
        .id
        .as_ref()
        .and_then(|id| profiles.iter().find(|p| &p.id == id))
        .cloned();
    let next = sanitize_incoming(payload, existing.as_ref())?;
    match profiles.iter_mut().find(|p| p.id == next.id) {
        Some(slot) => {
            let builtin = slot.builtin;
            *slot = CliProfile { builtin, ..next.clone() };
        }
        None => profiles.push(next.clone()),
    }
    write_store_at(store, &profiles).await?;
    Ok(next)
}

async fn delete_profile_at(store: &Path, legacy: &Path, id: &str) -> Result<bool, String> {
    let profiles = read_store_at(store, legacy).await;
    if !profiles.iter().any(|p| p.id == id) {
        return Ok(false);
    }
    let rest: Vec<CliProfile> = profiles.into_iter().filter(|p| p.id != id).collect();
    write_store_at(store, &rest).await?;
    Ok(true)
}

async fn reorder_profiles_at(
    store: &Path,
    legacy: &Path,
    ordered: Vec<OrderEntry>,
) -> Result<Vec<CliProfile>, String> {
    let mut profiles = read_store_at(store, legacy).await;
    for OrderEntry { id, order } in ordered {
        if let Some(p) = profiles.iter_mut().find(|p| p.id == id) {
            p.order = order;
        }
    }
    sort_by_order(&mut profiles);
    write_store_at(store, &profiles).await?;
    Ok(profiles)
}

pub async fn list_profiles() -> Vec<CliProfile> {
    let _g = STORE_LOCK.lock().await;
    read_store_at(&store_path(), &legacy_store_path()).await
}

pub fn register(r: &mut Registry) {
    r.add("cli:list_profiles", |_app, _args| async move { ok(list_profiles().await) });
    r.add("cli:save_profile", |_app, args| async move {
        let payload: Option<ProfilePatch> = arg(&args, 0)?;
        let _g = STORE_LOCK.lock().await;
        ok(save_profile_at(&store_path(), &legacy_store_path(), payload.unwrap_or_default()).await?)
    });
    r.add("cli:delete_profile", |_app, args| async move {
        let id: String = arg(&args, 0)?;
        let _g = STORE_LOCK.lock().await;
        ok(delete_profile_at(&store_path(), &legacy_store_path(), &id).await?)
    });
    r.add("cli:reorder_profiles", |_app, args| async move {
        let ordered: Vec<OrderEntry> = arg(&args, 0)?;
        let _g = STORE_LOCK.lock().await;
        ok(reorder_profiles_at(&store_path(), &legacy_store_path(), ordered).await?)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp() -> PathBuf {
        let d = std::env::temp_dir().join(format!("dripper-cli-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[tokio::test]
    async fn seeds_builtins_then_persists() {
        let d = tmp();
        let store = d.join("store/cli-profiles.json");
        let legacy = d.join("missing.json");
        let p = read_store_at(&store, &legacy).await;
        assert_eq!(p.len(), 4);
        assert_eq!(p[0].id, "builtin-claude");
        assert!(store.exists());
        let raw: Value = serde_json::from_str(&std::fs::read_to_string(&store).unwrap()).unwrap();
        assert_eq!(raw[0]["headlessArgs"][0], "--print");
        assert_eq!(raw[3]["mdRoot"], "AGENTS.md");
    }

    #[tokio::test]
    async fn seeds_from_legacy_and_migrates() {
        let d = tmp();
        let store = d.join("cli-profiles.json");
        let legacy = d.join("legacy.json");
        std::fs::write(
            &legacy,
            r#"[{"id":"builtin-gemini","label":"g","cmd":"gemini","args":[],"mdRoot":"GEMINI.md","format":"gemini","builtin":true,"order":1},
               {"id":"x","label":"c","cmd":"codex","args":[],"mdRoot":null,"format":"none","builtin":false,"order":0,"headlessArgs":[]}]"#,
        )
        .unwrap();
        let p = read_store_at(&store, &legacy).await;
        assert_eq!(p[0].format, "codex");
        assert_eq!(p[0].md_root.as_deref(), Some("AGENTS.md"));
        assert_eq!(p[1].id, "builtin-agy");
        assert_eq!(p[1].cmd, "agy");
        assert_eq!(p[1].format, "agy");
        let legacy_raw = std::fs::read_to_string(&legacy).unwrap();
        assert!(legacy_raw.contains("gemini"));
    }

    #[tokio::test]
    async fn save_delete_reorder() {
        let d = tmp();
        let store = d.join("cli-profiles.json");
        let legacy = d.join("none.json");
        let patch: ProfilePatch = serde_json::from_value(serde_json::json!({
            "label": " mine ", "cmd": "foo", "args": ["a", 1], "format": "claude", "mdRoot": "  "
        }))
        .unwrap();
        let saved = save_profile_at(&store, &legacy, patch).await.unwrap();
        assert!(saved.id.starts_with("profile-"));
        assert_eq!(saved.label, "mine");
        assert_eq!(saved.args, vec!["a", "1"]);
        assert_eq!(saved.md_root.as_deref(), Some(".claude"));
        assert!(!saved.builtin);

        let patch: ProfilePatch =
            serde_json::from_value(serde_json::json!({ "id": "builtin-claude", "label": "cl" })).unwrap();
        let upd = save_profile_at(&store, &legacy, patch).await.unwrap();
        assert!(upd.builtin);
        assert_eq!(upd.cmd, "d_claude");

        let bad: ProfilePatch =
            serde_json::from_value(serde_json::json!({ "label": "x", "cmd": "y", "format": "zz" })).unwrap();
        assert_eq!(
            save_profile_at(&store, &legacy, bad).await.unwrap_err(),
            "invalid format: zz"
        );

        assert!(delete_profile_at(&store, &legacy, "builtin-agy").await.unwrap());
        assert!(!delete_profile_at(&store, &legacy, "builtin-agy").await.unwrap());

        let next = reorder_profiles_at(
            &store,
            &legacy,
            vec![OrderEntry { id: "builtin-codex".into(), order: -1.0 }],
        )
        .await
        .unwrap();
        assert_eq!(next[0].id, "builtin-codex");
        assert_eq!(read_store_at(&store, &legacy).await.len(), 4);
    }

    #[test]
    fn none_format_clears_md_root() {
        let p = sanitize_incoming(
            ProfilePatch {
                label: Some("l".into()),
                cmd: Some("c".into()),
                md_root: Some("X".into()),
                ..Default::default()
            },
            None,
        )
        .unwrap();
        assert_eq!(p.format, "none");
        assert_eq!(p.md_root, None);
    }
}
