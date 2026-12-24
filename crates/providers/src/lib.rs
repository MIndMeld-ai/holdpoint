//! Issue-tracker providers: Jira, GitHub Issues, Linear, Local Markdown.
//!
//! All providers implement `holdpoint_core::TicketProvider` so they are
//! interchangeable behind the same interface. Currently only the
//! `LocalMarkdownProvider` is fully implemented; the others are stubs.

pub use holdpoint_core::TicketProvider;

use anyhow::{bail, Context, Result};
use holdpoint_core::{Ticket, TicketStatus, TicketDetail, TicketComment, ProviderKind};
use chrono::Utc;
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::env;
use base64::prelude::BASE64_STANDARD;
use base64::Engine;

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
            let repos = parse_repos(&content);
            tickets.push(Ticket {
                id: stem.to_string(),
                title,
                status: TicketStatus::ToDo,
                provider: ProviderKind::LocalMarkdown,
                url: None,
                repos,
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
        let repos = parse_repos(&content);
        let mut description = String::new();
        let mut comments = Vec::new();
        for line in lines {
            let trimmed = line.trim();
            if trimmed.starts_with("repos:") {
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
        Ok(Some(TicketDetail {
            ticket: Ticket {
                id: id.to_string(),
                title,
                status: TicketStatus::ToDo,
                provider: ProviderKind::LocalMarkdown,
                url: None,
                repos,
            },
            description,
            comments,
        }))
    }

    fn transition_status(&self, _id: &str, _status: &str) -> Result<()> {
        bail!("transition_status is not supported by LocalMarkdownProvider");
    }
}

/// Parse the optional `repos:` metadata line from a markdown ticket file.
/// Format: `repos: repo-a, repo-b`
pub fn parse_repos(content: &str) -> Vec<String> {
    for line in content.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("repos:") {
            return rest
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
        }
    }
    Vec::new()
}

/// Resolve the local tickets directory for a repo root (env > config > repo_root).
pub fn resolve_tickets_dir(repo_root: &std::path::Path) -> std::path::PathBuf {
    if let Ok(dir) = env::var("HOLDPOINT_TICKETS_DIR") {
        let p = std::path::PathBuf::from(dir);
        return if p.is_absolute() { p } else { repo_root.join(p) };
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
                return if p.is_absolute() { p } else { repo_root.join(p) };
            }
        }
    }
    repo_root.to_path_buf()
}

/// Create a new local markdown ticket file and return the created ticket.
pub fn create_local_ticket(
    tickets_dir: &std::path::Path,
    title: &str,
    description: &str,
    repos: &[String],
) -> Result<Ticket> {
    std::fs::create_dir_all(tickets_dir)
        .with_context(|| format!("failed to create tickets dir {}", tickets_dir.display()))?;
    let id = next_local_id(tickets_dir)?;
    let mut content = format!("# {}\n\n", title.trim());
    if !repos.is_empty() {
        content.push_str(&format!("repos: {}\n\n", repos.join(", ")));
    }
    content.push_str(description.trim());
    content.push('\n');
    let path = tickets_dir.join(format!("{}.md", id));
    std::fs::write(&path, content)
        .with_context(|| format!("failed to write ticket {}", path.display()))?;
    Ok(Ticket {
        id,
        title: title.trim().to_string(),
        status: TicketStatus::ToDo,
        provider: ProviderKind::LocalMarkdown,
        url: None,
        repos: repos.to_vec(),
    })
}

