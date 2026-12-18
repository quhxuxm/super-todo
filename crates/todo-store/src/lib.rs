//! Shared, platform-independent SQLite store for Super Todo.
//!
//! Both the Tauri desktop application and the MCP server use this crate so
//! project/task/dependency rules have a single implementation.

pub mod db;

pub use db::{Database, SyncDecision};
