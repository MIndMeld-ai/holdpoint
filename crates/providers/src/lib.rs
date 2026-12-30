//! Issue-tracker providers: Jira, GitHub Issues, Linear, Local Markdown.
//!
//! All providers implement `holdpoint_core::TicketProvider` so they are
//! interchangeable behind the same interface. Currently only the
//! `LocalMarkdownProvider` is fully implemented; the others are stubs.

pub use holdpoint_core::TicketProvider;

use anyhow::{bail, Context, Result};
use base64::prelude::BASE64_STANDARD;
use base64::Engine;
use chrono::Utc;
use holdpoint_core::{
    ProviderKind, Sprint, SprintDraft, SprintState, Ticket, TicketComment, TicketDetail,
    TicketDraft, TicketStatus,
};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use std::env;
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
        let path = self.ticket_file(id);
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
            if stem.is_empty() || stem == "sprints" {
                // `sprints.md` defines sprints, not a ticket.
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
            tickets.push(local_ticket_from_content(stem, &content, title));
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
        let title = lines
            .next()
            .map(|l| {
                let t = l.trim();
                let t = t.strip_prefix("# ").unwrap_or(t);
                t.trim().to_string()
            })
            .unwrap_or_else(|| id.to_string());
        let mut description = String::new();
        let mut comments = Vec::new();
        for line in lines {
            let trimmed = line.trim();
            if is_metadata_line(trimmed) {
                continue;
            }
            if trimmed.starts_with("Comment") || trimmed.starts_with("- ") {
                comments.push(TicketComment {
                    author: String::new(),
                    body: trimmed.to_string(),
                    created_at: Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
                });
            } else {
                description.push_str(trimmed);
                description.push(' ');
            }
        }
        let ticket = local_ticket_from_content(id, &content, title);
        Ok(Some(TicketDetail {
            ticket,
            description,
            comments,
        }))
    }

    fn transition_status(&self, _id: &str, _status: &str) -> Result<()> {
        bail!("transition_status is not supported by LocalMarkdownProvider");
    }

    fn fetch_sprints(&self) -> Result<Vec<Sprint>> {
        let path = self.tickets_dir.join("sprints.md");
        let content = std::fs::read_to_string(&path).unwrap_or_default();
        let sprints = parse_local_sprints(&content);
        if sprints.is_empty() {
            // Solo default: a single always-active sprint so tickets still
            // have somewhere to live.
            return Ok(vec![Sprint {
                id: "current".to_string(),
                name: "Current sprint".to_string(),
                state: SprintState::Active,
                start_date: None,
                end_date: None,
            }]);
        }
        Ok(sprints)
    }

    fn create_ticket(&self, draft: &TicketDraft) -> Result<Ticket> {
        create_local_ticket(&self.tickets_dir, draft)
    }

    fn create_sprint(&self, draft: &SprintDraft) -> Result<Sprint> {
        let mut sprints = parse_local_sprints(&read_sprints_file(&self.tickets_dir));
        // Unique id: slug of the name, with -2, -3… suffixes on collision.
        let base = slugify(&draft.name);
        let mut id = base.clone();
        let mut n = 1;
        while sprints.iter().any(|s| s.id == id) {
            n += 1;
            id = format!("{}-{}", base, n);
        }
        let sprint = Sprint {
            id,
            name: draft.name.trim().to_string(),
            state: draft.state,
            start_date: draft.start_date.clone(),
            end_date: draft.end_date.clone(),
        };
        sprints.push(sprint.clone());
        write_local_sprints(&self.tickets_dir, &sprints)?;
        Ok(sprint)
    }

    fn update_sprint(&self, sprint: &Sprint) -> Result<()> {
        let mut sprints = parse_local_sprints(&read_sprints_file(&self.tickets_dir));
        let existing = sprints
            .iter_mut()
            .find(|s| s.id == sprint.id)
            .with_context(|| format!("sprint {} not found", sprint.id))?;
        *existing = sprint.clone();
        write_local_sprints(&self.tickets_dir, &sprints)
    }

    fn delete_sprint(&self, id: &str) -> Result<()> {
        let mut sprints = parse_local_sprints(&read_sprints_file(&self.tickets_dir));
        let before = sprints.len();
        sprints.retain(|s| s.id != id);
        if sprints.len() == before {
            bail!("sprint {id} not found");
        }
        write_local_sprints(&self.tickets_dir, &sprints)
    }

    fn sprint_management_supported(&self) -> bool {
        true
    }
}

/// Metadata keys understood on markdown ticket files.
const META_KEYS: &[&str] = &["repos", "sprint", "sizing", "components", "agent"];

/// True when the line is a `key: value` metadata line HoldPoint understands.
fn is_metadata_line(trimmed: &str) -> bool {
    let key = trimmed.split(':').next().unwrap_or("").trim();
    META_KEYS.contains(&key)
}

/// Parse the first metadata value for `key` from a markdown ticket file.
/// Format: `key: value` (single-line, comma-separated for lists).
fn meta_value(content: &str, key: &str) -> Option<String> {
    let prefix = format!("{}:", key);
    for line in content.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix(&prefix) {
            let rest = rest.trim();
            if !rest.is_empty() {
                return Some(rest.to_string());
            }
            return None;
        }
    }
    None
}

