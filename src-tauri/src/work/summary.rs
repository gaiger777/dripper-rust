use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use futures_util::future::join_all;
use serde::Serialize;

use super::local_store::WorkLocalStore;
use super::types::WorkItem;

const CLI_NAME: &str = "cursor-agent";
const CLI_ARGS: [&str; 1] = ["-p"];
const CLI_TIMEOUT_MS: u64 = 60_000;
const SUMMARY_MODEL_LABEL: &str = "cursor-agent";

const MAX_ITEMS_PER_PROMPT: usize = 30;
const MAX_BODY_PER_ITEM: usize = 240;
const MAX_OUTPUT_CHARS: usize = 160;

const SYSTEM_PROMPT: &str =
    "You summarize a group of related work items pulled from JIRA, Confluence, \
and OneDrive. Reply with a single Korean sentence \
(80 characters or fewer) describing the shared topic, project, or recurring \
task. Be specific. Do not list individual items. No emoji. \
Output the sentence only, no preamble.";

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ClusterSummaryResult {
    pub total: usize,
    pub summarized: usize,
    pub skipped: usize,
    pub failed: usize,
    pub provider: Option<String>,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClusterLabelEvent {
    pub cluster_id: i64,
    pub label: Option<String>,
    pub source: &'static str,
}

pub type LabelCallback = Arc<dyn Fn(ClusterLabelEvent) + Send + Sync>;

#[derive(Default, Clone)]
pub struct SummarizeOptions {
    pub force: bool,
    pub concurrency: Option<usize>,
    pub on_label: Option<LabelCallback>,
}

fn snippet(item: &WorkItem) -> String {
    let body = if !item.summary.is_empty() {
        &item.summary
    } else {
        &item.content
    };
    let trimmed: String = body
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(MAX_BODY_PER_ITEM)
        .collect();
    let tag = item.source.to_uppercase();
    if trimmed.is_empty() {
        format!("- [{tag}] {}", item.title)
    } else {
        format!("- [{tag}] {}\n  {trimmed}", item.title)
    }
}

fn build_prompt(members: &[WorkItem]) -> String {
    let sample: Vec<String> = members
        .iter()
        .take(MAX_ITEMS_PER_PROMPT)
        .map(snippet)
        .collect();
    [SYSTEM_PROMPT, "", "Items:", &sample.join("\n")].join("\n")
}

enum CallError {
    Missing,
    Other(String),
}

const MISSING_MESSAGE: &str = "cursor-agent CLI not found in PATH. Install Cursor (or set the PATH inherited by the app's main process) and retry.";

async fn call_cursor_agent(prompt: &str) -> Result<String, CallError> {
    let child = tokio::process::Command::new(CLI_NAME)
        .args(CLI_ARGS)
        .arg(prompt)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                CallError::Missing
            } else {
                CallError::Other(e.to_string())
            }
        })?;
    let pid = child.id();
    let output = match tokio::time::timeout(
        Duration::from_millis(CLI_TIMEOUT_MS),
        child.wait_with_output(),
    )
    .await
    {
        Ok(result) => result.map_err(|e| CallError::Other(e.to_string()))?,
        Err(_) => {
            if let Some(pid) = pid {
                unsafe { libc::kill(pid as i32, libc::SIGTERM) };
            }
            return Err(CallError::Other(format!(
                "cursor-agent timed out after {CLI_TIMEOUT_MS}ms"
            )));
        }
    };
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    if output.status.success() {
        return Ok(stdout.trim().to_string());
    }
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let detail = if stderr.is_empty() { stdout } else { stderr };
    let trimmed: String = detail.trim().chars().take(400).collect();
    let code = output
        .status
        .code()
        .map(|c| c.to_string())
        .unwrap_or_else(|| "null".to_string());
    Err(CallError::Other(format!(
        "cursor-agent exited {code}: {trimmed}"
    )))
}

pub fn first_sentence(text: &str) -> String {
    let lines: Vec<&str> = text
        .split('\n')
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .collect();
    let candidate = lines
        .iter()
        .find(|l| !l.starts_with(['#', '>', '*', '-']))
        .or(lines.first())
        .copied()
        .unwrap_or("");
    let candidate = candidate
        .strip_prefix(['"', '「', '『'])
        .unwrap_or(candidate);
    let candidate = candidate
        .strip_suffix(['"', '」', '』'])
        .unwrap_or(candidate);
    candidate.chars().take(MAX_OUTPUT_CHARS).collect()
}

