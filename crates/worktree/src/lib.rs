//! Workspace Manager — Git worktree lifecycle, `.holdpoint.toml` bootstrap, port allocation.
//!
//! Creates one worktree per ticket, runs bootstrap hooks (copy/symlink,
//! post-create commands), allocates ports per the configured scheme, and
//! cleans up on removal.

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;

// ---------------------------------------------------------------------------
// .holdpoint.toml parsing
// ---------------------------------------------------------------------------

/// Parsed view of the root `.holdpoint.toml`.
#[derive(Debug, Clone, Default)]
pub struct HoldpointConfig {
    pub base_branch: String,
    pub worktree_dir: String,
    pub branch_template: String,
    pub copy_files: Vec<String>,
    pub symlink_dirs: Vec<String>,
    pub post_create_commands: Vec<String>,
    pub pre_remove_commands: Vec<String>,
    pub app_port_start: u16,
    pub db_port_start: u16,
}

/// Parse the root `.holdpoint.toml` located in `repo_root`.
pub fn load_config(repo_root: &Path) -> Result<HoldpointConfig> {
    let path = repo_root.join(".holdpoint.toml");
    if !path.exists() {
        return Ok(HoldpointConfig {
            base_branch: "main".to_string(),
            worktree_dir: "../.holdpoint-worktrees".to_string(),
            branch_template: "feat/{{ticket_key}}-{{slug}}".to_string(),
            copy_files: Vec::new(),
            symlink_dirs: Vec::new(),
            post_create_commands: Vec::new(),
            pre_remove_commands: Vec::new(),
            app_port_start: 4100,
            db_port_start: 5500,
        });
    }
    let raw = std::fs::read_to_string(&path)
        .with_context(|| format!("failed reading {}", path.display()))?;
    let v: toml::Value = raw.parse().context("invalid TOML in .holdpoint.toml")?;
    fn get_str(v: &toml::Value, k: &str) -> Option<String> {
        v.get(k).and_then(|x| x.as_str()).map(|s| s.to_string())
    }
    fn get_str_list(v: &toml::Value, k: &str) -> Vec<String> {
        v.get(k)
            .and_then(|x| x.as_array())
            .map(|arr| arr.iter().filter_map(|e| e.as_str().map(|s| s.to_string())).collect())
            .unwrap_or_default()
    }
    fn get_u16(v: &toml::Value, k: &str) -> Option<u16> {
        v.get(k).and_then(|x| x.as_integer()).map(|i| i as u16)
    }
    let mut base_branch = "main".to_string();
    let mut worktree_dir = "../.holdpoint-worktrees".to_string();
    let mut branch_template = "feat/{{ticket_key}}-{{slug}}".to_string();
    let mut app_port_start: u16 = 4100;
    let mut db_port_start: u16 = 5500;

    if let Some(p) = get_u16(&v, "app_port") {
        app_port_start = p;
    }
    if let Some(p) = get_u16(&v, "db_port") {
        db_port_start = p;
    }
    base_branch = get_str(&v, "base_branch").unwrap_or(base_branch);
    worktree_dir = get_str(&v, "worktree_dir").unwrap_or(worktree_dir);
    branch_template = get_str(&v, "branch_template").unwrap_or(branch_template);
    let copy_files = get_str_list(&v, "copy_files");
    let symlink_dirs = get_str_list(&v, "symlink_dirs");
    let post_create_commands = get_str_list(&v, "post_create_commands");
    let pre_remove_commands = get_str_list(&v, "pre_remove_commands");

    Ok(HoldpointConfig {
        base_branch,
        worktree_dir,
        branch_template,
        copy_files,
        symlink_dirs,
        post_create_commands,
        pre_remove_commands,
        app_port_start,
        db_port_start,
    })
}

// ---------------------------------------------------------------------------
// WorktreeManager
// ---------------------------------------------------------------------------

/// Manages the set of live worktrees for a repository.
pub struct WorktreeManager {
    repo_root: PathBuf,
    worktrees_root: PathBuf,
    config: HoldpointConfig,
}

impl WorktreeManager {
    pub fn new(repo_root: impl Into<PathBuf>, worktrees_root: impl Into<PathBuf>) -> Self {
        let repo_root = repo_root.into();
        let worktrees_root = worktrees_root.into();
        let config = load_config(&repo_root).unwrap_or_default();
        Self { repo_root, worktrees_root, config }
    }

    /// Create a worktree + branch for a ticket, returns the worktree path.
    pub fn create_for_ticket(&self, ticket: &holdpoint_core::Ticket, branch: &str) -> Result<PathBuf> {
        let path = self.worktrees_root.join(&ticket.id);
        if path.exists() {
            return Ok(path);
        }
        let status = Command::new("git")
            .arg("-C")
            .arg(&self.repo_root)
            .args(["worktree", "add", "-b", branch])
            .arg(&path)
            .arg(&self.config.base_branch)
            .status()
            .with_context(|| format!("git worktree add failed for {}", path.display()))?;
        if !status.success() {
            anyhow::bail!("git worktree add failed for {}", path.display());
        }
        // Run post-create bootstrap commands inside the new worktree.
        self.run_post_create_commands(&path, ticket.id.as_str())?;
        Ok(path)
    }

