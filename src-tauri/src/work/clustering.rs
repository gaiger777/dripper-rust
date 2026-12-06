use std::collections::HashMap;

use serde::Serialize;

use super::labeler::local_label;
use super::local_store::{knn, NewCluster, WorkLocalStore};
use super::types::WorkItem;

const SIMILARITY_THRESHOLD: f64 = 0.78;
const TOP_K_NEIGHBORS: usize = 20;
const MIN_CLUSTER_SIZE: usize = 2;

#[derive(Default)]
struct UnionFind {
    parent: HashMap<String, String>,
}

impl UnionFind {
    fn add(&mut self, id: &str) {
        self.parent
            .entry(id.to_string())
            .or_insert_with(|| id.to_string());
    }

    fn find(&mut self, id: &str) -> String {
        let parent = match self.parent.get(id) {
            Some(p) if p != id => p.clone(),
            _ => return id.to_string(),
        };
        let root = self.find(&parent);
        self.parent.insert(id.to_string(), root.clone());
        root
    }

    fn union(&mut self, a: &str, b: &str) {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra != rb {
            self.parent.insert(ra, rb);
        }
    }
}

fn similarity_from_l2(distance: f64) -> f64 {
    (1.0 - (distance * distance) / 2.0).clamp(-1.0, 1.0)
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClusterSummary {
    pub clusters: usize,
    pub clustered_items: usize,
    pub singletons: usize,
}

pub fn rebuild_clusters(store: &WorkLocalStore) -> Result<ClusterSummary, String> {
    let item_ids = store.get_embedded_item_ids()?;
    if item_ids.is_empty() {
        store.replace_clusters(&[])?;
        return Ok(ClusterSummary {
            clusters: 0,
            clustered_items: 0,
            singletons: 0,
        });
    }

    let all = store.all_embeddings()?;
    let by_id: HashMap<&str, &Vec<f32>> = all.iter().map(|(id, v)| (id.as_str(), v)).collect();
    let mut uf = UnionFind::default();
    for id in &item_ids {
        uf.add(id);
    }
    for item_id in &item_ids {
        let Some(embedding) = by_id.get(item_id.as_str()) else {
            continue;
        };
        for hit in knn(&all, embedding, TOP_K_NEIGHBORS) {
            if hit.item_id == *item_id {
                continue;
            }
            if similarity_from_l2(hit.distance) >= SIMILARITY_THRESHOLD {
                uf.union(item_id, &hit.item_id);
            }
        }
    }

    let mut order: Vec<String> = Vec::new();
    let mut groups: HashMap<String, Vec<String>> = HashMap::new();
    for id in &item_ids {
        let root = uf.find(id);
        if !groups.contains_key(&root) {
            order.push(root.clone());
        }
        groups.entry(root).or_default().push(id.clone());
    }

    let all_items: HashMap<String, WorkItem> = store
        .get_all_items()?
        .into_iter()
        .map(|item| (item.id.clone(), item))
        .collect();
    let mut clusters: Vec<NewCluster> = Vec::new();
    let mut singletons = 0;
    let mut clustered_items = 0;
    for root in order {
        let member_ids = groups.remove(&root).unwrap_or_default();
        if member_ids.len() < MIN_CLUSTER_SIZE {
            singletons += member_ids.len();
            continue;
        }
        let members: Vec<WorkItem> = member_ids
            .iter()
            .filter_map(|id| all_items.get(id).cloned())
            .collect();
        let label = local_label(&members);
        clustered_items += member_ids.len();
        clusters.push(NewCluster {
            label: Some(label.label),
            label_source: "local".to_string(),
            signature: Some(label.signature),
            item_ids: member_ids,
        });
    }

    clusters.sort_by(|a, b| b.item_ids.len().cmp(&a.item_ids.len()));
    store.replace_clusters(&clusters)?;
    Ok(ClusterSummary {
        clusters: clusters.len(),
        clustered_items,
        singletons,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::work::local_store::VECTOR_DIM;
    use crate::work::test_util::{item, temp_store, unit};

    #[test]
    fn work_rebuild_clusters_groups_near_vectors() {
        let store = temp_store();
        assert_eq!(rebuild_clusters(&store).unwrap().clusters, 0);
        let items: Vec<WorkItem> = ["a", "b", "c", "d", "e"]
            .iter()
            .map(|id| item(id, "jira", &format!("{id} payment gateway")))
            .collect();
        store.upsert_items("jira", &items).unwrap();
        store
            .upsert_vector("a", &unit(VECTOR_DIM, &[(0, 1.0)]), "m", "h")
            .unwrap();
        store
            .upsert_vector("b", &unit(VECTOR_DIM, &[(0, 1.0), (1, 0.1)]), "m", "h")
            .unwrap();
        store
            .upsert_vector("c", &unit(VECTOR_DIM, &[(0, 1.0), (2, 0.1)]), "m", "h")
            .unwrap();
        store
            .upsert_vector("d", &unit(VECTOR_DIM, &[(5, 1.0)]), "m", "h")
            .unwrap();
        store
            .upsert_vector("e", &unit(VECTOR_DIM, &[(5, 1.0), (6, 0.05)]), "m", "h")
            .unwrap();
        let s = rebuild_clusters(&store).unwrap();
        assert_eq!(
            s,
            ClusterSummary {
                clusters: 2,
                clustered_items: 5,
                singletons: 0
            }
        );
        let clusters = store.list_clusters().unwrap();
        assert_eq!(clusters[0].item_count, 3);
        assert_eq!(clusters[0].label_source, "local");
        assert!(clusters[0].label.as_deref().unwrap().contains("payment"));
    }
}