fn meta_list(content: &str, key: &str) -> Vec<String> {
    meta_value(content, key)
        .map(|v| {
            v.split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

/// Build a `Ticket` from a markdown ticket file's content.
fn local_ticket_from_content(id: &str, content: &str, title: String) -> Ticket {
    Ticket {
        id: id.to_string(),
        title,
        status: TicketStatus::ToDo,
        provider: ProviderKind::LocalMarkdown,
        url: None,
        repos: meta_list(content, "repos"),
        sprint: meta_value(content, "sprint"),
        sizing: meta_value(content, "sizing"),
        components: meta_list(content, "components"),
        agent: meta_value(content, "agent"),
    }
}

/// Parse sprints from a `sprints.md` file.
///
/// Each `## <Name>` heading starts a sprint; `id:`, `start:`, `end:` and
/// `state:` lines configure it. `state` is one of active/future/closed
/// (default active). When no `id:` is given, the slugified name is the id.
pub fn parse_local_sprints(content: &str) -> Vec<Sprint> {
    let mut sprints: Vec<Sprint> = Vec::new();
    for line in content.lines() {
        let trimmed = line.trim();
        if let Some(name) = trimmed.strip_prefix("## ") {
            let name = name.trim().to_string();
            if name.is_empty() {
                continue;
            }
            let id = slugify(&name);
            sprints.push(Sprint {
                id,
                name,
                state: SprintState::Active,
                start_date: None,
                end_date: None,
            });
            continue;
        }
        if let Some(sprint) = sprints.last_mut() {
            if let Some(v) = trimmed.strip_prefix("id:") {
                sprint.id = v.trim().to_string();
            } else if let Some(v) = trimmed.strip_prefix("start:") {
                sprint.start_date = Some(v.trim().to_string());
            } else if let Some(v) = trimmed.strip_prefix("end:") {
                sprint.end_date = Some(v.trim().to_string());
            } else if let Some(v) = trimmed.strip_prefix("state:") {
                sprint.state = match v.trim().to_lowercase().as_str() {
                    "future" => SprintState::Future,
                    "closed" => SprintState::Closed,
                    _ => SprintState::Active,
                };
            }
        }
    }
    sprints
}

fn slugify(s: &str) -> String {
    let slug: String = s
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let slug = slug.trim_matches('-').to_string();
    if slug.is_empty() {
        "sprint".to_string()
    } else {
        slug
    }
}

/// Read the raw `sprints.md` content (empty string when absent).
fn read_sprints_file(tickets_dir: &std::path::Path) -> String {
    std::fs::read_to_string(tickets_dir.join("sprints.md")).unwrap_or_default()
}

/// Serialize sprints back into `tickets/sprints.md`.
///
/// `id:` is written only when it differs from the slugified name, and
/// `state:` only when not active, keeping hand-written files minimal.
/// Unknown lines/comments in the file are not preserved.
pub fn write_local_sprints(tickets_dir: &std::path::Path, sprints: &[Sprint]) -> Result<()> {
    std::fs::create_dir_all(tickets_dir)
        .with_context(|| format!("failed to create tickets dir {}", tickets_dir.display()))?;
    let mut out = String::from("# Sprints\n");
    for s in sprints {
        out.push_str(&format!("\n## {}\n", s.name.trim()));
        if s.id != slugify(&s.name) {
            out.push_str(&format!("id: {}\n", s.id));
        }
        if let Some(d) = &s.start_date {
            out.push_str(&format!("start: {}\n", d));
        }
        if let Some(d) = &s.end_date {
            out.push_str(&format!("end: {}\n", d));
        }
        match s.state {
            SprintState::Active => {}
            SprintState::Future => out.push_str("state: future\n"),
            SprintState::Closed => out.push_str("state: closed\n"),
        }
    }
    let path = tickets_dir.join("sprints.md");
    std::fs::write(&path, out).with_context(|| format!("failed writing {}", path.display()))
}

/// Parse the optional `repos:` metadata line from a markdown ticket file.
/// Format: `repos: repo-a, repo-b`
pub fn parse_repos(content: &str) -> Vec<String> {
    meta_list(content, "repos")
}

/// Resolve the local tickets directory for a repo root (env > config > repo_root).
pub fn resolve_tickets_dir(repo_root: &std::path::Path) -> std::path::PathBuf {
    if let Ok(dir) = env::var("HOLDPOINT_TICKETS_DIR") {
        let p = std::path::PathBuf::from(dir);
        return if p.is_absolute() {
            p
        } else {
            repo_root.join(p)
        };
    }
    let config_path = repo_root.join(".holdpoint.toml");
    if let Ok(raw) = std::fs::read_to_string(&config_path) {
        if let Ok(v) = raw.parse::<toml::Value>() {
            if let Some(dir) = v
                .get("provider")
                .and_then(|p| p.get("tickets_dir"))
                .and_then(|s| s.as_str())
            {
                let p = std::path::PathBuf::from(dir);
                return if p.is_absolute() {
                    p
                } else {
                    repo_root.join(p)
                };
            }
        }
    }
    repo_root.to_path_buf()
}

/// Create a new local markdown ticket file from a draft and return the created ticket.
pub fn create_local_ticket(tickets_dir: &std::path::Path, draft: &TicketDraft) -> Result<Ticket> {
    std::fs::create_dir_all(tickets_dir)
        .with_context(|| format!("failed to create tickets dir {}", tickets_dir.display()))?;
    let id = next_local_id(tickets_dir)?;
    let mut meta = String::new();
    if let Some(s) = draft.sprint.as_deref() {
        meta.push_str(&format!("sprint: {}\n", s));
    }
    if let Some(s) = draft.sizing.as_deref() {
        meta.push_str(&format!("sizing: {}\n", s));
    }
    if !draft.components.is_empty() {
        meta.push_str(&format!("components: {}\n", draft.components.join(", ")));
    }
    if !draft.repos.is_empty() {
        meta.push_str(&format!("repos: {}\n", draft.repos.join(", ")));
    }
    if let Some(a) = draft.agent.as_deref() {
        meta.push_str(&format!("agent: {}\n", a));
    }
    let mut content = format!("# {}\n\n", draft.title.trim());
    if !meta.is_empty() {
        content.push_str(&meta);
        content.push('\n');
    }
    content.push_str(draft.description.trim());
    content.push('\n');
    let path = tickets_dir.join(format!("{}.md", id));
    std::fs::write(&path, content)
        .with_context(|| format!("failed to write ticket {}", path.display()))?;
    Ok(Ticket {
        id,
        title: draft.title.trim().to_string(),
        status: TicketStatus::ToDo,
        provider: ProviderKind::LocalMarkdown,
        url: None,
        repos: draft.repos.clone(),
        sprint: draft.sprint.clone(),
        sizing: draft.sizing.clone(),
        components: draft.components.clone(),
        agent: draft.agent.clone(),
    })
}

/// Generate the next `LOCAL-###` id based on existing ticket files.
fn next_local_id(tickets_dir: &std::path::Path) -> Result<String> {
    let mut max = 0u32;
    if let Ok(entries) = std::fs::read_dir(tickets_dir) {
        for entry in entries.flatten() {
            let stem = entry
                .path()
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string();
            if let Some(rest) = stem.strip_prefix("LOCAL-") {
                if let Ok(n) = rest.parse::<u32>() {
                    max = max.max(n);
                }
            }
        }
    }
    Ok(format!("LOCAL-{:03}", max + 1))
}

/// Update the `repos:` metadata line on a local markdown ticket.
pub fn set_local_ticket_repos(
    tickets_dir: &std::path::Path,
    id: &str,
    repos: &[String],
) -> Result<()> {
    if repos.is_empty() {
        return set_local_ticket_field(tickets_dir, id, "repos", None);
    }
    set_local_ticket_field(tickets_dir, id, "repos", Some(&repos.join(", ")))
}

/// Set the preferred CLI agent on a local markdown ticket.
pub fn set_local_ticket_agent(tickets_dir: &std::path::Path, id: &str, agent: &str) -> Result<()> {
    set_local_ticket_field(tickets_dir, id, "agent", Some(agent))
}

/// Set (or remove, when `value` is None) a single `key: value` metadata line
/// on a local markdown ticket, inserting it after the title.
pub fn set_local_ticket_field(
    tickets_dir: &std::path::Path,
    id: &str,
    key: &str,
    value: Option<&str>,
) -> Result<()> {
    let path = tickets_dir.join(format!("{}.md", id));
    let content = std::fs::read_to_string(&path)
        .with_context(|| format!("failed reading ticket {}", path.display()))?;
    let mut out: Vec<String> = Vec::new();
    let mut inserted = false;
    for line in content.lines() {
        let trimmed = line.trim();
        let line_key = trimmed.split(':').next().unwrap_or("").trim();
        if line_key == key {
            // Replace the first occurrence of this metadata key.
            if !inserted {
                if let Some(v) = value {
                    out.push(format!("{}: {}", key, v));
                }
                inserted = true;
            }
            continue;
        }
        out.push(line.to_string());
        if !inserted && line.trim_start().starts_with('#') {
            // Insert metadata right after the title line.
            if let Some(v) = value {
                out.push(String::new());
                out.push(format!("{}: {}", key, v));
                inserted = true;
            }
        }
    }
    if !inserted {
        if let Some(v) = value {
            out.insert(0, format!("{}: {}", key, v));
        }
    }
    std::fs::write(&path, out.join("\n") + "\n")
        .with_context(|| format!("failed writing ticket {}", path.display()))?;
    Ok(())
}

// ===========================================================================
// GitHub Issues provider
// ===========================================================================

/// Reads tickets from a GitHub repository's issue tracker.
///
/// Uses the GitHub REST API v3. Reads config from environment variables:
/// - `GITHUB_TOKEN` — personal access token (required)
/// - `GITHUB_OWNER` — repo owner/org (required)
/// - `GITHUB_REPO` — repo name (required)
#[derive(Debug, Clone)]
pub struct GitHubIssuesProvider {
    client: Client,
    owner: String,
    repo: String,
    base_url: String,
    token: String,
}

impl GitHubIssuesProvider {
    pub fn new() -> Result<Self> {
        let owner = env::var("GITHUB_OWNER")
            .context("GITHUB_OWNER env var is required for GitHubIssuesProvider")?;
        let repo = env::var("GITHUB_REPO")
            .context("GITHUB_REPO env var is required for GitHubIssuesProvider")?;
        let token = env::var("GITHUB_TOKEN")
            .context("GITHUB_TOKEN env var is required for GitHubIssuesProvider")?;
        let base_url =
            env::var("GITHUB_BASE_URL").unwrap_or_else(|_| "https://api.github.com".to_string());

        let client = Client::builder()
            .user_agent("holdpoint")
            .build()
            .context("failed to build GitHub HTTP client")?;

        Ok(Self {
            client,
            owner,
            repo,
            base_url,
            token,
        })
    }

    fn issues_url(&self) -> String {
        format!(
            "{}/repos/{}/{}/issues",
            self.base_url, self.owner, self.repo
        )
    }

    fn issue_url(&self, id: &str) -> String {
        format!(
            "{}/repos/{}/{}/issues/{}",
            self.base_url, self.owner, self.repo, id
        )
    }

    fn milestones_url(&self) -> String {
        format!(
            "{}/repos/{}/{}/milestones",
            self.base_url, self.owner, self.repo
        )
    }
}

/// GitHub milestone — HoldPoint's sprint equivalent for GitHub Issues.
#[derive(Deserialize, Debug, Clone)]
#[allow(dead_code)]
pub struct GitHubMilestone {
    pub number: i64,
    pub title: String,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub due_on: Option<String>,
}

#[derive(Serialize)]
struct GitHubCreateIssue<'a> {
    title: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    body: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    milestone: Option<i64>,
    #[serde(skip_serializing_if = "<[String]>::is_empty")]
    labels: &'a [String],
}

#[derive(Deserialize)]
#[allow(dead_code)]
struct GitHubIssue {
    number: i64,
    title: String,
    state: String,
    html_url: Option<String>,
    body: Option<String>,
    user: Option<GitHubUser>,
    created_at: Option<String>,
    labels: Option<Vec<GitHubLabel>>,
    milestone: Option<GitHubMilestone>,
}

#[derive(Deserialize)]
#[allow(dead_code)]
struct GitHubUser {
    login: String,
}

#[derive(Deserialize)]
#[allow(dead_code)]
struct GitHubLabel {
    name: String,
}

impl holdpoint_core::TicketProvider for GitHubIssuesProvider {
    fn fetch_tickets(&self) -> Result<Vec<Ticket>> {
        let url = self.issues_url();
        let issues: Vec<GitHubIssue> = self
            .client
            .get(&url)
            .header("Authorization", format!("token {}", self.token))
            .query(&[("state", "open"), ("per_page", "100")])
            .send()
            .with_context(|| format!("failed to fetch GitHub issues from {url}"))?
            .error_for_status()
            .with_context(|| format!("GitHub API returned error for {url}"))?
            .json()
            .context("failed to parse GitHub issues response")?;

        let mut tickets = Vec::new();
        for issue in issues {
            // Skip pull requests (GitHub returns PRs in the issues endpoint)
            if issue
                .html_url
                .as_ref()
                .map(|u| u.contains("/pull/"))
                .unwrap_or(false)
            {
                continue;
            }
            tickets.push(Ticket {
                id: issue.number.to_string(),
                title: issue.title,
                status: match issue.state.as_str() {
                    "open" => TicketStatus::ToDo,
                    "closed" => TicketStatus::Done,
                    _ => TicketStatus::ToDo,
                },
                provider: ProviderKind::Github,
                url: issue.html_url,
                repos: Vec::new(),
                sprint: issue.milestone.as_ref().map(|m| m.number.to_string()),
                ..Ticket::default()
            });
        }
        Ok(tickets)
    }

    fn get_ticket_detail(&self, id: &str) -> Result<Option<TicketDetail>> {
        let url = self.issue_url(id);
        let issue: GitHubIssue = self
            .client
            .get(&url)
            .header("Authorization", format!("token {}", self.token))
            .send()
            .with_context(|| format!("failed to fetch GitHub issue {id}"))?
            .error_for_status()
            .with_context(|| format!("GitHub API returned error for issue {id}"))?
            .json()
            .context("failed to parse GitHub issue response")?;

        let author = issue.user.map(|u| u.login).unwrap_or_default();
        let description = issue.body.unwrap_or_default();
        let comments = vec![TicketComment {
            author,
            body: description.clone(),
            created_at: issue.created_at.unwrap_or_default(),
        }];

        Ok(Some(TicketDetail {
            ticket: Ticket {
                id: issue.number.to_string(),
                title: issue.title,
                status: match issue.state.as_str() {
                    "open" => TicketStatus::ToDo,
                    "closed" => TicketStatus::Done,
                    _ => TicketStatus::ToDo,
                },
                provider: ProviderKind::Github,
                url: issue.html_url,
                repos: Vec::new(),
                sprint: issue.milestone.as_ref().map(|m| m.number.to_string()),
                ..Ticket::default()
            },
            description,
            comments,
        }))
    }

    fn transition_status(&self, id: &str, status: &str) -> Result<()> {
        // Map HoldPoint status to GitHub issue state: closed/open.
        let state = match status {
            "done" | "closed" => "closed",
            "todo" | "to do" | "in progress" | "in review" | "running" => "open",
            other => bail!(
                "GitHub issue state does not support status '{other}' — use 'done'/'closed' or 'open'"
            ),
        };

        self.client
            .patch(self.issue_url(id))
            .header("Authorization", format!("token {}", self.token))
            .json(&serde_json::json!({ "state": state }))
            .send()
            .with_context(|| format!("failed to transition GitHub issue {id} to {state}"))?
            .error_for_status()
            .with_context(|| {
                format!("GitHub API returned error transitioning issue {id} to {state}")
            })?;
        Ok(())
    }

    fn fetch_sprints(&self) -> Result<Vec<Sprint>> {
        let url = self.milestones_url();
        let milestones: Vec<GitHubMilestone> = self
            .client
            .get(&url)
            .header("Authorization", format!("token {}", self.token))
            .query(&[("state", "all"), ("per_page", "50")])
            .send()
            .with_context(|| format!("failed to fetch GitHub milestones from {url}"))?
            .error_for_status()
            .with_context(|| format!("GitHub API returned error for {url}"))?
            .json()
            .context("failed to parse GitHub milestones response")?;
        Ok(milestones
            .into_iter()
            .map(|m| Sprint {
                id: m.number.to_string(),
                name: m.title,
                state: match m.state.as_deref() {
                    Some("closed") => SprintState::Closed,
                    _ => SprintState::Active,
                },
                start_date: None,
                end_date: m.due_on,
            })
            .collect())
    }

    fn create_ticket(&self, draft: &TicketDraft) -> Result<Ticket> {
        let milestone = draft
            .sprint
            .as_deref()
            .map(|s| s.parse::<i64>())
            .transpose()
            .context("GitHub sprint id must be a milestone number")?;
        let body = Some(draft.description.trim()).filter(|s| !s.is_empty());
        let payload = GitHubCreateIssue {
            title: draft.title.trim(),
            body,
            milestone,
            labels: &draft.components,
        };
        let url = self.issues_url();
        let issue: GitHubIssue = self
            .client
            .post(&url)
            .header("Authorization", format!("token {}", self.token))
            .json(&payload)
            .send()
            .with_context(|| format!("failed to create GitHub issue at {url}"))?
            .error_for_status()
            .with_context(|| format!("GitHub API returned error creating issue at {url}"))?
            .json()
            .context("failed to parse GitHub issue response")?;
        Ok(Ticket {
            id: issue.number.to_string(),
            title: issue.title,
            status: TicketStatus::ToDo,
            provider: ProviderKind::Github,
            url: issue.html_url,
            repos: Vec::new(),
            sprint: draft.sprint.clone(),
            components: draft.components.clone(),
            ..Ticket::default()
        })
    }

    fn create_sprint(&self, draft: &SprintDraft) -> Result<Sprint> {
        let url = self.milestones_url();
        let payload = serde_json::json!({
            "title": draft.name.trim(),
            "state": "open",
            "due_on": draft.end_date,
        });
        let milestone: GitHubMilestone = self
            .client
            .post(&url)
            .header("Authorization", format!("token {}", self.token))
            .json(&payload)
            .send()
            .with_context(|| format!("failed to create GitHub milestone at {url}"))?
            .error_for_status()
            .with_context(|| format!("GitHub API returned error creating milestone at {url}"))?
            .json()
            .context("failed to parse GitHub milestone response")?;
        Ok(Sprint {
            id: milestone.number.to_string(),
            name: milestone.title,
            state: SprintState::Active,
            start_date: None,
            end_date: milestone.due_on,
        })
    }
}

// ===========================================================================
// Jira provider
// ===========================================================================

/// Reads tickets from a Jira instance via the REST API v3.
///
/// Uses the Jira REST API v3. Reads config from environment variables:
/// - `JIRA_BASE_URL` — base URL of your Jira instance (e.g. `https://company.atlassian.net`)
/// - `JIRA_PROJECT_KEY` — project key to query (e.g. `ENG`)
/// - `JIRA_API_TOKEN` — API token (required)
/// - `JIRA_EMAIL` — email for Basic auth (required with API token)
#[derive(Debug, Clone)]
pub struct JiraProvider {
    client: Client,
    base_url: String,
    project_key: String,
    email: String,
    api_token: String,
    /// Jira board id (required for sprint listing). Optional.
    board_id: Option<String>,
}

impl JiraProvider {
    pub fn new() -> Result<Self> {
        let base_url = env::var("JIRA_BASE_URL")
            .context("JIRA_BASE_URL env var is required for JiraProvider")?;
        let project_key = env::var("JIRA_PROJECT_KEY")
            .context("JIRA_PROJECT_KEY env var is required for JiraProvider")?;
        let email =
            env::var("JIRA_EMAIL").context("JIRA_EMAIL env var is required for JiraProvider")?;
        let api_token = env::var("JIRA_API_TOKEN")
            .context("JIRA_API_TOKEN env var is required for JiraProvider")?;
        let board_id = env::var("JIRA_BOARD_ID").ok().filter(|s| !s.is_empty());

        let client = Client::builder()
            .user_agent("holdpoint")
            .build()
            .context("failed to build Jira HTTP client")?;

        Ok(Self {
            client,
            base_url,
            project_key,
            email,
            api_token,
            board_id,
        })
    }

    fn auth_header(&self) -> String {
        format!(
            "Basic {}",
            BASE64_STANDARD.encode(format!("{}:{}", self.email, self.api_token))
        )
    }

    fn search_url(&self) -> String {
        format!("{}/rest/api/3/search", self.base_url)
    }

    fn issue_url(&self, id: &str) -> String {
        format!("{}/rest/api/3/issue/{}", self.base_url, id)
    }

    fn board_sprint_url(&self, board_id: &str) -> String {
        format!("{}/rest/agile/1.0/board/{}/sprint", self.base_url, board_id)
    }
}

#[derive(Deserialize)]
#[allow(dead_code)]
struct JiraSearchResponse {
    issues: Vec<JiraIssue>,
    total: i64,
}

#[derive(Deserialize)]
#[allow(dead_code)]
struct JiraIssue {
    key: String,
    fields: JiraIssueFields,
}

#[derive(Deserialize)]
#[allow(dead_code)]
struct JiraIssueFields {
    summary: String,
    status: JiraStatus,
    description: Option<JiraContent>,
    created: Option<String>,
}

#[derive(Deserialize)]
#[allow(dead_code)]
struct JiraStatus {
    name: String,
}

#[derive(Deserialize)]
#[allow(dead_code)]
struct JiraContent {
    #[serde(default)]
    content: Option<Vec<JiraContentBlock>>,
}

#[derive(Deserialize)]
#[allow(dead_code)]
struct JiraContentBlock {
    #[serde(default)]
    text: Option<String>,
}

impl holdpoint_core::TicketProvider for JiraProvider {
    fn fetch_tickets(&self) -> Result<Vec<Ticket>> {
        let jql = format!("project = {} ORDER BY created DESC", self.project_key);
        let response: JiraSearchResponse = self
            .client
            .get(self.search_url())
            .header(
                "Authorization",
                format!(
                    "Basic {}",
                    BASE64_STANDARD.encode(format!("{}:{}", self.email, self.api_token))
                ),
            )
            .query(&[("jql", jql.as_str()), ("maxResults", "100")])
            .send()
            .with_context(|| format!("failed to search Jira issues at {}", self.search_url()))?
            .error_for_status()
            .with_context(|| format!("Jira API returned error for search {}", self.search_url()))?
            .json()
            .context("failed to parse Jira search response")?;

        let mut tickets = Vec::new();
        for issue in response.issues {
            let id = issue.key.clone();
            let url_value = format!("{}/browse/{}", self.base_url, id);
            tickets.push(Ticket {
                id,
                title: issue.fields.summary,
                status: match issue.fields.status.name.as_str() {
                    "To Do" => TicketStatus::ToDo,
                    "In Progress" => TicketStatus::InProgress,
                    "In Review" => TicketStatus::InReview,
                    "Done" => TicketStatus::Done,
                    "Closed" => TicketStatus::Closed,
                    _ => TicketStatus::ToDo,
                },
                provider: ProviderKind::Jira,
                url: Some(url_value),
                repos: Vec::new(),
                ..Ticket::default()
            });
        }
        Ok(tickets)
    }

    fn get_ticket_detail(&self, id: &str) -> Result<Option<TicketDetail>> {
        let issue: JiraIssue = self
            .client
            .get(self.issue_url(id))
            .header(
                "Authorization",
                format!(
                    "Basic {}",
                    BASE64_STANDARD.encode(format!("{}:{}", self.email, self.api_token))
                ),
            )
            .send()
            .with_context(|| format!("failed to fetch Jira issue {id}"))?
            .error_for_status()
            .with_context(|| format!("Jira API returned error for issue {id}"))?
            .json()
            .context("failed to parse Jira issue response")?;

        let description = issue
            .fields
            .description
            .and_then(|d| d.content)
            .map(|blocks| {
                blocks
                    .into_iter()
                    .filter_map(|b| b.text)
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default();

        let url_value = format!("{}/browse/{}", self.base_url, issue.key);
        let comments = vec![TicketComment {
            author: String::new(),
            body: description.clone(),
            created_at: issue.fields.created.unwrap_or_default(),
        }];

        Ok(Some(TicketDetail {
            ticket: Ticket {
                id: issue.key,
                title: issue.fields.summary,
                status: match issue.fields.status.name.as_str() {
                    "To Do" => TicketStatus::ToDo,
                    "In Progress" => TicketStatus::InProgress,
                    "In Review" => TicketStatus::InReview,
                    "Done" => TicketStatus::Done,
                    "Closed" => TicketStatus::Closed,
                    _ => TicketStatus::ToDo,
                },
                provider: ProviderKind::Jira,
                url: Some(url_value.clone()),
                repos: Vec::new(),
                ..Ticket::default()
            },
            description,
            comments,
        }))
    }

    fn transition_status(&self, id: &str, status: &str) -> Result<()> {
        // Map HoldPoint status to a Jira status name.
        let status_name = match status {
            "done" | "completed" => "Done",
            "closed" => "Closed",
            "in progress" | "in_progress" | "running" => "In Progress",
            "in review" | "in_review" => "In Review",
            "to do" | "todo" | "open" => "To Do",
            other => bail!(
                "Jira status does not support '{other}' — use Jira standard status names (To Do, In Progress, In Review, Done, Closed)"
            ),
        };

        let auth_header = format!(
            "Basic {}",
            BASE64_STANDARD.encode(format!("{}:{}", self.email, self.api_token))
        );
        self.client
            .patch(self.issue_url(id))
            .header("Authorization", auth_header)
            .json(&serde_json::json!({
                "fields": { "status": { "name": status_name } }
            }))
            .send()
            .with_context(|| format!("failed to transition Jira issue {id} to {status_name}"))?
            .error_for_status()
            .with_context(|| {
                format!("Jira API returned error transitioning issue {id} to {status_name}")
            })?;
        Ok(())
    }

    fn fetch_sprints(&self) -> Result<Vec<Sprint>> {
        let board_id = self.board_id.as_deref().context(
            "JIRA_BOARD_ID (or [provider].jira_board_id) is required to list Jira sprints",
        )?;
        let url = self.board_sprint_url(board_id);
        #[derive(Deserialize)]
        struct JiraSprintPage {
            #[serde(default)]
            values: Vec<JiraSprint>,
        }
        #[derive(Deserialize)]
        #[allow(dead_code)]
        struct JiraSprint {
            id: i64,
            name: String,
            #[serde(default)]
            state: Option<String>,
            #[serde(default)]
            start_date: Option<String>,
            #[serde(default)]
            end_date: Option<String>,
        }
        let page: JiraSprintPage = self
            .client
            .get(&url)
            .header("Authorization", self.auth_header())
            .query(&[("maxResults", "50")])
            .send()
            .with_context(|| format!("failed to fetch Jira sprints from {url}"))?
            .error_for_status()
            .with_context(|| format!("Jira API returned error for {url}"))?
            .json()
            .context("failed to parse Jira sprints response")?;
        Ok(page
            .values
            .into_iter()
            .map(|s| Sprint {
                id: s.id.to_string(),
                name: s.name,
                state: match s.state.as_deref() {
                    Some("future") => SprintState::Future,
                    Some("closed") => SprintState::Closed,
                    _ => SprintState::Active,
                },
                start_date: s.start_date,
                end_date: s.end_date,
            })
            .collect())
    }

    fn create_ticket(&self, draft: &TicketDraft) -> Result<Ticket> {
        // Jira ADF (Atlassian Document Format) description.
        let description = serde_json::json!({
            "type": "doc",
            "version": 1,
            "content": [{
                "type": "paragraph",
                "content": [{
                    "type": "text",
                    "text": draft.description.trim(),
                }],
            }],
        });
        let payload = serde_json::json!({
            "fields": {
                "project": { "key": self.project_key },
                "summary": draft.title.trim(),
                "issuetype": { "name": "Task" },
                "description": description,
            }
        });
        let url = format!("{}/rest/api/3/issue", self.base_url);
        #[derive(Deserialize)]
        struct JiraCreateResponse {
            key: String,
        }
        let created: JiraCreateResponse = self
            .client
            .post(&url)
            .header("Authorization", self.auth_header())
            .json(&payload)
            .send()
            .with_context(|| format!("failed to create Jira issue at {url}"))?
            .error_for_status()
            .with_context(|| format!("Jira API returned error creating issue at {url}"))?
            .json()
            .context("failed to parse Jira issue response")?;
        Ok(Ticket {
            id: created.key.clone(),
            title: draft.title.trim().to_string(),
            status: TicketStatus::ToDo,
            provider: ProviderKind::Jira,
            url: Some(format!("{}/browse/{}", self.base_url, created.key)),
            repos: Vec::new(),
            ..Ticket::default()
        })
    }

    fn create_sprint(&self, draft: &SprintDraft) -> Result<Sprint> {
        let url = format!("{}/rest/agile/1.0/sprint", self.base_url);
        let mut payload = serde_json::json!({ "name": draft.name.trim() });
        if let Some(d) = &draft.start_date {
            payload["startDate"] = serde_json::json!(d);
        }
        if let Some(d) = &draft.end_date {
            payload["endDate"] = serde_json::json!(d);
        }
        if let Some(b) = &self.board_id {
            if let Ok(n) = b.parse::<i64>() {
                payload["originBoardId"] = serde_json::json!(n);
            }
        }
        #[derive(Deserialize)]
        #[allow(dead_code)]
        struct JiraSprintCreated {
            id: i64,
            name: String,
            #[serde(default)]
            state: Option<String>,
            #[serde(default)]
            start_date: Option<String>,
            #[serde(default)]
            end_date: Option<String>,
        }
        let created: JiraSprintCreated = self
            .client
            .post(&url)
            .header("Authorization", self.auth_header())
            .json(&payload)
            .send()
            .with_context(|| format!("failed to create Jira sprint at {url}"))?
            .error_for_status()
            .with_context(|| format!("Jira API returned error creating sprint at {url}"))?
            .json()
            .context("failed to parse Jira sprint response")?;
        Ok(Sprint {
            id: created.id.to_string(),
            name: created.name,
            state: match created.state.as_deref() {
                Some("future") => SprintState::Future,
                Some("closed") => SprintState::Closed,
                _ => SprintState::Active,
            },
            start_date: created.start_date,
            end_date: created.end_date,
        })
    }
}

// ===========================================================================
// Linear provider
// ===========================================================================

/// Reads tickets from Linear via the GraphQL API.
///
/// Uses Linear's GraphQL API. Reads config from environment variables:
/// - `LINEAR_API_TOKEN` — Linear API token (required)
#[derive(Debug, Clone)]
pub struct LinearProvider {
    client: Client,
    api_url: String,
    token: String,
}

impl LinearProvider {
    pub fn new() -> Result<Self> {
        let token = env::var("LINEAR_API_TOKEN")
            .context("LINEAR_API_TOKEN env var is required for LinearProvider")?;
        let api_url = env::var("LINEAR_API_URL")
            .unwrap_or_else(|_| "https://api.linear.app/graphql".to_string());

        let client = Client::builder()
            .user_agent("holdpoint")
            .build()
            .context("failed to build Linear HTTP client")?;

        Ok(Self {
            client,
            api_url,
            token,
        })
    }

    /// Resolve the first team's id (Linear requires a teamId on creation).
    fn first_team_id(&self) -> Result<String> {
        let teams_query = r#"
            query {
                teams(first: 1) { nodes { id name } }
            }
        "#;
        #[derive(Deserialize)]
        struct LinearTeamsData {
            teams: LinearTeamConnection,
        }
        #[derive(Deserialize)]
        struct LinearTeamConnection {
            nodes: Vec<LinearTeamRef>,
        }
        #[derive(Deserialize)]
        #[allow(dead_code)]
        struct LinearTeamRef {
            id: String,
            name: String,
        }
        let response: LinearGraphQLResponse<LinearTeamsData> = self
            .client
            .post(&self.api_url)
            .header("Authorization", format!("Bearer {}", self.token))
            .json(&LinearGraphQLRequest {
                query: teams_query.to_string(),
            })
            .send()
            .context("failed to query Linear teams")?
            .error_for_status()
            .context("Linear GraphQL returned HTTP error")?
            .json()
            .context("failed to parse Linear GraphQL response")?;
        if let Some(errors) = response.errors {
            bail!(
                "Linear GraphQL errors: {}",
                errors
                    .iter()
                    .map(|e| e.message.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        response
            .data
            .and_then(|d| d.teams.nodes.into_iter().next())
            .map(|t| t.id)
            .context("no Linear team found")
    }
}

// GraphQL request/response types
#[derive(Serialize)]
#[allow(dead_code)]
struct LinearGraphQLRequest {
    query: String,
}

#[derive(Deserialize)]
#[allow(dead_code)]
struct LinearGraphQLResponse<T> {
    data: Option<T>,
    errors: Option<Vec<LinearGraphQLError>>,
}

#[derive(Deserialize)]
#[allow(dead_code)]
struct LinearGraphQLError {
    message: String,
}

#[derive(Deserialize)]
#[allow(dead_code)]
struct LinearIssuesData {
    issues: LinearIssueConnection,
}

#[derive(Deserialize)]
#[allow(dead_code)]
struct LinearIssueConnection {
    nodes: Vec<LinearIssue>,
}

#[derive(Deserialize)]
#[allow(dead_code)]
struct LinearIssue {
    id: String,
    identifier: String,
    title: String,
    state: LinearState,
    url: String,
    #[serde(rename = "createdAt")]
    created_at: Option<String>,
    description: Option<String>,
    cycle: Option<LinearCycleRef>,
}

#[derive(Deserialize, Debug, Clone)]
#[allow(dead_code)]
struct LinearCycleRef {
    id: String,
    name: Option<String>,
}

#[derive(Deserialize)]
#[allow(dead_code)]
struct LinearState {
    name: String,
    #[serde(default, rename = "type")]
    type_: Option<String>,
}

impl holdpoint_core::TicketProvider for LinearProvider {
    fn fetch_tickets(&self) -> Result<Vec<Ticket>> {
        let query = r#"
            query {
                issues(first: 100, orderBy: createdAt) {
                    nodes {
                        id
                        identifier
                        title
                        state { name type }
                        url
                        createdAt
                        description
                        cycle { id }
                    }
                }
            }
        "#;

        let response: LinearGraphQLResponse<LinearIssuesData> = self
            .client
            .post(&self.api_url)
            .header("Authorization", format!("Bearer {}", self.token))
            .json(&LinearGraphQLRequest {
                query: query.to_string(),
            })
            .send()
            .with_context(|| format!("failed to query Linear GraphQL at {}", self.api_url))?
            .error_for_status()
            .context("Linear GraphQL returned HTTP error")?
            .json()
            .context("failed to parse Linear GraphQL response")?;

        if let Some(errors) = response.errors {
            bail!(
                "Linear GraphQL errors: {}",
                errors
                    .iter()
                    .map(|e| e.message.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }

        let data = response.data.context("Linear GraphQL returned no data")?;
        let mut tickets = Vec::new();
        for issue in data.issues.nodes {
            tickets.push(Ticket {
                id: issue.identifier,
                title: issue.title,
                status: match issue.state.type_.as_deref() {
                    Some("started") => TicketStatus::InProgress,
                    Some("completed") => TicketStatus::Done,
                    Some("canceled") => TicketStatus::Closed,
                    _ => TicketStatus::ToDo,
                },
                provider: ProviderKind::Linear,
                url: Some(issue.url),
                repos: Vec::new(),
                sprint: issue.cycle.map(|c| c.id),
                ..Ticket::default()
            });
        }
        Ok(tickets)
    }

    fn get_ticket_detail(&self, id: &str) -> Result<Option<TicketDetail>> {
        let query = format!(
            r#"{{
                issue(idOrKey: "{id}") {{
                    id
                    identifier
                    title
                    state {{ name type }}
                    url
                    createdAt
                    description
                    cycle {{ id }}
                }}
            }}"#
        );

        let response: LinearGraphQLResponse<LinearIssue> = self
            .client
            .post(&self.api_url)
            .header("Authorization", format!("Bearer {}", self.token))
            .json(&LinearGraphQLRequest { query })
            .send()
            .with_context(|| format!("failed to query Linear GraphQL at {}", self.api_url))?
            .error_for_status()
            .context("Linear GraphQL returned HTTP error")?
            .json()
            .context("failed to parse Linear GraphQL response")?;

        if let Some(errors) = response.errors {
            bail!(
                "Linear GraphQL errors: {}",
                errors
                    .iter()
                    .map(|e| e.message.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }

        let issue = match response.data {
            Some(issue) => issue,
            None => return Ok(None),
        };

        let description = issue.description.unwrap_or_default();
        let comments = vec![TicketComment {
            author: String::new(),
            body: description.clone(),
            created_at: issue.created_at.unwrap_or_default(),
        }];

        Ok(Some(TicketDetail {
            ticket: Ticket {
                id: issue.identifier,
                title: issue.title,
                status: match issue.state.type_.as_deref() {
                    Some("started") => TicketStatus::InProgress,
                    Some("completed") => TicketStatus::Done,
                    Some("canceled") => TicketStatus::Closed,
                    _ => TicketStatus::ToDo,
                },
                provider: ProviderKind::Linear,
                url: Some(issue.url),
                repos: Vec::new(),
                sprint: issue.cycle.map(|c| c.id),
                ..Ticket::default()
            },
            description,
            comments,
        }))
    }

    fn transition_status(&self, id: &str, status: &str) -> Result<()> {
        // Map HoldPoint status to Linear state type/name.
        let target_state_type = match status {
            "done" | "completed" => "completed",
            "closed" | "canceled" => "canceled",
            "in progress" | "in_progress" | "running" | "started" => "started",
            "to do" | "todo" | "open" | "backlog" => "unstarted",
            other => bail!(
                "Linear status does not support '{other}' — use: done/completed, closed/canceled, in progress/started, to do/backlog"
            ),
        };

        // Step 1: Get the issue's internal ID and its project ID.
        let query_issue = format!(
            r#"{{
                issue(idOrKey: "{id}") {{
                    id
                    project {{ id }}
                    state {{ id name type }}
                }}
            }}"#
        );

        #[derive(Deserialize)]
        #[allow(dead_code)]
        struct IssueWithProject {
            id: String,
            project: LinearProject,
            state: LinearState,
        }

        #[derive(Deserialize)]
        #[allow(dead_code)]
        struct LinearProject {
            id: String,
        }

        let issue_response: LinearGraphQLResponse<IssueWithProject> = self
            .client
            .post(&self.api_url)
            .header("Authorization", format!("Bearer {}", self.token))
            .json(&LinearGraphQLRequest { query: query_issue })
            .send()
            .with_context(|| format!("failed to fetch Linear issue {id}"))?
            .error_for_status()
            .context("Linear GraphQL returned HTTP error")?
            .json()
            .context("failed to parse Linear GraphQL response")?;

        if let Some(errors) = issue_response.errors {
            bail!(
                "Linear GraphQL errors: {}",
                errors
                    .iter()
                    .map(|e| e.message.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }

        let issue = issue_response.data.context("Linear issue not found")?;
        let issue_internal_id = issue.id;

        // Step 2: Query the project's workflow states to find the target state ID.
        let query_states = format!(
            r#"{{
                project(id: "{}") {{
                    workflowStates {{
                        nodes {{ id name type }}
                    }}
                }}
            }}"#,
            issue.project.id
        );

        #[derive(Deserialize)]
        #[allow(dead_code)]
        struct WorkflowStatesData {
            project: LinearWorkflowStates,
        }

        #[derive(Deserialize)]
        #[allow(dead_code)]
        struct LinearWorkflowStates {
            #[serde(rename = "workflowStates")]
            workflow_states: LinearStatesConnection,
        }

        #[derive(Deserialize)]
        #[allow(dead_code)]
        struct LinearStatesConnection {
            nodes: Vec<LinearWorkflowState>,
        }

        #[derive(Deserialize)]
        #[allow(dead_code)]
        struct LinearWorkflowState {
            id: String,
            name: String,
            type_: String,
        }

        let states_response: LinearGraphQLResponse<WorkflowStatesData> = self
            .client
            .post(&self.api_url)
            .header("Authorization", format!("Bearer {}", self.token))
            .json(&LinearGraphQLRequest {
                query: query_states,
            })
            .send()
            .context("failed to query Linear workflow states")?
            .error_for_status()
            .context("Linear GraphQL returned HTTP error")?
            .json()
            .context("failed to parse Linear GraphQL response")?;

        if let Some(errors) = states_response.errors {
            bail!(
                "Linear GraphQL errors: {}",
                errors
                    .iter()
                    .map(|e| e.message.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }

        let project = states_response.data.context("Linear project not found")?;
        let target_state_id = project
            .project
            .workflow_states
            .nodes
            .iter()
            .find(|s| s.type_ == target_state_type)
            .map(|s| s.id.clone())
            .ok_or_else(|| {
                anyhow::anyhow!("No Linear workflow state found for type '{target_state_type}'")
            })?;

        // Step 3: Update the issue state via issueUpdate mutation.
        let mutation = format!(
            r#"{{
                issueUpdate(id: "{}", input: {{ stateId: "{}" }}) {{
                    issue {{ id identifier state {{ name type }} }}
                }}
            }}"#,
            issue_internal_id, target_state_id
        );

        #[derive(Deserialize)]
        #[allow(dead_code)]
        struct UpdateIssueData {
            #[serde(rename = "issueUpdate")]
            _issue_update: UpdatedIssue,
        }

        #[derive(Deserialize)]
        #[allow(dead_code)]
        struct UpdatedIssue {
            issue: UpdatedIssueInner,
        }

        #[derive(Deserialize)]
        #[allow(dead_code)]
        struct UpdatedIssueInner {
            id: String,
            identifier: String,
            state: LinearState,
        }

        let update_response: LinearGraphQLResponse<UpdateIssueData> = self
            .client
            .post(&self.api_url)
            .header("Authorization", format!("Bearer {}", self.token))
            .json(&LinearGraphQLRequest { query: mutation })
            .send()
            .with_context(|| format!("failed to update Linear issue {id} state"))?
            .error_for_status()
            .context("Linear GraphQL returned HTTP error")?
            .json()
            .context("failed to parse Linear GraphQL response")?;

        if let Some(errors) = update_response.errors {
            bail!(
                "Linear GraphQL errors: {}",
                errors
                    .iter()
                    .map(|e| e.message.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }

        Ok(())
    }

    fn fetch_sprints(&self) -> Result<Vec<Sprint>> {
        let query = r#"
            query {
                cycles(first: 25, orderBy: -startsAt) {
                    nodes {
                        id
                        name
                        startsAt
                        endsAt
                        completedAt
                    }
                }
            }
        "#;
        #[derive(Deserialize)]
        struct LinearCyclesData {
            cycles: LinearCycleConnection,
        }
        #[derive(Deserialize)]
        struct LinearCycleConnection {
            nodes: Vec<LinearCycle>,
        }
        #[derive(Deserialize)]
        #[allow(dead_code)]
        struct LinearCycle {
            id: String,
            name: String,
            #[serde(default, rename = "startsAt")]
            starts_at: Option<String>,
            #[serde(default, rename = "endsAt")]
            ends_at: Option<String>,
            #[serde(default, rename = "completedAt")]
            completed_at: Option<String>,
        }
        let response: LinearGraphQLResponse<LinearCyclesData> = self
            .client
            .post(&self.api_url)
            .header("Authorization", format!("Bearer {}", self.token))
            .json(&LinearGraphQLRequest {
                query: query.to_string(),
            })
            .send()
            .with_context(|| format!("failed to query Linear cycles at {}", self.api_url))?
            .error_for_status()
            .context("Linear GraphQL returned HTTP error")?
            .json()
            .context("failed to parse Linear GraphQL response")?;
        if let Some(errors) = response.errors {
            bail!(
                "Linear GraphQL errors: {}",
                errors
                    .iter()
                    .map(|e| e.message.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        let data = response.data.context("Linear GraphQL returned no data")?;
        let now = Utc::now();
        Ok(data
            .cycles
            .nodes
            .into_iter()
            .map(|c| {
                let state = if c.completed_at.is_some() {
                    SprintState::Closed
                } else if c
                    .starts_at
                    .as_deref()
                    .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                    .map(|s| s.with_timezone(&Utc) > now)
                    .unwrap_or(false)
                {
                    SprintState::Future
                } else {
                    SprintState::Active
                };
                Sprint {
                    id: c.id,
                    name: c.name,
                    state,
                    start_date: c.starts_at,
                    end_date: c.ends_at,
                }
            })
            .collect())
    }

    fn create_ticket(&self, draft: &TicketDraft) -> Result<Ticket> {
        let team_id = self.first_team_id()?;

        // Map t-shirt sizing onto Linear's 0-8 estimate scale.
        let estimate = draft
            .sizing
            .as_deref()
            .map(|s| match s.to_uppercase().as_str() {
                "XS" | "0" => 0,
                "S" | "1" => 1,
                "M" | "2" => 2,
                "L" | "3" => 3,
                _ => 4,
            });
        let mut input = serde_json::json!({
            "teamId": team_id,
            "title": draft.title.trim(),
        });
        if !draft.description.trim().is_empty() {
            input["description"] = serde_json::json!(draft.description.trim());
        }
        if let Some(cycle) = draft.sprint.as_deref() {
            input["cycleId"] = serde_json::json!(cycle);
        }
        if let Some(e) = estimate {
            input["estimate"] = serde_json::json!(e);
        }
        let mutation = format!(
            r#"{{
                issueCreate(input: {}) {{
                    success
                    issue {{ id identifier title url state {{ name type }} }}
                }}
            }}"#,
            serde_json::to_string(&input).context("failed to serialize issue input")?
        );
        #[derive(Deserialize)]
        struct LinearCreateData {
            #[serde(rename = "issueCreate")]
            issue_create: LinearCreatePayload,
        }
        #[derive(Deserialize)]
        struct LinearCreatePayload {
            #[serde(rename = "success")]
            _success: bool,
            issue: Option<LinearIssue>,
        }
        let response: LinearGraphQLResponse<LinearCreateData> = self
            .client
            .post(&self.api_url)
            .header("Authorization", format!("Bearer {}", self.token))
            .json(&LinearGraphQLRequest { query: mutation })
            .send()
            .context("failed to create Linear issue")?
            .error_for_status()
            .context("Linear GraphQL returned HTTP error")?
            .json()
            .context("failed to parse Linear GraphQL response")?;
        if let Some(errors) = response.errors {
            bail!(
                "Linear GraphQL errors: {}",
                errors
                    .iter()
                    .map(|e| e.message.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        let created = response
            .data
            .and_then(|d| d.issue_create.issue)
            .context("Linear issueCreate did not return an issue")?;
        Ok(Ticket {
            id: created.identifier,
            title: created.title,
            status: match created.state.type_.as_deref() {
                Some("started") => TicketStatus::InProgress,
                Some("completed") => TicketStatus::Done,
                Some("canceled") => TicketStatus::Closed,
                _ => TicketStatus::ToDo,
            },
            provider: ProviderKind::Linear,
            url: Some(created.url),
            repos: Vec::new(),
            sprint: draft.sprint.clone(),
            sizing: draft.sizing.clone(),
            ..Ticket::default()
        })
    }

    fn create_sprint(&self, draft: &SprintDraft) -> Result<Sprint> {
        let team_id = self.first_team_id()?;
        let mut input = serde_json::json!({
            "teamId": team_id,
            "name": draft.name.trim(),
        });
        if let Some(d) = &draft.start_date {
            input["startsAt"] = serde_json::json!(d);
        }
        if let Some(d) = &draft.end_date {
            input["endsAt"] = serde_json::json!(d);
        }
        let mutation = format!(
            r#"{{
                cycleCreate(input: {}) {{
                    success
                    cycle {{ id name startsAt endsAt }}
                }}
            }}"#,
            serde_json::to_string(&input).context("failed to serialize cycle input")?
        );
        #[derive(Deserialize)]
        struct LinearCycleCreateData {
            #[serde(rename = "cycleCreate")]
            cycle_create: LinearCycleCreatePayload,
        }
        #[derive(Deserialize)]
        struct LinearCycleCreatePayload {
            #[serde(rename = "success")]
            _success: bool,
            cycle: Option<LinearCreatedCycle>,
        }
        #[derive(Deserialize)]
        #[allow(dead_code)]
        struct LinearCreatedCycle {
            id: String,
            name: String,
            #[serde(default, rename = "startsAt")]
            starts_at: Option<String>,
            #[serde(default, rename = "endsAt")]
            ends_at: Option<String>,
        }
        let response: LinearGraphQLResponse<LinearCycleCreateData> = self
            .client
            .post(&self.api_url)
            .header("Authorization", format!("Bearer {}", self.token))
            .json(&LinearGraphQLRequest { query: mutation })
            .send()
            .context("failed to create Linear cycle")?
            .error_for_status()
            .context("Linear GraphQL returned HTTP error")?
            .json()
            .context("failed to parse Linear GraphQL response")?;
        if let Some(errors) = response.errors {
            bail!(
                "Linear GraphQL errors: {}",
                errors
                    .iter()
                    .map(|e| e.message.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        let cycle = response
            .data
            .and_then(|d| d.cycle_create.cycle)
            .context("Linear cycleCreate did not return a cycle")?;
        Ok(Sprint {
            id: cycle.id,
            name: cycle.name,
            state: SprintState::Future,
            start_date: cycle.starts_at,
            end_date: cycle.ends_at,
        })
    }
}

// ===========================================================================
// Shortcut (formerly Clubhouse) provider
// ===========================================================================

/// Reads tickets from Shortcut via its REST API v3.
///
/// Env:
/// - `SHORTCUT_API_TOKEN` — API token (required)
/// - `SHORTCUT_API_URL` — optional base URL (default https://api.app.shortcut.com/api/v3)
#[derive(Debug, Clone)]
pub struct ShortcutProvider {
    client: Client,
    base_url: String,
    token: String,
}

impl ShortcutProvider {
    pub fn new() -> Result<Self> {
        let token = env::var("SHORTCUT_API_TOKEN")
            .context("SHORTCUT_API_TOKEN env var is required for ShortcutProvider")?;
        let base_url = env::var("SHORTCUT_API_URL")
            .unwrap_or_else(|_| "https://api.app.shortcut.com/api/v3".to_string());
        let client = Client::builder()
            .user_agent("holdpoint")
            .build()
            .context("failed to build Shortcut HTTP client")?;
        Ok(Self {
            client,
            base_url,
            token,
        })
    }

    fn stories_url(&self) -> String {
        format!("{}/stories", self.base_url)
    }

    fn story_url(&self, id: &str) -> String {
        format!("{}/stories/{}", self.base_url, id)
    }

    fn groups_url(&self) -> String {
        format!("{}/groups", self.base_url)
    }

    fn iterations_url(&self, group_id: &str) -> String {
        format!("{}/groups/{}/iterations", self.base_url, group_id)
    }

    /// Resolve the group whose iterations we list: env override > first group.
    fn resolve_group_id(&self) -> Result<String> {
        if let Ok(id) = env::var("SHORTCUT_GROUP_ID") {
            if !id.is_empty() {
                return Ok(id);
            }
        }
        let groups: Vec<ShortcutGroup> = self
            .client
            .get(self.groups_url())
            .header("Shortcut-Token", &self.token)
            .send()
            .context("failed to fetch Shortcut groups")?
            .error_for_status()
            .context("Shortcut API returned error for groups")?
            .json()
            .context("failed to parse Shortcut groups response")?;
        groups
            .into_iter()
            .next()
            .map(|g| g.id)
            .context("no Shortcut group found — set SHORTCUT_GROUP_ID")
    }
}

#[allow(dead_code)]
#[derive(Deserialize)]
struct ShortcutStory {
    id: i64,
    name: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    completed: Option<bool>,
    #[serde(default)]
    app_url: Option<String>,
    #[serde(default)]
    created_at: Option<String>,
    #[serde(default)]
    iteration_id: Option<String>,
}

/// Shortcut iteration — HoldPoint's sprint equivalent.
#[allow(dead_code)]
#[derive(Deserialize)]
struct ShortcutIteration {
    id: String,
    name: String,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    start_date: Option<String>,
    #[serde(default)]
    end_date: Option<String>,
}

/// Shortcut group (used to resolve which group's iterations to list).
#[allow(dead_code)]
#[derive(Deserialize)]
struct ShortcutGroup {
    id: String,
    #[serde(default)]
    name: Option<String>,
}

fn shortcut_status(completed: Option<bool>) -> TicketStatus {
    if completed.unwrap_or(false) {
        TicketStatus::Done
    } else {
        TicketStatus::ToDo
    }
}

impl holdpoint_core::TicketProvider for ShortcutProvider {
    fn fetch_tickets(&self) -> Result<Vec<Ticket>> {
        let url = self.stories_url();
        let stories: Vec<ShortcutStory> = self
            .client
            .get(&url)
            .header("Shortcut-Token", &self.token)
            .send()
            .with_context(|| format!("failed to fetch Shortcut stories from {url}"))?
            .error_for_status()
            .with_context(|| format!("Shortcut API returned error for {url}"))?
            .json()
            .context("failed to parse Shortcut stories response")?;
        Ok(stories
            .into_iter()
            .map(|s| Ticket {
                id: s.id.to_string(),
                title: s.name,
                status: shortcut_status(s.completed),
                provider: ProviderKind::Shortcut,
                url: s.app_url,
                repos: Vec::new(),
                sprint: s.iteration_id,
                ..Ticket::default()
            })
            .collect())
    }

    fn get_ticket_detail(&self, id: &str) -> Result<Option<TicketDetail>> {
        let url = self.story_url(id);
        let story: ShortcutStory = self
            .client
            .get(&url)
            .header("Shortcut-Token", &self.token)
            .send()
            .with_context(|| format!("failed to fetch Shortcut story {id}"))?
            .error_for_status()
            .with_context(|| format!("Shortcut API returned error for story {id}"))?
            .json()
            .context("failed to parse Shortcut story response")?;
        let description = story.description.unwrap_or_default();
        Ok(Some(TicketDetail {
            ticket: Ticket {
                id: story.id.to_string(),
                title: story.name,
                status: shortcut_status(story.completed),
                provider: ProviderKind::Shortcut,
                url: story.app_url,
                repos: Vec::new(),
                sprint: story.iteration_id,
                ..Ticket::default()
            },
            description: description.clone(),
            comments: vec![TicketComment {
                author: String::new(),
                body: description,
                created_at: story.created_at.unwrap_or_default(),
            }],
        }))
    }

    fn transition_status(&self, _id: &str, _status: &str) -> Result<()> {
        bail!("transition_status is not yet supported by ShortcutProvider")
    }

    fn fetch_sprints(&self) -> Result<Vec<Sprint>> {
        let group_id = self.resolve_group_id()?;
        let url = self.iterations_url(&group_id);
        let iterations: Vec<ShortcutIteration> = self
            .client
            .get(&url)
            .header("Shortcut-Token", &self.token)
            .send()
            .with_context(|| format!("failed to fetch Shortcut iterations from {url}"))?
            .error_for_status()
            .with_context(|| format!("Shortcut API returned error for {url}"))?
            .json()
            .context("failed to parse Shortcut iterations response")?;
        Ok(iterations
            .into_iter()
            .map(|i| Sprint {
                id: i.id,
                name: i.name,
                state: match i.status.as_deref() {
                    Some("done") => SprintState::Closed,
                    Some("started") | Some("in_progress") => SprintState::Active,
                    _ => SprintState::Future,
                },
                start_date: i.start_date,
                end_date: i.end_date,
            })
            .collect())
    }

    fn create_ticket(&self, draft: &TicketDraft) -> Result<Ticket> {
        let payload = serde_json::json!({
            "name": draft.title.trim(),
            "description": draft.description.trim(),
            "iteration_id": draft.sprint,
        });
        let url = self.stories_url();
        let story: ShortcutStory = self
            .client
            .post(&url)
            .header("Shortcut-Token", &self.token)
            .json(&payload)
            .send()
            .with_context(|| format!("failed to create Shortcut story at {url}"))?
            .error_for_status()
            .with_context(|| format!("Shortcut API returned error creating story at {url}"))?
            .json()
            .context("failed to parse Shortcut story response")?;
        Ok(Ticket {
            id: story.id.to_string(),
            title: story.name,
            status: shortcut_status(story.completed),
            provider: ProviderKind::Shortcut,
            url: story.app_url,
            repos: Vec::new(),
            sprint: draft.sprint.clone(),
            ..Ticket::default()
        })
    }

    fn create_sprint(&self, draft: &SprintDraft) -> Result<Sprint> {
        let group_id = self.resolve_group_id()?;
        let url = self.iterations_url(&group_id);
        let payload = serde_json::json!({
            "name": draft.name.trim(),
            "start_date": draft.start_date,
            "end_date": draft.end_date,
        });
        let iteration: ShortcutIteration = self
            .client
            .post(&url)
            .header("Shortcut-Token", &self.token)
            .json(&payload)
            .send()
            .with_context(|| format!("failed to create Shortcut iteration at {url}"))?
            .error_for_status()
            .with_context(|| format!("Shortcut API returned error creating iteration at {url}"))?
            .json()
            .context("failed to parse Shortcut iteration response")?;
        Ok(Sprint {
            id: iteration.id,
            name: iteration.name,
            state: match iteration.status.as_deref() {
                Some("done") => SprintState::Closed,
                Some("started") | Some("in_progress") => SprintState::Active,
                _ => SprintState::Future,
            },
            start_date: iteration.start_date,
            end_date: iteration.end_date,
        })
    }
}

// ---------------------------------------------------------------------------
// Provider factory
// ---------------------------------------------------------------------------

/// Create a configured provider from the repo root's `.holdpoint.toml`.
///
/// Reads the `[provider]` section and returns the appropriate provider
/// instance (or a default LocalMarkdownProvider when unconfigured).
pub fn create_provider(
    repo_root: &std::path::Path,
) -> Result<Box<dyn holdpoint_core::TicketProvider>> {
    // Resolve the tickets dir: env override > config [provider].tickets_dir > repo_root.
    let config_path = repo_root.join(".holdpoint.toml");
    let mut tickets_dir = env::var("HOLDPOINT_TICKETS_DIR").ok();

    if !config_path.exists() {
        let dir = tickets_dir.unwrap_or_else(|| repo_root.display().to_string());
        return Ok(Box::new(LocalMarkdownProvider::new(dir)));
    }

    let raw = std::fs::read_to_string(&config_path).context("failed reading .holdpoint.toml")?;
    let v: toml::Value = raw.parse().context("invalid TOML in .holdpoint.toml")?;

    if tickets_dir.is_none() {
        tickets_dir = v
            .get("provider")
            .and_then(|p| p.get("tickets_dir"))
            .and_then(|s| s.as_str())
            .map(|s| s.to_string());
    }
    let local_dir = match tickets_dir {
        Some(dir) if std::path::Path::new(&dir).is_absolute() => dir,
        Some(dir) => repo_root.join(dir).display().to_string(),
        None => repo_root.display().to_string(),
    };

    let provider_type = v
        .get("provider")
        .and_then(|p| p.get("type"))
        .and_then(|t| t.as_str())
        .unwrap_or("local")
        .to_string();

    match provider_type.as_str() {
        "github" => {
            let owner = v
                .get("provider")
                .and_then(|p| p.get("github_owner"))
                .and_then(|s| s.as_str())
                .unwrap_or("your-org")
                .to_string();
            let repo = v
                .get("provider")
                .and_then(|p| p.get("github_repo"))
                .and_then(|s| s.as_str())
                .unwrap_or("your-repo")
                .to_string();
            env::set_var("GITHUB_OWNER", &owner);
            env::set_var("GITHUB_REPO", &repo);
            Ok(Box::new(GitHubIssuesProvider::new()?))
        }
        "jira" => {
            let get_cfg = |key: &str| {
                v.get("provider")
                    .and_then(|p| p.get(key))
                    .and_then(|s| s.as_str())
                    .map(|s| s.to_string())
            };
            if let Some(base_url) = get_cfg("jira_base_url") {
                env::set_var("JIRA_BASE_URL", base_url);
            }
            if let Some(project_key) = get_cfg("jira_project_key") {
                env::set_var("JIRA_PROJECT_KEY", project_key);
            }
            if let Some(board_id) = get_cfg("jira_board_id") {
                env::set_var("JIRA_BOARD_ID", board_id);
            }
            Ok(Box::new(JiraProvider::new()?))
        }
        "linear" => Ok(Box::new(LinearProvider::new()?)),
        "shortcut" => Ok(Box::new(ShortcutProvider::new()?)),
        _ => Ok(Box::new(LocalMarkdownProvider::new(local_dir))),
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use holdpoint_core::TicketProvider;

    fn tmp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("holdpoint-test-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn parses_local_ticket_metadata() {
        let content = "# Fix auth\n\nsprint: current\nsizing: M\ncomponents: auth, api\nagent: codex\nrepos: a, b\n\nBody text.";
        let t = local_ticket_from_content("LOCAL-001", content, "Fix auth".to_string());
        assert_eq!(t.sprint.as_deref(), Some("current"));
        assert_eq!(t.sizing.as_deref(), Some("M"));
        assert_eq!(t.components, vec!["auth", "api"]);
        assert_eq!(t.agent.as_deref(), Some("codex"));
        assert_eq!(t.repos, vec!["a", "b"]);
    }

    #[test]
    fn parses_local_sprints_file() {
        let content = "# Sprints\n\n## Sprint 24 · Auth rework\nstart: 2026-12-15\nend: 2026-12-29\n\n## Next up\nstate: future\n\n## Old\nstate: closed\nid: sprint-old\n";
        let sprints = parse_local_sprints(content);
        assert_eq!(sprints.len(), 3);
        assert_eq!(sprints[0].name, "Sprint 24 · Auth rework");
        assert_eq!(sprints[0].state, SprintState::Active);
        assert_eq!(sprints[0].start_date.as_deref(), Some("2026-12-15"));
        assert_eq!(sprints[1].state, SprintState::Future);
        assert_eq!(sprints[2].state, SprintState::Closed);
        assert_eq!(sprints[2].id, "sprint-old");
    }

    #[test]
    fn local_sprints_default_when_undefined() {
        let dir = tmp_dir("sprints-default");
        let provider = LocalMarkdownProvider::new(&dir);
        let sprints = provider.fetch_sprints().unwrap();
        assert_eq!(sprints.len(), 1);
        assert!(sprints[0].is_active());
        assert_eq!(sprints[0].id, "current");
    }

    #[test]
    fn creates_local_ticket_with_full_metadata() {
        let dir = tmp_dir("create");
        let draft = TicketDraft {
            title: "Add retry on 429".to_string(),
            description: "Retry with backoff.".to_string(),
            sprint: Some("current".to_string()),
            sizing: Some("M".to_string()),
            components: vec!["api".to_string()],
            repos: vec![".".to_string()],
            agent: Some("claude".to_string()),
        };
        let ticket = create_local_ticket(&dir, &draft).unwrap();
        assert_eq!(ticket.id, "LOCAL-001");
        let raw = std::fs::read_to_string(dir.join("LOCAL-001.md")).unwrap();
        assert!(raw.contains("sprint: current"));
        assert!(raw.contains("sizing: M"));
        assert!(raw.contains("components: api"));
        assert!(raw.contains("agent: claude"));
        assert!(raw.contains("repos: ."));

        // And it round-trips through the provider.
        let provider = LocalMarkdownProvider::new(&dir);
        let tickets = provider.fetch_tickets().unwrap();
        assert_eq!(tickets.len(), 1);
        assert_eq!(tickets[0].agent.as_deref(), Some("claude"));
        assert_eq!(tickets[0].sprint.as_deref(), Some("current"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn set_local_ticket_field_inserts_and_replaces() {
        let dir = tmp_dir("set-field");
        let draft = TicketDraft {
            title: "Some work".to_string(),
            description: "Body".to_string(),
            sprint: None,
            sizing: None,
            components: vec![],
            repos: vec![],
            agent: None,
        };
        create_local_ticket(&dir, &draft).unwrap();
        // Insert a new key after the title.
        set_local_ticket_field(&dir, "LOCAL-001", "agent", Some("codex")).unwrap();
        let raw = std::fs::read_to_string(dir.join("LOCAL-001.md")).unwrap();
        assert!(raw.contains("agent: codex"));
        assert!(raw.contains("# Some work"));
        // Replace it.
        set_local_ticket_field(&dir, "LOCAL-001", "agent", Some("claude")).unwrap();
        let raw = std::fs::read_to_string(dir.join("LOCAL-001.md")).unwrap();
        assert_eq!(raw.matches("agent:").count(), 1);
        assert!(raw.contains("agent: claude"));
        // Remove it.
        set_local_ticket_field(&dir, "LOCAL-001", "agent", None).unwrap();
        let raw = std::fs::read_to_string(dir.join("LOCAL-001.md")).unwrap();
        assert!(!raw.contains("agent:"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod sprints_excluded_tests {
    use super::*;
    use holdpoint_core::TicketProvider;

    #[test]
    fn sprints_md_is_not_listed_as_a_ticket() {
        let dir = std::env::temp_dir().join(format!(
            "holdpoint-test-sprints-excl-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("sprints.md"), "## Current\nstate: active\n").unwrap();
        std::fs::write(dir.join("LOCAL-001.md"), "# A task\n\nBody\n").unwrap();
        let provider = LocalMarkdownProvider::new(&dir);
        let tickets = provider.fetch_tickets().unwrap();
        assert_eq!(tickets.len(), 1);
        assert_eq!(tickets[0].id, "LOCAL-001");
        let sprints = provider.fetch_sprints().unwrap();
        assert_eq!(sprints.len(), 1);
        assert_eq!(sprints[0].name, "Current");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod sprint_crud_tests {
    use super::*;
    use holdpoint_core::TicketProvider;

    fn tmp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("holdpoint-test-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn local_sprint_crud_round_trip() {
        let dir = tmp_dir("sprint-crud");
        let provider = LocalMarkdownProvider::new(&dir);
        assert!(provider.sprint_management_supported());

        // Create two sprints (same name -> unique ids).
        let a = provider
            .create_sprint(&SprintDraft {
                name: "Auth rework".to_string(),
                state: SprintState::Active,
                start_date: Some("2026-12-15".to_string()),
                end_date: Some("2026-12-29".to_string()),
            })
            .unwrap();
        let b = provider
            .create_sprint(&SprintDraft {
                name: "Auth rework".to_string(),
                state: SprintState::Future,
                start_date: None,
                end_date: None,
            })
            .unwrap();
        assert_eq!(a.id, "auth-rework");
        assert_eq!(b.id, "auth-rework-2");

        // The file is written and re-parses to the same sprints.
        let listed = provider.fetch_sprints().unwrap();
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].id, "auth-rework");
        assert_eq!(listed[1].state, SprintState::Future);
        assert!(dir.join("sprints.md").exists());

        // Update one.
        let mut edited = listed[1].clone();
        edited.name = "Auth rework v2".to_string();
        edited.state = SprintState::Active;
        edited.start_date = Some("2027-01-05".to_string());
        provider.update_sprint(&edited).unwrap();
        let listed = provider.fetch_sprints().unwrap();
        assert_eq!(listed[1].name, "Auth rework v2");
        assert_eq!(listed[1].start_date.as_deref(), Some("2027-01-05"));
        assert_eq!(listed[1].state, SprintState::Active);

        // Delete one; missing ids error.
        provider.delete_sprint("auth-rework-2").unwrap();
        let listed = provider.fetch_sprints().unwrap();
        assert_eq!(listed.len(), 1);
        assert!(provider.delete_sprint("auth-rework-2").is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
