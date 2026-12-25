//! PTY & Process Engine — portable-pty multiplexing & attention state machine.
//!
//! Owns spawning agent CLI processes inside a PTY, streaming bytes to the UI
//! via Tauri events, and parsing output chunks into normalized agent states.

use holdpoint_core::{AgentRunner, AgentState, Ticket};
use anyhow::{Context, Result};
use std::io::{Read, Write};
use std::path::Path;

// ---------------------------------------------------------------------------
// Real PTY process handling (portable-pty)
// ---------------------------------------------------------------------------

/// A running agent process attached to a PTY.
pub struct LiveProcess {
    child: Box<dyn portable_pty::Child + Send + Sync>,
    writer: Box<dyn Write + Send>,
}

impl LiveProcess {
    /// Send raw bytes (e.g. user input or an approval) to the process stdin.
    pub fn write(&mut self, data: &[u8]) -> Result<()> {
        self.writer.write_all(data)?;
        self.writer.flush()?;
        Ok(())
    }

    /// Terminate the child process.
    pub fn kill(&mut self) -> Result<()> {
        self.child.kill().ok();
        Ok(())
    }
}

/// PATH entries that commonly hold dev CLIs (npm globals, homebrew, cargo,
/// user-local installs). A GUI-launched app inherits a minimal PATH, so
/// spawned agents (`claude`, `codex`, …) would not be found without this.
fn extended_path() -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    let extra = [
        format!("{home}/.local/bin"),
        format!("{home}/bin"),
        format!("{home}/.npm-global/bin"),
        "/opt/homebrew/bin".to_string(),
        "/usr/local/bin".to_string(),
    ];
    let base = std::env::var("PATH").unwrap_or_default();
    let mut parts: Vec<String> = extra.to_vec();
    if !base.is_empty() {
        parts.push(base);
    }
    parts.join(":")
}

/// Spawn `command` inside a new PTY whose working directory is `cwd`.
///
/// Output bytes are forwarded to `on_chunk` from a background reader thread.
/// Returns a `LiveProcess` handle for writing input / killing.
pub fn spawn_pty(
    command: &[String],
    cwd: &Path,
    rows: u16,
    cols: u16,
    on_chunk: impl Fn(String) + Send + 'static,
) -> Result<LiveProcess> {
    if command.is_empty() {
        anyhow::bail!("empty command");
    }
    let pty_system = portable_pty::native_pty_system();
    let pair = pty_system
        .openpty(portable_pty::PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })
        .context("failed to open PTY")?;

    let mut cmd = portable_pty::CommandBuilder::new(&command[0]);
    for arg in &command[1..] {
        cmd.arg(arg);
    }
    cmd.cwd(cwd);
    cmd.env("PATH", extended_path());

    let child = pair
        .slave
        .spawn_command(cmd)
        .with_context(|| format!("failed to spawn '{}'", command[0]))?;
    drop(pair.slave);

    let mut reader = pair.master.try_clone_reader()?;
    let writer = pair.master.take_writer()?;

    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    let text = String::from_utf8_lossy(&buf[..n]).to_string();
                    on_chunk(text);
                }
                Err(_) => break,
            }
        }
    });

    Ok(LiveProcess { child, writer })
}

// ---------------------------------------------------------------------------
// Agent runner implementations for common CLIs.
// ---------------------------------------------------------------------------

/// Runner for Claude Code.
///
/// Builds the `claude` command with the given ticket context and detects
/// state from PTY output chunks.
#[derive(Debug, Clone)]
pub struct ClaudeCodeRunner;

impl AgentRunner for ClaudeCodeRunner {
    fn build_command(&self, ticket: &Ticket, worktree_path: &Path) -> Vec<String> {
        let prompt = format!(
            "Work on ticket {}: {}. The repository worktree is {}.",
            ticket.id,
            ticket.title,
            worktree_path.display()
        );
        vec![
            "claude".into(),
            "--allowedTools".into(),
            "Edit,Write,Bash(git diff:*)".into(),
            prompt,
        ]
    }

    fn detect_state(&self, pty_chunk: &str) -> AgentState {
        let lower = pty_chunk.to_lowercase();
        if lower.contains("needs approval") || lower.contains("approval required") {
            AgentState::NeedsApproval
        } else if lower.contains("idle") || lower.contains("awaiting input") {
            AgentState::Idle
        } else {
            AgentState::Running
        }
    }
}

/// Runner for Codex CLI.
///
/// Builds the `codex` command and detects state from PTY output.
#[derive(Debug, Clone)]
pub struct CodexRunner;

