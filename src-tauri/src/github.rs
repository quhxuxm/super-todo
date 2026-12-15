//! Optional GitHub repository backup.
//!
//! The whole local SQLite database is exported with `VACUUM INTO`, base64
//! encoded and committed as a single file in a **Git repository**. Only
//! `reqwest` + rustls is used, so this module builds and runs on macOS, Windows
//! and Linux without OpenSSL or other platform TLS libraries.

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use base64::Engine as _;
use reqwest::header::{ACCEPT, AUTHORIZATION};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use super_todo_core::{GithubSyncConfigView, GithubSyncSettingsInput};

pub const BACKUP_FILE_NAME: &str = "super-todo.db.b64";
pub const DEFAULT_BRANCH: &str = "main";
const COMMIT_MESSAGE: &str = "Update Super Todo backup";
const API_BASE: &str = "https://api.github.com";
const CONFIG_FILE_NAME: &str = "github-sync.json";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct StoredConfig {
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    token: Option<String>,
    #[serde(default)]
    repository: Option<String>,
    #[serde(default)]
    branch: Option<String>,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    last_sync_at: Option<i64>,
    #[serde(default)]
    last_sync_url: Option<String>,
    #[serde(default)]
    last_sync_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncTarget {
    pub token: String,
    pub repository: String,
    pub branch: String,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadOutcome {
    pub repository: String,
    pub url: String,
    pub file_name: String,
}

/// Local settings store for GitHub sync. It lives next to the app data in the
/// platform config directory, never inside the SQLite file that gets uploaded.
pub struct GithubSyncStore {
    path: PathBuf,
    config: StoredConfig,
}

impl GithubSyncStore {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            config: StoredConfig::default(),
        }
    }

    pub fn load(path: PathBuf) -> Result<Self, String> {
        let raw =
            fs::read_to_string(&path).map_err(|error| format!("无法读取同步配置：{error}"))?;
        let mut config: StoredConfig =
            serde_json::from_str(&raw).map_err(|error| format!("同步配置格式无效：{error}"))?;
        // Configs from the removed Gist mode have no repository; keep them from
        // launching automatic uploads that can never succeed.
        if config.enabled && config.repository.is_none() {
            config.enabled = false;
        }
        Ok(Self { path, config })
    }

    /// Load an existing config, falling back to defaults when the file is
    /// missing or unreadable so a damaged file never prevents the app starting.
    pub fn load_or_default(path: PathBuf) -> Self {
        Self::load(path.clone()).unwrap_or_else(|_| Self::new(path))
    }

    pub fn config_path(config_dir: &std::path::Path) -> PathBuf {
        config_dir.join(CONFIG_FILE_NAME)
    }

    pub fn view(&self) -> GithubSyncConfigView {
        GithubSyncConfigView {
            enabled: self.config.enabled,
            token_configured: self
                .config
                .token
                .as_ref()
                .is_some_and(|token| !token.trim().is_empty()),
            repository: self.config.repository.clone(),
            branch: self.config.branch.clone(),
            path: self.config.path.clone(),
            last_sync_at: self.config.last_sync_at,
            last_sync_url: self.config.last_sync_url.clone(),
            last_sync_error: self.config.last_sync_error.clone(),
        }
    }

    pub fn save_settings(
        &mut self,
        input: GithubSyncSettingsInput,
    ) -> Result<GithubSyncConfigView, String> {
        let token_input = input.token.trim();
        let token = if token_input.is_empty() {
            self.config.token.clone()
        } else {
            Some(token_input.to_string())
        };
        let has_token = token
            .as_ref()
            .is_some_and(|stored| !stored.trim().is_empty());
        if input.enabled && !has_token {
            return Err("启用 GitHub 同步前，请先填写访问令牌".to_string());
        }

        let repository = normalize_repository(&input.repository)?;
        let branch = normalize_branch(&input.branch)?;
        let path = normalize_path(&input.path)?;
        if input.enabled && repository.is_none() {
            return Err("启用仓库同步前，请填写仓库，例如 owner/repo".to_string());
        }

        let changed = repository != self.config.repository
            || branch != self.config.branch
            || path != self.config.path;
        let was_enabled = self.config.enabled;
        self.config.enabled = input.enabled;
        self.config.token = token;
        self.config.repository = repository;
        self.config.branch = branch;
        self.config.path = path;
        if changed {
            self.config.last_sync_at = None;
            self.config.last_sync_url = None;
            self.config.last_sync_error = None;
        }
        if !input.enabled || !was_enabled {
            self.config.last_sync_error = None;
        }
        self.persist()?;
        Ok(self.view())
    }

    /// Returns the token and destination for an upload, or a human-readable
    /// reason why syncing is not available right now.
    pub fn sync_target(&self) -> Result<SyncTarget, String> {
        if !self.config.enabled {
            return Err("请先在同步设置中启用 GitHub 同步".to_string());
        }
        let Some(token) = self
            .config
            .token
            .as_ref()
            .map(|value| value.trim())
            .filter(|value| !value.is_empty())
        else {
            return Err("尚未配置 GitHub 访问令牌".to_string());
        };
        let Some(repository) = self.config.repository.clone() else {
            return Err("尚未配置同步仓库，请填写 owner/repo".to_string());
        };
        Ok(SyncTarget {
            token: token.to_string(),
            repository,
            branch: self
                .config
                .branch
                .clone()
                .unwrap_or_else(|| DEFAULT_BRANCH.to_string()),
            path: self
                .config
                .path
                .clone()
                .unwrap_or_else(|| BACKUP_FILE_NAME.to_string()),
        })
    }

    pub fn record_sync_success(
        &mut self,
        outcome: &UploadOutcome,
        synced_at: i64,
    ) -> Result<(), String> {
        self.config.last_sync_at = Some(synced_at);
        self.config.last_sync_url = Some(outcome.url.clone());
        self.config.last_sync_error = None;
        self.persist()
    }

    /// Best-effort persistence of the latest error so the UI can display it
    /// after reopening the app. The original sync error is still returned.
    pub fn record_sync_failure(&mut self, message: &str) {
        self.config.last_sync_error = Some(message.to_string());
        let _ = self.persist();
    }

    fn persist(&self) -> Result<(), String> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent).map_err(|error| format!("无法创建同步配置目录：{error}"))?;
        }
        let payload = serde_json::to_vec_pretty(&self.config)
            .map_err(|error| format!("无法序列化同步配置：{error}"))?;
        let temp_path = self.path.with_extension("json.tmp");
        fs::write(&temp_path, payload).map_err(|error| format!("无法写入同步配置：{error}"))?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&temp_path, fs::Permissions::from_mode(0o600))
                .map_err(|error| format!("无法设置同步配置权限：{error}"))?;
        }

        match fs::rename(&temp_path, &self.path) {
            Ok(()) => Ok(()),
            Err(error) => {
                // Windows cannot rename over an existing file; replace it
                // explicitly there. On Unix the rename is atomic.
                if cfg!(windows) && self.path.exists() {
                    let _ = fs::remove_file(&self.path);
                    fs::rename(&temp_path, &self.path)
                        .map_err(|error| format!("无法保存同步配置：{error}"))
                } else {
                    let _ = fs::remove_file(&temp_path);
                    Err(format!("无法保存同步配置：{error}"))
                }
            }
        }
    }
}