/// Generate the next `LOCAL-###` id based on existing ticket files.
fn next_local_id(tickets_dir: &std::path::Path) -> Result<String> {
    let mut max = 0u32;
    if let Ok(entries) = std::fs::read_dir(tickets_dir) {
        for entry in entries.flatten() {
            let stem = entry.path().file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string();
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
    let path = tickets_dir.join(format!("{}.md", id));
    let content = std::fs::read_to_string(&path)
        .with_context(|| format!("failed reading ticket {}", path.display()))?;
    let mut out: Vec<String> = Vec::new();
    let mut inserted = false;
    for line in content.lines() {
        if line.trim().starts_with("repos:") {
            if !inserted {
                if !repos.is_empty() {
                    out.push(format!("repos: {}", repos.join(", ")));
                }
                inserted = true;
            }
            continue;
        }
        out.push(line.to_string());
        // insert after the title line if no repos line existed
        if !inserted && line.trim_start().starts_with('#') && !repos.is_empty() {
            out.push(String::new());
            out.push(format!("repos: {}", repos.join(", ")));
            inserted = true;
        }
    }
    if !inserted && !repos.is_empty() {
        out.insert(0, format!("repos: {}", repos.join(", ")));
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
        let base_url = env::var("GITHUB_BASE_URL").unwrap_or_else(|_| "https://api.github.com".to_string());

        let client = Client::builder()
            .user_agent("holdpoint")
            .build()
            .context("failed to build GitHub HTTP client")?;

        Ok(Self { client, owner, repo, base_url, token })
    }

    fn issues_url(&self) -> String {
        format!("{}/repos/{}/{}/issues", self.base_url, self.owner, self.repo)
    }

    fn issue_url(&self, id: &str) -> String {
        format!("{}/repos/{}/{}/issues/{}", self.base_url, self.owner, self.repo, id)
    }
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
            if issue.html_url.as_ref().map(|u| u.contains("/pull/")).unwrap_or(false) {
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
            .patch(&self.issue_url(id))
            .header("Authorization", format!("token {}", self.token))
            .json(&serde_json::json!({ "state": state }))
            .send()
            .with_context(|| format!("failed to transition GitHub issue {id} to {state}"))?
            .error_for_status()
            .with_context(|| {
                format!(
                    "GitHub API returned error transitioning issue {id} to {state}"
                )
            })?;
        Ok(())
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
}

impl JiraProvider {
    pub fn new() -> Result<Self> {
        let base_url = env::var("JIRA_BASE_URL")
            .context("JIRA_BASE_URL env var is required for JiraProvider")?;
        let project_key = env::var("JIRA_PROJECT_KEY")
            .context("JIRA_PROJECT_KEY env var is required for JiraProvider")?;
        let email = env::var("JIRA_EMAIL")
            .context("JIRA_EMAIL env var is required for JiraProvider")?;
        let api_token = env::var("JIRA_API_TOKEN")
            .context("JIRA_API_TOKEN env var is required for JiraProvider")?;

        let client = Client::builder()
            .user_agent("holdpoint")
            .build()
            .context("failed to build Jira HTTP client")?;

        Ok(Self { client, base_url, project_key, email, api_token })
    }

    fn search_url(&self) -> String {
        format!("{}/rest/api/3/search", self.base_url)
    }

    fn issue_url(&self, id: &str) -> String {
        format!("{}/rest/api/3/issue/{}", self.base_url, id)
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
            .get(&self.search_url())
            .header("Authorization", format!("Basic {}", BASE64_STANDARD.encode(format!("{}:{}", self.email, self.api_token))))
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
            });
        }
        Ok(tickets)
    }

    fn get_ticket_detail(&self, id: &str) -> Result<Option<TicketDetail>> {
        let issue: JiraIssue = self
            .client
            .get(&self.issue_url(id))
            .header("Authorization", format!("Basic {}", BASE64_STANDARD.encode(format!("{}:{}", self.email, self.api_token))))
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
            .patch(&self.issue_url(id))
            .header("Authorization", auth_header)
            .json(&serde_json::json!({
                "fields": { "status": { "name": status_name } }
            }))
            .send()
            .with_context(|| format!("failed to transition Jira issue {id} to {status_name}"))?
            .error_for_status()
            .with_context(|| {
                format!(
                    "Jira API returned error transitioning issue {id} to {status_name}"
                )
            })?;
        Ok(())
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
        let api_url = env::var("LINEAR_API_URL").unwrap_or_else(|_| "https://api.linear.app/graphql".to_string());

        let client = Client::builder()
            .user_agent("holdpoint")
            .build()
            .context("failed to build Linear HTTP client")?;

        Ok(Self { client, api_url, token })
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
    createdAt: Option<String>,
    description: Option<String>,
}

#[derive(Deserialize)]
#[allow(dead_code)]
struct LinearState {
    name: String,
    #[serde(default)]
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
            bail!("Linear GraphQL errors: {}", errors.iter().map(|e| e.message.as_str()).collect::<Vec<_>>().join(", "));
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
                }}
            }}"#
        );

        let response: LinearGraphQLResponse<LinearIssue> = self
            .client
            .post(&self.api_url)
            .header("Authorization", format!("Bearer {}", self.token))
            .json(&LinearGraphQLRequest {
                query,
            })
            .send()
            .with_context(|| format!("failed to query Linear GraphQL at {}", self.api_url))?
            .error_for_status()
            .context("Linear GraphQL returned HTTP error")?
            .json()
            .context("failed to parse Linear GraphQL response")?;

        if let Some(errors) = response.errors {
            bail!("Linear GraphQL errors: {}", errors.iter().map(|e| e.message.as_str()).collect::<Vec<_>>().join(", "));
        }

        let issue = match response.data {
            Some(issue) => issue,
            None => return Ok(None),
        };

        let description = issue.description.unwrap_or_default();
        let comments = vec![TicketComment {
            author: String::new(),
            body: description.clone(),
            created_at: issue.createdAt.unwrap_or_default(),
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
            .json(&LinearGraphQLRequest {
                query: query_issue,
            })
            .send()
            .with_context(|| format!("failed to fetch Linear issue {id}"))?
            .error_for_status()
            .context("Linear GraphQL returned HTTP error")?
            .json()
            .context("failed to parse Linear GraphQL response")?;

        if let Some(errors) = issue_response.errors {
            bail!("Linear GraphQL errors: {}", errors.iter().map(|e| e.message.as_str()).collect::<Vec<_>>().join(", "));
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
            workflowStates: LinearStatesConnection,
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
            .with_context(|| format!("failed to query Linear workflow states"))?
            .error_for_status()
            .context("Linear GraphQL returned HTTP error")?
            .json()
            .context("failed to parse Linear GraphQL response")?;

        if let Some(errors) = states_response.errors {
            bail!("Linear GraphQL errors: {}", errors.iter().map(|e| e.message.as_str()).collect::<Vec<_>>().join(", "));
        }

        let project = states_response.data.context("Linear project not found")?;
        let target_state_id = project.project.workflowStates.nodes
            .iter()
            .find(|s| s.type_ == target_state_type)
            .map(|s| s.id.clone())
            .ok_or_else(|| anyhow::anyhow!("No Linear workflow state found for type '{target_state_type}'"))?;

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
            issueUpdate: UpdatedIssue,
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
            bail!("Linear GraphQL errors: {}", errors.iter().map(|e| e.message.as_str()).collect::<Vec<_>>().join(", "));
        }

        Ok(())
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
        Ok(Self { client, base_url, token })
    }

    fn stories_url(&self) -> String {
        format!("{}/stories", self.base_url)
    }

    fn story_url(&self, id: &str) -> String {
        format!("{}/stories/{}", self.base_url, id)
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
}

// ---------------------------------------------------------------------------
// Provider factory
// ---------------------------------------------------------------------------

/// Create a configured provider from the repo root's `.holdpoint.toml`.
///
/// Reads the `[provider]` section and returns the appropriate provider
/// instance (or a default LocalMarkdownProvider when unconfigured).
pub fn create_provider(repo_root: &std::path::Path) -> Result<Box<dyn holdpoint_core::TicketProvider>> {
    // Resolve the tickets dir: env override > config [provider].tickets_dir > repo_root.
    let config_path = repo_root.join(".holdpoint.toml");
    let mut tickets_dir = env::var("HOLDPOINT_TICKETS_DIR").ok();

    if !config_path.exists() {
        let dir = tickets_dir.unwrap_or_else(|| repo_root.display().to_string());
        return Ok(Box::new(LocalMarkdownProvider::new(dir)));
    }

    let raw = std::fs::read_to_string(&config_path)
        .context("failed reading .holdpoint.toml")?;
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
            let base_url = v
                .get("provider")
                .and_then(|p| p.get("jira_base_url"))
                .and_then(|s| s.as_str())
                .unwrap_or("https://your-domain.atlassian.net")
                .to_string();
            env::set_var("JIRA_BASE_URL", &base_url);
            Ok(Box::new(JiraProvider::new()?))
        }
        "linear" => {
            Ok(Box::new(LinearProvider::new()?))
        }
        "shortcut" => {
            Ok(Box::new(ShortcutProvider::new()?))
        }
        _ => Ok(Box::new(LocalMarkdownProvider::new(local_dir))),
    }
}
