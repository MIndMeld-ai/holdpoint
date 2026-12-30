use holdpoint_core::{Sprint, SprintDraft, Ticket, TicketDraft};
use pty_manager::{AgentSession, OutputBatch, PtyManager};
use serde::{Deserialize, Serialize};
use std::{path::PathBuf, sync::Mutex};
use tauri::{Manager, State};

type CommandResult<T> = Result<T, String>;
fn error(e: impl std::fmt::Display) -> String {
    e.to_string()
}

struct AppState {
    root: PathBuf,
    ptys: Mutex<PtyManager>,
    store: Mutex<storage::SessionStore>,
    // Serializes creation/restart and worktree preparation without blocking terminal IO.
    launches: Mutex<()>,
}
struct TaskWorktree {
    name: String,
    manager: worktree::WorktreeManager,
}

impl AppState {
    fn provider(&self) -> CommandResult<Box<dyn holdpoint_core::TicketProvider>> {
        providers::create_provider(&self.root).map_err(error)
    }
    fn config(&self) -> CommandResult<toml::Value> {
        let path = self.root.join(".holdpoint.toml");
        if !path.exists() {
            return Ok(toml::Value::Table(Default::default()));
        }
        std::fs::read_to_string(path)
            .map_err(error)?
            .parse()
            .map_err(error)
    }
    fn task_worktrees(&self, ticket_id: &str) -> CommandResult<(Ticket, Vec<TaskWorktree>)> {
        let ticket = self
            .provider()?
            .fetch_tickets()
            .map_err(error)?
            .into_iter()
            .find(|t| t.id == ticket_id)
            .ok_or("Task no longer exists")?;
        if ticket.id.is_empty()
            || !ticket
                .id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Err(
                "Task ID must contain only letters, numbers, underscores and hyphens".into(),
            );
        }
        let config = worktree::load_config(&self.root).map_err(error)?;
        let root = worktree::worktrees_root(&self.root, &config.worktree_dir);
        let repos = if ticket.repos.is_empty() {
            vec![".".into()]
        } else {
            ticket.repos.clone()
        };
        let mut names = std::collections::HashSet::new();
        let mut worktrees = Vec::new();
        for repo in repos {
            let source = self.root.join(repo).canonicalize().map_err(error)?;
            let name = source
                .file_name()
                .ok_or("Invalid repository path")?
                .to_string_lossy()
                .into_owned();
            if !names.insert(name.clone()) {
                return Err("Selected repositories must have distinct directory names".into());
            }
            let manager = worktree::WorktreeManager::new(&source, root.join(&name));
            worktrees.push(TaskWorktree { name, manager });
        }
        Ok((ticket, worktrees))
    }
    fn persist(&self, s: &AgentSession) -> CommandResult<()> {
        self.store
            .lock()
            .unwrap()
            .save_session(
                &s.session_id,
                &s.ticket_id,
                &s.worktree_path.to_string_lossy(),
                &s.agent,
                &s.state,
            )
            .map_err(error)
    }
}

#[tauri::command]
fn fetch_tickets(state: State<AppState>) -> CommandResult<Vec<Ticket>> {
    state.provider()?.fetch_tickets().map_err(error)
}
#[tauri::command]
fn create_ticket(state: State<AppState>, draft: TicketDraft) -> CommandResult<Ticket> {
    if let Some(ref agent) = draft.agent {
        pty_manager::runner_for(agent).map_err(error)?;
    }
    state.provider()?.create_ticket(&draft).map_err(error)
}
#[tauri::command]
fn set_ticket_agent(state: State<AppState>, id: String, agent: String) -> CommandResult<()> {
    pty_manager::runner_for(&agent).map_err(error)?;
    providers::set_local_ticket_agent(&providers::resolve_tickets_dir(&state.root), &id, &agent)
        .map_err(error)
}
#[tauri::command]
fn set_ticket_repos(state: State<AppState>, id: String, repos: Vec<String>) -> CommandResult<()> {
    providers::set_local_ticket_repos(&providers::resolve_tickets_dir(&state.root), &id, &repos)
        .map_err(error)
}
#[tauri::command]
fn fetch_sprints(state: State<AppState>) -> CommandResult<Vec<Sprint>> {
    state.provider()?.fetch_sprints().map_err(error)
}
#[tauri::command]
fn sprint_management_supported(state: State<AppState>) -> CommandResult<bool> {
    Ok(state.provider()?.sprint_management_supported())
}
#[tauri::command]
fn create_sprint(state: State<AppState>, draft: SprintDraft) -> CommandResult<Sprint> {
    state.provider()?.create_sprint(&draft).map_err(error)
}
#[tauri::command]
fn update_sprint(state: State<AppState>, sprint: Sprint) -> CommandResult<()> {
    state.provider()?.update_sprint(&sprint).map_err(error)
}
#[tauri::command]
fn delete_sprint(state: State<AppState>, id: String) -> CommandResult<()> {
    state.provider()?.delete_sprint(&id).map_err(error)
}

