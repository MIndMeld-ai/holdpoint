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
            .map(|arr| {
                arr.iter()
                    .filter_map(|e| e.as_str().map(|s| s.to_string()))
                    .collect()
            })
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
    let workspace = v.get("workspace").unwrap_or(&v);
    let bootstrap = v.get("bootstrap").unwrap_or(&v);
    base_branch = get_str(workspace, "base_branch").unwrap_or(base_branch);
    worktree_dir = get_str(workspace, "worktree_dir").unwrap_or(worktree_dir);
    branch_template = get_str(workspace, "branch_template").unwrap_or(branch_template);
    let copy_files = get_str_list(bootstrap, "copy_files");
    let symlink_dirs = get_str_list(bootstrap, "symlink_dirs");
    let post_create_commands = get_str_list(bootstrap, "post_create_commands");
    let pre_remove_commands = get_str_list(bootstrap, "pre_remove_commands");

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
        Self {
            repo_root,
            worktrees_root,
            config,
        }
    }

    pub fn worktree_path(&self, ticket_id: &str) -> PathBuf {
        self.worktrees_root.join(ticket_id)
    }

    /// Validate an existing task worktree without creating branches or running hooks.
    pub fn existing_for_ticket(&self, ticket_id: &str) -> Result<PathBuf> {
        let path = self.worktree_path(ticket_id);
        if !path.exists() {
            anyhow::bail!("This task has no worktree yet. Start its agent first.");
        }
        let actual = Command::new("git")
            .arg("-C")
            .arg(&path)
            .args(["rev-parse", "--show-toplevel"])
            .output()?;
        let common = |dir: &Path| -> Result<PathBuf> {
            let out = Command::new("git")
                .arg("-C")
                .arg(dir)
                .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
                .output()?;
            if !out.status.success() {
                anyhow::bail!("Invalid Git worktree: {}", dir.display());
            }
            Ok(PathBuf::from(String::from_utf8(out.stdout)?.trim()).canonicalize()?)
        };
        if !actual.status.success()
            || PathBuf::from(String::from_utf8(actual.stdout)?.trim()).canonicalize()?
                != path.canonicalize()?
            || common(&path)? != common(&self.repo_root)?
        {
            anyhow::bail!(
                "Existing task directory is not a worktree of {}: {}",
                self.repo_root.display(),
                path.display()
            );
        }
        Ok(path.canonicalize()?)
    }

    /// Create a worktree + branch for a ticket, returns the worktree path.
    pub fn create_for_ticket(
        &self,
        ticket: &holdpoint_core::Ticket,
        branch: &str,
    ) -> Result<PathBuf> {
        let path = self.worktree_path(&ticket.id);
        if path.exists() {
            return self.existing_for_ticket(&ticket.id);
        }
        std::fs::create_dir_all(&self.worktrees_root)?;
        let branch_exists = Command::new("git")
            .arg("-C")
            .arg(&self.repo_root)
            .args([
                "show-ref",
                "--verify",
                "--quiet",
                &format!("refs/heads/{branch}"),
            ])
            .status()?
            .success();
        let mut cmd = Command::new("git");
        cmd.arg("-C").arg(&self.repo_root).args(["worktree", "add"]);
        if branch_exists {
            cmd.arg(&path).arg(branch);
        } else {
            cmd.args(["-b", branch])
                .arg(&path)
                .arg(&self.config.base_branch);
        }
        let status = cmd
            .status()
            .with_context(|| format!("git worktree add failed for {}", path.display()))?;
        if !status.success() {
            anyhow::bail!("git worktree add failed for {}", path.display());
        }
        // Run post-create bootstrap commands inside the new worktree.
        self.run_post_create_commands(&path, ticket.id.as_str())?;
        Ok(path.canonicalize()?)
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
                std::fs::copy(&src, &dest).with_context(|| {
                    format!("failed copying {} to {}", src.display(), dest.display())
                })?;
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
                std::os::windows::fs::symlink_dir(&src, &dest)
                    .with_context(|| format!("failed symlinking {}", dest.display()))?;
            }
        }
        // Run each post_create command in the worktree dir.
        for cmd in &self.config.post_create_commands {
            let cmd = cmd
                .replace("{{ticket_key}}", ticket_id)
                .replace("{{slug}}", ticket_id);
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
            let cmd = cmd
                .replace("{{ticket_key}}", ticket_id)
                .replace("{{slug}}", ticket_id);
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
    (
        allocate_port(config.app_port_start, 10, index),
        allocate_port(config.db_port_start, 10, index),
    )
}

/// Render the branch name from the configured template, e.g.
/// `feat/{{ticket_key}}-{{slug}}` with ticket ENG-412 / "Fix auth"
/// becomes `feat/ENG-412-fix-auth`.
pub fn render_branch_template(template: &str, ticket_key: &str, title: &str) -> String {
    let slug: String = title
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { ' ' }) // replace non-alnum with space
        .collect::<String>();
    let parts: Vec<&str> = slug.split_whitespace().collect(); // split on whitespace
    let slug = parts.join("-"); // join with hyphens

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

// ---------------------------------------------------------------------------
// Multi-repo worktrees
// ---------------------------------------------------------------------------

