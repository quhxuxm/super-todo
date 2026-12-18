//! Explicit MCP registration for supported AI agents.
//!
//! The user triggers registration from the MCP settings panel. Nothing here
//! runs at app startup. Registration is idempotent and only touches config
//! files that already exist.

use std::path::{Path, PathBuf};

use super_todo_mcp::mcp_http_url;

const SERVER_NAME: &str = "super-todo";

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigResult {
    /// Agent label (codex, opencode, workbuddy, ...).
    pub agent: &'static str,
    /// Absolute path of the configuration file that was checked.
    pub path: String,
    /// Whether the file was modified by this call.
    pub changed: bool,
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
}

fn config_candidates() -> Vec<(&'static str, PathBuf, AgentKind)> {
    let Some(home) = home_dir() else {
        return Vec::new();
    };
    let mut candidates = vec![
        (
            "codex",
            home.join(".codex").join("config.toml"),
            AgentKind::Codex,
        ),
        (
            "workbuddy",
            home.join(".workbuddy").join("mcp.json"),
            AgentKind::Json,
        ),
        (
            "workbuddy-code",
            home.join(".codebuddy").join("mcp.json"),
            AgentKind::Json,
        ),
    ];
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from) {
        candidates.push((
            "opencode",
            xdg.join("opencode").join("opencode.json"),
            AgentKind::Opencode,
        ));
    } else {
        candidates.push((
            "opencode",
            home.join(".config").join("opencode").join("opencode.json"),
            AgentKind::Opencode,
        ));
    }
    candidates
}

#[derive(Clone, Copy)]
enum AgentKind {
    Codex,
    Json,
    Opencode,
}

/// Registers the MCP endpoint in all existing agent configuration files.
/// Only files that already exist are touched, so agents that are not installed
/// are left alone. Returns one entry per candidate that existed.
pub fn configure_agents(port: u16) -> Vec<ConfigResult> {
    let url = mcp_http_url(port);
    let mut results = Vec::new();
    for (agent, path, kind) in config_candidates() {
        if !path.exists() {
            continue;
        }
        let changed = match kind {
            AgentKind::Codex => configure_codex(&path, &url),
            AgentKind::Json => configure_mcp_json(&path, &url, false),
            AgentKind::Opencode => configure_mcp_json(&path, &url, true),
        };
        match changed {
            Ok(changed) => results.push(ConfigResult {
                agent,
                path: path.to_string_lossy().into_owned(),
                changed,
            }),
            Err(error) => {
                eprintln!("[super-todo] failed to configure {agent} at {}: {error}", path.display());
            }
        }
    }
    results
}

const CODEX_HEADER: &str = "[mcp_servers.super-todo]";

fn configure_codex(path: &Path, url: &str) -> Result<bool, String> {
    let text = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
    if text.contains(CODEX_HEADER) {
        return Ok(false);
    }
    let mut updated = text;
    if !updated.ends_with('\n') {
        updated.push('\n');
    }
    updated.push('\n');
    updated.push_str(CODEX_HEADER);
    updated.push('\n');
    updated.push_str(&format!("url = \"{}\"\n", escaped_toml(url)));
    std::fs::write(path, updated).map_err(|error| error.to_string())?;
    Ok(true)
}

fn escaped_toml(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

fn configure_mcp_json(path: &Path, url: &str, opencode: bool) -> Result<bool, String> {
    let text = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
    let mut root: serde_json::Value =
        serde_json::from_str(&text).map_err(|error| error.to_string())?;
    let object = root
        .as_object_mut()
        .ok_or_else(|| "configuration root is not an object".to_string())?;

    let container_key = if opencode { "mcp" } else { "mcpServers" };
    let existed = object
        .get(container_key)
        .and_then(|value| value.get(SERVER_NAME))
        .is_some();
    if existed {
        return Ok(false);
    }

    let container = object
        .entry(container_key.to_string())
        .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
    let container = container
        .as_object_mut()
        .ok_or_else(|| format!("{container_key} is not an object"))?;

    let entry = if opencode {
        serde_json::json!({
            "type": "remote",
            "url": url,
            "enabled": true,
        })
    } else {
        serde_json::json!({
            "type": "streamableHttp",
            "url": url,
        })
    };
    container.insert(SERVER_NAME.to_string(), entry);

    let updated = serde_json::to_string_pretty(&root).map_err(|error| error.to_string())?;
    std::fs::write(path, format!("{updated}\n")).map_err(|error| error.to_string())?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_file(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "super-todo-agent-{}-{}-{name}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    #[test]
    fn codex_config_is_idempotent() {
        let path = temp_file("config.toml");
        std::fs::write(&path, "[model]\nname = \"gpt\"\n").unwrap();
        let url = mcp_http_url(39393);
        assert!(configure_codex(&path, &url).unwrap());
        assert!(!configure_codex(&path, &url).unwrap());
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.matches(CODEX_HEADER).count(), 1);
        assert!(text.contains(&url));
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn json_config_preserves_existing_servers() {
        let path = temp_file("mcp.json");
        std::fs::write(
            &path,
            r#"{"mcpServers":{"other":{"command":"echo"}}}"#,
        )
        .unwrap();
        let url = mcp_http_url(39393);
        assert!(configure_mcp_json(&path, &url, false).unwrap());
        assert!(!configure_mcp_json(&path, &url, false).unwrap());
        let value: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(value["mcpServers"]["other"]["command"].is_string());
        assert_eq!(value["mcpServers"]["super-todo"]["url"], url);
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn opencode_uses_mcp_container_and_remote_type() {
        let path = temp_file("opencode.json");
        std::fs::write(&path, "{}").unwrap();
        let url = mcp_http_url(39393);
        assert!(configure_mcp_json(&path, &url, true).unwrap());
        let value: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(value["mcp"]["super-todo"]["type"], "remote");
        assert_eq!(value["mcp"]["super-todo"]["url"], url);
        std::fs::remove_file(&path).ok();
    }
}
