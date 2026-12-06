use std::collections::VecDeque;
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::Instant;

use rand::Rng;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::AppHandle;

use super::cli::{list_profiles, CliProfile};
use super::harness_paths::{resolve_resource_target, CreateResourceArgs};
use super::headless::{log_headless_trace, run_headless, HeadlessOpts, HeadlessResult, StdinMode};
use super::writer::{create_resource, modify_resource};
use crate::core::{arg, emit, ok, Registry};

#[path = "scaffold_prompts.rs"]
mod scaffold_prompts;
#[path = "scaffold_schema.rs"]
mod scaffold_schema;

use scaffold_prompts::{
    build_body_prompt, build_brownfield_skeleton_prompt, build_greenfield_skeleton_prompt, render_inventory,
    InventoryEntry, ModifyContext,
};
use scaffold_schema::{
    extract_json_object, validate_change_plan, validate_skeleton, ScaffoldResourceMeta, ValidatedChangePlan,
    ValidatedSkeleton,
};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ScaffoldPlanArgs {
    mode: String,
    agent: String,
    project_root: String,
    request: String,
    #[serde(default)]
    planner_profile_id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ScaffoldPlanResult {
    plan_id: String,
    mode: String,
    agent: String,
    project_root: String,
    request: String,
    planner_profile_id: String,
    // Greenfield only
    skeleton: Option<ValidatedSkeleton>,
    // Brownfield only
    change_plan: Option<ValidatedChangePlan>,
    inventory_entries: Vec<InventoryEntry>,
    raw_response: String,
    ms: u64,
    error: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ScaffoldGenerateArgs {
    plan_id: String,
    selected_indices: Vec<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ResourceBodyResult {
    index: usize,
    body_text: String,
    error: Option<String>,
    ms: u64,
}

#[derive(Debug, Deserialize)]
struct CommitResource {
    index: i64,
    body: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ScaffoldCommitArgs {
    plan_id: String,
    resources: Vec<CommitResource>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct CommittedResource {
    index: i64,
    path: String,
    action: String,
    backup_path: Option<String>,
    error: Option<String>,
}

const PLANNER_TIMEOUT_MS: u64 = 90_000;
const BODY_TIMEOUT_MS: u64 = 90_000;
const BODY_CONCURRENCY: usize = 4;
const MAX_CACHE: usize = 10;

#[derive(Debug, Clone)]
struct PlanAction {
    action: String,
    existing_path: Option<String>,
    modify_hint: Option<String>,
}

// Holds the validated plan + request so generate / commit can run without the
// renderer re-shipping it. Oldest evicted past MAX_CACHE. Lifetime is the
// process; on app restart the user just re-runs Stage 1.
#[derive(Debug, Clone)]
struct CachedPlan {
    result: ScaffoldPlanResult,
    // Same index space as selectedIndices and ScaffoldCommitArgs.resources.
    resources: Vec<ScaffoldResourceMeta>,
    actions: Vec<PlanAction>,
}

static PLAN_CACHE: LazyLock<Mutex<VecDeque<CachedPlan>>> = LazyLock::new(Default::default);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn remember_plan(plan: CachedPlan) {
    let mut cache = lock(&PLAN_CACHE);
    cache.retain(|p| p.result.plan_id != plan.result.plan_id);
    cache.push_back(plan);
    while cache.len() > MAX_CACHE {
        cache.pop_front();
    }
}

fn cached_plan(plan_id: &str) -> Result<CachedPlan, String> {
    lock(&PLAN_CACHE)
        .iter()
        .find(|p| p.result.plan_id == plan_id)
        .cloned()
        .ok_or_else(|| format!("알 수 없는 planId: {plan_id}"))
}

fn new_plan_id() -> String {
    const ALPHA: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut rng = rand::thread_rng();
    let tail: String = (0..4)
        .map(|_| ALPHA[rng.gen_range(0..ALPHA.len())] as char)
        .collect();
    format!("scaffold-{}-{tail}", chrono::Utc::now().timestamp_millis())
}

fn pick_planner<'a>(profiles: &'a [CliProfile], preferred: Option<&str>) -> Option<&'a CliProfile> {
    let headless = |p: &&CliProfile| !p.headless_args.is_empty();
    preferred
        .filter(|id| !id.is_empty())
        .and_then(|id| profiles.iter().find(|p| p.id == id))
        .filter(headless)
        .or_else(|| profiles.iter().find(headless))
}

fn entry(kind: &str, name: &str, path: &str) -> InventoryEntry {
    InventoryEntry {
        kind: kind.into(),
        name: name.into(),
        path: path.into(),
        description: None,
    }
}

async fn inventory_for(agent: &str, project_root: &str) -> Vec<InventoryEntry> {
    let mut out = Vec::new();
    if agent == "claude" {
        let cfg = super::claude::get_config(Some(project_root)).await;
        for s in std::iter::once(&cfg.global).chain(cfg.project.as_ref()).filter(|s| s.exists) {
            if let Some(p) = &s.claude_md_path {
                out.push(entry("claudemd", "", p));
            }
            out.extend(s.agents.iter().map(|a| entry("agent", &a.name, &a.path)));
            out.extend(s.commands.iter().map(|c| entry("command", &c.name, &c.path)));
            out.extend(s.skills.iter().map(|k| entry("skill", &k.name, &k.path)));
        }
    } else {
        let cfg = super::cursor::get_config(Some(project_root)).await;
        for s in std::iter::once(&cfg.global).chain(cfg.project.as_ref()).filter(|s| s.exists) {
            if let Some(p) = &s.agents_md_path {
                out.push(entry("agentsmd", "", p));
            }
            for r in &s.rules {
                let name = r.name.strip_suffix(".mdc").unwrap_or(&r.name);
                out.push(entry("rule", name, &r.path));
            }
            out.extend(s.skills.iter().map(|k| entry("skill", &k.name, &k.path)));
        }
    }
    out
}

fn clip(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn exit_code(r: &HeadlessResult) -> String {
    r.exit_code.map_or("null".into(), |c| c.to_string())
}

async fn run_profile(profile: &CliProfile, cwd: &str, prompt: String, timeout_ms: u64) -> HeadlessResult {
    run_headless(HeadlessOpts {
        cmd: profile.cmd.clone(),
        args: [profile.args.clone(), profile.headless_args.clone()].concat(),
        prompt,
        cwd: cwd.into(),
        timeout_ms: Some(timeout_ms),
        stdin_mode: Some(StdinMode::Stdin),
    })
    .await
}

struct PlannerOutput {
    raw: String,
    ms: u64,
    error: Option<String>,
}

async fn call_planner(profile: &CliProfile, project_root: &str, prompt: String, label: &str) -> PlannerOutput {
    let result = run_profile(profile, project_root, prompt.clone(), PLANNER_TIMEOUT_MS).await;
    log_headless_trace(label, &result, json!({ "profile": profile.label, "prompt": prompt })).await;
    if !result.ok && result.stdout.is_empty() {
        let error = if result.timed_out {
            "Planner timed out".to_string()
        } else {
            format!("Planner exit {}: {}", exit_code(&result), clip(&result.stderr, 400))
        };
        return PlannerOutput {
            raw: result.stderr,
            ms: result.ms,
            error: Some(error),
        };
    }
    PlannerOutput {
        raw: result.stdout,
        ms: result.ms,
        error: None,
    }
}

fn unparsed_warning() -> Vec<String> {
    vec!["could-not-parse-json".into()]
}

async fn plan(args: ScaffoldPlanArgs, profiles: &[CliProfile]) -> Result<ScaffoldPlanResult, String> {
    let planner = pick_planner(profiles, args.planner_profile_id.as_deref())
        .ok_or("헤드리스 호출 가능한 CLI 프로필이 없습니다 (headlessArgs 비어 있음)")?;
    let greenfield = args.mode == "greenfield";
    let mut inventory_entries = Vec::new();
    let prompt = if greenfield {
        build_greenfield_skeleton_prompt(&args.agent, &args.request)
    } else {
        inventory_entries = inventory_for(&args.agent, &args.project_root).await;
        let text = render_inventory(&inventory_entries);
        build_brownfield_skeleton_prompt(&args.agent, &args.request, &text)
    };
    let label = format!("scaffold-{}-{}", args.mode, planner.id);
    let r = call_planner(planner, &args.project_root, prompt, &label).await;
    let obj = extract_json_object(&r.raw);
    let mut result = ScaffoldPlanResult {
        plan_id: new_plan_id(),
        mode: args.mode.clone(),
        agent: args.agent.clone(),
        project_root: args.project_root,
        request: args.request,
        planner_profile_id: planner.id.clone(),
        skeleton: None,
        change_plan: None,
        inventory_entries,
        raw_response: r.raw,
        ms: r.ms,
        error: r.error,
    };
    let (resources, actions) = if greenfield {
        let skeleton = obj.map_or_else(
            || ValidatedSkeleton {
                resources: vec![],
                rationale: String::new(),
                warnings: unparsed_warning(),
            },
            |o| validate_skeleton(&o, &args.agent),
        );
        let resources = skeleton.resources.clone();
        let actions = resources
            .iter()
            .map(|_| PlanAction {
                action: "create".into(),
                existing_path: None,
                modify_hint: None,
            })
            .collect();
        result.skeleton = Some(skeleton);
        (resources, actions)
    } else {
        let change_plan = obj.map_or_else(
            || ValidatedChangePlan {
                items: vec![],
                rationale: String::new(),
                warnings: unparsed_warning(),
            },
            |o| validate_change_plan(&o, &args.agent),
        );
        let resources = change_plan.items.iter().map(|i| i.meta.clone()).collect();
        let actions = change_plan
            .items
            .iter()
            .map(|i| PlanAction {
                action: i.action.clone(),
                existing_path: i.existing_path.clone(),
                modify_hint: i.modify_hint.clone(),
            })
            .collect();
        result.change_plan = Some(change_plan);
        (resources, actions)
    };
    remember_plan(CachedPlan {
        result: result.clone(),
        resources,
        actions,
    });
    Ok(result)
}

fn emit_progress(app: &AppHandle, plan_id: &str, payload: Value) {
    let mut body = json!({ "planId": plan_id });
    if let (Some(b), Value::Object(p)) = (body.as_object_mut(), payload) {
        b.extend(p);
    }
    emit(app, "scaffold:progress", body);
}

// LLMs sometimes ignore "no fences" — strip a single top-level ``` ... ```
// wrapper if present. Inner fences are left alone.
static OUTER_FENCE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)\A```(?:markdown|md)?\s*\n(.*?)\n```\s*\z").unwrap());

fn strip_fences(s: &str) -> String {
    let trimmed = s.trim();
    match OUTER_FENCE_RE.captures(trimmed) {
        Some(c) => c[1].to_string(),
        None => trimmed.to_string(),
    }
}

struct GenState {
    queue: VecDeque<usize>,
    bodies: Vec<ResourceBodyResult>,
    completed: usize,
}

// Err = the file to modify couldn't be read; Electron's worker `continue`d
// past that item without an item-done event.
async fn generate_one(
    plan: &CachedPlan,
    planner: &CliProfile,
    plan_id: &str,
    idx: usize,
) -> Result<ResourceBodyResult, ResourceBodyResult> {
    let resource = &plan.resources[idx];
    let action = &plan.actions[idx];
    let mut modify = None;
    if action.action == "modify" {
        if let Some(p) = &action.existing_path {
            match tokio::fs::read_to_string(p).await {
                Ok(existing_body) => {
                    modify = Some(ModifyContext {
                        existing_body,
                        hint: action.modify_hint.clone().unwrap_or_default(),
                    })
                }
                Err(e) => {
                    return Err(ResourceBodyResult {
                        index: idx,
                        body_text: String::new(),
                        error: Some(format!("기존 파일 읽기 실패: Error: {e}")),
                        ms: 0,
                    })
                }
            }
        }
    }
    let siblings: Vec<&ScaffoldResourceMeta> = plan
        .resources
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != idx)
        .map(|(_, r)| r)
        .collect();
    let prompt = build_body_prompt(&plan.result.agent, &plan.result.request, resource, &siblings, modify.as_ref());
    let start = Instant::now();
    let headless = run_profile(planner, &plan.result.project_root, prompt, BODY_TIMEOUT_MS).await;
    log_headless_trace(
        &format!("scaffold-body-{}-{idx}", planner.id),
        &headless,
        json!({ "planId": plan_id, "resource": { "kind": resource.kind, "name": resource.name } }),
    )
    .await;
    let ms = start.elapsed().as_millis() as u64;
    if !headless.ok && headless.stdout.is_empty() {
        let error = if headless.timed_out {
            "Body generator timed out".to_string()
        } else {
            format!("Body generator exit {}: {}", exit_code(&headless), clip(&headless.stderr, 400))
        };
        return Ok(ResourceBodyResult {
            index: idx,
            body_text: String::new(),
            error: Some(error),
            ms,
        });
    }
    Ok(ResourceBodyResult {
        index: idx,
        body_text: strip_fences(&headless.stdout),
        error: None,
        ms,
    })
}

async fn generate_bodies(app: &AppHandle, args: ScaffoldGenerateArgs, profiles: &[CliProfile]) -> Result<Value, String> {
    let plan = cached_plan(&args.plan_id)?;
    let planner = pick_planner(profiles, Some(&plan.result.planner_profile_id))
        .ok_or("헤드리스 가능한 CLI 프로필이 없습니다")?;
    let selected: Vec<usize> = args
        .selected_indices
        .iter()
        .filter(|&&i| i >= 0 && (i as usize) < plan.resources.len())
        .map(|&i| i as usize)
        .filter(|&i| plan.actions[i].action != "reuse")
        .collect();
    let total = selected.len();
    let plan_id = args.plan_id.as_str();
    emit_progress(app, plan_id, json!({ "stage": 2, "status": "starting", "total": total, "current": 0 }));

    let state = tokio::sync::Mutex::new(GenState {
        queue: selected.into_iter().collect(),
        bodies: Vec::new(),
        completed: 0,
    });
    let worker = || async {
        loop {
            let (idx, completed) = {
                let mut s = state.lock().await;
                let Some(idx) = s.queue.pop_front() else { return };
                (idx, s.completed)
            };
            let resource = &plan.resources[idx];
            emit_progress(
                app,
                plan_id,
                json!({ "stage": 2, "status": "generating", "index": idx, "kind": resource.kind,
                        "name": resource.name, "completed": completed, "total": total }),
            );
            let outcome = generate_one(&plan, planner, plan_id, idx).await;
            let read_failed = outcome.is_err();
            let completed = {
                let mut s = state.lock().await;
                s.bodies.push(outcome.unwrap_or_else(|b| b));
                s.completed += 1;
                s.completed
            };
            if !read_failed {
                emit_progress(
                    app,
                    plan_id,
                    json!({ "stage": 2, "status": "item-done", "index": idx, "completed": completed, "total": total }),
                );
            }
        }
    };
    let workers: Vec<_> = (0..BODY_CONCURRENCY.min(total)).map(|_| worker()).collect();
    futures_util::future::join_all(workers).await;
    let mut bodies = state.into_inner().bodies;
    bodies.sort_by_key(|b| b.index);

    emit_progress(app, plan_id, json!({ "stage": 2, "status": "done", "total": total, "current": total }));
    Ok(json!({ "planId": args.plan_id, "bodies": bodies }))
}

struct Target {
    index: i64,
    final_path: String,
    action: &'static str,
    args: CreateResourceArgs,
}

async fn commit(app: &AppHandle, args: ScaffoldCommitArgs) -> Result<Value, String> {
    let plan = cached_plan(&args.plan_id)?;
    let root = plan.result.project_root.as_str();
    let safe_id: String = args.plan_id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
    // Created so progress consumers can confirm the IPC fired even on no-op
    // runs; writes go straight to their final paths and it's removed at the end.
    let staging_root = std::path::Path::new(root).join(format!(".dripper-scaffold-{safe_id}"));
    tokio::fs::create_dir_all(&staging_root).await.map_err(|e| e.to_string())?;

    let mut committed = Vec::new();
    emit_progress(
        app,
        &args.plan_id,
        json!({ "stage": 3, "status": "starting", "total": args.resources.len(), "current": 0 }),
    );

    // First pass: resolve each target path. A resolution failure is recorded
    // and skipped rather than aborting the batch.
    let mut targets = Vec::new();
    for r in &args.resources {
        let Some(i) = usize::try_from(r.index).ok().filter(|&i| i < plan.resources.len()) else {
            continue;
        };
        let resource = &plan.resources[i];
        let action = match plan.actions[i].action.as_str() {
            "reuse" => continue,
            "modify" => "modify",
            _ => "create",
        };
        let write_args = CreateResourceArgs {
            agent: plan.result.agent.clone(),
            scope: "project".into(),
            kind: resource.kind.clone(),
            name: resource.name.clone(),
            description: Some(resource.description.clone()),
            body: r.body.clone(),
        };
        match resolve_resource_target(&write_args, Some(root)) {
            Ok(t) => targets.push(Target {
                index: r.index,
                final_path: t.file_path.to_string_lossy().into_owned(),
                action,
                args: write_args,
            }),
            Err(e) => committed.push(CommittedResource {
                index: r.index,
                path: String::new(),
                action: action.into(),
                backup_path: None,
                error: Some(format!("Error: {e}")),
            }),
        }
    }

    // Second pass: write each. Partial writes are recorded and the user can
    // roll back via the undo list.
    let total = targets.len();
    for (n, t) in targets.iter().enumerate() {
        emit_progress(
            app,
            &args.plan_id,
            json!({ "stage": 3, "status": "writing", "index": t.index, "kind": t.args.kind,
                    "name": t.args.name, "current": n + 1, "total": total }),
        );
        let outcome = if t.action == "create" {
            create_resource(&t.args, Some(root)).await.map(|_| None)
        } else {
            modify_resource(&t.args, Some(root)).await.map(|m| Some(m.backup_path))
        };
        let (backup_path, error) = match outcome {
            Ok(b) => (b, None),
            Err(e) => (None, Some(format!("Error: {e}"))),
        };
        committed.push(CommittedResource {
            index: t.index,
            path: t.final_path.clone(),
            action: t.action.into(),
            backup_path,
            error,
        });
    }

    let _ = tokio::fs::remove_dir_all(&staging_root).await;
    emit_progress(
        app,
        &args.plan_id,
        json!({ "stage": 3, "status": "done", "total": total, "current": total }),
    );
    Ok(json!({ "planId": args.plan_id, "committed": committed }))
}

async fn rollback(paths: Vec<String>) -> Value {
    let mut deleted = Vec::new();
    for p in paths {
        if tokio::fs::remove_file(&p).await.is_ok() {
            deleted.push(p);
        }
    }
    json!({ "deleted": deleted })
}

pub fn register(r: &mut Registry) {
    r.add("scaffold:plan", |_app, args| async move {
        let a: ScaffoldPlanArgs = arg(&args, 0)?;
        let profiles = list_profiles().await;
        ok(plan(a, &profiles).await?)
    });
    r.add("scaffold:generate_bodies", |app, args| async move {
        let a: ScaffoldGenerateArgs = arg(&args, 0)?;
        let profiles = list_profiles().await;
        ok(generate_bodies(&app, a, &profiles).await?)
    });
    r.add("scaffold:commit", |app, args| async move {
        let a: ScaffoldCommitArgs = arg(&args, 0)?;
        ok(commit(&app, a).await?)
    });
    r.add("scaffold:rollback", |_app, args| async move {
        let paths: Vec<String> = arg(&args, 0)?;
        ok(rollback(paths).await)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(id: &str, headless: bool) -> CliProfile {
        CliProfile {
            id: id.into(),
            label: id.into(),
            cmd: id.into(),
            args: vec![],
            md_root: None,
            format: "claude".into(),
            builtin: false,
            order: 0.0,
            headless_args: if headless { vec!["--print".into()] } else { vec![] },
        }
    }

    #[test]
    fn strips_only_outer_fence() {
        assert_eq!(strip_fences("```markdown\n# A\n```"), "# A");
        assert_eq!(strip_fences("  ```\nx\n```\n  "), "x");
        assert_eq!(strip_fences("# T\n```js\ncode\n```"), "# T\n```js\ncode\n```");
    }

    #[test]
    fn picks_preferred_headless_planner_or_first_headless() {
        let ps = vec![profile("a", false), profile("b", true), profile("c", true)];
        assert_eq!(pick_planner(&ps, Some("c")).unwrap().id, "c");
        assert_eq!(pick_planner(&ps, Some("a")).unwrap().id, "b");
        assert_eq!(pick_planner(&ps, None).unwrap().id, "b");
        assert!(pick_planner(&ps[..1], None).is_none());
    }

    #[test]
    fn plan_cache_evicts_oldest() {
        let base = ScaffoldPlanResult {
            plan_id: String::new(),
            mode: "greenfield".into(),
            agent: "claude".into(),
            project_root: "/p".into(),
            request: String::new(),
            planner_profile_id: "b".into(),
            skeleton: None,
            change_plan: None,
            inventory_entries: vec![],
            raw_response: String::new(),
            ms: 0,
            error: None,
        };
        for i in 0..(MAX_CACHE + 2) {
            let mut result = base.clone();
            result.plan_id = format!("evict-test-{i}");
            remember_plan(CachedPlan { result, resources: vec![], actions: vec![] });
        }
        assert!(cached_plan("evict-test-0").is_err());
        assert!(cached_plan(&format!("evict-test-{}", MAX_CACHE + 1)).is_ok());
    }

    #[test]
    fn plan_result_serializes_camel_case() {
        let r = ScaffoldPlanResult {
            plan_id: "p".into(),
            mode: "brownfield".into(),
            agent: "cursor".into(),
            project_root: "/p".into(),
            request: "r".into(),
            planner_profile_id: "b".into(),
            skeleton: None,
            change_plan: None,
            inventory_entries: vec![],
            raw_response: "raw".into(),
            ms: 5,
            error: None,
        };
        let v = serde_json::to_value(&r).unwrap();
        for k in ["planId", "plannerProfileId", "changePlan", "inventoryEntries", "rawResponse", "projectRoot"] {
            assert!(v.get(k).is_some(), "{k}");
        }
        assert!(v["skeleton"].is_null());
    }

    #[tokio::test]
    async fn rollback_reports_only_deleted() {
        let dir = std::env::temp_dir().join(format!("scaffold-test-{}", new_plan_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("a.md");
        std::fs::write(&f, "x").unwrap();
        let f = f.to_string_lossy().into_owned();
        let v = rollback(vec![f.clone(), dir.join("missing").to_string_lossy().into_owned()]).await;
        assert_eq!(v, json!({ "deleted": [f] }));
        let _ = std::fs::remove_dir_all(dir);
    }
}
