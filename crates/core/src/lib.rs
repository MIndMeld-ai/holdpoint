use serde::{Deserialize, Serialize};
use std::path::Path;

use anyhow::Result;

// ---------------------------------------------------------------------------
// Domain models
// ---------------------------------------------------------------------------

/// Represents a ticket from any issue tracker.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Ticket {
    /// Unique ticket identifier (e.g. "ENG-412", "PROJ-99")
    pub id: String,
    /// Human-readable ticket title
    pub title: String,
    /// Current status of the ticket
    pub status: TicketStatus,
    /// Source provider (jira, github, linear, local-markdown)
    pub provider: ProviderKind,
    /// Optional URL linking to the ticket in its web UI
    pub url: Option<String>,
    /// Local repo paths (names relative to the workspace root) the agent should work in.
    #[serde(default)]
    pub repos: Vec<String>,
}

impl Default for Ticket {
    fn default() -> Self {
        Ticket {
            id: String::new(),
            title: String::new(),
            status: TicketStatus::ToDo,
            provider: ProviderKind::LocalMarkdown,
            url: None,
            repos: Vec::new(),
        }
    }
}

/// Ticket status enumeration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TicketStatus {
    ToDo,
    InProgress,
    InReview,
    Done,
    Closed,
}

/// Source provider kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProviderKind {
    Jira,
    Github,
    Linear,
    Shortcut,
    LocalMarkdown,
}

/// Detailed ticket information including description and comments.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TicketDetail {
    pub ticket: Ticket,
    pub description: String,
    pub comments: Vec<TicketComment>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TicketComment {
    pub author: String,
    pub body: String,
    pub created_at: String,
}

/// Agent execution state machine, normalized across all PTY-compatible CLIs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentState {
    NeedsApproval,
    Running,
    Idle,
}

/// Worktree configuration extracted from `.holdpoint.toml`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorktreeConfig {
    pub base_branch: String,
    pub worktree_dir: String,
    pub branch_template: String,
    #[serde(default)]
    pub post_create_commands: Vec<String>,
    #[serde(default)]
    pub pre_remove_commands: Vec<String>,
    #[serde(default)]
    pub copy_files: Vec<String>,
    #[serde(default)]
    pub symlink_dirs: Vec<String>,
    #[serde(default)]
    pub app_port: u16,
    #[serde(default)]
    pub db_port: u16,
}

// ---------------------------------------------------------------------------
// Trait abstractions (from blueprint §3 Core Trait Abstractions)
// ---------------------------------------------------------------------------

/// Standardizes fetching and manipulating tickets across providers.
pub trait TicketProvider: Send + Sync + std::any::Any {
    /// Fetch all open tickets from the provider.
    fn fetch_tickets(&self) -> Result<Vec<Ticket>>;

    /// Get detailed information for a specific ticket, including description and comments.
    fn get_ticket_detail(&self, id: &str) -> Result<Option<TicketDetail>>;

    /// Transition a ticket to a new status and return the updated ticket.
    fn transition_status(&self, id: &str, status: &str) -> Result<()>;
}

/// Standardizes build-command generation and PTY output detection for any CLI agent.
pub trait AgentRunner: Send + Sync + std::any::Any {
    /// Build the CLI command to launch the agent in the given worktree, given the ticket context.
    fn build_command(&self, ticket: &Ticket, worktree_path: &Path) -> Vec<String>;

    /// Detect the current agent state from a PTY output chunk.
    fn detect_state(&self, pty_chunk: &str) -> AgentState;
}

/// Provides `TicketProvider` for a `Box<dyn TicketProvider>`, enabling the provider
/// to be stored in containers or passed across interfaces without knowing the concrete type.
impl TicketProvider for Box<dyn TicketProvider> {
    fn fetch_tickets(&self) -> Result<Vec<Ticket>> {
        self.as_ref().fetch_tickets()
    }

    fn get_ticket_detail(&self, id: &str) -> Result<Option<TicketDetail>> {
        self.as_ref().get_ticket_detail(id)
    }

    fn transition_status(&self, id: &str, status: &str) -> Result<()> {
        self.as_ref().transition_status(id, status)
    }
}