fn normalize_repository(raw: &str) -> Result<Option<String>, String> {
    let mut value = raw.trim();
    if value.is_empty() {
        return Ok(None);
    }
    for prefix in [
        "https://github.com/",
        "http://github.com/",
        "https://www.github.com/",
        "github.com/",
    ] {
        if let Some(rest) = value.strip_prefix(prefix) {
            value = rest;
            break;
        }
    }
    let value = value.trim_matches('/');
    let value = value.strip_suffix(".git").unwrap_or(value);
    let mut segments = value.split('/');
    let owner = segments.next().unwrap_or_default();
    let repo = segments.next().unwrap_or_default();
    if owner.is_empty()
        || repo.is_empty()
        || segments.next().is_some()
        || !is_github_name(owner)
        || !is_github_name(repo)
    {
        return Err("仓库格式不正确，应为 owner/repo".to_string());
    }
    Ok(Some(format!("{owner}/{repo}")))
}

fn is_github_name(value: &str) -> bool {
    value
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn normalize_branch(raw: &str) -> Result<Option<String>, String> {
    let value = raw.trim();
    if value.is_empty() {
        return Ok(None);
    }
    let valid = value.len() <= 200
        && !value.starts_with('/')
        && !value.ends_with('/')
        && !value.contains("..")
        && !value.contains("//")
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '-' | '_' | '.' | '@'));
    if !valid {
        return Err("分支名称格式不正确".to_string());
    }
    Ok(Some(value.to_string()))
}

