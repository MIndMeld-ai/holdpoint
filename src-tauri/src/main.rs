//! Tauri desktop binary & IPC bindings for HoldPoint.
//!
//! Launches the HoldPoint desktop app, exposing workspace management, ticket
//! fetching, and PTY session commands to the existing HTML/JS frontend via
//! Tauri commands and event streams.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use holdpoint_core::{AgentRunner, AgentState, ProviderKind, Sprint, SprintDraft, SprintState, Ticket, TicketDraft, TicketProvider, TicketDetail, TicketStatus};
use pty_manager::{ClaudeCodeRunner, CodexRunner, CopilotRunner, GeminiRunner, OpenCodeRunner, PtyManager};
use providers::{create_provider, LocalMarkdownProvider};
use worktree::render_branch_template;
use storage::SessionStore;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use tauri::Emitter;

/// Shared app state managed by Tauri.
struct AppState {
    pty: Arc<Mutex<PtyManager>>,
    /// Live PTY-backed agent processes by session id.
    live: Mutex<HashMap<String, pty_manager::LiveProcess>>,
}

fn main() {
    tauri::Builder::default()
        .manage(AppState {
            pty: Arc::new(Mutex::new(PtyManager::new())),
            live: Mutex::new(HashMap::new()),
        })
        .invoke_handler(tauri::generate_handler![
            fetch_tickets,
            get_ticket_detail,
            fetch_sprints,
            sprint_management_supported,
            create_sprint,
            update_sprint,
            delete_sprint,
            restore_sessions,
            render_branch,
            spawn_agent,
            stream_pty_output,
            get_session_states,
            transition_ticket,
            list_repos,
            create_ticket,
            set_ticket_repos,
            set_ticket_agent,
            send_pty_input,
            get_settings,
            save_settings,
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

/// Resolve the configured repos base folder (`[workspace].repos_dir`).
///
/// Env `HOLDPOINT_REPOS_DIR` overrides config; relative paths resolve
/// against the repo root. Returns None when unconfigured.
fn resolve_repos_dir(root: &Path) -> Option<std::path::PathBuf> {
    let dir = match std::env::var("HOLDPOINT_REPOS_DIR") {
        Ok(d) if !d.is_empty() => d,
        _ => {
            let raw = std::fs::read_to_string(root.join(".holdpoint.toml")).unwrap_or_default();
            let v: toml::Value = raw.parse().unwrap_or(toml::Value::Table(Default::default()));
            v.get("workspace")?
                .get("repos_dir")?
                .as_str()?
                .to_string()
        }
    };
    let p = Path::new(&dir);
    Some(if p.is_absolute() { p.to_path_buf() } else { root.join(p) })
}

/// Scan a repos base folder for local git clones (immediate subdirectories
/// containing a `.git`). Returns repo names, sorted.
fn scan_repos_dir(dir: &Path) -> Vec<String> {
    let mut names = Vec::new();
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return names,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.join(".git").exists() {
            if let Some(name) = path.file_name().and_then(|s| s.to_str()) {
                names.push(name.to_string());
            }
        }
    }
    names.sort();
    names
}

/// Resolve repo names (as stored on tickets) to absolute repo paths.
///
/// `"."` maps to the repo root (backward compat); absolute names pass
/// through; otherwise names resolve against the repos folder when
/// configured, or the repo root.
fn resolve_repo_paths(root: &Path, repos: &[String]) -> Vec<String> {
    let base = resolve_repos_dir(root);
    repos
        .iter()
        .map(|repo| {
            if repo == "." {
                return root.display().to_string();
            }
            let p = Path::new(repo);
            if p.is_absolute() {
                return repo.clone();
            }
            match &base {
                Some(b) => b.join(repo).display().to_string(),
                None => root.join(repo).display().to_string(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::scan_repos_dir;

    #[test]
    fn scans_immediate_git_clones_only() {
        let dir = std::env::temp_dir().join(format!("holdpoint-scan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("repo-a/.git")).unwrap();
        std::fs::create_dir_all(dir.join("repo-b/.git")).unwrap();
        std::fs::create_dir_all(dir.join("not-a-repo")).unwrap();
        std::fs::create_dir_all(dir.join("repo-c/nested/.git")).unwrap(); // depth 2 — skipped
        let names = scan_repos_dir(&dir);
        assert_eq!(names, vec!["repo-a".to_string(), "repo-b".to_string()]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Resolve the AgentRunner for a given agent name (from the UI agent selector).
fn runner_for(agent: &str) -> Box<dyn AgentRunner> {
    match agent {
        "codex" => Box::new(CodexRunner),
        "opencode" => Box::new(OpenCodeRunner),
        "gemini" => Box::new(GeminiRunner),
        "copilot" => Box::new(CopilotRunner),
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
/// Creates git worktrees for the assigned repos, launches the agent in a real
/// PTY, and streams its output to the UI via `pty-output` events.
#[tauri::command]
async fn spawn_agent(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    ticket_id: String,
    ticket_title: String,
    agent: String,
    repos: Vec<String>,
) -> Result<serde_json::Value, String> {
    let root = repo_root();
    let cfg = worktree::load_config(&root).unwrap_or_default();
    let branch = worktree::render_branch_template(&cfg.branch_template, &ticket_id, &ticket_title);
    let wt_root = worktree::worktrees_root(&root, &cfg.worktree_dir);

    // Resolve repo names (from the ticket) to absolute clone paths, honoring
    // the configured repos folder.
    let repo_paths = resolve_repo_paths(&root, &repos);

    // Create a git worktree per assigned repo (e.g. worktree/ticket-id/repo-name).
    let mut created: Vec<(String, std::path::PathBuf)> = Vec::new();
    let mut worktree_error: Option<String> = None;
    if !repos.is_empty() {
        match worktree::create_ticket_worktrees(
            &root,
            &ticket_id,
            &repo_paths,
            &branch,
            &cfg.base_branch,
            &wt_root,
        ) {
            Ok(list) => created = list,
            Err(e) => worktree_error = Some(e.to_string()),
        }
    }

    let working_dir = created
        .first()
        .map(|(_, p)| p.clone())
        .unwrap_or_else(|| root.clone());

    let ticket = Ticket {
        id: ticket_id.clone(),
        title: ticket_title,
        status: TicketStatus::ToDo,
        provider: ProviderKind::LocalMarkdown,
        url: None,
        repos,
        ..Ticket::default()
    };
    let runner = runner_for(&agent);
    let command = runner.build_command(&ticket, &working_dir);

    // Kill any previous live process for this ticket.
    if let Ok(mut live) = state.live.lock() {
        if let Some(mut old) = live.remove(&ticket_id) {
            let _ = old.kill();
        }
    }

    let mut pty = state.pty.lock().map_err(|e| e.to_string())?;
    let session = pty
        .spawn(runner.as_ref(), &ticket, &working_dir)
        .map_err(|e| e.to_string())?;
    drop(pty);

    // Launch the real PTY process and stream its output via Tauri events.
    let pty_arc = state.pty.clone();
    let sid = session.session_id.clone();
    let agent_name = agent.clone();
    let app_handle = app.clone();
    let spawn_result = pty_manager::spawn_pty(&command, &working_dir, 24, 80, move |chunk| {
        let runner = runner_for(&agent_name);
        let new_state = {
            let mut p = pty_arc.lock().unwrap();
            p.ingest_output(&sid, runner.as_ref(), &chunk)
        };
        let state_str = match new_state {
            AgentState::NeedsApproval => "needs_approval",
            AgentState::Running => "running",
            AgentState::Idle => "idle",
        };
        let _ = app_handle.emit(
            "pty-output",
            serde_json::json!({
                "session_id": sid,
                "chunk": chunk,
                "state": state_str,
            }),
        );
    });

    let (live, spawn_error) = match spawn_result {
        Ok(proc) => {
            state
                .live
                .lock()
                .map_err(|e| e.to_string())?
                .insert(session.session_id.clone(), proc);
            (true, None)
        }
        Err(e) => (false, Some(e.to_string())),
    };

    Ok(serde_json::json!({
        "session_id": session.session_id,
        "ticket_id": session.ticket_id,
        "state": session.state,
        "branch": branch,
        "working_dir": working_dir.display().to_string(),
        "command": command,
        "live": live,
        "spawn_error": spawn_error,
        "worktrees": created.iter().map(|(name, path)| serde_json::json!({
            "repo": name,
            "path": path.display().to_string(),
        })).collect::<Vec<_>>(),
        "worktree_error": worktree_error,
    }))
}

/// Write data to a live PTY session (e.g. approval or composer input).
#[tauri::command]
async fn send_pty_input(
    state: tauri::State<'_, AppState>,
    session_id: String,
    data: String,
) -> Result<(), String> {
    let mut live = state.live.lock().map_err(|e| e.to_string())?;
    match live.get_mut(&session_id) {
        Some(proc) => proc.write(data.as_bytes()).map_err(|e| e.to_string()),
        None => Err(format!("no live process for session {session_id}")),
    }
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

/// List local repos available for ticket assignment.
///
/// When `[workspace].repos_dir` (a base folder of local clones) is
/// configured, the folder is scanned for git repos and their names are
/// returned. Otherwise the static `[workspace].repos` list is used.
#[tauri::command]
async fn list_repos() -> Result<Vec<String>, String> {
    let root = repo_root();
    if let Some(dir) = resolve_repos_dir(&root) {
        let scanned = scan_repos_dir(&dir);
        if !scanned.is_empty() {
            return Ok(scanned);
        }
    }
    let cfg_path = root.join(".holdpoint.toml");
    let raw = match std::fs::read_to_string(&cfg_path) {
        Ok(r) => r,
        Err(_) => return Ok(vec![]),
    };
    let v: toml::Value = raw.parse::<toml::Value>().map_err(|e| e.to_string())?;
    let repos = v
        .get("workspace")
        .and_then(|w| w.get("repos"))
        .and_then(|r| r.as_array())
        .map(|arr| arr.iter().filter_map(|e| e.as_str().map(|s| s.to_string())).collect())
        .unwrap_or_default();
    Ok(repos)
}

/// Fetch sprints/iterations/milestones from the configured provider.
#[tauri::command]
async fn fetch_sprints() -> Result<Vec<Sprint>, String> {
    let provider = resolve_provider(&repo_root());
    TicketProvider::fetch_sprints(&provider).map_err(|e| e.to_string())
}

/// True when sprints can be fully managed (edit/delete) through HoldPoint.
#[tauri::command]
async fn sprint_management_supported() -> Result<bool, String> {
    let provider = resolve_provider(&repo_root());
    Ok(TicketProvider::sprint_management_supported(&provider))
}

/// Create a sprint on the configured provider.
#[tauri::command]
async fn create_sprint(
    name: String,
    start_date: Option<String>,
    end_date: Option<String>,
    state: Option<String>,
) -> Result<Sprint, String> {
    let provider = resolve_provider(&repo_root());
    let state = match state.as_deref() {
        Some("future") => SprintState::Future,
        Some("closed") => SprintState::Closed,
        _ => SprintState::Active,
    };
    let draft = SprintDraft { name, state, start_date, end_date };
    TicketProvider::create_sprint(&provider, &draft).map_err(|e| e.to_string())
}

/// Update an existing sprint (matched by id) — local markdown only.
#[tauri::command]
async fn update_sprint(sprint: Sprint) -> Result<(), String> {
    let provider = resolve_provider(&repo_root());
    TicketProvider::update_sprint(&provider, &sprint).map_err(|e| e.to_string())
}

/// Delete a sprint by id — local markdown only.
#[tauri::command]
async fn delete_sprint(id: String) -> Result<(), String> {
    let provider = resolve_provider(&repo_root());
    TicketProvider::delete_sprint(&provider, &id).map_err(|e| e.to_string())
}

/// Create a new ticket on the configured provider.
///
/// Local markdown tickets persist all fields as metadata; enterprise
/// providers map what they support (sprint/milestone, components/labels,
/// sizing/estimate).
#[tauri::command]
async fn create_ticket(
    title: String,
    description: String,
    repos: Vec<String>,
    components: Vec<String>,
    sizing: Option<String>,
    sprint: Option<String>,
    agent: Option<String>,
) -> Result<Ticket, String> {
    let provider = resolve_provider(&repo_root());
    let draft = TicketDraft {
        title,
        description,
        sprint,
        sizing,
        components,
        repos,
        agent,
    };
    TicketProvider::create_ticket(&provider, &draft).map_err(|e| e.to_string())
}

/// Assign repos to a local markdown ticket by updating its `repos:` metadata line.
#[tauri::command]
async fn set_ticket_repos(id: String, repos: Vec<String>) -> Result<(), String> {
    let dir = providers::resolve_tickets_dir(&repo_root());
    providers::set_local_ticket_repos(&dir, &id, &repos).map_err(|e| e.to_string())
}

/// Set the preferred CLI agent on a ticket (persisted for local markdown tickets).
#[tauri::command]
async fn set_ticket_agent(id: String, agent: String) -> Result<(), String> {
    let dir = providers::resolve_tickets_dir(&repo_root());
    providers::set_local_ticket_agent(&dir, &id, &agent).map_err(|e| e.to_string())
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

// ---------------------------------------------------------------------------
// Settings (ticketing, version control, CLI platforms)
// ---------------------------------------------------------------------------

/// Read UI settings from `.holdpoint.toml`.
#[tauri::command]
async fn get_settings() -> Result<serde_json::Value, String> {
    let p = repo_root().join(".holdpoint.toml");
    let raw = std::fs::read_to_string(&p).unwrap_or_default();
    let v: toml::Value = raw
        .parse::<toml::Value>()
        .unwrap_or_else(|_| toml::Value::Table(Default::default()));

    let ticketing = v
        .get("provider")
        .and_then(|x| x.get("type"))
        .and_then(|x| x.as_str())
        .unwrap_or("local")
        .to_string();
    let version_control = v
        .get("version_control")
        .and_then(|x| x.get("type"))
        .and_then(|x| x.as_str())
        .unwrap_or("github")
        .to_string();
    let cli_platforms: Vec<String> = v
        .get("cli")
        .and_then(|x| x.get("platforms"))
        .and_then(|x| x.as_array())
        .map(|a| a.iter().filter_map(|e| e.as_str().map(|s| s.to_string())).collect())
        .unwrap_or_else(|| vec!["claude".to_string()]);
    let solo_sprints = v
        .get("ui")
        .and_then(|x| x.get("solo_sprints"))
        .and_then(|x| x.as_bool())
        .unwrap_or(false);
    let repos_dir = v
        .get("workspace")
        .and_then(|x| x.get("repos_dir"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();

    Ok(serde_json::json!({
        "ticketing": ticketing,
        "version_control": version_control,
        "cli_platforms": cli_platforms,
        "solo_sprints": solo_sprints,
        "repos_dir": repos_dir,
    }))
}

/// Persist UI settings to `.holdpoint.toml`.
#[tauri::command]
async fn save_settings(settings: serde_json::Value) -> Result<(), String> {
    let p = repo_root().join(".holdpoint.toml");
    let raw = std::fs::read_to_string(&p).unwrap_or_default();
    let mut doc: toml_edit::DocumentMut = raw
        .parse::<toml_edit::DocumentMut>()
        .map_err(|e| e.to_string())?;

    if let Some(t) = settings.get("ticketing").and_then(|x| x.as_str()) {
        doc["provider"]["type"] = toml_edit::value(t);
    }
    if let Some(vc) = settings.get("version_control").and_then(|x| x.as_str()) {
        doc["version_control"]["type"] = toml_edit::value(vc);
    }
    if let Some(platforms) = settings.get("cli_platforms").and_then(|x| x.as_array()) {
        let mut arr = toml_edit::Array::new();
        for item in platforms {
            if let Some(s) = item.as_str() {
                arr.push(s);
            }
        }
        doc["cli"]["platforms"] = toml_edit::value(arr);
    }
    if let Some(sp) = settings.get("solo_sprints").and_then(|x| x.as_bool()) {
        doc["ui"]["solo_sprints"] = toml_edit::value(sp);
    }
    if let Some(rd) = settings.get("repos_dir").and_then(|x| x.as_str()) {
        // Empty string clears the setting (falls back to [workspace].repos).
        doc["workspace"]["repos_dir"] = toml_edit::value(rd);
    }

    std::fs::write(&p, doc.to_string()).map_err(|e| e.to_string())?;
    Ok(())
}
