use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::core::{arg, dripper_home, err, home, ok, Registry};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    // Cap on how many job records the maestro store keeps (newest first).
    pub max_jobs: i64,
    // Shared time window (minutes) for the live tool-call widgets. Doubles as
    // the replay filter that drops primed transcript tails older than the window.
    pub pulse_window_min: i64,
    pub tape_max: i64,
    pub history_max: i64,
    pub skills_max: i64,
    pub relay_url: String,
    // Context-budget reset: threshold (% of the model's context window) for the
    // active claude session, and what to do when it's crossed at a turn boundary.
    pub context_limit_pct: i64,
    pub context_mode: String,
}

const CONTEXT_MODES: [&str; 3] = ["banner", "auto", "off"];

const BOUNDS: [(&str, i64, i64, i64); 6] = [
    ("maxJobs", 10, 1000, 100),
    ("pulseWindowMin", 5, 180, 30),
    ("tapeMax", 5, 200, 30),
    ("historyMax", 50, 2000, 600),
    ("skillsMax", 5, 200, 40),
    ("contextLimitPct", 10, 95, 70),
];

fn clamp(key: &str, v: Option<&Value>) -> i64 {
    let (_, min, max, default) = BOUNDS.iter().find(|b| b.0 == key).copied().unwrap_or(("", 0, 0, 0));
    let n = match v.and_then(Value::as_f64) {
        Some(f) if f.is_finite() => (f + 0.5).floor() as i64,
        _ => default,
    };
    n.clamp(min, max)
}

fn context_mode(v: Option<&Value>, fallback: &str) -> String {
    match v.and_then(Value::as_str) {
        Some(s) if CONTEXT_MODES.contains(&s) => s.into(),
        _ => fallback.into(),
    }
}

fn from_parsed(parsed: &Value) -> AppSettings {
    let g = |k: &str| parsed.get(k);
    AppSettings {
        max_jobs: clamp("maxJobs", g("maxJobs")),
        pulse_window_min: clamp("pulseWindowMin", g("pulseWindowMin")),
        tape_max: clamp("tapeMax", g("tapeMax")),
        history_max: clamp("historyMax", g("historyMax")),
        skills_max: clamp("skillsMax", g("skillsMax")),
        relay_url: g("relayUrl").and_then(Value::as_str).unwrap_or("").into(),
        context_limit_pct: clamp("contextLimitPct", g("contextLimitPct")),
        context_mode: context_mode(g("contextMode"), "banner"),
    }
}

// A key absent from the patch keeps the current value (JS `=== undefined`);
// a present-but-invalid number falls back to the default, as clamp() does there.
fn apply_patch(cur: &AppSettings, patch: &Value) -> AppSettings {
    let num = |k: &str, c: i64| match patch.get(k) {
        None => c,
        v => clamp(k, v),
    };
    AppSettings {
        max_jobs: num("maxJobs", cur.max_jobs),
        pulse_window_min: num("pulseWindowMin", cur.pulse_window_min),
        tape_max: num("tapeMax", cur.tape_max),
        history_max: num("historyMax", cur.history_max),
        skills_max: num("skillsMax", cur.skills_max),
        relay_url: patch
            .get("relayUrl")
            .and_then(Value::as_str)
            .map_or_else(|| cur.relay_url.clone(), String::from),
        context_limit_pct: num("contextLimitPct", cur.context_limit_pct),
        context_mode: context_mode(patch.get("contextMode"), &cur.context_mode),
    }
}

// get_settings()/relay_url() are called without an AppHandle, so resolve the
// same dir Tauri's app_data_dir() gives on macOS (data_dir/<identifier>).
fn settings_path() -> PathBuf {
    dirs::data_dir()
        .map(|d| d.join("com.gaiger.dripper.tauri"))
        .unwrap_or_else(|| dripper_home().join("userData"))
        .join("settings.json")
}

// Electron's userData; read (never written) once to seed a fresh install.
fn legacy_settings_path() -> PathBuf {
    home()
        .join("Library")
        .join("Application Support")
        .join("dripper")
        .join("settings.json")
}