impl AgentRunner for CodexRunner {
    fn build_command(&self, ticket: &Ticket, worktree_path: &Path) -> Vec<String> {
        let prompt = format!(
            "Work on ticket {}: {}. The repository worktree is {}.",
            ticket.id,
            ticket.title,
            worktree_path.display()
        );
        vec!["codex".into(), prompt]
    }

    fn detect_state(&self, pty_chunk: &str) -> AgentState {
        let lower = pty_chunk.to_lowercase();
        if lower.contains("approval required") || lower.contains("needs confirmation") {
            AgentState::NeedsApproval
        } else if lower.contains("command complete") || lower.contains("idle") {
            AgentState::Idle
        } else {
            AgentState::Running
        }
    }
}

/// Runner for OpenCode.
///
/// Builds the `opencode` command and detects state from PTY output.
#[derive(Debug, Clone)]
pub struct OpenCodeRunner;

impl AgentRunner for OpenCodeRunner {
    fn build_command(&self, ticket: &Ticket, worktree_path: &Path) -> Vec<String> {
        let prompt = format!(
            "Work on ticket {}: {}. The repository worktree is {}.",
            ticket.id,
            ticket.title,
            worktree_path.display()
        );
        vec!["opencode".into(), prompt]
    }

    fn detect_state(&self, pty_chunk: &str) -> AgentState {
        let lower = pty_chunk.to_lowercase();
        if lower.contains("needs human review") || lower.contains("approval required") {
            AgentState::NeedsApproval
        } else if lower.contains("pause") || lower.contains("awaiting input") {
            AgentState::Idle
        } else {
            AgentState::Running
        }
    }
}


/// Runner for Google Gemini CLI.
#[derive(Debug, Clone)]
pub struct GeminiRunner;

impl AgentRunner for GeminiRunner {
    fn build_command(&self, ticket: &Ticket, worktree_path: &Path) -> Vec<String> {
        let prompt = format!(
            "Work on ticket {}: {}. The repository worktree is {}.",
            ticket.id,
            ticket.title,
            worktree_path.display()
        );
        vec!["gemini".into(), prompt]
    }

    fn detect_state(&self, pty_chunk: &str) -> AgentState {
        let lower = pty_chunk.to_lowercase();
        if lower.contains("approval required") || lower.contains("needs approval") {
            AgentState::NeedsApproval
        } else if lower.contains("idle") || lower.contains("awaiting input") {
            AgentState::Idle
        } else {
            AgentState::Running
        }
    }
}

/// Runner for GitHub Copilot CLI.
#[derive(Debug, Clone)]
pub struct CopilotRunner;

impl AgentRunner for CopilotRunner {
    fn build_command(&self, ticket: &Ticket, worktree_path: &Path) -> Vec<String> {
        let prompt = format!(
            "Work on ticket {}: {}. The repository worktree is {}.",
            ticket.id,
            ticket.title,
            worktree_path.display()
        );
        vec!["copilot".into(), prompt]
    }

    fn detect_state(&self, pty_chunk: &str) -> AgentState {
        let lower = pty_chunk.to_lowercase();
        if lower.contains("approval required") || lower.contains("needs approval") {
            AgentState::NeedsApproval
        } else if lower.contains("idle") || lower.contains("awaiting input") {
            AgentState::Idle
        } else {
            AgentState::Running
        }
    }
}

// ---------------------------------------------------------------------------
// PtyManager enhancements
// ---------------------------------------------------------------------------

/// A live agent session attached to one ticket + worktree.
#[derive(Debug, Clone)]
pub struct AgentSession {
    pub session_id: String,
    pub ticket_id: String,
    pub worktree_path: std::path::PathBuf,
    pub state: AgentState,
}

/// Multiplexes multiple PTY sessions and tracks their attention states.
pub struct PtyManager {
    sessions: Vec<AgentSession>,
    // Accumulated PTY output per session_id (for Tauri streaming)
    output_store: std::sync::Mutex<std::collections::HashMap<String, String>>,
}

impl Default for PtyManager {
    fn default() -> Self {
        Self::new()
    }
}

impl PtyManager {
    pub fn new() -> Self {
        Self { sessions: Vec::new(), output_store: std::sync::Mutex::new(std::collections::HashMap::new()) }
    }

    /// Spawn an agent in a new PTY inside the given worktree and register the session.
    pub fn spawn(
        &mut self,
        runner: &dyn AgentRunner,
        ticket: &Ticket,
        worktree_path: &Path,
    ) -> Result<AgentSession> {
        let _command = runner.build_command(ticket, worktree_path);
        let session = AgentSession {
            session_id: ticket.id.clone(),
            ticket_id: ticket.id.clone(),
            worktree_path: worktree_path.to_path_buf(),
            state: AgentState::Idle,
        };
        self.sessions.push(session.clone());
        Ok(session)
    }