fn normalize_path(raw: &str) -> Result<Option<String>, String> {
    let value = raw.trim().trim_matches('/');
    if value.is_empty() {
        return Ok(None);
    }
    let valid = value.len() <= 300
        && value.split('/').all(|segment| {
            !segment.is_empty()
                && segment != "."
                && segment != ".."
                && segment.chars().all(|c| {
                    c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/' | '@' | '+')
                })
        });
    if !valid {
        return Err("仓库文件路径格式不正确".to_string());
    }
    Ok(Some(value.to_string()))
}

// ---------------------------------------------------------------- HTTP upload

#[derive(Serialize)]
struct RepositoryFilePayload<'a> {
    message: &'a str,
    content: &'a str,
    branch: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    sha: Option<&'a str>,
}

#[derive(Deserialize)]
struct GithubErrorBody {
    #[serde(default)]
    message: String,
}

#[derive(Deserialize)]
struct RepositoryContentResponse {
    #[serde(default)]
    sha: String,
}

#[derive(Deserialize)]
struct RepositoryWriteResponse {
    #[serde(default)]
    content: Option<RepositoryContentUrl>,
}

#[derive(Deserialize)]
struct RepositoryContentUrl {
    #[serde(default)]
    html_url: String,
}

pub fn encode_backup(database: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(database)
}

fn repository_payload<'a>(
    encoded: &'a str,
    branch: &'a str,
    sha: Option<&'a str>,
) -> RepositoryFilePayload<'a> {
    RepositoryFilePayload {
        message: COMMIT_MESSAGE,
        content: encoded,
        branch,
        sha,
    }
}

