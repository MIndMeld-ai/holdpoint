//! Issue-tracker providers: Jira, GitHub Issues, Linear, Local Markdown.
//!
//! All providers implement `holdpoint_core::TicketProvider` so they are
//! interchangeable behind the same interface. Currently only the
//! `LocalMarkdownProvider` is fully implemented; the others are stubs.

pub use holdpoint_core::TicketProvider;

use anyhow::{bail, Context, Result};
use holdpoint_core::{Ticket, TicketStatus, TicketDetail, TicketComment, ProviderKind};
use std::path::PathBuf;

// ---------------------------------------------------------------------------
// Local Markdown provider — zero-config tickets from `.md` files.
// ---------------------------------------------------------------------------

/// Reads tickets from Markdown files in a directory.
///
/// Each `.md` file is one ticket. The file stem is the ticket id
/// (e.g. `ENG-412.md`, `ENG-412-fix-auth.md`). The first line is treated
/// as the title unless it matches `# <title>`.
#[derive(Debug, Clone)]
pub struct LocalMarkdownProvider {
    tickets_dir: PathBuf,
}

impl LocalMarkdownProvider {
    pub fn new(tickets_dir: impl Into<PathBuf>) -> Self {
        Self {
            tickets_dir: tickets_dir.into(),
        }
    }

    fn ticket_file(&self, id: &str) -> PathBuf {
        self.tickets_dir.join(format!("{}.md", id))
    }

    fn read_file(&self, id: &str) -> Result<String> {
        let path = self.tickets_dir.join(format!("{}.md", id));
        std::fs::read_to_string(&path)
            .with_context(|| format!("Failed reading ticket file {}", path.display()))
    }
}

impl holdpoint_core::TicketProvider for LocalMarkdownProvider {
    fn fetch_tickets(&self) -> Result<Vec<Ticket>> {
        let mut tickets = Vec::new();
        if !self.tickets_dir.exists() {
            return Ok(tickets);
        }
        for entry in std::fs::read_dir(&self.tickets_dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("md") {
                continue;
            }
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            if stem.is_empty() {
                continue;
            }
            let content = std::fs::read_to_string(&path).unwrap_or_default();
            let title = content
                .lines()
                .next()
                .map(|l| {
                    let t = l.trim();
                    let t = t.strip_prefix("# ").unwrap_or(t);
                    t.trim().to_string()
                })
                .unwrap_or_else(|| stem.to_string());
            tickets.push(Ticket {
                id: stem.to_string(),
                title,
                status: TicketStatus::ToDo,
                provider: ProviderKind::LocalMarkdown,
                url: None,
            });
        }
        Ok(tickets)
    }

    fn get_ticket_detail(&self, id: &str) -> Result<Option<TicketDetail>> {
        let path = self.ticket_file(id);
        if !path.exists() {
            return Ok(None);
        }
        let content = self.read_file(id)?;
        let mut lines = content.lines();
        let title = lines.next().map(|l| {
            let t = l.trim();
            let t = t.strip_prefix("# ").unwrap_or(t);
            t.trim().to_string()
        }).unwrap_or_else(|| id.to_string());
        let mut description = String::new();
        let mut comments = Vec::new();
        for line in lines {
            let trimmed = line.trim();
            if trimmed.starts_with("Comment") || trimmed.starts_with("- ") {
                comments.push(TicketComment {
                    author: String::new(),
                    body: trimmed.to_string(),
                    created_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
                });
            } else {
                description.push_str(trimmed);
                description.push(' ');
            }
        }
        Ok(Some(TicketDetail {
            ticket: Ticket {
                id: id.to_string(),
                title,
                status: TicketStatus::ToDo,
                provider: ProviderKind::LocalMarkdown,
                url: None,
            },
            description,
            comments,
        }))
    }

    fn transition_status(&self, _id: &str, _status: &str) -> Result<()> {
        bail!("transition_status is not supported by LocalMarkdownProvider");
    }
}

// ---------------------------------------------------------------------------
// Stub providers — return Err with guidance.
// ---------------------------------------------------------------------------

/// Placeholder Jira provider.
pub struct JiraProvider;

impl holdpoint_core::TicketProvider for JiraProvider {
    fn fetch_tickets(&self) -> Result<Vec<Ticket>> {
        bail!("JiraProvider::fetch_tickets not yet implemented; use LocalMarkdownProvider for zero-config tickets")
    }
    fn get_ticket_detail(&self, _id: &str) -> Result<Option<TicketDetail>> {
        bail!("JiraProvider::get_ticket_detail not yet implemented")
    }
    fn transition_status(&self, _id: &str, _status: &str) -> Result<()> {
        bail!("JiraProvider::transition_status not yet implemented")
    }
}

/// Placeholder GitHub Issues provider.
pub struct GitHubIssuesProvider;

impl holdpoint_core::TicketProvider for GitHubIssuesProvider {
    fn fetch_tickets(&self) -> Result<Vec<Ticket>> {
        bail!("GitHubIssuesProvider::fetch_tickets not yet implemented; use LocalMarkdownProvider for zero-config tickets")
    }
    fn get_ticket_detail(&self, _id: &str) -> Result<Option<TicketDetail>> {
        bail!("GitHubIssuesProvider::get_ticket_detail not yet implemented")
    }
    fn transition_status(&self, _id: &str, _status: &str) -> Result<()> {
        bail!("GitHubIssuesProvider::transition_status not yet implemented")
    }
}

/// Placeholder Linear provider.
pub struct LinearProvider;

impl holdpoint_core::TicketProvider for LinearProvider {
    fn fetch_tickets(&self) -> Result<Vec<Ticket>> {
        bail!("LinearProvider::fetch_tickets not yet implemented; use LocalMarkdownProvider for zero-config tickets")
    }
    fn get_ticket_detail(&self, _id: &str) -> Result<Option<TicketDetail>> {
        bail!("LinearProvider::get_ticket_detail not yet implemented")
    }
    fn transition_status(&self, _id: &str, _status: &str) -> Result<()> {
        bail!("LinearProvider::transition_status not yet implemented")
    }
}