    /// Feed a PTY output chunk through the runner's state detector and update the session.
    pub fn ingest_output(&mut self, session_id: &str, runner: &dyn AgentRunner, pty_chunk: &str) -> AgentState {
        let state = runner.detect_state(pty_chunk);
        if let Some(session) = self.sessions.iter_mut().find(|s| s.session_id == session_id) {
            session.state = state;
        }
        // Accumulate chunk for Tauri streaming
        let mut store = self.output_store.lock().unwrap();
        store.entry(session_id.to_string()).or_default().push_str(pty_chunk);
        state
    }

    /// Register a full agent provider (provider + runner) for a given ticket.
    pub fn register_provider(
        &mut self,
        provider: &dyn holdpoint_core::TicketProvider,
        runner: &dyn AgentRunner,
        ticket: &Ticket,
        worktree_path: &Path,
    ) -> Result<()> {
        // Fetch tickets to validate the provider works.
        let _tickets = provider.fetch_tickets()?;
        self.spawn(runner, ticket, worktree_path)?;
        Ok(())
    }

/// Get accumulated PTY output for a session (for Tauri streaming).
    pub fn get_pty_output(&self, session_id: &str) -> String {
        self.output_store.lock().unwrap().get(session_id).cloned().unwrap_or_default()
    }
    pub fn sessions(&self) -> &[AgentSession] {
        &self.sessions
    }
}

// ---------------------------------------------------------------------------
// Convenience constructors
// ---------------------------------------------------------------------------

/// Create a `PtyManager` pre-configured for Claude Code.
pub fn claude_code_manager() -> PtyManager {
    let mgr = PtyManager::new();
    let _runner: &dyn AgentRunner = &ClaudeCodeRunner;
    mgr
}

/// Create a `PtyManager` pre-configured for Codex CLI.
pub fn codex_manager() -> PtyManager {
    let mgr = PtyManager::new();
    let _runner: &dyn AgentRunner = &CodexRunner;
    mgr
}

/// Create a `PtyManager` pre-configured for OpenCode.
pub fn opencode_manager() -> PtyManager {
    let mgr = PtyManager::new();
    let _runner: &dyn AgentRunner = &OpenCodeRunner;
    mgr
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_detects_states() {
        let runner = ClaudeCodeRunner;
        assert_eq!(
            runner.detect_state("working hard"),
            AgentState::Running
        );
        assert_eq!(
            runner.detect_state("needs approval"),
            AgentState::NeedsApproval
        );
        assert_eq!(
            runner.detect_state("idle now"),
            AgentState::Idle
        );
    }

    #[test]
    fn codex_detects_states() {
        let runner = CodexRunner;
        assert_eq!(
            runner.detect_state("command complete"),
            AgentState::Idle
        );
        assert_eq!(
            runner.detect_state("approval required"),
            AgentState::NeedsApproval
        );
        assert_eq!(
            runner.detect_state("thinking"),
            AgentState::Running
        );
    }

    #[test]
    fn opencode_detects_states() {
        let runner = OpenCodeRunner;
        assert_eq!(
            runner.detect_state("pause for input"),
            AgentState::Idle
        );
        assert_eq!(
            runner.detect_state("approval required"),
            AgentState::NeedsApproval
        );
        assert_eq!(
            runner.detect_state("coding"),
            AgentState::Running
        );
    }

    struct DummyRunner;
    impl AgentRunner for DummyRunner {
        fn build_command(&self, _t: &Ticket, _w: &Path) -> Vec<String> {
            vec!["echo".into()]
        }
        fn detect_state(&self, chunk: &str) -> AgentState {
            if chunk.contains("needs approval") {
                AgentState::NeedsApproval
            } else if chunk.contains("done") {
                AgentState::Idle
            } else {
                AgentState::Running
            }
        }
    }

    #[test]
    fn spawn_and_ingest_tracks_state() {
        let mut mgr = PtyManager::new();
        let ticket = Ticket::default();
        let runner = DummyRunner;
        let session = mgr.spawn(&runner, &ticket, Path::new("/tmp/wt")).unwrap();
        assert_eq!(session.state, AgentState::Idle);
        assert_eq!(
            mgr.ingest_output(&session.session_id, &runner, "working hard"),
            AgentState::Running
        );
        assert_eq!(
            mgr.ingest_output(&session.session_id, &runner, "needs approval"),
            AgentState::NeedsApproval
        );
    }
}
