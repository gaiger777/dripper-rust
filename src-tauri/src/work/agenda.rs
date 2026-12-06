use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::Value;

use super::local_store::WorkLocalStore;
use super::now_iso;
use super::types::{
    AgendaCluster, AgendaSection, ClusterRow, SourceFilter, WorkAgenda, WorkAgendaArgs, WorkItem,
};

const SECTIONS: [(&str, &str); 3] = [
    ("jira", "JIRA"),
    ("confluence", "Confluence"),
    ("onedrive", "OneDrive"),
];
const DEFAULT_LIMIT: f64 = 100.0;
const MAX_LIMIT: f64 = 500.0;

fn status_key(item: &WorkItem) -> String {
    item.metadata
        .pointer("/fields/status/name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("unknown")
        .to_string()
}

// Canonical composition for Hangul only: macOS readdir returns Hangul
// filenames in NFD (e.g. "박" as ㅂ+ㅏ+ㄱ jamo) while keyboard input is NFC.
// There is no unicode-normalization crate here, so non-Hangul combining marks
// are left decomposed.
fn compose_hangul(s: &str) -> String {
    const S_BASE: u32 = 0xAC00;
    const L_BASE: u32 = 0x1100;
    const V_BASE: u32 = 0x1161;
    const T_BASE: u32 = 0x11A7;
    let mut out: Vec<char> = Vec::with_capacity(s.len());
    for c in s.chars() {
        let cp = c as u32;
        if let Some(&prev) = out.last() {
            let p = prev as u32;
            if (L_BASE..L_BASE + 19).contains(&p) && (V_BASE..V_BASE + 21).contains(&cp) {
                let lv = S_BASE + ((p - L_BASE) * 21 + (cp - V_BASE)) * 28;
                *out.last_mut().unwrap() = char::from_u32(lv).unwrap_or(prev);
                continue;
            }
            if (S_BASE..S_BASE + 11172).contains(&p)
                && (p - S_BASE) % 28 == 0
                && (T_BASE + 1..T_BASE + 28).contains(&cp)
            {
                *out.last_mut().unwrap() = char::from_u32(p + (cp - T_BASE)).unwrap_or(prev);
                continue;
            }
        }
        out.push(c);
    }
    out.into_iter().collect()
}

// Normalize both sides of search comparison.
// - NFC (Hangul): see compose_hangul.
// - Lowercase: case-insensitive match for ASCII.
// - Whitespace + ZW chars stripped: NBSP, ZWSP, ZWNJ, ZWJ, BOM, etc. — handles
//   SharePoint/OneDrive shared folder names with non-standard spaces, and lets
//   CJK users break naturally ("박 일수" matches "박일수공유" too).
fn normalize_for_search(s: Option<&str>) -> String {
    let Some(s) = s.filter(|s| !s.is_empty()) else {
        return String::new();
    };
    compose_hangul(s)
        .to_lowercase()
        .chars()
        .filter(|c| {
            !(c.is_whitespace() || matches!(c, '\u{200B}'..='\u{200D}' | '\u{2060}' | '\u{FEFF}'))
        })
        .collect()
}

// Mirrors `extractFieldValue` in src/components/itemDetail.tsx so search and
// rendered display stay aligned — anything visible on the JIRA row body must
// also be searchable.
fn extract_jira_field_value(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::Null => None,
        Value::String(s) => Some(s.clone()).filter(|s| !s.is_empty()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        Value::Array(values) => {
            let parts: Vec<String> = values
                .iter()
                .filter_map(|v| extract_jira_field_value(Some(v)))
                .collect();
            Some(parts.join(" ")).filter(|_| !parts.is_empty())
        }
        Value::Object(obj) => ["displayName", "name", "value", "summary", "key"]
            .iter()
            .find_map(|k| {
                obj.get(*k)
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
            })
            .map(str::to_string),
    }
}

const JIRA_CUSTOM_LABELS: [&str; 13] = [
    "솔루션 구분",
    "솔루션구분",
    "Solution",
    "기능 구분",
    "기능구분",
    "Feature",
    "결함 구분",
    "결함구분",
    "Defect Type",
    "Defect Category",
    "결함 심각도",
    "심각도",
    "Severity",
];

fn jira_search_haystack(item: &WorkItem) -> String {
    let Some(fields) = item.metadata.get("fields").and_then(Value::as_object) else {
        return String::new();
    };
    let mut parts: Vec<String> = Vec::new();
    // Direct fields visible on the row body (담당자/우선순위/타입/상위/상태) + people
    for key in [
        "status",
        "priority",
        "issuetype",
        "parent",
        "assignee",
        "reporter",
        "creator",
    ] {
        parts.extend(extract_jira_field_value(fields.get(key)));
    }
    for key in ["assignee", "reporter", "creator"] {
        if let Some(email) = fields
            .get(key)
            .and_then(|p| p.get("emailAddress"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            parts.push(email.to_string());
        }
    }
    // Custom Korean-named fields resolved via the `names` map
    if let Some(names) = item.metadata.get("names").and_then(Value::as_object) {
        for (field_id, display_name) in names {
            let Some(display_name) = display_name.as_str() else {
                continue;
            };
            if JIRA_CUSTOM_LABELS.iter().any(|l| display_name.contains(l)) {
                parts.extend(extract_jira_field_value(fields.get(field_id)));
            }
        }
    }
    // Fallback: direct lookup by label (in case the field is keyed by the label itself)
    for label in JIRA_CUSTOM_LABELS {
        if fields.contains_key(label) {
            parts.extend(extract_jira_field_value(fields.get(label)));
        }
    }
    parts.join(" ")
}

fn search_matches(item: &WorkItem, q: &str) -> bool {
    let needle = normalize_for_search(Some(q));
    if needle.is_empty() {
        return true;
    }
    let hit = |s: Option<&str>| normalize_for_search(s).contains(&needle);
    if hit(Some(&item.title))
        || hit(Some(&item.summary))
        || hit(Some(&item.content))
        || hit(Some(&item.external_id))
        || hit(item.author.as_deref())
    {
        return true;
    }
    item.source == "jira" && hit(Some(&jira_search_haystack(item)))
}

fn group_by_cluster(
    items: &[&WorkItem],
    cluster_map: &HashMap<String, i64>,
    clusters: &[ClusterRow],
) -> Vec<AgendaCluster> {
    let mut buckets: Vec<(Option<i64>, Vec<String>)> = Vec::new();
    for item in items {
        let key = cluster_map.get(&item.id).copied();
        match buckets.iter_mut().find(|(k, _)| *k == key) {
            Some((_, ids)) => ids.push(item.id.clone()),
            None => buckets.push((key, vec![item.id.clone()])),
        }
    }
    let mut result: Vec<AgendaCluster> = buckets
        .into_iter()
        .map(|(key, item_ids)| {
            let label = match key {
                None => "Other".to_string(),
                Some(id) => clusters
                    .iter()
                    .find(|c| c.id == id)
                    .and_then(|c| c.label.clone())
                    .unwrap_or_else(|| format!("Cluster {id}")),
            };
            AgendaCluster {
                cluster_id: key,
                label,
                item_ids,
            }
        })
        .collect();
    result.sort_by(|a, b| b.item_ids.len().cmp(&a.item_ids.len()));
    result
}

struct SectionSlice<'a> {
    page: Vec<&'a WorkItem>,
    total: usize,
    has_more: bool,
    status_counts: BTreeMap<String, i64>,
}

fn slice_section<'a>(
    base: &[&'a WorkItem],
    filter: Option<&SourceFilter>,
    is_jira: bool,
) -> SectionSlice<'a> {
    let search = filter
        .and_then(|f| f.search.as_deref())
        .unwrap_or("")
        .trim();
    let offset = filter.and_then(|f| f.offset).unwrap_or(0.0).max(0.0);
    let limit = filter
        .and_then(|f| f.limit)
        .unwrap_or(DEFAULT_LIMIT)
        .min(MAX_LIMIT)
        .max(1.0);

    // statusCounts is computed on the base set BEFORE search/status filtering
    // so the dropdown counts stay stable as the user narrows results.
    let mut status_counts = BTreeMap::new();
    if is_jira {
        for item in base {
            *status_counts.entry(status_key(item)).or_default() += 1;
        }
    }

    let allowed: Option<HashSet<&str>> = match filter.and_then(|f| f.statuses.as_ref()) {
        Some(statuses) if is_jira => Some(statuses.iter().map(String::as_str).collect()),
        _ => None,
    };
    let filtered: Vec<&WorkItem> = base
        .iter()
        .copied()
        .filter(|it| search.is_empty() || search_matches(it, search))
        .filter(|it| {
            allowed
                .as_ref()
                .is_none_or(|a| a.contains(status_key(it).as_str()))
        })
        .collect();

    let start = (offset as usize).min(filtered.len());
    let end = ((offset + limit) as usize).min(filtered.len()).max(start);
    let page = filtered[start..end].to_vec();
    SectionSlice {
        has_more: start + page.len() < filtered.len(),
        total: filtered.len(),
        page,
        status_counts,
    }
}

