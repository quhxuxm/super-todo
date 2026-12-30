use super_todo_core::GithubSyncConfigView;

use crate::api::{AiAgentSettings, ProxySettings, SqliteLocation, UpdateDownloadLocation};
use crate::components::theme_modal::Theme;
use crate::i18n::Lang;

#[derive(Clone, PartialEq, Default)]
pub struct SyncDraft {
    pub enabled: bool,
    pub token: String,
    pub repository: String,
    pub branch: String,
    pub path: String,
}

impl SyncDraft {
    pub fn from_config(config: &GithubSyncConfigView) -> Self {
        Self {
            enabled: config.enabled,
            token: String::new(),
            repository: config.repository.clone().unwrap_or_default(),
            branch: config.branch.clone().unwrap_or_else(|| "main".to_string()),
            path: config
                .path
                .clone()
                .unwrap_or_else(|| "super-todo.db.b64".to_string()),
        }
    }
}

#[derive(Clone, PartialEq, Default)]
pub struct ProxyDraft {
    pub enabled: bool,
    pub scheme: String,
    pub host: String,
    pub port: String,
    pub username: String,
    pub password: String,
}

impl ProxyDraft {
    pub fn from_settings(settings: &ProxySettings) -> Self {
        Self {
            enabled: settings.enabled,
            scheme: settings.scheme.clone(),
            host: settings.host.clone(),
            port: settings.port.to_string(),
            username: settings.username.clone(),
            password: settings.password.clone(),
        }
    }
}

#[derive(Clone, PartialEq)]
pub struct SettingsDrafts {
    pub theme: Theme,
    pub lang: Lang,
    pub task_page_size: String,
    pub running_page_size: String,
    pub stopped_page_size: String,
    pub result_page_size: String,
    pub sync: SyncDraft,
    pub proxy: ProxyDraft,
    pub agent: AiAgentSettings,
    pub storage_dir: String,
    pub update_dir: String,
}

impl SettingsDrafts {
    #[allow(clippy::too_many_arguments)]
    pub fn from_applied(
        theme: Theme,
        lang: Lang,
        task_page_size: usize,
        running_page_size: usize,
        stopped_page_size: usize,
        result_page_size: usize,
        sync_config: &GithubSyncConfigView,
        proxy: &ProxySettings,
        agent: &AiAgentSettings,
        storage_location: Option<&SqliteLocation>,
        update_location: Option<&UpdateDownloadLocation>,
    ) -> Self {
        Self {
            theme,
            lang,
            task_page_size: task_page_size.to_string(),
            running_page_size: running_page_size.to_string(),
            stopped_page_size: stopped_page_size.to_string(),
            result_page_size: result_page_size.to_string(),
            sync: SyncDraft::from_config(sync_config),
            proxy: ProxyDraft::from_settings(proxy),
            agent: agent.clone(),
            storage_dir: storage_location
                .map(|location| location.dir.clone())
                .unwrap_or_default(),
            update_dir: update_location
                .map(|location| location.dir.clone())
                .unwrap_or_default(),
        }
    }
}