#[derive(Serialize, Deserialize)]
struct Settings {
    ticketing: String,
    version_control: String,
    cli_platforms: Vec<String>,
    solo_sprints: bool,
    repos_dir: String,
    #[serde(default)]
    workspace_repo: String,
}
#[tauri::command]
fn get_settings(state: State<AppState>) -> CommandResult<Settings> {
    let v = state.config()?;
    let string = |section: &str, key: &str, default: &str| {
        v.get(section)
            .and_then(|x| x.get(key))
            .and_then(|x| x.as_str())
            .unwrap_or(default)
            .to_string()
    };
    Ok(Settings {
        ticketing: string("provider", "type", "local"),
        version_control: string("version_control", "type", "github"),
        cli_platforms: v
            .get("cli")
            .and_then(|x| x.get("platforms"))
            .and_then(|x| x.as_array())
            .map(|xs| {
                xs.iter()
                    .filter_map(|x| x.as_str())
                    .filter(|x| pty_manager::runner_for(x).is_ok())
                    .map(String::from)
                    .collect::<Vec<_>>()
            })
            .filter(|xs| !xs.is_empty())
            .unwrap_or_else(|| vec!["claude".into(), "codex".into()]),
        solo_sprints: v
            .get("ui")
            .and_then(|x| x.get("solo_sprints"))
            .and_then(|x| x.as_bool())
            .unwrap_or(false),
        repos_dir: std::env::var("HOLDPOINT_REPOS_DIR")
            .unwrap_or_else(|_| string("workspace", "repos_dir", "")),
        workspace_repo: if state.root.join(".git").exists() {
            state.root.to_string_lossy().into_owned()
        } else {
            String::new()
        },
    })
}
#[tauri::command]
fn save_settings(state: State<AppState>, settings: Settings) -> CommandResult<()> {
    if !settings.repos_dir.is_empty() {
        let dir = state.root.join(&settings.repos_dir);
        std::fs::read_dir(&dir)
            .map_err(|e| format!("Cannot read repos folder {}: {e}", dir.display()))?;
    }
    let path = state.root.join(".holdpoint.toml");
    let raw = if path.exists() {
        std::fs::read_to_string(&path).map_err(error)?
    } else {
        String::new()
    };
    let mut doc: toml_edit::DocumentMut = raw.parse().map_err(error)?;
    doc["provider"]["type"] = toml_edit::value(settings.ticketing);
    doc["version_control"]["type"] = toml_edit::value(settings.version_control);
    doc["workspace"]["repos_dir"] = toml_edit::value(settings.repos_dir);
    doc["ui"]["solo_sprints"] = toml_edit::value(settings.solo_sprints);
    let mut platforms = toml_edit::Array::new();
    for agent in settings.cli_platforms {
        pty_manager::runner_for(&agent).map_err(error)?;
        platforms.push(agent);
    }
    doc["cli"]["platforms"] = toml_edit::value(platforms);
    std::fs::write(path, doc.to_string()).map_err(error)
}
#[tauri::command]
fn list_repos(state: State<AppState>) -> CommandResult<Vec<String>> {
    let settings = get_settings(state.clone())?;
    if !settings.repos_dir.is_empty() {
        let dir = state.root.join(settings.repos_dir);
        let mut repos = Vec::new();
        for entry in std::fs::read_dir(dir).map_err(error)? {
            let path = entry.map_err(error)?.path();
            if path.join(".git").exists() {
                repos.push(path.to_string_lossy().into_owned());
            }
        }
        repos.sort();
        return Ok(repos);
    }
    Ok(state
        .config()?
        .get("workspace")
        .and_then(|x| x.get("repos"))
        .and_then(|x| x.as_array())
        .map(|xs| {
            xs.iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_else(|| {
            if state.root.join(".git").exists() {
                vec![".".into()]
            } else {
                Vec::new()
            }
        }))
}

/// This blocking command runs on Tauri's async worker pool, leaving IPC responsive.
#[tauri::command(rename_all = "snake_case")]
async fn spawn_agent(
    app: tauri::AppHandle,
    ticket_id: String,
    agent: String,
    restart: bool,
    rows: u16,
    cols: u16,
) -> CommandResult<AgentSession> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let _launch = state.launches.lock().unwrap();
        let existing = state.ptys.lock().unwrap().for_ticket(&ticket_id);
        if let Some(ref session) = existing {
            if !restart {
                return Ok(session.clone());
            }
        }
        // Validate before stopping the previous process or creating worktrees.
        let executable = pty_manager::preflight(&agent).map_err(|e| format!("{e:#}"))?;
        let (ticket, worktrees) = state.task_worktrees(&ticket_id)?;
        let config = worktree::load_config(&state.root).map_err(error)?;
        let branch =
            worktree::render_branch_template(&config.branch_template, &ticket.id, &ticket.title);
        let mut paths = Vec::new();
        for worktree in worktrees {
            paths.push(
                worktree
                    .manager
                    .create_for_ticket(&ticket, &branch)
                    .map_err(|e| format!("{e:#}"))?,
            );
        }
        let cwd = paths.first().ok_or("No repository selected")?;
        let runner = pty_manager::runner_for(&agent).map_err(error)?;
        let mut command = runner.build_command(&ticket, cwd);
        command[0] = executable.to_string_lossy().into_owned();
        // Both adapters explicitly grant access to additional selected worktrees.
        for path in paths.iter().skip(1) {
            command.push("--add-dir".into());
            command.push(path.to_string_lossy().into_owned());
        }
        let mut ptys = state.ptys.lock().unwrap();
        if let Some(old) = existing {
            ptys.remove(&old.session_id).map_err(error)?;
        }
        let session = ptys
            .spawn(&agent, &command, &ticket, cwd, rows, cols)
            .map_err(|e| format!("{e:#}"))?;
        if let Err(e) = state.persist(&session) {
            let _ = ptys.remove(&session.session_id);
            return Err(format!("Failed to persist session: {e}"));
        }
        Ok(session)
    })
    .await
    .map_err(error)?
}
#[tauri::command(rename_all = "snake_case")]
fn read_pty_output(
    state: State<AppState>,
    session_id: String,
    offset: u64,
) -> CommandResult<OutputBatch> {
    // Keep the manager locked through persistence so a late read from an old
    // session cannot replace metadata written by a concurrent Restart.
    let ptys = state.ptys.lock().unwrap();
    let batch = ptys.read(&session_id, offset).map_err(error)?;
    // Persist terminal lifecycle transitions, without writing every output chunk.
    if batch.session.state != "running" {
        state.persist(&batch.session)?;
    }
    Ok(batch)
}
#[tauri::command(rename_all = "snake_case")]
fn send_pty_input(state: State<AppState>, session_id: String, data: String) -> CommandResult<()> {
    state
        .ptys
        .lock()
        .unwrap()
        .write(&session_id, data.as_bytes())
        .map_err(error)
}
#[tauri::command(rename_all = "snake_case")]
fn resize_pty(
    state: State<AppState>,
    session_id: String,
    rows: u16,
    cols: u16,
) -> CommandResult<()> {
    state
        .ptys
        .lock()
        .unwrap()
        .resize(&session_id, rows, cols)
        .map_err(error)
}
#[tauri::command(rename_all = "snake_case")]
fn stop_agent(state: State<AppState>, session_id: String) -> CommandResult<()> {
    let mut ptys = state.ptys.lock().unwrap();
    let session = ptys.stop(&session_id).map_err(error)?;
    state.persist(&session)
}
#[tauri::command]
fn restore_sessions(state: State<AppState>) -> CommandResult<Vec<AgentSession>> {
    let mut sessions = state.ptys.lock().unwrap().sessions();
    for (session_id, ticket_id, path, agent, _) in
        state.store.lock().unwrap().list_sessions().map_err(error)?
    {
        if sessions.iter().any(|s| s.ticket_id == ticket_id) {
            continue;
        }
        // OS PTYs cannot survive an application crash. Never claim a stale PID is live.
        sessions.push(AgentSession { session_id, ticket_id, agent, worktree_path: path.into(),
            process_id: None, state: "interrupted".into(), exit_code: None,
            error: Some("Previous application session ended. Use Restart to start a new agent in the existing worktree.".into()), rows: 24, cols: 80 });
    }
    Ok(sessions)
}
#[derive(Serialize)]
struct RepositoryChanges {
    name: String,
    path: PathBuf,
    files: Vec<worktree::diff::ChangedFile>,
    error: Option<String>,
}

