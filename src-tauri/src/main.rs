//! Tauri desktop binary & IPC bindings for HoldPoint.
//!
//! Launches the HoldPoint desktop app, exposing workspace management, ticket
//! fetching, and PTY session commands to the existing HTML/JS frontend via
//! Tauri commands and event streams.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use holdpoint_core::{Ticket, TicketProvider, TicketDetail};
use providers::{create_provider, LocalMarkdownProvider};
use worktree::render_branch_template;
use storage::SessionStore;
use std::path::Path;

fn main() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            fetch_tickets,
            get_ticket_detail,
            restore_sessions,
            render_branch,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

/// Resolve the configured TicketProvider from `.holdpoint.toml` (or env fallbacks).
fn resolve_provider(repo_root: &Path) -> Box<dyn TicketProvider> {
    match create_provider(repo_root) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("Warning: failed to create configured provider ({}), falling back to LocalMarkdownProvider: {}", e, std::backtrace::Backtrace::force_capture());
            let _ = repo_root; // suppress unused
            Box::new(LocalMarkdownProvider::new("."))
        }
    }
}

/// Fetch tickets from the configured provider (default: LocalMarkdownProvider).
#[tauri::command]
async fn fetch_tickets() -> Result<Vec<Ticket>, String> {
    let provider = resolve_provider(std::path::Path::new("."));
    TicketProvider::fetch_tickets(&provider).map_err(|e| e.to_string())
}

/// Get a ticket detail by id.
#[tauri::command]
async fn get_ticket_detail(id: String) -> Result<Option<TicketDetail>, String> {
    let provider = resolve_provider(std::path::Path::new("."));
    TicketProvider::get_ticket_detail(&provider, &id).map_err(|e| e.to_string())
}

/// Restore persisted sessions from SQLite.
#[tauri::command]
async fn stream_pty_output(_session_id: String, _chunk: String) -> Result<(), String> {
    // Acknowledge receipt of PTY output chunk for session `_session_id`
    Ok(())
}

#[tauri::command]
async fn restore_sessions(db_path: String) -> Result<Vec<serde_json::Value>, String> {
    let store = SessionStore::open(&db_path).map_err(|e| e.to_string())?;
    let sessions = store.list_sessions().map_err(|e| e.to_string())?;
    Ok(sessions
        .into_iter()
        .map(|s| serde_json::json!({
            "session_id": s.0,
            "ticket_id": s.1,
            "worktree_path": s.2,
            "agent": s.3,
            "state": s.4,
        }))
        .collect())
}

#[tauri::command]
fn render_branch(template: String, ticket_key: String, title: String) -> String {
    render_branch_template(&template, &ticket_key, &title)
}