pub fn compute_agenda(store: &WorkLocalStore, args: &WorkAgendaArgs) -> Result<WorkAgenda, String> {
    let global_search = args
        .global_search
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let all_items = store.get_all_items()?;
    let all: Vec<&WorkItem> = all_items
        .iter()
        .filter(|it| {
            global_search
                .as_deref()
                .is_none_or(|q| search_matches(it, q))
        })
        .collect();

    let cluster_map = store.get_item_cluster_map()?;
    let clusters = store.list_clusters()?;
    let mut sections = Vec::new();
    let mut referenced: BTreeMap<String, WorkItem> = BTreeMap::new();
    for (key, label) in SECTIONS {
        let base: Vec<&WorkItem> = all.iter().copied().filter(|it| it.source == key).collect();
        let filter = args
            .filters
            .as_ref()
            .and_then(|f| f.get(key))
            .and_then(Option::as_ref);
        let slice = slice_section(&base, filter, key == "jira");
        for item in &slice.page {
            referenced.insert(item.id.clone(), (*item).clone());
        }
        sections.push(AgendaSection {
            key,
            label,
            item_ids: slice.page.iter().map(|i| i.id.clone()).collect(),
            clusters: group_by_cluster(&slice.page, &cluster_map, &clusters),
            status_counts: slice.status_counts,
            total: slice.total,
            has_more: slice.has_more,
        });
    }

    let ids: Vec<String> = referenced.keys().cloned().collect();
    let relations = store.get_relations_for_items(&ids)?;
    let cluster_summaries = clusters.iter().map(|c| (c.id, c.summary.clone())).collect();

    Ok(WorkAgenda {
        global_search,
        generated_at: now_iso(),
        sections,
        items: referenced,
        relations,
        cluster_summaries,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::work::local_store::NewCluster;
    use crate::work::test_util::{item, temp_store};
    use serde_json::json;

    #[test]
    fn work_normalize_composes_hangul_and_strips_spaces() {
        let nfd = "\u{1107}\u{1161}\u{11A8} \u{1112}\u{1161}";
        assert_eq!(normalize_for_search(Some(nfd)), "박하");
        assert_eq!(
            normalize_for_search(Some("A\u{00A0}b\u{200B}C\u{FEFF}")),
            "abc"
        );
        assert_eq!(normalize_for_search(None), "");
    }

    #[test]
    fn work_search_matches_jira_custom_fields() {
        let mut it = item("j", "jira", "ABC-1 Title");
        it.metadata = json!({
            "fields": {"customfield_1": {"value": "결제모듈"}, "assignee": {"displayName": "Kim", "emailAddress": "kim@x.com"}},
            "names": {"customfield_1": "솔루션 구분"}
        });
        assert!(search_matches(&it, "결제 모듈"));
        assert!(search_matches(&it, "KIM@x"));
        assert!(search_matches(&it, "title"));
        assert!(!search_matches(&it, "nothing"));
        let mut od = item("o", "onedrive", "\u{1107}\u{1161}\u{11A8}일수공유.docx");
        od.metadata = it.metadata.clone();
        assert!(search_matches(&od, "박 일수"));
        assert!(!search_matches(&od, "결제"));
        assert_eq!(
            extract_jira_field_value(Some(&json!([{"name": "a"}, 3, null, true]))).as_deref(),
            Some("a 3 true")
        );
    }

    #[test]
    fn work_compute_agenda_sections_paging_and_clusters() {
        let store = temp_store();
        let mut items = Vec::new();
        for i in 0..5 {
            let mut it = item(&format!("j{i}"), "jira", &format!("Issue {i}"));
            it.updated_at = Some(format!("2026-01-0{}T00:00:00.000Z", i + 1));
            let status = if i % 2 == 0 { "Open" } else { "Done" };
            it.metadata = json!({"fields": {"status": {"name": status}}});
            items.push(it);
        }
        items.push(item("c1", "confluence", "Page"));
        store.upsert_items("jira", &items).unwrap();
        store
            .replace_clusters(&[NewCluster {
                label: Some("Group".into()),
                label_source: "local".into(),
                signature: None,
                item_ids: vec!["j4".into(), "j3".into()],
            }])
            .unwrap();

        let mut filters = BTreeMap::new();
        filters.insert(
            "jira".to_string(),
            Some(SourceFilter {
                statuses: Some(vec!["Open".into()]),
                limit: Some(2.0),
                ..Default::default()
            }),
        );
        let agenda = compute_agenda(
            &store,
            &WorkAgendaArgs {
                global_search: Some("  ".into()),
                filters: Some(filters),
            },
        )
        .unwrap();
        assert_eq!(agenda.global_search, None);
        let jira = &agenda.sections[0];
        assert_eq!(jira.item_ids, vec!["j4", "j2"]);
        assert_eq!(jira.total, 3);
        assert!(jira.has_more);
        assert_eq!(jira.status_counts["Open"], 3);
        assert_eq!(jira.status_counts["Done"], 2);
        assert_eq!(jira.clusters[0].label, "Group");
        assert_eq!(jira.clusters[1].label, "Other");
        assert_eq!(agenda.sections[1].item_ids, vec!["c1"]);
        assert!(agenda.sections[1].status_counts.is_empty());
        assert_eq!(agenda.items.len(), 3);
        assert_eq!(agenda.cluster_summaries.len(), 1);

        let v = serde_json::to_value(&agenda).unwrap();
        assert!(v["sections"][0]["hasMore"].as_bool().unwrap());
        assert!(v["clusterSummaries"]
            .as_object()
            .unwrap()
            .keys()
            .all(|k| k.parse::<i64>().is_ok()));
    }
}
