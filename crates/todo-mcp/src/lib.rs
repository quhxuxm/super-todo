//! MCP server for Super Todo.
//!
//! Exposes projects, tasks and their prerequisite dependencies to AI agents.
//! Usable either as a standalone stdio binary or embedded in the Tauri desktop
//! app over Streamable HTTP.

pub mod args;
pub mod server;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use super_todo_store::Database;

pub use server::TodoMcpServer;

/// Default loopback port for the embedded HTTP MCP endpoint. The desktop app
/// tries this port, then increments if it is already in use.
pub const MCP_HTTP_PORT: u16 = 39393;
pub const MCP_HTTP_PATH: &str = "/mcp";

/// Returns the URL agents should use to reach the embedded MCP endpoint.
pub fn mcp_http_url(port: u16) -> String {
    format!("http://127.0.0.1:{port}{MCP_HTTP_PATH}")
}

/// Starts the Streamable HTTP MCP endpoint on the given loopback address.
///
/// `db` is the desktop app's existing database handle, shared with every
/// request handler. `cancel` stops the server when the app shuts down.
pub async fn serve_http(
    addr: std::net::SocketAddr,
    db: Arc<Mutex<Database>>,
    db_path: PathBuf,
    cancel: tokio_util::sync::CancellationToken,
) -> Result<(), String> {
    let config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true)
        .with_cancellation_token(cancel.child_token());

    let service = StreamableHttpService::new(
        move || Ok(TodoMcpServer::from_shared(db.clone(), db_path.clone())),
        LocalSessionManager::default().into(),
        config,
    );
    let router = axum::Router::new().route_service(MCP_HTTP_PATH, service);
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .map_err(|error| error.to_string())?;
    axum::serve(listener, router)
        .with_graceful_shutdown(async move { cancel.cancelled().await })
        .await
        .map_err(|error| error.to_string())?;
    Ok(())
}