#[tauri::command(rename_all = "snake_case")]
async fn list_task_changes(
    app: tauri::AppHandle,
    ticket_id: String,
) -> CommandResult<Vec<RepositoryChanges>> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let (ticket, worktrees) = state.task_worktrees(&ticket_id)?;
        Ok(worktrees
            .into_iter()
            .map(|worktree| {
                let path = worktree.manager.worktree_path(&ticket.id);
                let changes = worktree
                    .manager
                    .existing_for_ticket(&ticket.id)
                    .and_then(|path| worktree::diff::list_changes(&path));
                match changes {
                    Ok(files) => RepositoryChanges {
                        name: worktree.name,
                        path,
                        files,
                        error: None,
                    },
                    Err(e) => RepositoryChanges {
                        name: worktree.name,
                        path,
                        files: Vec::new(),
                        error: Some(format!("{e:#}")),
                    },
                }
            })
            .collect())
    })
    .await
    .map_err(error)?
}

#[tauri::command(rename_all = "snake_case")]
async fn read_task_diff(
    app: tauri::AppHandle,
    ticket_id: String,
    repository: String,
    path: String,
    layer: worktree::diff::ChangeLayer,
) -> CommandResult<worktree::diff::FileDiff> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let (ticket, worktrees) = state.task_worktrees(&ticket_id)?;
        let worktree = worktrees
            .into_iter()
            .find(|w| w.name == repository)
            .ok_or("Repository is not assigned to this task")?;
        let root = worktree
            .manager
            .existing_for_ticket(&ticket.id)
            .map_err(|e| format!("{e:#}"))?;
        worktree::diff::file_diff(&root, &path, layer).map_err(|e| format!("{e:#}"))
    })
    .await
    .map_err(error)?
}

