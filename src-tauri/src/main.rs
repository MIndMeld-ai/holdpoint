//! Tauri desktop binary & IPC bindings for HoldPoint.
//!
//! Launches the HoldPoint desktop app, exposing workspace management, ticket
//! fetching, and PTY session commands to the existing HTML/JS frontend via
//! Tauri commands and event streams.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use holdpoint_core::{AgentRunner, AgentState, ProviderKind, Ticket, TicketProvider, TicketDetail, TicketStatus};
use pty_manager::{ClaudeCodeRunner, CodexRunner, OpenCodeRunner, PtyManager};
use providers::{create_provider, LocalMarkdownProvider};
use worktree::render_branch_template;
use storage::SessionStore;
use std::path::Path;
use std::sync::Mutex;

/// Shared app state managed by Tauri.
struct AppState {
    pty: Mutex<PtyManager>,
}

fn main() {
    tauri::Builder::default()
        .manage(AppState {
            pty: Mutex::new(PtyManager::new()),
        })
        .invoke_handler(tauri::generate_handler![
            fetch_tickets,
            get_ticket_detail,
            restore_sessions,
            render_branch,
            spawn_agent,
            stream_pty_output,
            get_session_states,
            transition_ticket,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

/// Find the repo root by walking up from the current dir until `.holdpoint.toml` is found.
fn repo_root() -> std::path::PathBuf {
    let mut dir = std::env::current_dir().unwrap_or_default();
    loop {
        if dir.join(".holdpoint.toml").exists() {
            return dir;
        }
        if !dir.pop() {
            break;
        }
    }
    std::env::current_dir().unwrap_or_default()
}

/// Resolve the configured TicketProvider from `.holdpoint.toml` (or env fallbacks).
fn resolve_provider(repo_root: &Path) -> Box<dyn TicketProvider> {
    match create_provider(repo_root) {
        Ok(p) => p,
        Err(e) => {
            eprintln!(
                "Warning: failed to create configured provider ({}), falling back to LocalMarkdownProvider",
                e
            );
            Box::new(LocalMarkdownProvider::new(repo_root))
        }
    }
}

/// Resolve the AgentRunner for a given agent name (from the UI agent selector).
fn runner_for(agent: &str) -> Box<dyn AgentRunner> {
    match agent {
        "codex" => Box::new(CodexRunner),
        "opencode" => Box::new(OpenCodeRunner),
        _ => Box::new(ClaudeCodeRunner),
    }
}

/// Fetch tickets from the configured provider (default: LocalMarkdownProvider).
#[tauri::command]
async fn fetch_tickets() -> Result<Vec<Ticket>, String> {
    let provider = resolve_provider(&repo_root());
    TicketProvider::fetch_tickets(&provider).map_err(|e| e.to_string())
}

/// Get a ticket detail by id.
#[tauri::command]
async fn get_ticket_detail(id: String) -> Result<Option<TicketDetail>, String> {
    let provider = resolve_provider(&repo_root());
    TicketProvider::get_ticket_detail(&provider, &id).map_err(|e| e.to_string())
}

/// Spawn an agent session for a ticket and register it in the PtyManager.
///
/// Returns the session info including its initial state.
#[tauri::command]
async fn spawn_agent(
    state: tauri::State<'_, AppState>,
    ticket_id: String,
    ticket_title: String,
    agent: String,
) -> Result<serde_json::Value, String> {
    let ticket = Ticket {
        id: ticket_id,
        title: ticket_title,
        status: TicketStatus::ToDo,
        provider: ProviderKind::LocalMarkdown,
        url: None,
    };
    let runner = runner_for(&agent);
    let mut pty = state.pty.lock().map_err(|e| e.to_string())?;
    let session = pty
        .spawn(runner.as_ref(), &ticket, Path::new("."))
        .map_err(|e| e.to_string())?;
    Ok(serde_json::json!({
        "session_id": session.session_id,
        "ticket_id": session.ticket_id,
        "state": session.state,
    }))
}

/// Ingest a PTY output chunk for a session, update its state, and return
/// the new `AgentState` (as a string) so the frontend can update badges live.
#[tauri::command]
async fn stream_pty_output(
    state: tauri::State<'_, AppState>,
    session_id: String,
    chunk: String,
    agent: String,
) -> Result<String, String> {
    let runner = runner_for(&agent);
    let new_state = {
        let mut pty = state.pty.lock().map_err(|e| e.to_string())?;
        pty.ingest_output(&session_id, runner.as_ref(), &chunk)
    };
    let state_name = match new_state {
        AgentState::NeedsApproval => "needs_approval".to_string(),
        AgentState::Running => "running".to_string(),
        AgentState::Idle => "idle".to_string(),
    };
    Ok(state_name)
}

/// Get the current attention state of all live sessions.
#[tauri::command]
async fn get_session_states(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<serde_json::Value>, String> {
    let pty = state.pty.lock().map_err(|e| e.to_string())?;
    Ok(pty
        .sessions()
        .iter()
        .map(|s| {
            serde_json::json!({
                "session_id": s.session_id,
                "ticket_id": s.ticket_id,
                "state": s.state,
            })
        })
        .collect())
}

/// Transition a ticket to a new status on the configured provider.
#[tauri::command]
async fn transition_ticket(id: String, status: String) -> Result<(), String> {
    let provider = resolve_provider(&repo_root());
    TicketProvider::transition_status(&provider, &id, &status).map_err(|e| e.to_string())
}

/// Restore persisted sessions from SQLite.
#[tauri::command]
async fn restore_sessions(db_path: String) -> Result<Vec<serde_json::Value>, String> {
    let store = SessionStore::open(&db_path).map_err(|e| e.to_string())?;
    let sessions = store.list_sessions().map_err(|e| e.to_string())?;
    Ok(sessions
        .into_iter()
        .map(|s| {
            serde_json::json!({
                "session_id": s.0,
                "ticket_id": s.1,
                "worktree_path": s.2,
                "agent": s.3,
                "state": s.4,
            })
        })
        .collect())
}

#[tauri::command]
fn render_branch(template: String, ticket_key: String, title: String) -> String {
    render_branch_template(&template, &ticket_key, &title)
}
