//! Git-worktree isolation for parallel agent sessions.
//!
//! Each worktree session gets a real `git worktree` checkout on its own branch. The adapter works
//! in that checkout; applying the session commits its changes and merges the branch into the
//! workspace's current branch. A dirty target, a merge conflict or a non-git workspace fails with a
//! typed sentence and leaves the worktree intact for review — no silent overwrite.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::{AgentError, AgentErrorCode};

/// Worktrees live under `<data>/agent-worktrees`.
pub const AGENT_WORKTREE_ROOT: &str = "agent-worktrees";

/// One session's git worktree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Worktree {
    /// The session id (the branch suffix).
    pub id: String,
    /// The worktree checkout.
    pub path: PathBuf,
    /// The trusted workspace root.
    pub root: PathBuf,
    /// `codedon/agent/<id>`.
    pub branch: String,
}

/// Run git without a shell and return stdout, or a typed error with stderr.
fn git(directory: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(directory)
        .args(args)
        .output()
        .map_err(|error| format!("could not run git: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(stderr.trim().to_string());
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

/// Git with an explicit identity for the bookkeeping commit/merge.
fn git_identity(directory: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(directory)
        .arg("-c")
        .arg("user.name=codedon-agent")
        .arg("-c")
        .arg("user.email=agent@codedon.invalid")
        .args(args)
        .output()
        .map_err(|error| format!("could not run git: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(stderr.trim().to_string());
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

fn sanitize_id(id: &str) -> String {
    id.chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '-' || character == '_' {
                character
            } else {
                '-'
            }
        })
        .collect()
}

/// Create `<data>/agent-worktrees/<id>` on branch `codedon/agent/<id>` from the workspace HEAD.
pub fn create(data_dir: &Path, root: &Path, id: &str) -> Result<Worktree, AgentError> {
    if !root.join(".git").exists() {
        return Err(AgentError::new(
            AgentErrorCode::StageFailed,
            "the workspace is not a git work tree; choose a staged copy instead",
        ));
    }
    let safe = sanitize_id(id);
    let branch = format!("codedon/agent/{safe}");
    let path = data_dir.join(AGENT_WORKTREE_ROOT).join(&safe);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| {
            AgentError::new(
                AgentErrorCode::StageFailed,
                format!("could not create the worktree directory: {error}"),
            )
        })?;
    }
    if path.exists() {
        return Err(AgentError::new(
            AgentErrorCode::StageFailed,
            format!("the worktree path already exists: {}", path.display()),
        ));
    }
    let path_text = path.display().to_string();
    git(
        root,
        &["worktree", "add", "-b", &branch, &path_text, "HEAD"],
    )
    .map_err(|message| {
        AgentError::new(
            AgentErrorCode::StageFailed,
            format!("could not create the git worktree: {message}"),
        )
    })?;
    Ok(Worktree {
        id: safe,
        path,
        root: root.to_path_buf(),
        branch,
    })
}

/// The changed paths in the worktree (tracked and untracked), sorted.
pub fn changed_paths(worktree: &Worktree) -> Result<Vec<String>, AgentError> {
    let status = git(
        &worktree.path,
        &["status", "--porcelain=v1", "--untracked-files=all"],
    )
    .map_err(|message| {
        AgentError::new(
            AgentErrorCode::StageFailed,
            format!("could not read the worktree status: {message}"),
        )
    })?;
    let mut paths: Vec<String> = status
        .lines()
        .filter(|line| line.len() > 3)
        .map(|line| {
            let path = line[3..].to_string();
            path.rsplit(" -> ")
                .next()
                .unwrap_or(&path)
                .trim_matches('"')
                .to_string()
        })
        .collect();
    paths.sort();
    paths.dedup();
    Ok(paths)
}

fn unmerged_paths(root: &Path) -> Vec<String> {
    git(root, &["diff", "--name-only", "--diff-filter=U"])
        .map(|text| {
            text.lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Commit the worktree changes and merge its branch into the workspace's current branch.
///
/// The workspace must be clean: an uncommitted target is refused rather than merged into. On a
/// conflict the merge is aborted (`git merge --abort`) so the target is untouched, and the
/// worktree remains for review.
pub fn apply(worktree: &Worktree) -> Result<Vec<String>, AgentError> {
    let changed = changed_paths(worktree)?;
    if changed.is_empty() {
        return Ok(Vec::new());
    }
    // A dirty target cannot be attributed to the agent or safely merged.
    let target_status = git(
        &worktree.root,
        &["status", "--porcelain=v1", "--untracked-files=all"],
    )
    .map_err(|message| {
        AgentError::new(
            AgentErrorCode::StageFailed,
            format!("could not read the workspace status: {message}"),
        )
    })?;
    // The engine's own `.codedon/` metadata is not user work. Everything else is.
    let user_dirty = target_status
        .lines()
        .filter(|line| line.len() > 3)
        .any(|line| !line[3..].starts_with(".codedon/"));
    if user_dirty {
        return Err(AgentError::new(
            AgentErrorCode::MergeConflict,
            "the workspace has uncommitted changes; commit or stash them before applying an agent \
             worktree (nothing was merged)",
        ));
    }
    git(&worktree.path, &["add", "-A"]).map_err(|message| {
        AgentError::new(
            AgentErrorCode::StageFailed,
            format!("could not stage the agent changes: {message}"),
        )
    })?;
    git_identity(
        &worktree.path,
        &[
            "commit",
            "-m",
            &format!("codedon agent {}: session changes", worktree.id),
        ],
    )
    .map_err(|message| {
        AgentError::new(
            AgentErrorCode::StageFailed,
            format!("could not commit the agent changes: {message}"),
        )
    })?;
    let merged = git_identity(
        &worktree.root,
        &[
            "merge",
            "--no-ff",
            "--no-edit",
            "-m",
            &format!(
                "merge codedon agent {} (attribution: {})",
                worktree.id, worktree.branch
            ),
            &worktree.branch,
        ],
    );
    if let Err(message) = merged {
        let mut conflicts = unmerged_paths(&worktree.root);
        let _ = git(&worktree.root, &["merge", "--abort"]);
        conflicts.sort();
        conflicts.dedup();
        let detail = if conflicts.is_empty() {
            message
        } else {
            format!("{message}; conflicting paths: {}", conflicts.join(", "))
        };
        return Err(AgentError::new(
            AgentErrorCode::MergeConflict,
            format!("the agent branch did not merge: {detail}"),
        ));
    }
    Ok(changed)
}

/// Remove the worktree and its branch (never applies changes).
pub fn discard(worktree: &Worktree) -> Result<(), AgentError> {
    let path_text = worktree.path.display().to_string();
    let _ = git(
        &worktree.root,
        &["worktree", "remove", "--force", &path_text],
    );
    let _ = git(&worktree.root, &["branch", "-D", &worktree.branch]);
    if worktree.path.exists() {
        // The worktree is registered with git; a manual remove would leave metadata. Report it.
        return Err(AgentError::new(
            AgentErrorCode::StageFailed,
            format!(
                "the worktree could not be removed: {}",
                worktree.path.display()
            ),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{changed_paths, create, discard};
    use std::process::Command;

    fn git(directory: &std::path::Path, args: &[&str]) {
        let status = Command::new("git")
            .arg("-C")
            .arg(directory)
            .args(args)
            .status()
            .expect("git");
        assert!(status.success());
    }

    fn repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("repo");
        git(dir.path(), &["init"]);
        git(dir.path(), &["config", "user.name", "Test"]);
        git(
            dir.path(),
            &["config", "user.email", "test@example.invalid"],
        );
        std::fs::write(dir.path().join("a.txt"), "one\n").expect("a");
        git(dir.path(), &["add", "."]);
        git(dir.path(), &["commit", "-m", "seed"]);
        dir
    }

    #[test]
    fn a_worktree_is_isolated_and_its_changes_are_reported() {
        let repo = repo();
        let data = tempfile::tempdir().expect("data");
        let worktree = create(data.path(), repo.path(), "sess-1").expect("worktree");
        assert!(worktree.path.is_dir());
        assert_eq!(worktree.branch, "codedon/agent/sess-1");
        std::fs::write(worktree.path.join("a.txt"), "two\n").expect("write");
        std::fs::write(worktree.path.join("b.txt"), "new\n").expect("new");
        assert_eq!(
            changed_paths(&worktree).expect("changed"),
            vec!["a.txt".to_string(), "b.txt".to_string()]
        );
        discard(&worktree).expect("discard");
        assert!(!worktree.path.exists());
    }

    #[test]
    fn a_worktree_on_a_non_git_workspace_is_refused() {
        let workspace = tempfile::tempdir().expect("workspace");
        let data = tempfile::tempdir().expect("data");
        let error = create(data.path(), workspace.path(), "sess-1").expect_err("not git");
        assert_eq!(error.code, crate::AgentErrorCode::StageFailed);
    }
}