fn workspace_root(data: &std::path::Path) -> std::io::Result<PathBuf> {
    if let Some(path) = std::env::var_os("HOLDPOINT_WORKSPACE") {
        return Ok(PathBuf::from(path));
    }
    let cwd = std::env::current_dir()?;
    let candidate = if cwd.file_name().is_some_and(|n| n == "src-tauri") {
        cwd.parent().unwrap_or(&cwd)
    } else {
        &cwd
    };
    if candidate.join(".git").exists() || candidate.join(".holdpoint.toml").exists() {
        return Ok(candidate.to_path_buf());
    }
    let root = data.join("workspace");
    std::fs::create_dir_all(&root)?;
    Ok(root)
}
fn main() {
    tauri::Builder::default()
        .menu(|app| {
            use tauri::menu::{AboutMetadata, Menu, PredefinedMenuItem};
            let menu = Menu::default(app)?;
            let about = PredefinedMenuItem::about(
                app,
                Some("About HoldPoint"),
                Some(AboutMetadata {
                    name: Some("HoldPoint".into()),
                    version: Some(app.package_info().version.to_string()),
                    comments: Some("A workspace for interactive CLI coding agents".into()),
                    website: Some("https://github.com/MIndMeld-ai/holdpoint".into()),
                    icon: Some(tauri::include_image!("icons/128x128@2x.png")),
                    ..Default::default()
                }),
            )?;
            // Keep Tauri's standard Edit/Window menus and native keyboard shortcuts.
            #[cfg(target_os = "macos")]
            let submenu = menu
                .items()?
                .first()
                .and_then(|item| item.as_submenu().cloned());
            #[cfg(not(target_os = "macos"))]
            let submenu = menu
                .get(tauri::menu::HELP_SUBMENU_ID)
                .and_then(|item| item.as_submenu().cloned());
            if let Some(submenu) = submenu {
                submenu.remove_at(0)?;
                submenu.insert(&about, 0)?;
            }
            Ok(menu)
        })
        .setup(|app| {
            let data = app.path().app_data_dir()?;
            std::fs::create_dir_all(&data)?;
            let root = workspace_root(&data)?.canonicalize()?;
            use std::hash::{Hash, Hasher};
            let mut hash = std::collections::hash_map::DefaultHasher::new();
            root.hash(&mut hash);
            let database = data.join(format!("sessions-{:x}.db", hash.finish()));
            app.manage(AppState {
                root,
                ptys: Mutex::new(PtyManager::new()),
                store: Mutex::new(storage::SessionStore::open(database)?),
                launches: Mutex::new(()),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            fetch_tickets,
            create_ticket,
            set_ticket_agent,
            set_ticket_repos,
            fetch_sprints,
            sprint_management_supported,
            create_sprint,
            update_sprint,
            delete_sprint,
            get_settings,
            save_settings,
            list_repos,
            spawn_agent,
            read_pty_output,
            send_pty_input,
            resize_pty,
            stop_agent,
            restore_sessions,
            list_task_changes,
            read_task_diff
        ])
        .build(tauri::generate_context!())
        .expect("error building HoldPoint")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                let state = app.state::<AppState>();
                let mut ptys = state.ptys.lock().unwrap();
                for session in ptys.sessions() {
                    if let Ok(stopped) = ptys.stop(&session.session_id) {
                        let _ = state.persist(&stopped);
                    }
                }
            }
        });
}
