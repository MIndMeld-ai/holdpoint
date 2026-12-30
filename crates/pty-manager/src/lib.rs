//! Backend-owned interactive PTYs. Frontend attachment never owns process lifetime.
use anyhow::{bail, Context, Result};
use holdpoint_core::{AgentRunner, AgentState, Ticket};
use portable_pty::{Child, MasterPty, PtySize};
use serde::Serialize;
use std::{
    collections::HashMap,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use uuid::Uuid;

/// GUI apps do not necessarily inherit the user's development PATH.
pub fn extended_path() -> std::ffi::OsString {
    let mut dirs = Vec::new();
    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        let home = PathBuf::from(home);
        for path in [".local/bin", "bin", ".npm-global/bin", ".cargo/bin"] {
            dirs.push(home.join(path));
        }
    }
    #[cfg(unix)]
    dirs.extend([
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
    ]);
    if let Some(path) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path));
    }
    std::env::join_paths(dirs).unwrap_or_default()
}

pub fn resolve_executable(name: &str) -> Result<PathBuf> {
    for dir in std::env::split_paths(&extended_path()) {
        let path = dir.join(name);
        #[cfg(windows)]
        let path = path.with_extension("exe");
        if !path.is_file() {
            continue;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if path.metadata()?.permissions().mode() & 0o111 == 0 {
                continue;
            }
        }
        return Ok(path);
    }
    bail!("{name} executable was not found. Install the CLI and make it available on PATH, then restart HoldPoint.")
}

pub fn runner_for(agent: &str) -> Result<Box<dyn AgentRunner>> {
    Ok(match agent {
        "claude" => Box::new(ClaudeCodeRunner),
        "codex" => Box::new(CodexRunner),
        // New adapters must define an interactive command and an authentication probe.
        _ => bail!("Interactive sessions for '{agent}' are not supported yet. Choose Claude Code or Codex."),
    })
}

