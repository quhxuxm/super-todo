use std::path::PathBuf;

use rmcp::ServiceExt;
use rmcp::transport::stdio;
use super_todo_mcp::TodoMcpServer;

const DB_ENV: &str = "SUPER_TODO_DB";

fn default_db_path() -> PathBuf {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|home| {
                PathBuf::from(home)
                    .join("Library")
                    .join("Application Support")
            })
        })
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("com.supertodo.desktop").join("super-todo.db")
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
