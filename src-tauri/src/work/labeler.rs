use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;

use super::types::WorkItem;

const KO_STOP: &[&str] = &[
    "그리고",
    "또한",
    "그러나",
    "에서",
    "이슈",
    "관련",
    "테스트",
    "버그",
    "수정",
    "확인",
    "필요",
    "있음",
    "없음",
    "있는",
    "위한",
];
const EN_STOP: &[&str] = &[
    "the", "and", "for", "with", "that", "this", "from", "into", "issue", "bug", "fix", "test",
    "todo", "task", "ticket", "story",
];

// JS \b and \d are ASCII-only; keep that so Hangul next to a key still splits.
pub static JIRA_KEY_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?-u:\b)[A-Z][A-Z0-9]+-[0-9]+(?-u:\b)").unwrap());
static TOKEN_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[A-Za-z0-9가-힣]{2,}").unwrap());

fn tokens(text: &str) -> Vec<String> {
    let lower = text.to_lowercase();
    TOKEN_RE
        .find_iter(&lower)
        .map(|m| m.as_str())
        .filter(|t| !KO_STOP.contains(t) && !EN_STOP.contains(t))
        .map(str::to_string)
        .collect()
}

// Insertion-ordered counter so ties resolve like a JS Map.
#[derive(Default)]
struct OrderedCounts<V> {
    keys: Vec<String>,
    values: HashMap<String, V>,
}

impl<V: Default + Copy + std::ops::AddAssign> OrderedCounts<V> {
    fn add(&mut self, key: &str, by: V) {
        if !self.values.contains_key(key) {
            self.keys.push(key.to_string());
        }
        *self.values.entry(key.to_string()).or_default() += by;
    }

    fn entries(&self) -> Vec<(String, V)> {
        self.keys
            .iter()
            .map(|k| (k.clone(), self.values[k]))
            .collect()
    }
}

fn dominant_jira_key(items: &[WorkItem]) -> Option<String> {
    let mut counts = OrderedCounts::<usize>::default();
    for item in items {
        let mut found: Vec<String> = Vec::new();
        if item.source == "jira" {
            found.push(item.external_id.clone());
        }
        let text = format!(
            "{}\n{}\n{}\n{}",
            item.title,
            item.summary,
            item.content,
            item.url.as_deref().unwrap_or("")
        );
        for m in JIRA_KEY_RE.find_iter(&text) {
            if !found.iter().any(|f| f == m.as_str()) {
                found.push(m.as_str().to_string());
            }
        }
        for key in found {
            counts.add(&key, 1);
        }
    }
    if items.is_empty() {
        return None;
    }
    let threshold = items.len().div_ceil(2);
    let mut best: Option<(String, usize)> = None;
    for (key, n) in counts.entries() {
        if n < threshold {
            continue;
        }
        if best.as_ref().is_none_or(|(_, b)| n > *b) {
            best = Some((key, n));
        }
    }
    best.map(|(k, _)| k)
}

fn top_keywords(items: &[WorkItem], k: usize) -> Vec<String> {
    let mut doc_freq: HashMap<String, usize> = HashMap::new();
    let mut doc_tokens: Vec<Vec<String>> = Vec::new();
    for item in items {
        let toks = tokens(&format!("{} {}", item.title, item.summary));
        let seen: HashSet<&String> = toks.iter().collect();
        for tok in seen {
            *doc_freq.entry(tok.clone()).or_default() += 1;
        }
        doc_tokens.push(toks);
    }
    let n = items.len().max(1) as f64;
    let mut score = OrderedCounts::<f64>::default();
    for toks in &doc_tokens {
        let mut tf = OrderedCounts::<usize>::default();
        for tok in toks {
            tf.add(tok, 1);
        }
        for (tok, freq) in tf.entries() {
            let df = *doc_freq.get(&tok).unwrap_or(&1) as f64;
            let idf = (1.0 + n / df).ln();
            score.add(&tok, freq as f64 * idf);
        }
    }
    let mut ranked = score.entries();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
    ranked.into_iter().take(k).map(|(t, _)| t).collect()
}

pub struct LocalLabel {
    pub label: String,
    pub signature: String,
}

pub fn local_label(items: &[WorkItem]) -> LocalLabel {
    let mut sorted_ids: Vec<&str> = items.iter().map(|i| i.id.as_str()).collect();
    sorted_ids.sort();
    let signature = super::sha1_hex(&sorted_ids.join("\n"))[..16].to_string();

    if items.is_empty() {
        return LocalLabel {
            label: String::new(),
            signature,
        };
    }

    let keywords = top_keywords(items, 3);
    let jira_key = dominant_jira_key(items);
    let stamp = |i: &WorkItem| i.updated_at.clone().unwrap_or_else(|| i.created_at.clone());
    let mut seed = &items[0];
    for item in &items[1..] {
        if stamp(item) > stamp(seed) {
            seed = item;
        }
    }

    let body = if keywords.is_empty() {
        seed.title.chars().take(24).collect()
    } else {
        keywords.join(" ")
    };
    let label = match jira_key {
        Some(key) => format!("[{key}] {body}"),
        None => body,
    };
    LocalLabel {
        label: label.chars().take(60).collect(),
        signature,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::work::test_util::item;

    #[test]
    fn work_jira_key_regex_is_ascii_bounded() {
        let found: Vec<&str> = JIRA_KEY_RE
            .find_iter("see 가ABC-12 and xABC-3 and (PRJ-7)")
            .map(|m| m.as_str())
            .collect();
        assert_eq!(found, vec!["ABC-12", "PRJ-7"]);
    }

    #[test]
    fn work_local_label_uses_keywords_and_dominant_key() {
        let mut a = item("jira:1", "jira", "PAY-1 결제 게이트웨이 timeout");
        a.external_id = "PAY-1".into();
        let mut b = item(
            "confluence:2",
            "confluence",
            "결제 게이트웨이 장애 회고 PAY-1",
        );
        b.updated_at = Some("2026-02-01T00:00:00.000Z".into());
        let label = local_label(&[a.clone(), b.clone()]);
        assert!(label.label.starts_with("[PAY-1] "), "{}", label.label);
        assert!(label.label.contains("결제"));
        assert_eq!(label.signature.len(), 16);
        assert_eq!(label.signature, local_label(&[b, a]).signature);
    }

    #[test]
    fn work_local_label_falls_back_to_newest_title() {
        let mut a = item("a", "onedrive", "x");
        a.updated_at = Some("2026-01-01T00:00:00.000Z".into());
        let mut b = item("b", "onedrive", "가 나 the");
        b.updated_at = Some("2026-03-01T00:00:00.000Z".into());
        assert_eq!(local_label(&[a, b]).label, "가 나 the");
        assert_eq!(local_label(&[]).label, "");
    }
}
