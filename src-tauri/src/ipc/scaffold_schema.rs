use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

// Shared meta for a single resource the LLM proposes. Used by both
// greenfield ("scaffold this empty project") and brownfield ("plan changes
// against this existing project") flows.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ScaffoldResourceMeta {
    pub kind: String,
    // kebab-case. Empty string for claudemd / agentsmd.
    pub name: String,
    pub description: String,
    // 2-3 sentence brief of what this resource does. Fed back into the body
    // generator at Stage 2.
    pub purpose: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ChangePlanItem {
    #[serde(flatten)]
    pub meta: ScaffoldResourceMeta,
    pub action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub existing_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modify_hint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ValidatedSkeleton {
    pub resources: Vec<ScaffoldResourceMeta>,
    pub rationale: String,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ValidatedChangePlan {
    pub items: Vec<ChangePlanItem>,
    pub rationale: String,
    pub warnings: Vec<String>,
}

static FENCE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)```(?:json)?\s*(.*?)```").unwrap());
static KEBAB_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z][a-z0-9]*(-[a-z0-9]+)*$").unwrap());
static NON_ALNUM_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^a-z0-9]+").unwrap());

// Extracts the first valid JSON object from arbitrary LLM output, tolerating
// markdown fences and surrounding prose. Returns None if nothing parses.
pub fn extract_json_object(text: &str) -> Option<Map<String, Value>> {
    if text.is_empty() {
        return None;
    }
    let trimmed = text.trim();
    let mut candidates = Vec::new();
    if let Some(c) = FENCE_RE.captures(trimmed) {
        candidates.push(c.get(1).map_or("", |m| m.as_str()));
    }
    if let (Some(s), Some(e)) = (trimmed.find('{'), trimmed.rfind('}')) {
        if e > s {
            candidates.push(&trimmed[s..=e]);
        }
    }
    candidates.push(trimmed);
    candidates
        .into_iter()
        .find_map(|c| match serde_json::from_str::<Value>(c) {
            Ok(Value::Object(m)) => Some(m),
            _ => None,
        })
}

// Forgive common LLM mistakes in resource names — spaces, underscores,
// PascalCase, leading digits — by normalizing to kebab-case.
pub fn normalize_name(raw: &str) -> String {
    let s = raw.trim().to_lowercase();
    let s = NON_ALNUM_RE.replace_all(&s, "-");
    let s = s.trim_matches('-').to_string();
    if s.is_empty() {
        return s;
    }
    let s = if s.starts_with(|c: char| c.is_ascii_digit()) {
        format!("r-{s}")
    } else {
        s
    };
    if s.len() > 64 {
        s[..64].trim_end_matches('-').to_string()
    } else {
        s
    }
}

fn allowed_kinds_for(agent: &str) -> &'static [&'static str] {
    if agent == "claude" {
        &["claudemd", "agent", "command", "skill"]
    } else {
        &["agentsmd", "agent", "command", "skill", "rule"]
    }
}

fn coerce_kind(raw: Option<&Value>) -> Option<String> {
    let k = raw?.as_str()?.to_lowercase();
    ["claudemd", "agentsmd", "agent", "command", "skill", "rule"]
        .contains(&k.as_str())
        .then_some(k)
}

fn coerce_tools(raw: Option<&Value>) -> Option<Vec<String>> {
    let out: Vec<String> = raw?
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect();
    (!out.is_empty()).then_some(out)
}

fn trimmed_str(o: &Map<String, Value>, k: &str) -> String {
    o.get(k).and_then(Value::as_str).map_or(String::new(), |s| s.trim().to_string())
}

fn coerce_meta(raw: &Value, agent: &str) -> Option<ScaffoldResourceMeta> {
    let o = raw.as_object()?;
    let kind = coerce_kind(o.get("kind"))?;
    if !allowed_kinds_for(agent).contains(&kind.as_str()) {
        return None;
    }
    let needs_name = kind != "claudemd" && kind != "agentsmd";
    let name = if needs_name {
        normalize_name(o.get("name").and_then(Value::as_str).unwrap_or(""))
    } else {
        String::new()
    };
    if needs_name && name.is_empty() {
        return None;
    }
    let purpose = trimmed_str(o, "purpose");
    if purpose.is_empty() {
        return None;
    }
    let tools = if kind == "agent" { coerce_tools(o.get("tools")) } else { None };
    Some(ScaffoldResourceMeta {
        description: trimmed_str(o, "description"),
        kind,
        name,
        purpose,
        tools,
    })
}

fn rationale(o: &Map<String, Value>) -> String {
    o.get("rationale").and_then(Value::as_str).unwrap_or("").to_string()
}

