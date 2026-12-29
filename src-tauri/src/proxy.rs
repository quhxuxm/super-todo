//! Application-level HTTP / SOCKS5 proxy configuration.
//!
//! The proxy is stored in `app-settings.json` and applied to every outbound
//! connection: GitHub sync requests, auto-update checks/downloads, and AI
//! agent child processes (through the standard proxy environment variables).

use std::collections::HashMap;
use std::process::Command;
use std::sync::{OnceLock, RwLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use super_todo_core::{t, t_args};

const PROXY_ENV_VARS: [&str; 6] = [
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "http_proxy",
    "https_proxy",
    "all_proxy",
];
const NO_PROXY_VARS: [&str; 2] = ["NO_PROXY", "no_proxy"];
const DEFAULT_NO_PROXY: &str = "localhost,127.0.0.1,::1";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxySettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_scheme")]
    pub scheme: String,
    #[serde(default)]
    pub host: String,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
}

fn default_scheme() -> String {
    "http".into()
}

fn default_port() -> u16 {
    7890
}

impl Default for ProxySettings {
    fn default() -> Self {
        Self {
            enabled: false,
            scheme: default_scheme(),
            host: String::new(),
            port: default_port(),
            username: String::new(),
            password: String::new(),
        }
    }
}

impl ProxySettings {
    /// Validates the fields and builds the proxy URL used by reqwest and
    /// subprocesses. Returns `None` when proxying is disabled.
    pub fn url(&self) -> Result<Option<String>, String> {
        if !self.enabled {
            return Ok(None);
        }
        let scheme = self.scheme.trim().to_ascii_lowercase();
        if !matches!(scheme.as_str(), "http" | "socks5") {
            return Err(t("proxy.error.invalid_scheme").to_string());
        }
        let host = self.host.trim();
        if host.is_empty()
            || host.contains(char::is_whitespace)
            || host.contains("://")
            || host.contains('/')
            || host.contains(':')
        {
            return Err(t("proxy.error.invalid_host").to_string());
        }
        if self.port == 0 {
            return Err(t("proxy.error.invalid_port").to_string());
        }
        let mut url = reqwest::Url::parse(&format!("{scheme}://{host}:{}", self.port))
            .map_err(|error| t_args("proxy.error.invalid_url", &[error.to_string()]))?;
        let username = self.username.trim();
        if !username.is_empty() {
            url.set_username(username)
                .map_err(|_| t("proxy.error.invalid_auth").to_string())?;
        }
        if !self.password.is_empty() {
            url.set_password(Some(self.password.as_str()))
                .map_err(|_| t("proxy.error.invalid_auth").to_string())?;
        }
        Ok(Some(url.to_string()))
    }
}

static CURRENT_URL: RwLock<Option<String>> = RwLock::new(None);
static ORIGINAL_ENV: OnceLock<HashMap<&'static str, Option<String>>> = OnceLock::new();

fn original_env() -> &'static HashMap<&'static str, Option<String>> {
    ORIGINAL_ENV.get_or_init(|| {
        PROXY_ENV_VARS
            .iter()
            .chain(NO_PROXY_VARS.iter())
            .map(|&name| (name, std::env::var(name).ok()))
            .collect()
    })
}

/// Activates (or clears) the proxy for this process and future child processes.
/// Called on startup and whenever the user saves the proxy settings.
pub fn configure(settings: &ProxySettings) -> Result<(), String> {
    let url = settings.url()?;
    if let Ok(mut current) = CURRENT_URL.write() {
        *current = url.clone();
    }
    let originals = original_env();
    match url {
        Some(url) => {
            for &name in &PROXY_ENV_VARS {
                // SAFETY-free std API in edition 2021; called from the main
                // setup thread or a serialized settings command.
                std::env::set_var(name, &url);
            }
            for &name in &NO_PROXY_VARS {
                std::env::set_var(name, DEFAULT_NO_PROXY);
            }
        }
        None => {
            for &name in PROXY_ENV_VARS.iter().chain(NO_PROXY_VARS.iter()) {
                match originals.get(name).and_then(|value| value.as_deref()) {
                    Some(value) => std::env::set_var(name, value),
                    None => std::env::remove_var(name),
                }
            }
        }
    }
    Ok(())
}

pub fn url() -> Option<String> {
    CURRENT_URL.read().ok().and_then(|guard| guard.clone())
}

/// Builds a reqwest 0.12 proxy matcher from the active settings.
pub fn reqwest_proxy() -> Result<Option<reqwest::Proxy>, String> {
    let Some(url) = url() else {
        return Ok(None);
    };
    reqwest::Proxy::all(url)
        .map(Some)
        .map_err(|error| t_args("proxy.error.invalid_url", &[error.to_string()]))
}

/// Passes the active proxy to AI agent CLI processes, which read the standard
/// `HTTP_PROXY` / `HTTPS_PROXY` / `ALL_PROXY` environment variables.
pub fn apply_to_command(command: &mut Command) {
    if let Some(url) = url() {
        for &name in &PROXY_ENV_VARS {
            command.env(name, &url);
        }
        for &name in &NO_PROXY_VARS {
            command.env(name, DEFAULT_NO_PROXY);
        }
    }
}

/// Tests connectivity to GitHub through the given (possibly unsaved) settings.
pub async fn test_connection(settings: &ProxySettings) -> Result<(), String> {
    let proxy_url = settings.url()?;
    let mut builder = reqwest::Client::builder()
        .user_agent(format!("SuperTodo/{}", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(12));
    if let Some(proxy_url) = proxy_url {
        builder = builder.proxy(
            reqwest::Proxy::all(proxy_url)
                .map_err(|error| t_args("proxy.error.invalid_url", &[error.to_string()]))?,
        );
    }
    let client = builder
        .build()
        .map_err(|error| t_args("proxy.error.init_failed", &[error.to_string()]))?;
    let response = client
        .get("https://github.com")
        .send()
        .await
        .map_err(|error| t_args("proxy.error.connect_failed", &[error.to_string()]))?;
    if !response.status().is_success() {
        return Err(t_args("proxy.error.http_status", &[response.status().to_string()]));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_http_and_socks5_urls() {
        let mut settings = ProxySettings {
            enabled: true,
            scheme: "http".into(),
            host: "127.0.0.1".into(),
            port: 7890,
            ..Default::default()
        };
        assert_eq!(settings.url().unwrap().as_deref(), Some("http://127.0.0.1:7890/"));
        settings.scheme = "SOCKS5".into();
        settings.username = "user".into();
        settings.password = "p@ss".into();
        assert_eq!(
            settings.url().unwrap().as_deref(),
            Some("socks5://user:p%40ss@127.0.0.1:7890")
        );
        settings.enabled = false;
        assert_eq!(settings.url().unwrap(), None);
    }

    #[test]
    fn rejects_invalid_settings() {
        assert!(ProxySettings {
            enabled: true,
            scheme: "ftp".into(),
            host: "127.0.0.1".into(),
            port: 7890,
            ..Default::default()
        }
        .url()
        .is_err());
        assert!(ProxySettings {
            enabled: true,
            scheme: "http".into(),
            host: "http://127.0.0.1".into(),
            port: 7890,
            ..Default::default()
        }
        .url()
        .is_err());
        assert!(ProxySettings {
            enabled: true,
            scheme: "http".into(),
            host: "127.0.0.1".into(),
            port: 0,
            ..Default::default()
        }
        .url()
        .is_err());
    }
}