/// Ask the installed CLI to validate its own credentials (including OS keychains).
/// Neither credentials nor probe output are sent to the frontend or logs.
pub fn preflight(agent: &str) -> Result<PathBuf> {
    runner_for(agent)?;
    let executable = resolve_executable(agent)?;
    let (args, login): (&[&str], &str) = match agent {
        "claude" => (&["auth", "status"], "claude auth login"),
        "codex" => (&["login", "status"], "codex login"),
        _ => unreachable!(),
    };
    let mut child = std::process::Command::new(&executable)
        .args(args)
        .env("PATH", extended_path())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .context("Could not check CLI authentication")?;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(status) = child.try_wait()? {
            if status.success() {
                return Ok(executable);
            }
            bail!("{agent} authentication check failed. Run `{login}` and retry. If already signed in, update the CLI to a version supporting its auth status command.");
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!("{agent} authentication check timed out. Run `{login}` to verify your login, then retry.");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct AgentSession {
    pub session_id: String,
    pub ticket_id: String,
    pub agent: String,
    pub worktree_path: PathBuf,
    pub process_id: Option<u32>,
    pub state: String,
    pub exit_code: Option<u32>,
    pub error: Option<String>,
    pub rows: u16,
    pub cols: u16,
}

struct Output {
    bytes: std::collections::VecDeque<u8>,
    start: u64,
    eof: bool,
    info: AgentSession,
}
const OUTPUT_LIMIT: usize = 16 * 1024 * 1024;
const READ_LIMIT: usize = 256 * 1024;

struct LiveProcess {
    child: Arc<Mutex<Box<dyn Child + Send + Sync>>>,
    writer: Box<dyn Write + Send>,
    // Keep the master open for the whole session, including while the UI is detached.
    master: Box<dyn MasterPty + Send>,
    output: Arc<Mutex<Output>>,
}

#[derive(Serialize)]
pub struct OutputBatch {
    pub session: AgentSession,
    pub bytes: Vec<u8>,
    pub offset: u64,
    pub truncated: bool,
    pub eof: bool,
}

#[derive(Default)]
pub struct PtyManager {
    sessions: HashMap<String, LiveProcess>,
}

impl PtyManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn for_ticket(&self, ticket_id: &str) -> Option<AgentSession> {
        self.sessions
            .values()
            .filter_map(|s| {
                let info = s.output.lock().unwrap().info.clone();
                (info.ticket_id == ticket_id).then_some(info)
            })
            .next()
    }

    pub fn sessions(&self) -> Vec<AgentSession> {
        self.sessions
            .values()
            .map(|s| s.output.lock().unwrap().info.clone())
            .collect()
    }

    /// Idempotent task lookup prevents selection races from creating extra processes.
    pub fn spawn(
        &mut self,
        agent: &str,
        command: &[String],
        ticket: &Ticket,
        cwd: &Path,
        rows: u16,
        cols: u16,
    ) -> Result<AgentSession> {
        if let Some(existing) = self.for_ticket(&ticket.id) {
            return Ok(existing);
        }
        if command.is_empty() {
            bail!("Empty CLI command");
        }
        if rows == 0 || cols == 0 {
            bail!("Terminal dimensions must be positive");
        }
        let pair = portable_pty::native_pty_system()
            .openpty(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .context("Failed to open PTY")?;
        // Acquire descriptors before spawning so setup errors cannot orphan a child.
        let mut reader = pair.master.try_clone_reader()?;
        let writer = pair.master.take_writer()?;
        let mut cmd = portable_pty::CommandBuilder::new(&command[0]);
        cmd.args(&command[1..]);
        cmd.cwd(cwd);
        cmd.env("PATH", extended_path());
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        // A GUI launched by an automation host may inherit disabled colors.
        // Embedded PTYs support ANSI colors regardless of the host's output mode.
        cmd.env_remove("NO_COLOR");
        let child = pair
            .slave
            .spawn_command(cmd)
            .with_context(|| format!("Failed to launch {} in {}", command[0], cwd.display()))?;
        drop(pair.slave);
        let info = AgentSession {
            session_id: Uuid::new_v4().to_string(),
            ticket_id: ticket.id.clone(),
            agent: agent.into(),
            worktree_path: cwd.to_path_buf(),
            process_id: child.process_id(),
            state: "running".into(),
            exit_code: None,
            error: None,
            rows,
            cols,
        };
        let output = Arc::new(Mutex::new(Output {
            bytes: Default::default(),
            start: 0,
            eof: false,
            info: info.clone(),
        }));
        let child = Arc::new(Mutex::new(child));
        let read_output = output.clone();
        std::thread::spawn(move || {
            let mut buf = [0; 16384];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        let mut out = read_output.lock().unwrap();
                        out.bytes.extend(&buf[..n]);
                        if out.bytes.len() > OUTPUT_LIMIT {
                            let remove = out.bytes.len() - OUTPUT_LIMIT;
                            out.bytes.drain(..remove);
                            out.start += remove as u64;
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(e) => {
                        read_output.lock().unwrap().info.error =
                            Some(format!("PTY read failed: {e}"));
                        break;
                    }
                }
            }
            read_output.lock().unwrap().eof = true;
        });
        let wait_child = child.clone();
        let wait_output = output.clone();
        std::thread::spawn(move || loop {
            match wait_child.lock().unwrap().try_wait() {
                Ok(Some(status)) => {
                    let mut out = wait_output.lock().unwrap();
                    if out.info.state != "stopped" {
                        out.info.state = "exited".into();
                    }
                    out.info.exit_code = Some(status.exit_code());
                    break;
                }
                Ok(None) => (),
                Err(e) => {
                    let mut out = wait_output.lock().unwrap();
                    out.info.state = "error".into();
                    out.info.error = Some(format!("Process wait failed: {e}"));
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(50));
        });
        self.sessions.insert(
            info.session_id.clone(),
            LiveProcess {
                child,
                writer,
                master: pair.master,
                output,
            },
        );
        Ok(info)
    }

    pub fn read(&self, id: &str, offset: u64) -> Result<OutputBatch> {
        let out = self
            .sessions
            .get(id)
            .context("Unknown PTY session")?
            .output
            .lock()
            .unwrap();
        let end = out.start + out.bytes.len() as u64;
        let cursor = offset.clamp(out.start, end);
        let bytes: Vec<_> = out
            .bytes
            .iter()
            .skip((cursor - out.start) as usize)
            .take(READ_LIMIT)
            .copied()
            .collect();
        let next = cursor + bytes.len() as u64;
        Ok(OutputBatch {
            session: out.info.clone(),
            bytes,
            offset: next,
            truncated: offset < out.start || offset > end,
            eof: out.eof && next == end,
        })
    }

    pub fn write(&mut self, id: &str, data: &[u8]) -> Result<()> {
        let session = self.sessions.get_mut(id).context("Unknown PTY session")?;
        if session.output.lock().unwrap().info.state != "running" {
            bail!("Agent is no longer running. Use Restart to launch it again.");
        }
        session.writer.write_all(data).context("PTY input failed")?;
        session.writer.flush()?;
        Ok(())
    }

    pub fn resize(&mut self, id: &str, rows: u16, cols: u16) -> Result<()> {
        if rows == 0 || cols == 0 {
            bail!("Terminal dimensions must be positive");
        }
        let session = self.sessions.get_mut(id).context("Unknown PTY session")?;
        session.master.resize(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })?;
        let mut out = session.output.lock().unwrap();
        out.info.rows = rows;
        out.info.cols = cols;
        Ok(())
    }

    pub fn stop(&mut self, id: &str) -> Result<AgentSession> {
        let session = self.sessions.get_mut(id).context("Unknown PTY session")?;
        let mut child = session.child.lock().unwrap();
        if child.try_wait()?.is_none() {
            #[cfg(unix)]
            if let Some(pid) = child.process_id() {
                // portable-pty creates a new session/process group. Terminate only this group.
                let result = unsafe { libc::kill(-(pid as i32), libc::SIGKILL) };
                if result != 0
                    && std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
                {
                    return Err(std::io::Error::last_os_error().into());
                }
            }
            #[cfg(not(unix))]
            child.kill()?;
            let status = child.wait()?;
            let mut out = session.output.lock().unwrap();
            out.info.exit_code = Some(status.exit_code());
            out.info.state = "stopped".into();
        }
        Ok(session.output.lock().unwrap().info.clone())
    }

    /// Explicit restart only; detaching a frontend must never call this.
    pub fn remove(&mut self, id: &str) -> Result<()> {
        self.stop(id)?;
        self.sessions.remove(id);
        Ok(())
    }
}

impl Drop for PtyManager {
    fn drop(&mut self) {
        for id in self.sessions.keys().cloned().collect::<Vec<_>>() {
            let _ = self.stop(&id);
        }
    }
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
        vec!["claude".into(), prompt]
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
        vec!["opencode".into(), "--prompt".into(), prompt]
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
        vec!["gemini".into(), "--prompt-interactive".into(), prompt]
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
        vec!["copilot".into(), "--interactive".into(), prompt]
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

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn ticket(id: &str) -> Ticket {
        Ticket {
            id: id.into(),
            ..Ticket::default()
        }
    }
    fn shell(manager: &mut PtyManager, id: &str, cwd: &Path) -> AgentSession {
        manager.spawn("test", &["/bin/sh".into(), "-c".into(),
            "stty -echo; printf '\\033[32mready\\033[0m\\n'; while IFS= read -r line; do if [ \"$line\" = size ]; then stty size; else printf 'reply:%s\\n' \"$line\"; fi; done".into()],
            &ticket(id), cwd, 24, 80).unwrap()
    }
    fn wait_for(manager: &PtyManager, id: &str, needle: &str) -> OutputBatch {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let batch = manager.read(id, 0).unwrap();
            if String::from_utf8_lossy(&batch.bytes).contains(needle) {
                return batch;
            }
            assert!(
                Instant::now() < deadline,
                "missing {needle:?}; output: {:?}",
                String::from_utf8_lossy(&batch.bytes)
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    #[test]
    fn independent_ptys_preserve_identity_route_input_resize_and_stop() {
        let a_dir = tempfile::tempdir().unwrap();
        let b_dir = tempfile::tempdir().unwrap();
        let mut manager = PtyManager::new();
        let a = shell(&mut manager, "A", a_dir.path());
        let b = shell(&mut manager, "B", b_dir.path());
        assert_ne!(a.session_id, b.session_id);
        assert_ne!(a.process_id, b.process_id);
        let initial = wait_for(&manager, &a.session_id, "ready");
        assert!(initial.bytes.windows(5).any(|x| x == b"\x1b[32m"));
        wait_for(&manager, &b.session_id, "ready");
        // Reattaching a task is idempotent even when a caller supplies another command.
        let same = manager
            .spawn(
                "test",
                &["/does/not/exist".into()],
                &ticket("A"),
                a_dir.path(),
                40,
                100,
            )
            .unwrap();
        assert_eq!(a.session_id, same.session_id);
        manager.write(&a.session_id, b"first\n").unwrap();
        wait_for(&manager, &a.session_id, "reply:first");
        assert!(
            !String::from_utf8_lossy(&manager.read(&b.session_id, 0).unwrap().bytes)
                .contains("first")
        );
        // Independent offsets allow detaching and replaying without changing the process.
        let replay = manager.read(&a.session_id, initial.offset).unwrap();
        assert!(String::from_utf8_lossy(&replay.bytes).contains("reply:first"));
        assert_eq!(manager.for_ticket("A").unwrap().process_id, a.process_id);
        manager.resize(&b.session_id, 39, 101).unwrap();
        manager.write(&b.session_id, b"size\n").unwrap();
        wait_for(&manager, &b.session_id, "39 101");
        manager.stop(&a.session_id).unwrap();
        assert!(manager.write(&a.session_id, b"no\n").is_err());
        manager.write(&b.session_id, b"still-alive\n").unwrap();
        wait_for(&manager, &b.session_id, "reply:still-alive");
        assert_eq!(manager.for_ticket("B").unwrap().state, "running");
    }
    #[test]
    fn real_cwd_raw_utf8_and_exit_status() {
        let cwd = tempfile::tempdir().unwrap();
        let mut manager = PtyManager::new();
        let session = manager
            .spawn(
                "test",
                &[
                    "/bin/sh".into(),
                    "-c".into(),
                    "pwd; printf '\\342'; sleep 0.05; printf '\\234\\223'; exit 7".into(),
                ],
                &ticket("utf8"),
                cwd.path(),
                24,
                80,
            )
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let batch = manager.read(&session.session_id, 0).unwrap();
            if batch.eof && batch.session.state == "exited" {
                let text = String::from_utf8(batch.bytes).unwrap();
                assert!(text.contains(cwd.path().canonicalize().unwrap().to_str().unwrap()));
                assert!(text.contains('✓'));
                assert_eq!(batch.session.exit_code, Some(7));
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    #[test]
    fn spawn_failure_and_invalid_session_are_errors() {
        let mut manager = PtyManager::new();
        assert!(manager
            .spawn(
                "test",
                &["/does/not/exist".into()],
                &ticket("bad"),
                Path::new("/tmp"),
                24,
                80
            )
            .is_err());
        assert!(manager.sessions().is_empty());
        assert!(manager.write("missing", b"x").is_err());
        assert!(manager.resize("missing", 24, 80).is_err());
        assert!(manager.stop("missing").is_err());
        assert!(runner_for("imaginary").is_err());
        assert!(resolve_executable("holdpoint-definitely-missing-cli").is_err());
    }
    #[test]
    fn runners_use_interactive_entrypoints_and_preserve_approval_prompts() {
        for name in ["claude", "codex"] {
            let cmd = runner_for(name)
                .unwrap()
                .build_command(&ticket("A"), Path::new("/tmp/wt"));
            assert_eq!(cmd[0], name);
            assert_eq!(cmd.len(), 2);
            assert!(cmd[1].contains("/tmp/wt"));
        }
    }
}

/// Opt-in local integration check: starts both installed TUIs without a task prompt,
/// verifies their PTYs remain alive, and stops both. Never sends approval input.
#[cfg(all(test, unix))]
mod installed_cli_tests {
    use super::*;
    #[test]
    #[ignore = "requires installed Claude Code and Codex CLIs and access to their user configuration"]
    fn installed_clis_open_independent_interactive_ptys() {
        let temp = tempfile::tempdir().unwrap();
        let mut manager = PtyManager::new();
        let mut sessions = Vec::new();
        for agent in ["claude", "codex"] {
            let cwd = temp.path().join(agent);
            std::fs::create_dir(&cwd).unwrap();
            let executable = resolve_executable(agent).unwrap();
            let session = manager
                .spawn(
                    agent,
                    &[executable.to_string_lossy().into_owned()],
                    &Ticket {
                        id: agent.into(),
                        ..Default::default()
                    },
                    &cwd,
                    30,
                    100,
                )
                .unwrap();
            sessions.push(session);
        }
        assert_ne!(sessions[0].process_id, sessions[1].process_id);
        let deadline = Instant::now() + Duration::from_secs(20);
        for session in &sessions {
            loop {
                let batch = manager.read(&session.session_id, 0).unwrap();
                assert_eq!(
                    batch.session.state, "running",
                    "{} exited before interactive startup",
                    session.agent
                );
                if !batch.bytes.is_empty() {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "{} produced no terminal output",
                    session.agent
                );
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        std::thread::sleep(Duration::from_secs(2));
        for session in &sessions {
            assert_eq!(
                manager.for_ticket(&session.ticket_id).unwrap().state,
                "running"
            );
        }
        manager.stop(&sessions[0].session_id).unwrap();
        assert_eq!(
            manager.for_ticket(&sessions[1].ticket_id).unwrap().state,
            "running"
        );
        manager.stop(&sessions[1].session_id).unwrap();
    }
}
