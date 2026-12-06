use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WorkSource {
    Jira,
    Confluence,
    Onedrive,
}

impl WorkSource {
    pub fn as_str(self) -> &'static str {
        match self {
            WorkSource::Jira => "jira",
            WorkSource::Confluence => "confluence",
            WorkSource::Onedrive => "onedrive",
        }
    }

    pub fn parse(source: &str) -> Result<Self, String> {
        match source {
            "jira" => Ok(WorkSource::Jira),
            "confluence" => Ok(WorkSource::Confluence),
            "onedrive" => Ok(WorkSource::Onedrive),
            _ => Err(format!("unsupported source: {source}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncMode {
    All,
    Latest,
    Days,
}

impl SyncMode {
    pub fn as_str(self) -> &'static str {
        match self {
            SyncMode::All => "all",
            SyncMode::Latest => "latest",
            SyncMode::Days => "days",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkItem {
    pub id: String,
    pub source: String,
    #[serde(rename = "type")]
    pub item_type: String,
    pub title: String,
    pub summary: String,
    pub content: String,
    pub url: Option<String>,
    pub author: Option<String>,
    pub external_id: String,
    pub updated_at: Option<String>,
    pub created_at: String,
    pub metadata: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkRelation {
    pub id: String,
    pub from_item_id: String,
    pub to_item_id: String,
    #[serde(rename = "type")]
    pub relation_type: String,
    pub status: String,
    pub reason: String,
    pub confidence: f64,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IntegrationCapability {
    pub source: WorkSource,
    pub label: &'static str,
    pub auth_mode: &'static str,
    pub status: &'static str,
    pub read_models: Vec<&'static str>,
    pub notes: Vec<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IntegrationConnection {
    pub id: String,
    pub source: String,
    pub label: String,
    pub base_url: Option<String>,
    pub cloud_id: Option<String>,
    pub tenant_id: Option<String>,
    pub client_id: Option<String>,
    pub account_hint: Option<String>,
    pub has_secret: bool,
    pub has_oauth: bool,
    pub selected_space_keys: Vec<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveIntegrationConnectionArgs {
    pub source: String,
    pub label: String,
    pub base_url: Option<String>,
    pub cloud_id: Option<String>,
    pub tenant_id: Option<String>,
    pub client_id: Option<String>,
    pub account_hint: Option<String>,
    pub access_token: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ConfluenceSpace {
    pub id: String,
    pub key: String,
    pub name: String,
    #[serde(rename = "type")]
    pub space_type: &'static str,
    pub status: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub struct JiraProject {
    pub id: String,
    pub key: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncState {
    pub source: String,
    pub last_sync_at: Option<String>,
    pub cursor: Option<String>,
    pub status: String,
    pub message: Option<String>,
    pub progress_current: Option<i64>,
    pub progress_total: Option<i64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkSearchArgs {
    pub query: Option<String>,
    pub source: Option<String>,
    #[serde(rename = "type")]
    pub item_type: Option<String>,
    pub limit: Option<f64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SourceFilter {
    pub search: Option<String>,
    pub statuses: Option<Vec<String>>,
    pub offset: Option<f64>,
    pub limit: Option<f64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkAgendaArgs {
    pub global_search: Option<String>,
    pub filters: Option<BTreeMap<String, Option<SourceFilter>>>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgendaCluster {
    pub cluster_id: Option<i64>,
    pub label: String,
    pub item_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgendaSection {
    pub key: &'static str,
    pub label: &'static str,
    pub item_ids: Vec<String>,
    pub clusters: Vec<AgendaCluster>,
    pub status_counts: BTreeMap<String, i64>,
    pub total: usize,
    pub has_more: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkAgenda {
    pub global_search: Option<String>,
    pub generated_at: String,
    pub sections: Vec<AgendaSection>,
    pub items: BTreeMap<String, WorkItem>,
    pub relations: Vec<WorkRelation>,
    pub cluster_summaries: BTreeMap<i64, Option<String>>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkSearchResult {
    pub items: Vec<WorkItem>,
    pub relations: Vec<WorkRelation>,
    pub sync_states: Vec<SyncState>,
    pub total_items: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WorkSyncResult {
    pub source: String,
    pub imported: usize,
    pub relations: usize,
    pub status: String,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelationSearchArgs {
    pub item_ids: Vec<String>,
    pub top_k: Option<f64>,
    pub exclude_selected: Option<bool>,
    pub max_distance: Option<f64>,
    pub sources: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RelationSearchHit {
    pub item: WorkItem,
    pub distance: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct RelationSearchResult {
    pub selected: Vec<WorkItem>,
    pub related: Vec<RelationSearchHit>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClusterRow {
    pub id: i64,
    pub label: Option<String>,
    pub summary: Option<String>,
    pub label_source: String,
    pub signature: Option<String>,
    pub item_count: i64,
    pub updated_at: String,
    pub status_counts: BTreeMap<String, i64>,
    pub source_counts: BTreeMap<String, i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct PurgeCounts {
    pub items: i64,
    pub relations: i64,
    pub vectors: i64,
    pub clusters: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VectorHit {
    pub item_id: String,
    pub distance: f64,
}
