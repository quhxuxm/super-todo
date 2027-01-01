//! Types shared by the backend and frontend for optional GitHub repository sync.
//!
//! The access token never crosses this boundary after it has been saved: the
//! frontend only learns whether a token is configured.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct GithubSyncSettingsInput {
    pub enabled: bool,
    /// Empty (or whitespace) keeps the token that is already stored locally.
    #[serde(default)]
    pub token: String,
    /// `owner/repo`, or a GitHub repository URL.
    #[serde(default)]
    pub repository: String,
    /// Branch used by the backup. Empty means `main`.
    #[serde(default)]
    pub branch: String,
    /// File path inside the repository. Empty means `super-todo.db.b64`.
    #[serde(default)]
    pub path: String,
    /// Display name for a newly created repository profile.
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GithubSyncProfileView {
    pub id: String,
    pub name: String,
    pub token_configured: bool,
    pub repository: Option<String>,
    pub branch: Option<String>,
    pub path: Option<String>,
    pub last_sync_at: Option<i64>,
    pub last_sync_url: Option<String>,
    pub last_sync_error: Option<String>,
    #[serde(default)]
    pub pinned: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GithubSyncConfigView {
    pub enabled: bool,
    pub token_configured: bool,
    pub repository: Option<String>,
    pub branch: Option<String>,
    pub path: Option<String>,
    pub last_sync_at: Option<i64>,
    pub last_sync_url: Option<String>,
    pub last_sync_error: Option<String>,
    pub active_id: Option<String>,
    #[serde(default)]
    pub profiles: Vec<GithubSyncProfileView>,
}

impl Default for GithubSyncConfigView {
    fn default() -> Self {
        Self {
            enabled: false,
            token_configured: false,
            repository: None,
            branch: None,
            path: None,
            last_sync_at: None,
            last_sync_url: None,
            last_sync_error: None,
            active_id: None,
            profiles: Vec::new(),
        }
    }
}

/// Which side of the sync changed, so the UI can say what actually happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SyncDirection {
    /// GitHub held the newer database, so the local data was replaced.
    Pulled,
    /// The local database was newer and was written to GitHub.
    Uploaded,
    /// Both sides already hold the same database.
    Unchanged,
    /// Local and GitHub hold different versions; the user must choose which
    /// side wins before anything is overwritten.
    Conflict,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GithubSyncConflict {
    pub repository: String,
    pub file_name: String,
    pub local_revision: i64,
    pub remote_revision: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GithubSyncResult {
    pub repository: String,
    pub url: String,
    pub synced_at: i64,
    pub size_bytes: u64,
    pub file_name: String,
    pub direction: SyncDirection,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restored_snapshot: Option<crate::AppSnapshot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conflict: Option<GithubSyncConflict>,
}
