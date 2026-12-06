// Ported from electron/work/*.ts.
pub mod agenda;
pub mod clustering;
pub mod connectors;
pub mod embedding;
pub mod labeler;
pub mod linker;
pub mod local_store;
pub mod orchestrator;
pub mod relation;
pub mod service_access;
pub mod summary;
pub mod types;

use sha1::{Digest, Sha1};

pub fn now_iso() -> String {
    chrono::Utc::now()
        .format("%Y-%m-%dT%H:%M:%S%.3fZ")
        .to_string()
}

pub fn sha1_hex(input: &str) -> String {
    hex::encode(Sha1::digest(input.as_bytes()))
}

#[cfg(test)]
pub(crate) mod test_util {
    use super::local_store::WorkLocalStore;
    use super::types::WorkItem;
    use std::path::PathBuf;

    pub fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("dripper-work-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    pub fn temp_store() -> WorkLocalStore {
        let store = WorkLocalStore::new(&temp_dir());
        store.init().unwrap();
        store
    }

    pub fn item(id: &str, source: &str, title: &str) -> WorkItem {
        WorkItem {
            id: id.to_string(),
            source: source.to_string(),
            item_type: "issue".to_string(),
            title: title.to_string(),
            summary: String::new(),
            content: String::new(),
            url: None,
            author: None,
            external_id: id.to_string(),
            updated_at: Some("2026-01-01T00:00:00.000Z".to_string()),
            created_at: "2026-01-01T00:00:00.000Z".to_string(),
            metadata: serde_json::json!({}),
        }
    }

    pub fn unit(dim: usize, hot: &[(usize, f32)]) -> Vec<f32> {
        let mut v = vec![0.0f32; dim];
        for &(i, x) in hot {
            v[i] = x;
        }
        let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        v.iter().map(|x| x / n).collect()
    }
}
