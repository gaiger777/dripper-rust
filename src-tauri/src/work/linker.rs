use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;

use super::labeler::JIRA_KEY_RE;
use super::now_iso;
use super::types::{WorkItem, WorkRelation};

static URL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"https?://[^\s)>\]]+").unwrap());

fn collect_tokens(item: &WorkItem) -> Vec<String> {
    let text = [
        item.title.as_str(),
        item.summary.as_str(),
        item.content.as_str(),
        item.url.as_deref().unwrap_or(""),
    ]
    .join("\n");
    let mut out: Vec<String> = Vec::new();
    for m in JIRA_KEY_RE.find_iter(&text).chain(URL_RE.find_iter(&text)) {
        if !out.iter().any(|t| t == m.as_str()) {
            out.push(m.as_str().to_string());
        }
    }
    out
}

fn add_relation(relations: &mut Vec<WorkRelation>, from: &str, to: &str, reason: String) {
    if from == to {
        return;
    }
    let (a, b) = if from <= to { (from, to) } else { (to, from) };
    relations.push(WorkRelation {
        id: super::sha1_hex(&format!("{a}:{b}:{reason}")),
        from_item_id: from.to_string(),
        to_item_id: to.to_string(),
        relation_type: "mentions".to_string(),
        status: "confirmed".to_string(),
        reason,
        confidence: 1.0,
        created_at: now_iso(),
    });
}

pub fn build_relations(items: &[WorkItem]) -> Vec<WorkRelation> {
    let mut relations = Vec::new();
    let mut by_external: HashMap<&str, &WorkItem> = HashMap::new();
    let mut by_url: HashMap<&str, &WorkItem> = HashMap::new();
    for item in items {
        by_external.insert(&item.external_id, item);
        if let Some(url) = item.url.as_deref().filter(|u| !u.is_empty()) {
            by_url.insert(url, item);
        }
    }

    let mut seen = HashSet::new();
    for item in items {
        for token in collect_tokens(item) {
            let Some(target) = by_external
                .get(token.as_str())
                .or_else(|| by_url.get(token.as_str()))
            else {
                continue;
            };
            if target.id == item.id {
                continue;
            }
            if !seen.insert(format!("{} {} {}", item.id, target.id, token)) {
                continue;
            }
            add_relation(
                &mut relations,
                &item.id,
                &target.id,
                format!("mentions {token}"),
            );
        }
    }
    relations
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::work::test_util::item;

    #[test]
    fn work_build_relations_links_keys_and_urls() {
        let mut issue = item("jira:1", "jira", "ABC-1 Login");
        issue.external_id = "ABC-1".into();
        issue.url = Some("https://x/browse/ABC-1".into());
        let mut page = item("confluence:2", "confluence", "Spec");
        page.content = "Tracks ABC-1 (https://x/browse/ABC-1) and ABC-1".into();
        let rels = build_relations(&[issue.clone(), page.clone()]);
        assert_eq!(rels.len(), 2);
        assert!(rels
            .iter()
            .all(|r| r.from_item_id == page.id && r.to_item_id == issue.id));
        assert_eq!(rels[0].reason, "mentions ABC-1");
        assert_eq!(rels[1].reason, "mentions https://x/browse/ABC-1");
        let again = build_relations(&[page, issue]);
        assert_eq!(again[0].id, rels[0].id);
    }
}
