//! Read-only status and patch inspection of a validated task worktree.
use anyhow::{bail, Context, Result};
use git2::{Delta, DiffFlags, DiffFormat, DiffOptions, Repository, Status, StatusOptions};
use serde::{Deserialize, Serialize};
use std::path::{Component, Path};

const MAX_TEXT_FILE: i64 = 1024 * 1024;
const MAX_PATCH: usize = 512 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeLayer {
    Staged,
    Unstaged,
    Untracked,
}

#[derive(Debug, Clone, Serialize)]
pub struct ChangedFile {
    pub path: String,
    pub previous_path: Option<String>,
    pub layer: ChangeLayer,
    pub status: String,
}

#[derive(Debug, Serialize)]
pub struct FileDiff {
    pub patch: String,
    pub binary: bool,
    pub truncated: bool,
}

fn open_worktree(path: &Path) -> Result<Repository> {
    let repo = Repository::open(path).context("Could not open task worktree")?;
    if repo
        .workdir()
        .context("A bare repository has no working files")?
        .canonicalize()?
        != path.canonicalize()?
    {
        bail!("Diff path is not the task worktree root");
    }
    Ok(repo)
}

pub fn list_changes(path: &Path) -> Result<Vec<ChangedFile>> {
    changes(&open_worktree(path)?)
}

fn changes(repo: &Repository) -> Result<Vec<ChangedFile>> {
    let mut options = StatusOptions::new();
    options
        .include_untracked(true)
        .recurse_untracked_dirs(true)
        .renames_head_to_index(true)
        .renames_index_to_workdir(true)
        .update_index(false);
    let statuses = repo.statuses(Some(&mut options))?;
    let mut files = Vec::new();
    for entry in statuses.iter() {
        let status = entry.status();
        let mut add = |layer, delta: Option<git2::DiffDelta<'_>>| -> Result<()> {
            let (path, previous_path, kind) = if let Some(delta) = delta {
                let old = delta.old_file();
                let new = delta.new_file();
                let bytes = if delta.status() == Delta::Deleted {
                    old.path_bytes()
                } else {
                    new.path_bytes()
                };
                let path =
                    std::str::from_utf8(bytes.context("Changed file has no path")?)?.to_owned();
                let previous = if delta.status() == Delta::Renamed {
                    Some(
                        std::str::from_utf8(
                            old.path_bytes()
                                .context("Renamed file has no previous path")?,
                        )?
                        .to_owned(),
                    )
                } else {
                    None
                };
                (
                    path,
                    previous,
                    match delta.status() {
                        Delta::Added => "added",
                        Delta::Deleted => "deleted",
                        Delta::Renamed => "renamed",
                        Delta::Typechange => "type_changed",
                        Delta::Untracked => "new",
                        Delta::Conflicted => "conflicted",
                        _ => "modified",
                    },
                )
            } else {
                (
                    std::str::from_utf8(entry.path_bytes())?.to_owned(),
                    None,
                    "conflicted",
                )
            };
            files.push(ChangedFile {
                path,
                previous_path,
                layer,
                status: kind.into(),
            });
            Ok(())
        };
        if status.intersects(
            Status::INDEX_NEW
                | Status::INDEX_MODIFIED
                | Status::INDEX_DELETED
                | Status::INDEX_RENAMED
                | Status::INDEX_TYPECHANGE,
        ) {
            add(ChangeLayer::Staged, entry.head_to_index())?;
        }
        if status.contains(Status::WT_NEW) {
            add(ChangeLayer::Untracked, entry.index_to_workdir())?;
        } else if status.intersects(
            Status::WT_MODIFIED
                | Status::WT_DELETED
                | Status::WT_RENAMED
                | Status::WT_TYPECHANGE
                | Status::WT_UNREADABLE
                | Status::CONFLICTED,
        ) {
            add(ChangeLayer::Unstaged, entry.index_to_workdir())?;
        }
    }
    files.sort_by(|a, b| a.layer.cmp(&b.layer).then(a.path.cmp(&b.path)));
    Ok(files)
}

