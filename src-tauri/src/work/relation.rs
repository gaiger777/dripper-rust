use std::collections::{HashMap, HashSet};

use super::local_store::WorkLocalStore;
use super::types::{RelationSearchArgs, RelationSearchHit, RelationSearchResult, WorkItem};

const DEFAULT_TOP_K: f64 = 15.0;
const MAX_TOP_K: f64 = 100.0;
// Embeddings are L2-normalized, so L2 distance = sqrt(2 - 2*cos).
// 0.6325 ≈ cosine 0.80 — "Balanced": related items, not just near-duplicates.
// Callers (UI) can override via RelationSearchArgs.maxDistance.
const DEFAULT_MAX_DISTANCE: f64 = 0.6325;

fn centroid(vectors: &[Vec<f32>]) -> Result<Vec<f32>, String> {
    let dim = vectors.first().ok_or("centroid of zero vectors")?.len();
    let mut out = vec![0.0f32; dim];
    for v in vectors {
        if v.len() != dim {
            return Err("inconsistent embedding dimension".to_string());
        }
        for (o, x) in out.iter_mut().zip(v) {
            *o += x;
        }
    }
    // Re-normalize so distance threshold actually means cos = 1 - d²/2.
    // (Average of unit vectors has length < 1, which silently loosens the cutoff.)
    let norm = out.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 0.0 {
        for o in out.iter_mut() {
            *o /= norm;
        }
    }
    Ok(out)
}

pub fn relation_search(
    store: &WorkLocalStore,
    args: &RelationSearchArgs,
) -> Result<RelationSearchResult, String> {
    let mut seen = HashSet::new();
    let ids: Vec<&String> = args.item_ids.iter().filter(|id| seen.insert(*id)).collect();
    if ids.is_empty() {
        return Ok(RelationSearchResult {
            selected: vec![],
            related: vec![],
        });
    }
    let top_k = args.top_k.unwrap_or(DEFAULT_TOP_K).min(MAX_TOP_K).max(1.0) as usize;
    let exclude = args.exclude_selected != Some(false);
    let max_distance = args
        .max_distance
        .filter(|d| *d > 0.0)
        .unwrap_or(DEFAULT_MAX_DISTANCE);

    let items_by_id: HashMap<String, WorkItem> = store
        .get_all_items()?
        .into_iter()
        .map(|i| (i.id.clone(), i))
        .collect();

    let mut selected = Vec::new();
    let mut vectors = Vec::new();
    for id in &ids {
        if let Some(item) = items_by_id.get(*id) {
            selected.push(item.clone());
        }
        if let Some(emb) = store.get_embedding_by_item_id(id)? {
            vectors.push(emb);
        }
    }
    if vectors.is_empty() {
        return Err(
            "selected items have no embeddings — sync and rebuild embeddings first".to_string(),
        );
    }

    let source_filter: Option<HashSet<&str>> = args
        .sources
        .as_ref()
        .filter(|s| !s.is_empty())
        .map(|s| s.iter().map(String::as_str).collect());

    let center = centroid(&vectors)?;
    let base = if exclude { top_k + ids.len() } else { top_k };
    // Source-scoped search drops most KNN hits, so over-fetch to still reach topK.
    let fetch_n = if source_filter.is_some() {
        base * 8
    } else {
        base
    };
    let hits = store.vector_search(&center, fetch_n)?;

    let mut related = Vec::new();
    for hit in hits {
        if exclude && ids.contains(&&hit.item_id) {
            continue;
        }
        if hit.distance > max_distance {
            continue;
        }
        let Some(item) = items_by_id.get(&hit.item_id) else {
            continue;
        };
        if source_filter
            .as_ref()
            .is_some_and(|f| !f.contains(item.source.as_str()))
        {
            continue;
        }
        related.push(RelationSearchHit {
            item: item.clone(),
            distance: hit.distance,
        });
        if related.len() >= top_k {
            break;
        }
    }
    Ok(RelationSearchResult { selected, related })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::work::local_store::VECTOR_DIM;
    use crate::work::test_util::{item, temp_store, unit};

    #[test]
    fn work_relation_search_filters_and_excludes() {
        let store = temp_store();
        let items = vec![
            item("a", "jira", "A"),
            item("b", "confluence", "B"),
            item("c", "jira", "C"),
            item("far", "jira", "F"),
            item("noemb", "jira", "N"),
        ];
        store.upsert_items("jira", &items).unwrap();
        store
            .upsert_vector("a", &unit(VECTOR_DIM, &[(0, 1.0)]), "m", "h")
            .unwrap();
        store
            .upsert_vector("b", &unit(VECTOR_DIM, &[(0, 1.0), (1, 0.1)]), "m", "h")
            .unwrap();
        store
            .upsert_vector("c", &unit(VECTOR_DIM, &[(0, 1.0), (2, 0.2)]), "m", "h")
            .unwrap();
        store
            .upsert_vector("far", &unit(VECTOR_DIM, &[(9, 1.0)]), "m", "h")
            .unwrap();

        let args = |ids: &[&str]| RelationSearchArgs {
            item_ids: ids.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        };
        let r = relation_search(&store, &args(&["a", "a"])).unwrap();
        assert_eq!(r.selected.len(), 1);
        let ids: Vec<&str> = r.related.iter().map(|h| h.item.id.as_str()).collect();
        assert_eq!(ids, vec!["b", "c"]);

        let mut scoped = args(&["a"]);
        scoped.sources = Some(vec!["jira".into()]);
        scoped.exclude_selected = Some(false);
        let r = relation_search(&store, &scoped).unwrap();
        let ids: Vec<&str> = r.related.iter().map(|h| h.item.id.as_str()).collect();
        assert_eq!(ids, vec!["a", "c"]);

        assert!(relation_search(&store, &args(&["noemb"])).is_err());
        assert!(relation_search(&store, &args(&[]))
            .unwrap()
            .selected
            .is_empty());
    }
}