pub fn validate_skeleton(o: &Map<String, Value>, agent: &str) -> ValidatedSkeleton {
    let mut warnings = Vec::new();
    let list = o.get("resources").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut cleaned = Vec::new();
    let mut seen = HashSet::new();
    let mut claudemd_seen = false;
    let mut agentsmd_seen = false;
    for (i, raw) in list.iter().enumerate() {
        let Some(meta) = coerce_meta(raw, agent) else {
            warnings.push(format!("dropped:bad-entry-{i}"));
            continue;
        };
        match meta.kind.as_str() {
            "claudemd" => {
                if claudemd_seen {
                    warnings.push("dropped:duplicate-claudemd".into());
                    continue;
                }
                claudemd_seen = true;
            }
            "agentsmd" => {
                if agentsmd_seen {
                    warnings.push("dropped:duplicate-agentsmd".into());
                    continue;
                }
                agentsmd_seen = true;
            }
            _ => {
                let key = format!("{}:{}", meta.kind, meta.name);
                if !seen.insert(key.clone()) {
                    warnings.push(format!("dropped:duplicate-{key}"));
                    continue;
                }
            }
        }
        cleaned.push(meta);
    }
    // Defensive: normalize_name should already produce valid kebab-case, but a
    // writer rejection would cascade into a half-written tree.
    let resources = cleaned
        .into_iter()
        .filter(|m| {
            if m.kind == "claudemd" || m.kind == "agentsmd" || KEBAB_RE.is_match(&m.name) {
                return true;
            }
            warnings.push(format!("dropped:invalid-name-{}-{}", m.kind, m.name));
            false
        })
        .collect();
    ValidatedSkeleton {
        resources,
        rationale: rationale(o),
        warnings,
    }
}

fn coerce_change_plan_item(raw: &Value, agent: &str) -> Option<ChangePlanItem> {
    let meta = coerce_meta(raw, agent)?;
    let o = raw.as_object()?;
    let action = o.get("action")?.as_str()?.to_lowercase();
    if !["create", "modify", "reuse"].contains(&action.as_str()) {
        return None;
    }
    let existing_path = o
        .get("existingPath")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(String::from);
    if action != "create" && existing_path.is_none() {
        return None;
    }
    let modify_hint = Some(trimmed_str(o, "modifyHint")).filter(|s| !s.is_empty());
    Some(ChangePlanItem {
        meta,
        action,
        existing_path,
        modify_hint,
    })
}

pub fn validate_change_plan(o: &Map<String, Value>, agent: &str) -> ValidatedChangePlan {
    let mut warnings = Vec::new();
    let mut items = Vec::new();
    let list = o.get("items").and_then(Value::as_array).cloned().unwrap_or_default();
    for (i, raw) in list.iter().enumerate() {
        match coerce_change_plan_item(raw, agent) {
            Some(item) => items.push(item),
            None => warnings.push(format!("dropped:bad-item-{i}")),
        }
    }
    ValidatedChangePlan {
        items,
        rationale: rationale(o),
        warnings,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn obj(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn extracts_json_from_fences_and_prose() {
        assert_eq!(extract_json_object("```json\n{\"a\":1}\n```").unwrap()["a"], 1);
        assert_eq!(extract_json_object("here: {\"b\":2} ok").unwrap()["b"], 2);
        assert!(extract_json_object("[1,2]").is_none());
        assert!(extract_json_object("").is_none());
    }

    #[test]
    fn normalizes_names() {
        assert_eq!(normalize_name("  My Cool_Agent "), "my-cool-agent");
        assert_eq!(normalize_name("9lives"), "r-9lives");
        assert_eq!(normalize_name("--"), "");
        assert_eq!(normalize_name(&"a-".repeat(40)).len(), 63);
    }

    #[test]
    fn skeleton_drops_bad_and_duplicate_entries() {
        let raw = obj(json!({
            "resources": [
                {"kind":"claudemd","purpose":"route","description":" d "},
                {"kind":"CLAUDEMD","purpose":"again"},
                {"kind":"agent","name":"Front End","purpose":"ui","tools":["Read"," ",3]},
                {"kind":"agent","name":"front-end","purpose":"dup"},
                {"kind":"rule","name":"x","purpose":"cursor only"},
                {"kind":"skill","name":"s","purpose":""}
            ],
            "rationale": "why"
        }));
        let v = validate_skeleton(&raw, "claude");
        assert_eq!(v.resources.len(), 2);
        assert_eq!(v.resources[0].description, "d");
        assert_eq!(v.resources[1].name, "front-end");
        assert_eq!(v.resources[1].tools, Some(vec!["Read".to_string()]));
        assert_eq!(
            v.warnings,
            vec![
                "dropped:duplicate-claudemd",
                "dropped:duplicate-agent:front-end",
                "dropped:bad-entry-4",
                "dropped:bad-entry-5"
            ]
        );
        assert_eq!(v.rationale, "why");
    }

    #[test]
    fn change_plan_requires_existing_path_for_modify_and_reuse() {
        let raw = obj(json!({
            "items": [
                {"action":"Create","kind":"rule","name":"r","purpose":"p"},
                {"action":"modify","kind":"agentsmd","purpose":"p","existingPath":"/a","modifyHint":"  h "},
                {"action":"reuse","kind":"skill","name":"s","purpose":"p"},
                {"action":"delete","kind":"skill","name":"s","purpose":"p"}
            ]
        }));
        let v = validate_change_plan(&raw, "cursor");
        assert_eq!(v.items.len(), 2);
        assert_eq!(v.items[0].action, "create");
        assert_eq!(v.items[1].modify_hint.as_deref(), Some("h"));
        assert_eq!(v.warnings, vec!["dropped:bad-item-2", "dropped:bad-item-3"]);
        let s = serde_json::to_value(&v.items[1]).unwrap();
        assert_eq!(s["existingPath"], "/a");
        assert_eq!(s["kind"], "agentsmd");
        assert!(s.get("tools").is_none());
    }
}
