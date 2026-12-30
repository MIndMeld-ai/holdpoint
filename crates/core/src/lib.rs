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
    /// Sprint/iteration/milestone id this ticket belongs to (provider-specific).
    #[serde(default)]
    pub sprint: Option<String>,
    /// T-shirt sizing or point estimate (e.g. "M", "XL", "3").
    #[serde(default)]
    pub sizing: Option<String>,
    /// Components / labels / areas the ticket belongs to.
    #[serde(default)]
    pub components: Vec<String>,
    /// Preferred CLI agent for this ticket (e.g. "claude", "codex"), if chosen.
    #[serde(default)]
    pub agent: Option<String>,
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
            sprint: None,
            sizing: None,
            components: Vec::new(),
            agent: None,
        }
    }
}

/// A sprint / iteration / milestone from a tracker.
///
/// Providers map their native concept onto this: Jira sprints, GitHub
/// milestones, Linear cycles, Shortcut iterations, local `sprints.md`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Sprint {
    /// Provider-specific sprint id (Jira numeric id, GitHub milestone number,
    /// Linear cycle id, Shortcut iteration id, local slug).
    pub id: String,
    /// Human-readable sprint name.
    pub name: String,
    /// Lifecycle state of the sprint.
    pub state: SprintState,
    /// ISO-8601 start date, when known.
    #[serde(default)]
    pub start_date: Option<String>,
    /// ISO-8601 end date, when known.
    #[serde(default)]
    pub end_date: Option<String>,
}

impl Sprint {
    /// True when this sprint is the one currently in flight.
    pub fn is_active(&self) -> bool {
        self.state == SprintState::Active
    }
}

/// Sprint lifecycle state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SprintState {
    #[default]
    Active,
    Future,
    Closed,
}

/// Draft for a new or edited sprint.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SprintDraft {
    pub name: String,
    #[serde(default)]
    pub state: SprintState,
    #[serde(default)]
    pub start_date: Option<String>,
    #[serde(default)]
    pub end_date: Option<String>,
}

/// Draft for a new ticket passed to `TicketProvider::create_ticket`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TicketDraft {
    pub title: String,
    pub description: String,
    /// Sprint id to file the ticket under (provider-specific).
    #[serde(default)]
    pub sprint: Option<String>,
    /// T-shirt sizing or point estimate.
    #[serde(default)]
    pub sizing: Option<String>,
    /// Components / labels.
    #[serde(default)]
    pub components: Vec<String>,
    /// Local repos (persisted by the local markdown provider only).
    #[serde(default)]
    pub repos: Vec<String>,
    /// Preferred CLI agent (persisted by the local markdown provider only).
    #[serde(default)]
    pub agent: Option<String>,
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

    /// Fetch sprints/iterations/milestones from the provider.
    /// Providers without a sprint concept return an empty list.
    fn fetch_sprints(&self) -> Result<Vec<Sprint>> {
        Ok(Vec::new())
    }

    /// Create a new ticket on the provider and return it.
    /// Providers without write support return an error.
    fn create_ticket(&self, draft: &TicketDraft) -> Result<Ticket> {
        let _ = draft;
        Err(anyhow::anyhow!(
            "create_ticket is not supported by this provider"
        ))
    }

    /// Create a sprint on the provider and return it.
    /// Providers without sprint write support return an error.
    fn create_sprint(&self, draft: &SprintDraft) -> Result<Sprint> {
        let _ = draft;
        Err(anyhow::anyhow!(
            "create_sprint is not supported by this provider"
        ))
    }

    /// Update an existing sprint in place (matched by id).
    fn update_sprint(&self, sprint: &Sprint) -> Result<()> {
        let _ = sprint;
        Err(anyhow::anyhow!(
            "update_sprint is not supported by this provider"
        ))
    }

    /// Delete a sprint by id.
    fn delete_sprint(&self, id: &str) -> Result<()> {
        let _ = id;
        Err(anyhow::anyhow!(
            "delete_sprint is not supported by this provider"
        ))
    }

    /// True when sprints can be fully managed (created, edited, deleted)
    /// through HoldPoint — the local markdown provider.
    fn sprint_management_supported(&self) -> bool {
        false
    }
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

    fn fetch_sprints(&self) -> Result<Vec<Sprint>> {
        self.as_ref().fetch_sprints()
    }

    fn create_ticket(&self, draft: &TicketDraft) -> Result<Ticket> {
        self.as_ref().create_ticket(draft)
    }

    fn create_sprint(&self, draft: &SprintDraft) -> Result<Sprint> {
        self.as_ref().create_sprint(draft)
    }

    fn update_sprint(&self, sprint: &Sprint) -> Result<()> {
        self.as_ref().update_sprint(sprint)
    }

    fn delete_sprint(&self, id: &str) -> Result<()> {
        self.as_ref().delete_sprint(id)
    }

    fn sprint_management_supported(&self) -> bool {
        self.as_ref().sprint_management_supported()
    }
}