/// Compute the worktree directory for one repo of a ticket.
/// Layout: `<worktrees_root>/<ticket_id>/<repo_name>`
pub fn ticket_repo_worktree_path(worktrees_root: &Path, ticket_id: &str, repo: &str) -> PathBuf {
    let repo_name = Path::new(repo)
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty() && *s != ".")
        .unwrap_or("repo")
        .to_string();
    worktrees_root.join(ticket_id).join(repo_name)
}

/// Ensure a git worktree exists for `repo_path` at `worktree_path` on `branch`.
///
/// If the worktree directory already exists it is reused. If the branch already
/// exists in the repo, it is checked out instead of creating a new one.
pub fn ensure_repo_worktree(
    repo_path: &Path,
    worktree_path: &Path,
    branch: &str,
    base_branch: &str,
) -> Result<PathBuf> {
    if worktree_path.exists() {
        return Ok(worktree_path.to_path_buf());
    }
    if let Some(parent) = worktree_path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }

    // First try: create a fresh branch off `base_branch`.
    let status = Command::new("git")
        .arg("-C")
        .arg(repo_path)
        .args(["worktree", "add", "-b", branch])
        .arg(worktree_path)
        .arg(base_branch)
        .status()
        .with_context(|| format!("git worktree add failed for {}", repo_path.display()))?;
    if status.success() {
        return Ok(worktree_path.to_path_buf());
    }

    // Second try: branch already exists — check it out into the worktree.
    let status = Command::new("git")
        .arg("-C")
        .arg(repo_path)
        .args(["worktree", "add"])
        .arg(worktree_path)
        .arg(branch)
        .status()
        .with_context(|| {
            format!(
                "git worktree add (existing branch) failed for {}",
                repo_path.display()
            )
        })?;
    if !status.success() {
        anyhow::bail!(
            "git worktree add failed for {} (branch {})",
            repo_path.display(),
            branch
        );
    }
    Ok(worktree_path.to_path_buf())
}

/// Create worktrees for every local repo assigned to a ticket.
///
/// `repos` are paths relative to `repo_root` (or absolute).
/// Returns `(repo_name, worktree_path)` pairs.
pub fn create_ticket_worktrees(
    repo_root: &Path,
    ticket_id: &str,
    repos: &[String],
    branch: &str,
    base_branch: &str,
    worktrees_root: &Path,
) -> Result<Vec<(String, PathBuf)>> {
    let mut out = Vec::new();
    for repo in repos {
        let repo_path = if Path::new(repo).is_absolute() {
            PathBuf::from(repo)
        } else {
            repo_root.join(repo)
        };
        let name = repo_path
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty() && *s != ".")
            .unwrap_or("repo")
            .to_string();
        let worktree_path = ticket_repo_worktree_path(worktrees_root, ticket_id, repo);
        ensure_repo_worktree(&repo_path, &worktree_path, branch, base_branch).with_context(
            || format!("failed creating worktree for repo {}", repo_path.display()),
        )?;
        out.push((name, worktree_path));
    }
    Ok(out)
}

/// Compute the absolute worktrees root from `repo_root` and the configured
/// (possibly relative) `worktree_dir`.
pub fn worktrees_root(repo_root: &Path, worktree_dir: &str) -> PathBuf {
    let p = Path::new(worktree_dir);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        repo_root.join(p)
    }
}

#[cfg(test)]
mod session_worktree_tests {
    use super::*;

    #[test]
    fn nested_workspace_and_bootstrap_configuration_is_respected() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(temp.path().join(".holdpoint.toml"), "[workspace]\nbase_branch='develop'\nworktree_dir='.tasks'\nbranch_template='task/{{ticket_key}}'\n[bootstrap]\ncopy_files=['.env']\nsymlink_dirs=['node_modules']\n").unwrap();
        let cfg = load_config(temp.path()).unwrap();
        assert_eq!(cfg.base_branch, "develop");
        assert_eq!(cfg.worktree_dir, ".tasks");
        assert_eq!(cfg.branch_template, "task/{{ticket_key}}");
        assert_eq!(cfg.copy_files, [".env"]);
    }

    #[test]
    fn task_worktrees_are_isolated_reusable_and_validated() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        let git = |args: &[&str]| {
            let output = Command::new("git")
                .arg("-C")
                .arg(&repo)
                .args(args)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
        };
        git(&["init", "-b", "main"]);
        git(&[
            "-c",
            "user.name=HoldPoint Test",
            "-c",
            "user.email=test@localhost",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--allow-empty",
            "-m",
            "initial",
        ]);
        let root = temp.path().join("worktrees");
        let manager = WorktreeManager::new(&repo, &root);
        let a = holdpoint_core::Ticket {
            id: "A".into(),
            ..Default::default()
        };
        let b = holdpoint_core::Ticket {
            id: "B".into(),
            ..Default::default()
        };
        let a_path = manager.create_for_ticket(&a, "task/A").unwrap();
        let b_path = manager.create_for_ticket(&b, "task/B").unwrap();
        assert_ne!(a_path, b_path);
        std::fs::write(a_path.join("only-in-A"), "independent").unwrap();
        assert!(!b_path.join("only-in-A").exists());
        assert_eq!(manager.create_for_ticket(&a, "task/A").unwrap(), a_path);
        std::fs::create_dir(root.join("invalid")).unwrap();
        let invalid = holdpoint_core::Ticket {
            id: "invalid".into(),
            ..Default::default()
        };
        assert!(manager.create_for_ticket(&invalid, "task/invalid").is_err());
    }
}

pub mod diff;
