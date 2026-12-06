use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use tokio::sync::oneshot;

use super::connectors::strip_html;
use super::local_store::WorkLocalStore;
use super::types::WorkItem;

pub const EMBEDDING_MODEL: &str = "Xenova/multilingual-e5-small";
pub const EMBEDDING_DIMENSIONS: usize = 384;

const MAX_INPUTS_PER_REQUEST: usize = 8;
const MAX_INPUT_CHARS: usize = 4000;

pub trait EmbeddingProvider: Send + Sync {
    fn model(&self) -> &str;
    fn dimensions(&self) -> usize;
    fn embed(
        &self,
        texts: Vec<String>,
    ) -> impl Future<Output = Result<Vec<Vec<f32>>, String>> + Send;
}

// Electron runs Xenova/multilingual-e5-small through @huggingface/transformers
// in Node. Here the same library runs in the webview (src/tauri/embedder.ts):
// embed() emits a request and awaits the vectors the renderer posts back via
// "work:embed_response". The first call may download the model, hence the
// long timeout.
pub struct OnnxEmbeddingProvider;

type Reply = Result<Vec<Vec<f32>>, String>;
static PENDING: LazyLock<Mutex<HashMap<u64, oneshot::Sender<Reply>>>> =
    LazyLock::new(Default::default);
static NEXT_REQ: AtomicU64 = AtomicU64::new(1);
const EMBED_TIMEOUT: Duration = Duration::from_secs(600);

pub fn resolve(req_id: u64, reply: Reply) {
    if let Some(tx) = PENDING.lock().unwrap_or_else(|e| e.into_inner()).remove(&req_id) {
        let _ = tx.send(reply);
    }
}

async fn embed_in_webview(texts: Vec<String>) -> Reply {
    let app = crate::core::app().ok_or("embedding unavailable: no window")?;
    let req_id = NEXT_REQ.fetch_add(1, Ordering::SeqCst);
    let (tx, rx) = oneshot::channel();
    PENDING.lock().unwrap_or_else(|e| e.into_inner()).insert(req_id, tx);
    crate::core::emit(
        app,
        "work:embed_request",
        serde_json::json!({ "reqId": req_id, "model": EMBEDDING_MODEL, "texts": texts }),
    );
    match tokio::time::timeout(EMBED_TIMEOUT, rx).await {
        Ok(Ok(reply)) => reply,
        Ok(Err(_)) => Err("embedding request dropped".into()),
        Err(_) => {
            PENDING.lock().unwrap_or_else(|e| e.into_inner()).remove(&req_id);
            Err("embedding timed out".into())
        }
    }
}

impl EmbeddingProvider for OnnxEmbeddingProvider {
    fn model(&self) -> &str {
        EMBEDDING_MODEL
    }

    fn dimensions(&self) -> usize {
        EMBEDDING_DIMENSIONS
    }

    async fn embed(&self, texts: Vec<String>) -> Result<Vec<Vec<f32>>, String> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }
        let vectors = embed_in_webview(texts).await?;
        if vectors.iter().any(|v| v.len() != EMBEDDING_DIMENSIONS) {
            return Err(format!("embedding has wrong dimensions (want {EMBEDDING_DIMENSIONS})"));
        }
        Ok(vectors)
    }
}

pub fn get_embedding_provider() -> OnnxEmbeddingProvider {
    OnnxEmbeddingProvider
}

fn embedding_text(item: &WorkItem) -> String {
    let parts = [
        item.source.to_uppercase(),
        item.title.clone(),
        item.summary.clone(),
        strip_html(&item.content),
    ];
    parts.join("\n").chars().take(MAX_INPUT_CHARS).collect()
}

