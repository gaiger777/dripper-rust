use super::types::{IntegrationCapability, WorkSource};

pub fn integration_capabilities() -> Vec<IntegrationCapability> {
    vec![
        IntegrationCapability {
            source: WorkSource::Jira,
            label: "JIRA",
            auth_mode: "oauth",
            status: "ready",
            read_models: vec!["issue"],
            notes: vec![
                "Cloud OAuth calls use api.atlassian.com with an accessible-resources cloudId.",
                "Data Center can use a site base URL plus a personal access token.",
                "MVP sync is read-only and imports recently updated issues.",
            ],
        },
        IntegrationCapability {
            source: WorkSource::Confluence,
            label: "Confluence",
            auth_mode: "oauth",
            status: "ready",
            read_models: vec!["page"],
            notes: vec![
                "Cloud OAuth shares Atlassian accessible-resources discovery with JIRA.",
                "Data Center can use a site base URL plus a personal access token.",
                "MVP sync imports recently updated pages and keeps source links.",
            ],
        },
        IntegrationCapability {
            source: WorkSource::Onedrive,
            label: "OneDrive",
            auth_mode: "vendor_api",
            status: "ready",
            read_models: vec!["file"],
            notes: vec![
                "Reads from a local folder synced by the OneDrive desktop app — no Azure or OAuth.",
                "Pick the folder you want indexed (e.g. ~/Library/CloudStorage/OneDrive-…).",
                "Sync walks the folder recursively and stores file name, path, size, and timestamps.",
            ],
        },
    ]
}