/// Uploads a raw SQLite snapshot to the configured repository file.
pub async fn upload_snapshot(
    target: &SyncTarget,
    database: &[u8],
) -> Result<UploadOutcome, String> {
    let encoded = encode_backup(database);
    let client = reqwest::Client::builder()
        .user_agent(format!("SuperTodo/{}", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(45))
        .build()
        .map_err(|error| format!("无法初始化网络客户端：{error}"))?;
    upload_repository(
        &client,
        &target.token,
        &target.repository,
        &target.branch,
        &target.path,
        &encoded,
    )
    .await
}

async fn upload_repository(
    client: &reqwest::Client,
    token: &str,
    repository: &str,
    branch: &str,
    path: &str,
    encoded: &str,
) -> Result<UploadOutcome, String> {
    let auth = format!("Bearer {token}");
    let contents_url = format!("{API_BASE}/repos/{repository}/contents/{path}");

    let existing = client
        .get(&contents_url)
        .query(&[("ref", branch)])
        .header(AUTHORIZATION, &auth)
        .header(ACCEPT, "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .await
        .map_err(|error| network_error(&error))?;
    let status = existing.status();
    let body = existing
        .text()
        .await
        .map_err(|error| format!("读取 GitHub 响应失败：{error}"))?;
    let sha = if status == StatusCode::NOT_FOUND {
        None
    } else if status.is_success() {
        let parsed: RepositoryContentResponse = serde_json::from_str(&body)
            .map_err(|error| format!("无法解析仓库文件信息：{error}"))?;
        (!parsed.sha.trim().is_empty()).then_some(parsed.sha)
    } else {
        return Err(describe_github_error(status, &body));
    };

    let payload = repository_payload(encoded, branch, sha.as_deref());
    let response = client
        .put(&contents_url)
        .header(AUTHORIZATION, &auth)
        .header(ACCEPT, "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .json(&payload)
        .send()
        .await
        .map_err(|error| network_error(&error))?;
    let status = response.status();
    let body = response
        .text()
        .await
        .map_err(|error| format!("读取 GitHub 响应失败：{error}"))?;
    if !status.is_success() {
        return Err(describe_github_error(status, &body));
    }

    let parsed = serde_json::from_str::<RepositoryWriteResponse>(&body).ok();
    let url = parsed
        .and_then(|value| value.content)
        .map(|content| content.html_url)
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| format!("https://github.com/{repository}/blob/{branch}/{path}"));
    Ok(UploadOutcome {
        repository: repository.to_string(),
        url,
        file_name: path.to_string(),
    })
}

fn network_error(error: &reqwest::Error) -> String {
    if error.is_timeout() {
        "连接 GitHub 超时，请检查网络后重试".to_string()
    } else if error.is_connect() {
        "无法连接 GitHub，请检查网络后重试".to_string()
    } else {
        format!("请求 GitHub 失败：{error}")
    }
}

fn describe_github_error(status: StatusCode, body: &str) -> String {
    let message = serde_json::from_str::<GithubErrorBody>(body)
        .map(|parsed| parsed.message)
        .unwrap_or_default();
    let detail = if message.trim().is_empty() {
        String::new()
    } else {
        format!("：{}", message.trim())
    };
    match status.as_u16() {
        401 => "GitHub 令牌无效或已过期（HTTP 401），请重新生成并更新访问令牌".to_string(),
        403 => {
            if message.to_ascii_lowercase().contains("rate limit") {
                "GitHub API 请求过于频繁，请稍后再试".to_string()
            } else {
                format!(
                    "GitHub 拒绝访问（HTTP 403），请确认令牌具有该仓库的 Contents 读写权限{detail}"
                )
            }
        }
        404 => {
            format!("找不到仓库、分支或文件（HTTP 404），请检查 owner/repo、分支和文件路径{detail}")
        }
        409 => format!("GitHub 仓库当前为空或发生冲突（HTTP 409）{detail}"),
        422 => {
            format!("GitHub 拒绝了仓库同步请求（HTTP 422），请确认分支已存在且文件路径有效{detail}")
        }
        _ => format!("GitHub 同步失败（HTTP {}）{detail}", status.as_u16()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_config_path(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "super-todo-sync-{label}-{}-{nanos}.json",
            std::process::id()
        ))
    }

    fn cleanup(path: &PathBuf) {
        let _ = fs::remove_file(path);
        let _ = fs::remove_file(path.with_extension("json.tmp"));
    }

    fn settings(enabled: bool, token: &str, repository: &str) -> GithubSyncSettingsInput {
        GithubSyncSettingsInput {
            enabled,
            token: token.into(),
            repository: repository.into(),
            ..GithubSyncSettingsInput::default()
        }
    }

    #[test]
    fn settings_are_validated_persisted_and_token_stays_private() {
        let path = temp_config_path("settings");
        let mut store = GithubSyncStore::new(path.clone());
        assert_eq!(store.view(), GithubSyncConfigView::default());

        let err = store
            .save_settings(settings(true, "   ", "acme/repo"))
            .unwrap_err();
        assert!(err.contains("访问令牌"), "{err}");
        assert!(!path.exists(), "invalid settings must not be written");

        let err = store
            .save_settings(settings(true, "ghp_super_secret", ""))
            .unwrap_err();
        assert!(err.contains("owner/repo"), "{err}");

        let view = store
            .save_settings(GithubSyncSettingsInput {
                enabled: true,
                token: "  ghp_super_secret  ".into(),
                repository: "https://github.com/acme/super-todo.git".into(),
                branch: "release".into(),
                path: "/backups/todo.db.b64".into(),
            })
            .unwrap();
        assert!(view.enabled);
        assert!(view.token_configured);
        assert_eq!(view.repository.as_deref(), Some("acme/super-todo"));
        assert_eq!(view.branch.as_deref(), Some("release"));
        assert_eq!(view.path.as_deref(), Some("backups/todo.db.b64"));
        assert!(!format!("{view:?}").contains("ghp_super_secret"));
        assert!(!serde_json::to_string(&view)
            .unwrap()
            .contains("ghp_super_secret"));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(
                mode & 0o077,
                0,
                "config file must not be readable by others"
            );
        }

        let loaded = GithubSyncStore::load(path.clone()).unwrap();
        assert!(loaded.view().token_configured);
        let target = loaded.sync_target().unwrap();
        assert_eq!(target.token, "ghp_super_secret");
        assert_eq!(target.repository, "acme/super-todo");
        assert_eq!(target.branch, "release");
        assert_eq!(target.path, "backups/todo.db.b64");

        // An empty token field keeps the stored token.
        let mut store = loaded;
        let view = store
            .save_settings(GithubSyncSettingsInput {
                enabled: true,
                token: String::new(),
                repository: "acme/repo".into(),
                ..GithubSyncSettingsInput::default()
            })
            .unwrap();
        assert_eq!(view.repository.as_deref(), Some("acme/repo"));
        assert!(view.token_configured);
        assert_eq!(store.sync_target().unwrap().token, "ghp_super_secret");

        let err = store
            .save_settings(settings(true, "", "bad/repo/name"))
            .unwrap_err();
        assert!(err.contains("owner/repo"), "{err}");

        let view = store
            .save_settings(GithubSyncSettingsInput {
                enabled: false,
                repository: "acme/repo".into(),
                ..GithubSyncSettingsInput::default()
            })
            .unwrap();
        assert!(!view.enabled);
        let err = store.sync_target().unwrap_err();
        assert!(err.contains("启用"), "{err}");
        cleanup(&path);
    }

    #[test]
    fn repository_settings_and_legacy_gist_config_are_safe() {
        let path = temp_config_path("repository");
        let mut store = GithubSyncStore::new(path.clone());
        store
            .save_settings(settings(true, "ghp_token", "acme/super-todo"))
            .unwrap();

        for invalid in ["acme", "acme/", "/repo", "a/b/c", "acme/re po"] {
            let err = store
                .save_settings(settings(true, "", invalid))
                .unwrap_err();
            assert!(err.contains("owner/repo"), "{invalid}: {err}");
        }

        let err = store
            .save_settings(GithubSyncSettingsInput {
                enabled: true,
                repository: "acme/repo".into(),
                branch: "../main".into(),
                ..GithubSyncSettingsInput::default()
            })
            .unwrap_err();
        assert!(err.contains("分支"), "{err}");

        let err = store
            .save_settings(GithubSyncSettingsInput {
                enabled: true,
                repository: "acme/repo".into(),
                path: "../todo.db".into(),
                ..GithubSyncSettingsInput::default()
            })
            .unwrap_err();
        assert!(err.contains("路径"), "{err}");

        // A config left behind by the removed Gist mode must not keep syncing.
        fs::write(
            &path,
            r#"{"enabled":true,"token":"ghp_old","gist_id":"abc123"}"#,
        )
        .unwrap();
        let legacy = GithubSyncStore::load(path.clone()).unwrap();
        assert!(!legacy.view().enabled);
        assert!(!legacy.view().repository.is_some());
        cleanup(&path);
    }

    #[test]
    fn sync_results_update_the_view_and_persist_errors() {
        let path = temp_config_path("results");
        let mut store = GithubSyncStore::new(path.clone());
        store
            .save_settings(settings(true, "ghp_token", "acme/repo"))
            .unwrap();

        let outcome = UploadOutcome {
            repository: "acme/repo".into(),
            url: "https://github.com/acme/repo/blob/main/super-todo.db.b64".into(),
            file_name: BACKUP_FILE_NAME.into(),
        };
        store
            .record_sync_success(&outcome, 1_800_000_000_000)
            .unwrap();
        let view = store.view();
        assert_eq!(view.last_sync_at, Some(1_800_000_000_000));
        assert_eq!(
            view.last_sync_url.as_deref(),
            Some("https://github.com/acme/repo/blob/main/super-todo.db.b64")
        );
        assert_eq!(view.last_sync_error, None);

        store.record_sync_failure("网络不可用");
        let reloaded = GithubSyncStore::load(path.clone()).unwrap();
        let view = reloaded.view();
        assert_eq!(view.last_sync_error.as_deref(), Some("网络不可用"));
        assert!(view.token_configured);
        assert_eq!(view.last_sync_at, Some(1_800_000_000_000));

        // A following success clears the stored error.
        store
            .record_sync_success(&outcome, 1_800_000_100_000)
            .unwrap();
        let view = GithubSyncStore::load(path.clone()).unwrap().view();
        assert_eq!(view.last_sync_error, None);
        assert_eq!(view.last_sync_at, Some(1_800_000_100_000));
        cleanup(&path);
    }

    #[test]
    fn repository_payload_updates_an_existing_file_with_its_sha() {
        assert_eq!(encode_backup(b"hello"), "aGVsbG8=");
        let encoded = encode_backup(b"SQLite format 3\0demo");
        let create = serde_json::to_value(repository_payload(&encoded, "main", None)).unwrap();
        assert_eq!(create["message"], COMMIT_MESSAGE);
        assert_eq!(create["content"], encoded);
        assert_eq!(create["branch"], "main");
        assert!(create.get("sha").is_none());
        assert!(!create.to_string().contains("token"));

        let update =
            serde_json::to_value(repository_payload(&encoded, "release", Some("abc123"))).unwrap();
        assert_eq!(update["sha"], "abc123");
        assert_eq!(update["branch"], "release");
    }

    #[test]
    fn github_errors_are_actionable() {
        assert!(describe_github_error(StatusCode::UNAUTHORIZED, "").contains("令牌无效"));
        assert!(describe_github_error(
            StatusCode::FORBIDDEN,
            r#"{"message":"rate limit exceeded"}"#
        )
        .contains("过于频繁"));
        assert!(describe_github_error(StatusCode::NOT_FOUND, "").contains("仓库、分支或文件"));
        assert!(describe_github_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            r#"{"message":"invalid"}"#
        )
        .contains("invalid"));
        assert!(describe_github_error(
            StatusCode::FORBIDDEN,
            r#"{"message":"Resource not accessible"}"#
        )
        .contains("Contents"));
    }
}