fn embed_hash(text: &str, model: &str) -> String {
    super::sha1_hex(&format!("{model}\n{text}"))[..24].to_string()
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct EmbedResult {
    pub attempted: usize,
    pub embedded: usize,
    pub skipped: usize,
    pub failed: usize,
}

pub async fn embed_items<P: EmbeddingProvider>(
    provider: &P,
    store: &WorkLocalStore,
    items: &[WorkItem],
    on_progress: Option<&(dyn Fn(usize, usize) + Send + Sync)>,
    cancel: Option<&AtomicBool>,
) -> Result<EmbedResult, String> {
    if items.is_empty() {
        return Ok(EmbedResult::default());
    }

    let meta = store.get_embedding_meta()?;
    let mut queue: Vec<(&WorkItem, String, String)> = Vec::new();
    let mut skipped = 0;
    for item in items {
        let text = embedding_text(item);
        if text.trim().is_empty() {
            skipped += 1;
            continue;
        }
        let hash = embed_hash(&text, provider.model());
        if let Some((model, existing)) = meta.get(&item.id) {
            if model == provider.model() && *existing == hash {
                skipped += 1;
                continue;
            }
        }
        queue.push((item, text, hash));
    }

    if queue.is_empty() {
        return Ok(EmbedResult {
            skipped,
            ..Default::default()
        });
    }

    let mut embedded = 0;
    let mut failed = 0;
    let total = queue.len();
    for batch in queue.chunks(MAX_INPUTS_PER_REQUEST) {
        if cancel.is_some_and(|c| c.load(Ordering::SeqCst)) {
            break;
        }
        let texts = batch.iter().map(|(_, t, _)| t.clone()).collect();
        let outcome: Result<(), String> = async {
            let vectors = provider.embed(texts).await?;
            for (i, (item, _, hash)) in batch.iter().enumerate() {
                match vectors.get(i) {
                    Some(v) if v.len() == provider.dimensions() => {
                        store.upsert_vector(&item.id, v, provider.model(), hash)?;
                        embedded += 1;
                    }
                    _ => failed += 1,
                }
            }
            Ok(())
        }
        .await;
        if let Err(e) = outcome {
            eprintln!("[work] embedding batch failed: {e}");
            failed += batch.len();
        }
        if let Some(cb) = on_progress {
            cb(embedded, total);
        }
        tokio::task::yield_now().await;
    }

    Ok(EmbedResult {
        attempted: total,
        embedded,
        skipped,
        failed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::work::test_util::{item, temp_store, unit};

    struct FakeProvider;

    impl EmbeddingProvider for FakeProvider {
        fn model(&self) -> &str {
            "fake"
        }
        fn dimensions(&self) -> usize {
            EMBEDDING_DIMENSIONS
        }
        async fn embed(&self, texts: Vec<String>) -> Result<Vec<Vec<f32>>, String> {
            Ok(texts
                .iter()
                .map(|t| {
                    if t.contains("bad") {
                        vec![1.0]
                    } else {
                        unit(EMBEDDING_DIMENSIONS, &[(t.len() % 10, 1.0)])
                    }
                })
                .collect())
        }
    }

    #[test]
    fn work_embedding_text_strips_html() {
        let mut it = item("a", "jira", "T");
        it.content = "<style>x{}</style><p>hi</p>".into();
        assert_eq!(embedding_text(&it), "JIRA\nT\n\n  hi ");
        assert_eq!(embed_hash("x", "m").len(), 24);
    }

    #[tokio::test]
    async fn work_embed_items_skips_unchanged_and_counts_failures() {
        let store = temp_store();
        let items: Vec<WorkItem> = (0..10)
            .map(|i| item(&format!("i{i}"), "jira", if i == 3 { "bad" } else { "ok" }))
            .collect();
        store.upsert_items("jira", &items).unwrap();
        let progress = std::sync::Mutex::new(Vec::new());
        let cb = |e: usize, t: usize| progress.lock().unwrap().push((e, t));
        let r = embed_items(&FakeProvider, &store, &items, Some(&cb), None)
            .await
            .unwrap();
        assert_eq!(
            r,
            EmbedResult {
                attempted: 10,
                embedded: 9,
                skipped: 0,
                failed: 1
            }
        );
        assert_eq!(*progress.lock().unwrap(), vec![(7, 10), (9, 10)]);
        let r = embed_items(&FakeProvider, &store, &items, None, None)
            .await
            .unwrap();
        assert_eq!(r.attempted, 1);
        assert_eq!(r.skipped, 9);
    }

    #[tokio::test]
    async fn work_unavailable_provider_degrades_to_failed() {
        let store = temp_store();
        let items = vec![item("a", "jira", "A"), item("b", "jira", "B")];
        store.upsert_items("jira", &items).unwrap();
        let r = embed_items(&get_embedding_provider(), &store, &items, None, None)
            .await
            .unwrap();
        assert_eq!(r.attempted, 2);
        assert_eq!(r.embedded, 0);
        assert_eq!(r.failed, 2);
        assert!(store.get_embedded_item_ids().unwrap().is_empty());
    }
}
