//! Types shared by the backend and frontend for optional GitHub remote sync.
//!
//! A backup can live in a private Gist or in a file inside a Git repository.
//! The access token itself never crosses this boundary after it has been saved:
//! the frontend only learns whether a token is configured.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum GithubSyncTarget {
    #[default]
    Gist,
    Repository,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct GithubSyncSettingsInput {
    #[serde(default)]
    pub target: GithubSyncTarget,
    pub enabled: bool,
    /// Empty (or whitespace) keeps the token that is already stored locally.
    #[serde(default)]
    pub token: String,
    /// Empty means "let the next upload create a fresh private gist".
    #[serde(default)]
    pub gist_id: String,
    /// `owner/repo` for repository backup. Empty for Gist backup.
    #[serde(default)]
    pub repository: String,
    /// Branch used by repository backup. Empty means `main`.
    #[serde(default)]
    pub branch: String,
    /// File path inside the repository. Empty means `super-todo.db.b64`.
    #[serde(default)]
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GithubSyncConfigView {
    pub target: GithubSyncTarget,
    pub enabled: bool,
    pub token_configured: bool,
    pub gist_id: Option<String>,
    pub repository: Option<String>,
    pub branch: Option<String>,
    pub path: Option<String>,
    pub last_sync_at: Option<i64>,
    pub last_sync_url: Option<String>,
    pub last_sync_error: Option<String>,
}

impl Default for GithubSyncConfigView {
    fn default() -> Self {
        Self {
            target: GithubSyncTarget::Gist,
            enabled: false,
            token_configured: false,
            gist_id: None,
            repository: None,
            branch: None,
            path: None,
            last_sync_at: None,
            last_sync_url: None,
            last_sync_error: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GithubSyncResult {
    pub target: GithubSyncTarget,
    /// Gist id or `owner/repo`.
    pub location: String,
    pub url: String,
    pub synced_at: i64,
    pub size_bytes: u64,
    pub file_name: String,
}