static CACHE: LazyLock<Mutex<Option<AppSettings>>> = LazyLock::new(|| Mutex::new(None));

type ChangeHandler = Box<dyn Fn(&AppSettings) + Send + Sync>;
static ON_CHANGE: OnceLock<ChangeHandler> = OnceLock::new();

// Electron called maestro's retrimJobs() after every settings:set; maestro
// registers that here.
pub fn set_change_handler(f: impl Fn(&AppSettings) + Send + Sync + 'static) {
    let _ = ON_CHANGE.set(Box::new(f));
}

fn read_at(p: &Path, legacy: &Path) -> AppSettings {
    if !p.exists() && legacy.exists() {
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::copy(legacy, p);
    }
    let parsed = std::fs::read_to_string(p)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .unwrap_or(Value::Null);
    from_parsed(&parsed)
}

fn write_at(p: &Path, next: &AppSettings) -> Result<(), String> {
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).map_err(err)?;
    }
    let text = serde_json::to_string_pretty(next).map_err(err)?;
    std::fs::write(p, text).map_err(err)
}

fn load() -> AppSettings {
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    cache
        .get_or_insert_with(|| read_at(&settings_path(), &legacy_settings_path()))
        .clone()
}

fn set(patch: &Value) -> Result<AppSettings, String> {
    let next = apply_patch(&load(), patch);
    write_at(&settings_path(), &next)?;
    *CACHE.lock().unwrap_or_else(|e| e.into_inner()) = Some(next.clone());
    if let Some(f) = ON_CHANGE.get() {
        f(&next);
    }
    Ok(next)
}

pub async fn get_settings() -> Value {
    serde_json::to_value(load()).unwrap_or(Value::Null)
}

// Read by maestro at every job write so a changed cap takes effect without a restart.
pub fn max_jobs() -> i64 {
    load().max_jobs
}

pub fn relay_url() -> String {
    load().relay_url
}

pub fn register(r: &mut Registry) {
    r.add("settings:get", |_app, _args| async move { ok(load()) });
    r.add("settings:set", |_app, args| async move {
        let patch: Value = arg(&args, 0)?;
        ok(set(&patch)?)
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn defaults_and_clamping() {
        let s = from_parsed(&Value::Null);
        assert_eq!(s.max_jobs, 100);
        assert_eq!(s.context_mode, "banner");
        assert_eq!(s.relay_url, "");
        let s = from_parsed(&json!({ "maxJobs": 5000, "tapeMax": 7.5, "skillsMax": "x", "contextMode": "auto" }));
        assert_eq!(s.max_jobs, 1000);
        assert_eq!(s.tape_max, 8);
        assert_eq!(s.skills_max, 40);
        assert_eq!(s.context_mode, "auto");
    }

    #[test]
    fn patch_keeps_absent_keys() {
        let cur = from_parsed(&json!({ "maxJobs": 200, "relayUrl": "wss://a" }));
        let next = apply_patch(&cur, &json!({ "tapeMax": 1, "contextMode": "bogus", "historyMax": null }));
        assert_eq!(next.max_jobs, 200);
        assert_eq!(next.relay_url, "wss://a");
        assert_eq!(next.tape_max, 5);
        assert_eq!(next.history_max, 600);
        assert_eq!(next.context_mode, "banner");
        let v = serde_json::to_value(&next).unwrap();
        assert_eq!(v["pulseWindowMin"], 30);
        assert_eq!(v["contextLimitPct"], 70);
    }

    #[test]
    fn read_seeds_from_legacy_once() {
        let d = std::env::temp_dir().join(format!("dripper-settings-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        let legacy = d.join("legacy.json");
        std::fs::write(&legacy, r#"{"maxJobs":42,"relayUrl":"wss://r"}"#).unwrap();
        let p = d.join("new/settings.json");
        let s = read_at(&p, &legacy);
        assert_eq!(s.max_jobs, 42);
        assert!(p.exists());
        write_at(&p, &AppSettings { max_jobs: 11, ..s }).unwrap();
        assert_eq!(read_at(&p, &legacy).max_jobs, 11);
    }
}
