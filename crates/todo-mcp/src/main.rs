use std::path::PathBuf;

use rmcp::ServiceExt;
use rmcp::transport::stdio;
use super_todo_mcp::TodoMcpServer;

const DB_ENV: &str = "SUPER_TODO_DB";
const APP_ID: &str = "com.supertodo.desktop";

fn default_data_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    if let Some(appdata) = std::env::var_os("APPDATA") {
        return PathBuf::from(appdata).join(APP_ID);
    }
    if cfg!(target_os = "macos") {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join(APP_ID);
        }
    }
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local").join("share"))
        })
        .unwrap_or_else(|| PathBuf::from("."));
    base.join(APP_ID)
}

fn config_dir_candidates() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if cfg!(target_os = "macos") {
        if let Some(home) = std::env::var_os("HOME") {
            dirs.push(
                PathBuf::from(home)
                    .join("Library")
                    .join("Application Support")
                    .join(APP_ID),
            );
        }
    } else {
        if let Some(config) = std::env::var_os("XDG_CONFIG_HOME") {
            dirs.push(PathBuf::from(config).join(APP_ID));
        }
        if let Some(home) = std::env::var_os("HOME") {
            dirs.push(PathBuf::from(home).join(".config").join(APP_ID));
        }
        if let Some(appdata) = std::env::var_os("APPDATA") {
            dirs.push(PathBuf::from(appdata).join(APP_ID));
        }
    }
    dirs
}

/// The desktop app can store its SQLite database in a user-selected folder.
/// Follow that setting when `--db` / `SUPER_TODO_DB` are not given.
fn configured_db_path() -> Option<PathBuf> {
    for dir in config_dir_candidates() {
        let Ok(raw) = std::fs::read_to_string(dir.join("app-settings.json")) else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw) else {
            continue;
        };
        let Some(configured) = value.get("sqliteDir").and_then(|v| v.as_str()) else {
            continue;
        };
        let path = PathBuf::from(configured.trim());
        if path.is_absolute() {
            return Some(path.join("super-todo.db"));
        }
    }
    None
}

fn default_db_path() -> PathBuf {
    configured_db_path().unwrap_or_else(|| default_data_dir().join("super-todo.db"))
}

fn db_path_from_args() -> PathBuf {
    let args: Vec<String> = std::env::args().skip(1).collect();
    for (index, arg) in args.iter().enumerate() {
        if (arg == "--db" || arg == "-d") && index + 1 < args.len() {
            return PathBuf::from(&args[index + 1]);
        }
    }
    std::env::var_os(DB_ENV)
        .map(PathBuf::from)
        .unwrap_or_else(default_db_path)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let db_path = db_path_from_args();
    if let Some(parent) = db_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let server = TodoMcpServer::new(db_path)?;
    let service = server.serve(stdio()).await?;
    service.waiting().await?;
    Ok(())
}