    /// Remove a worktree for a ticket.
    pub fn remove_for_ticket(&self, ticket: &holdpoint_core::Ticket) -> Result<()> {
        let path = self.worktrees_root.join(&ticket.id);
        if !path.exists() {
            return Ok(());
        }
        let status = Command::new("git")
            .arg("-C")
            .arg(&self.repo_root)
            .args(["worktree", "remove", "--force"])
            .arg(&path)
            .status()
            .with_context(|| format!("git worktree remove failed for {}", path.display()))?;
        if !status.success() {
            anyhow::bail!("git worktree remove failed for {}", path.display());
        }
        // Run pre-remove bootstrap commands.
        self.run_pre_remove_commands(ticket.id.as_str())?;
        Ok(())
    }

    /// Run post-create commands (cp/symlink/ports) inside a newly created worktree.
    fn run_post_create_commands(&self, worktree_path: &Path, ticket_id: &str) -> Result<()> {
        // Copy gitignored config files.
        for f in &self.config.copy_files {
            let src = self.repo_root.join(f);
            if src.exists() {
                let dest = worktree_path.join(f);
                if let Some(parent) = dest.parent() {
                    std::fs::create_dir_all(parent)
                        .with_context(|| format!("failed to create {}", parent.display()))?;
                }
                std::fs::copy(&src, &dest)
                    .with_context(|| format!("failed copying {} to {}", src.display(), dest.display()))?;
            }
        }
        // Symlink heavy dependency dirs.
        for d in &self.config.symlink_dirs {
            let src = self.repo_root.join(d);
            if src.exists() {
                let dest = worktree_path.join(d);
                let _ = std::fs::remove_file(&dest);
                #[cfg(unix)]
                std::os::unix::fs::symlink(&src, &dest)
                    .with_context(|| format!("failed symlinking {}", dest.display()))?;
                #[cfg(windows)]
                std::fs::os::windows::fs::symlink_file(&src, &dest)
                    .with_context(|| format!("failed symlinking {}", dest.display()))?;
            }
        }
        // Run each post_create command in the worktree dir.
        for cmd in &self.config.post_create_commands {
            let cmd = cmd.replace("{{ticket_key}}", ticket_id).replace("{{slug}}", ticket_id);
            let status = Command::new("sh")
                .arg("-c")
                .arg(&cmd)
                .current_dir(worktree_path)
                .status()
                .with_context(|| format!("failed running post-create command: {}", cmd))?;
            if !status.success() {
                anyhow::bail!("post-create command failed: {}", cmd);
            }
        }
        Ok(())
    }

    /// Run pre-remove commands in the worktree dir.
    fn run_pre_remove_commands(&self, ticket_id: &str) -> Result<()> {
        let worktree_path = self.worktrees_root.join(ticket_id);
        if !worktree_path.exists() {
            return Ok(());
        }
        for cmd in &self.config.pre_remove_commands {
            let cmd = cmd.replace("{{ticket_key}}", ticket_id).replace("{{slug}}", ticket_id);
            let status = Command::new("sh")
                .arg("-c")
                .arg(&cmd)
                .current_dir(&worktree_path)
                .status()
                .with_context(|| format!("failed running pre-remove command: {}", cmd))?;
            if !status.success() {
                anyhow::bail!("pre-remove command failed: {}", cmd);
            }
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Branch template rendering
// ---------------------------------------------------------------------------

/// Compute a unique port for worktree index `n` given a base port and step,
/// matching the scheme in `.holdpoint.toml` (e.g. APP_PORT start=4100 step=10).
pub fn allocate_port(base_port: u16, step: u16, index: u16) -> u16 {
    base_port.saturating_add(step.saturating_mul(index))
}

/// Allocate APP_PORT and DB_PORT for a worktree index using the manager config.
pub fn allocate_ports(config: &HoldpointConfig, index: u16) -> (u16, u16) {
    (allocate_port(config.app_port_start, 10, index), allocate_port(config.db_port_start, 10, index))
}

/// Render the branch name from the configured template, e.g.
/// `feat/{{ticket_key}}-{{slug}}` with ticket ENG-412 / "Fix auth"
/// becomes `feat/ENG-412-fix-auth`.
pub fn render_branch_template(template: &str, ticket_key: &str, title: &str) -> String {
    let slug: String = title
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { ' ' })  // replace non-alnum with space
        .collect::<String>();
    let parts: Vec<&str> = slug.split_whitespace().collect();  // split on whitespace
    let slug = parts.join("-");  // join with hyphens

    template
        .replace("{{ticket_key}}", ticket_key)
        .replace("{{slug}}", &slug)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_branch_template() {
        assert_eq!(
            render_branch_template("feat/{{ticket_key}}-{{slug}}", "ENG-412", "Fix Auth!"),
            "feat/ENG-412-fix-auth"
        );
    }

    #[test]
    fn parses_config() {
        let cfg = load_config(Path::new("/tmp/nonexistent-holdpoint")).unwrap();
        assert_eq!(cfg.base_branch, "main");
        assert!(cfg.copy_files.is_empty());
    }
}