pub fn file_diff(root: &Path, path: &str, layer: ChangeLayer) -> Result<FileDiff> {
    if path.is_empty()
        || !Path::new(path)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
    {
        bail!("File path must be relative to the task worktree");
    }
    let repo = open_worktree(root)?;
    // Only paths reported by this worktree's current status can be inspected.
    let file = changes(&repo)?
        .into_iter()
        .find(|f| f.path == path && f.layer == layer)
        .context("This file is no longer changed. Refresh the file list.")?;
    let mut options = DiffOptions::new();
    options
        .disable_pathspec_match(true)
        .pathspec(path)
        .max_size(MAX_TEXT_FILE)
        .update_index(false);
    if let Some(ref previous) = file.previous_path {
        options.pathspec(previous);
    }
    let mut diff = match layer {
        ChangeLayer::Staged => {
            let head = match repo.head() {
                Ok(head) => Some(head.peel_to_tree()?),
                Err(e)
                    if matches!(
                        e.code(),
                        git2::ErrorCode::UnbornBranch | git2::ErrorCode::NotFound
                    ) =>
                {
                    None
                }
                Err(e) => return Err(e.into()),
            };
            repo.diff_tree_to_index(head.as_ref(), None, Some(&mut options))?
        }
        ChangeLayer::Unstaged => repo.diff_index_to_workdir(None, Some(&mut options))?,
        ChangeLayer::Untracked => {
            options
                .include_untracked(true)
                .recurse_untracked_dirs(true)
                .show_untracked_content(true);
            repo.diff_index_to_workdir(None, Some(&mut options))?
        }
    };
    if file.previous_path.is_some() {
        diff.find_similar(Some(git2::DiffFindOptions::new().renames(true)))?;
    }
    let mut patch = String::new();
    let mut truncated = false;
    let printed = diff.print(DiffFormat::Patch, |_, _, line| {
        let text = String::from_utf8_lossy(line.content());
        let prefix = match line.origin() {
            '+' | '-' | ' ' => Some(line.origin()),
            _ => None,
        };
        let length = text.len() + usize::from(prefix.is_some());
        if patch.len() + length > MAX_PATCH {
            truncated = true;
            return false;
        }
        if let Some(prefix) = prefix {
            patch.push(prefix);
        }
        patch.push_str(&text);
        true
    });
    if !truncated {
        printed?;
    }
    let binary = diff.deltas().any(|d| d.flags().contains(DiffFlags::BINARY));
    Ok(FileDiff {
        patch,
        binary,
        truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn fixture() -> (tempfile::TempDir, Repository) {
        let dir = tempfile::tempdir().unwrap();
        let mut options = git2::RepositoryInitOptions::new();
        options.initial_head("main");
        let repo = Repository::init_opts(dir.path(), &options).unwrap();
        fs::write(dir.path().join("tracked.txt"), "base\n").unwrap();
        fs::write(dir.path().join("deleted.txt"), "remove-me\n").unwrap();
        fs::write(dir.path().join(".gitignore"), "ignored.secret\n").unwrap();
        let mut index = repo.index().unwrap();
        for file in ["tracked.txt", "deleted.txt", ".gitignore"] {
            index.add_path(Path::new(file)).unwrap();
        }
        index.write().unwrap();
        let tree_id = index.write_tree().unwrap();
        let signature = git2::Signature::now("HoldPoint Test", "test@localhost").unwrap();
        {
            let tree = repo.find_tree(tree_id).unwrap();
            repo.commit(Some("HEAD"), &signature, &signature, "initial", &tree, &[])
                .unwrap();
        }
        (dir, repo)
    }
    fn stage(repo: &Repository, file: &str) {
        let mut index = repo.index().unwrap();
        index.add_path(Path::new(file)).unwrap();
        index.write().unwrap();
    }

    #[test]
    fn staged_unstaged_new_deleted_files_are_separate_and_read_only() {
        let (dir, repo) = fixture();
        let root = dir.path();
        fs::write(root.join("tracked.txt"), "staged\n").unwrap();
        stage(&repo, "tracked.txt");
        fs::write(root.join("tracked.txt"), "working\n").unwrap();
        fs::remove_file(root.join("deleted.txt")).unwrap();
        fs::write(root.join("new [draft] file.txt"), "brand-new\n").unwrap();
        fs::write(root.join("ignored.secret"), "private\n").unwrap();
        let index = fs::read(repo.path().join("index")).unwrap();
        let head = repo.head().unwrap().target();
        let files = list_changes(root).unwrap();
        assert!(files
            .iter()
            .any(|f| f.path == "tracked.txt" && f.layer == ChangeLayer::Staged));
        assert!(files
            .iter()
            .any(|f| f.path == "tracked.txt" && f.layer == ChangeLayer::Unstaged));
        assert!(files
            .iter()
            .any(|f| f.path == "deleted.txt" && f.status == "deleted"));
        assert!(!files.iter().any(|f| f.path == "ignored.secret"));
        let staged = file_diff(root, "tracked.txt", ChangeLayer::Staged).unwrap();
        assert!(staged.patch.contains("-base\n"));
        assert!(staged.patch.contains("+staged\n"));
        assert!(!staged.patch.contains("working"));
        let unstaged = file_diff(root, "tracked.txt", ChangeLayer::Unstaged).unwrap();
        assert!(unstaged.patch.contains("-staged\n"));
        assert!(unstaged.patch.contains("+working\n"));
        assert!(
            file_diff(root, "new [draft] file.txt", ChangeLayer::Untracked)
                .unwrap()
                .patch
                .contains("+brand-new")
        );
        assert!(file_diff(root, "deleted.txt", ChangeLayer::Unstaged)
            .unwrap()
            .patch
            .contains("-remove-me"));
        assert!(file_diff(root, "../ignored.secret", ChangeLayer::Untracked).is_err());
        assert!(file_diff(root, "ignored.secret", ChangeLayer::Untracked).is_err());
        assert_eq!(fs::read(repo.path().join("index")).unwrap(), index);
        assert_eq!(repo.head().unwrap().target(), head);
        assert_eq!(
            fs::read_to_string(root.join("tracked.txt")).unwrap(),
            "working\n"
        );
    }

    #[test]
    fn renamed_files_and_literal_paths_render_without_other_files() {
        let (dir, repo) = fixture();
        let root = dir.path();
        fs::rename(root.join("tracked.txt"), root.join("renamed.txt")).unwrap();
        let mut index = repo.index().unwrap();
        index.remove_path(Path::new("tracked.txt")).unwrap();
        index.add_path(Path::new("renamed.txt")).unwrap();
        index.write().unwrap();
        let files = list_changes(root).unwrap();
        let renamed = files.iter().find(|f| f.path == "renamed.txt").unwrap();
        assert_eq!(renamed.status, "renamed");
        assert_eq!(renamed.previous_path.as_deref(), Some("tracked.txt"));
        let patch = file_diff(root, "renamed.txt", ChangeLayer::Staged)
            .unwrap()
            .patch;
        assert!(patch.contains("rename from tracked.txt"));
        assert!(patch.contains("rename to renamed.txt"));
        fs::write(root.join("name[1].txt"), "literal-match\n").unwrap();
        fs::write(root.join("name1.txt"), "must-not-appear\n").unwrap();
        let patch = file_diff(root, "name[1].txt", ChangeLayer::Untracked)
            .unwrap()
            .patch;
        assert!(patch.contains("literal-match"));
        assert!(!patch.contains("must-not-appear"));
    }

    #[test]
    fn binary_and_large_patches_have_bounded_previews() {
        let (dir, _) = fixture();
        let root = dir.path();
        fs::write(root.join("image.bin"), [0, 1, 2, 3]).unwrap();
        let binary = file_diff(root, "image.bin", ChangeLayer::Untracked).unwrap();
        assert!(binary.binary);
        fs::write(root.join("large.txt"), "x".repeat(MAX_PATCH + 1000)).unwrap();
        let large = file_diff(root, "large.txt", ChangeLayer::Untracked).unwrap();
        assert!(large.truncated);
        assert!(large.patch.len() <= MAX_PATCH);
    }

    #[test]
    fn reads_the_task_worktree_without_mixing_in_source_repo_changes() {
        let (dir, _) = fixture();
        let worktrees = tempfile::tempdir().unwrap();
        let manager = crate::WorktreeManager::new(dir.path(), worktrees.path());
        let ticket = holdpoint_core::Ticket {
            id: "TASK-1".into(),
            ..Default::default()
        };
        let task = manager
            .create_for_ticket(&ticket, "task/diff-test")
            .unwrap();
        fs::write(dir.path().join("tracked.txt"), "source-only\n").unwrap();
        fs::write(task.join("tracked.txt"), "task-only\n").unwrap();
        let patch = file_diff(
            &manager.existing_for_ticket(&ticket.id).unwrap(),
            "tracked.txt",
            ChangeLayer::Unstaged,
        )
        .unwrap()
        .patch;
        assert!(patch.contains("task-only"));
        assert!(!patch.contains("source-only"));
    }

    #[cfg(unix)]
    #[test]
    fn symlink_preview_does_not_read_its_external_target() {
        let (dir, _) = fixture();
        let outside = tempfile::tempdir().unwrap();
        let secret = outside.path().join("outside.txt");
        fs::write(&secret, "external-contents-must-not-appear").unwrap();
        std::os::unix::fs::symlink(&secret, dir.path().join("link")).unwrap();
        let patch = file_diff(dir.path(), "link", ChangeLayer::Untracked)
            .unwrap()
            .patch;
        assert!(!patch.contains("external-contents-must-not-appear"));
        assert!(patch.contains("120000"));
    }
}