async fn summarize_one(
    store: &WorkLocalStore,
    cluster_id: i64,
    on_label: Option<&LabelCallback>,
) -> Result<Option<String>, CallError> {
    let members = store
        .list_cluster_members(cluster_id)
        .map_err(CallError::Other)?;
    if members.is_empty() {
        return Ok(None);
    }
    let raw = call_cursor_agent(&build_prompt(&members)).await?;
    let text = first_sentence(&raw);
    let label: Option<String> =
        Some(text.chars().take(60).collect()).filter(|l: &String| !l.is_empty());
    let summary = Some(text.as_str()).filter(|t| !t.is_empty());
    store
        .set_cluster_summary(cluster_id, summary)
        .map_err(CallError::Other)?;
    if let Some(label) = label {
        let signature = store
            .list_clusters()
            .map_err(CallError::Other)?
            .into_iter()
            .find(|c| c.id == cluster_id)
            .and_then(|c| c.signature);
        store
            .set_cluster_label(cluster_id, Some(&label), "ai", signature.as_deref())
            .map_err(CallError::Other)?;
        if let Some(cb) = on_label {
            cb(ClusterLabelEvent {
                cluster_id,
                label: Some(label),
                source: "ai",
            });
        }
    }
    Ok(Some(text).filter(|t| !t.is_empty()))
}

pub async fn summarize_clusters(
    store: &WorkLocalStore,
    options: SummarizeOptions,
) -> Result<ClusterSummaryResult, String> {
    let concurrency = options.concurrency.unwrap_or(3).clamp(1, 8);
    let clusters = store.list_clusters()?;
    let provider = Some(SUMMARY_MODEL_LABEL.to_string());
    if clusters.is_empty() {
        return Ok(ClusterSummaryResult {
            total: 0,
            summarized: 0,
            skipped: 0,
            failed: 0,
            provider,
            message: None,
        });
    }

    let queue: Vec<i64> = clusters
        .iter()
        .filter(|c| options.force || c.summary.as_deref().is_none_or(str::is_empty))
        .map(|c| c.id)
        .collect();
    let mut skipped = clusters.len() - queue.len();
    if queue.is_empty() {
        return Ok(ClusterSummaryResult {
            total: clusters.len(),
            summarized: 0,
            skipped,
            failed: 0,
            provider,
            message: Some(
                "all clusters already summarized; use Re-summarize to regenerate.".to_string(),
            ),
        });
    }

    let mut summarized = 0;
    let mut failed = 0;
    let mut abort_message: Option<String> = None;
    for batch in queue.chunks(concurrency) {
        if abort_message.is_some() {
            break;
        }
        let settled = join_all(
            batch
                .iter()
                .map(|id| summarize_one(store, *id, options.on_label.as_ref())),
        )
        .await;
        for result in settled {
            match result {
                Ok(Some(_)) => summarized += 1,
                Ok(None) => skipped += 1,
                Err(CallError::Missing) => {
                    failed += 1;
                    abort_message = Some(MISSING_MESSAGE.to_string());
                }
                Err(CallError::Other(e)) => {
                    failed += 1;
                    eprintln!("[work] cluster summary failed: {e}");
                }
            }
        }
    }

    Ok(ClusterSummaryResult {
        total: clusters.len(),
        summarized,
        skipped,
        failed,
        provider,
        message: abort_message,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::work::test_util::{item, temp_store};

    #[test]
    fn work_first_sentence_picks_plain_line() {
        assert_eq!(
            first_sentence("# Title\n\n- bullet\n\"결제 장애 대응\"\n"),
            "결제 장애 대응"
        );
        assert_eq!(first_sentence("- only bullet"), "- only bullet");
        assert_eq!(first_sentence(""), "");
        assert_eq!(first_sentence(&"가".repeat(200)).chars().count(), 160);
    }

    #[test]
    fn work_build_prompt_snippets() {
        let mut a = item("a", "jira", "T1");
        a.summary = "  many \n spaces ".into();
        let b = item("b", "onedrive", "T2");
        let p = build_prompt(&[a, b]);
        assert!(p.starts_with(SYSTEM_PROMPT));
        assert!(p.ends_with("Items:\n- [JIRA] T1\n  many spaces\n- [ONEDRIVE] T2"));
    }

    #[tokio::test]
    async fn work_summarize_skips_when_nothing_to_do() {
        let store = temp_store();
        let r = summarize_clusters(&store, SummarizeOptions::default())
            .await
            .unwrap();
        assert_eq!(r.total, 0);
        assert_eq!(r.provider.as_deref(), Some("cursor-agent"));
        store
            .upsert_items("jira", &[item("a", "jira", "A"), item("b", "jira", "B")])
            .unwrap();
        store
            .replace_clusters(&[crate::work::local_store::NewCluster {
                label: None,
                label_source: "local".into(),
                signature: None,
                item_ids: vec!["a".into(), "b".into()],
            }])
            .unwrap();
        let id = store.list_clusters().unwrap()[0].id;
        store.set_cluster_summary(id, Some("done")).unwrap();
        let r = summarize_clusters(&store, SummarizeOptions::default())
            .await
            .unwrap();
        assert_eq!(r.skipped, 1);
        assert!(r
            .message
            .unwrap()
            .starts_with("all clusters already summarized"));
    }
}
