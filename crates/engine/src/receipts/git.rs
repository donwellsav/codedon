//! The argv-only git reader/writer used by the receipt lifecycle.
//!
//! Every call is `Command::new("git")` with an argument vector: no shell, no string interpolation of
//! user input, `GIT_TERMINAL_PROMPT=0`, a bounded timeout, and output caps. Commit ids are validated
//! as hex before they reach an argument (research §6.3). Attaching evidence must work with the
//! user's own git configuration, so the binary is invoked, never reimplemented with libgit2.

use std::path::{Path, PathBuf};
use std::time::Duration;

/// The notes ref receipt attachments live on.
pub const NOTES_REF: &str = "refs/notes/receipts";
/// The temp ref a safe fetch writes to (never overwrites the local notes ref).
pub const NOTES_REMOTE_REF: &str = "refs/notes/receipts.remote";
/// The refspec the engine suggests for a one-click fetch.
pub const FETCH_REFSPEC: &str = "+refs/notes/*:refs/notes/*";
/// The per-command timeout.
pub const GIT_TIMEOUT: Duration = Duration::from_secs(15);
/// The stdout/stderr cap per command.
pub const GIT_OUTPUT_CAP: usize = 4 * 1024 * 1024;

/// Why a git operation failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GitError {
    /// `git` is not on PATH.
    #[error("git is not available on PATH")]
    Unavailable,
    /// The directory is not inside a git work tree.
    #[error("the workspace is not a git work tree")]
    NotARepo,
    /// The command failed (exit code + message).
    #[error("git {command} failed: {detail}")]
    Failed {
        /// The subcommand.
        command: String,
        /// The safe detail.
        detail: String,
    },
    /// The command exceeded its timeout.
    #[error("git timed out")]
    Timeout,
    /// The input was refused before reaching git.
    #[error("{0}")]
    Refused(String),
}

/// The observed repository state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoState {
    /// The work-tree root.
    pub root: PathBuf,
    /// `HEAD`'s commit, when the repo has one.
    pub commit: Option<String>,
    /// `HEAD^{tree}`, when the repo has a commit.
    pub tree: Option<String>,
    /// True when `git status --porcelain` is non-empty.
    pub dirty: bool,
}

/// The output of one git invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitOutput {
    /// Exit status code.
    pub code: i32,
    /// Stdout bytes (capped).
    pub stdout: Vec<u8>,
    /// Stderr bytes (capped).
    pub stderr: Vec<u8>,
}

impl GitOutput {
    /// Stdout as a trimmed UTF-8 string.
    #[must_use]
    pub fn stdout_text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).trim().to_string()
    }

    /// True for exit code 0.
    #[must_use]
    pub fn ok(&self) -> bool {
        self.code == 0
    }
}

/// Validate a git object id: 40 or 64 lowercase hex characters. Anything else is refused before it
/// can reach an argv.
#[must_use]
pub fn valid_oid(value: &str) -> bool {
    (value.len() == 40 || value.len() == 64) && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Run one git command in `root`.
pub async fn run(root: &Path, args: &[&str], stdin: Option<&[u8]>) -> Result<GitOutput, GitError> {
    for arg in args {
        if arg.contains('\0') {
            return Err(GitError::Refused("a git argument contains NUL".to_string()));
        }
    }
    let mut command = tokio::process::Command::new("git");
    command
        .args(args)
        .current_dir(root)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ASKPASS", "echo")
        .env("GCM_INTERACTIVE", "never")
        .stdin(if stdin.is_some() {
            std::process::Stdio::piped()
        } else {
            std::process::Stdio::null()
        })
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    codedon_core::process::hide_console_tokio(&mut command);
    let mut child = command.spawn().map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            GitError::Unavailable
        } else {
            GitError::Failed {
                command: args.join(" "),
                detail: error.to_string(),
            }
        }
    })?;
    if let Some(bytes) = stdin {
        use tokio::io::AsyncWriteExt as _;
        if let Some(mut pipe) = child.stdin.take() {
            pipe.write_all(bytes)
                .await
                .map_err(|error| GitError::Failed {
                    command: args.join(" "),
                    detail: error.to_string(),
                })?;
            pipe.shutdown().await.ok();
        }
    }
    let output = tokio::time::timeout(GIT_TIMEOUT, child.wait_with_output())
        .await
        .map_err(|_| GitError::Timeout)?
        .map_err(|error| GitError::Failed {
            command: args.join(" "),
            detail: error.to_string(),
        })?;
    let mut stdout = output.stdout;
    let mut stderr = output.stderr;
    stdout.truncate(GIT_OUTPUT_CAP);
    stderr.truncate(GIT_OUTPUT_CAP);
    Ok(GitOutput {
        code: output.status.code().unwrap_or(-1),
        stdout,
        stderr,
    })
}

fn failure(command: &str, output: &GitOutput) -> GitError {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let detail = stderr.trim();
    let detail = if detail.is_empty() {
        format!("exit code {}", output.code)
    } else {
        detail.to_string()
    };
    GitError::Failed {
        command: command.to_string(),
        detail,
    }
}

/// Read the repository state for a workspace root.
pub async fn read_repo(root: &Path) -> Result<RepoState, GitError> {
    let toplevel = run(root, &["rev-parse", "--show-toplevel"], None).await?;
    if !toplevel.ok() {
        return Err(GitError::NotARepo);
    }
    let root = PathBuf::from(toplevel.stdout_text());
    let inside = run(&root, &["rev-parse", "--is-inside-work-tree"], None).await?;
    if !inside.ok() || inside.stdout_text() != "true" {
        return Err(GitError::NotARepo);
    }
    let head = run(&root, &["rev-parse", "--verify", "HEAD"], None).await?;
    let (commit, tree) = if head.ok() {
        let commit = head.stdout_text();
        let tree = run(&root, &["rev-parse", "HEAD^{tree}"], None).await?;
        (
            (!commit.is_empty()).then_some(commit),
            tree.ok()
                .then(|| tree.stdout_text())
                .filter(|text| !text.is_empty()),
        )
    } else {
        (None, None)
    };
    // The engine's own workspace marker (`.codedon/`) is not part of the user's change; excluding
    // it is what makes a registered workspace's clean commit receipt attachable at all.
    let status = run(
        &root,
        &[
            "status",
            "--porcelain",
            "-z",
            "--untracked-files=all",
            "--",
            ".",
            ":(exclude).codedon",
        ],
        None,
    )
    .await?;
    Ok(RepoState {
        root,
        commit,
        tree,
        dirty: !status.stdout.is_empty(),
    })
}

/// The state of one recorded commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommitState {
    /// The commit exists in this repository.
    Present,
    /// The commit does not exist.
    Missing,
    /// The commit exists but is not an ancestor of `HEAD` (a rewrite orphaned it).
    Orphaned,
    /// The repository has no commits / no recorded commit.
    NotGit,
    /// The state could not be determined (git failed unexpectedly).
    Unknown,
}

/// Read a recorded commit's state.
pub async fn commit_state(root: &Path, commit: Option<&str>) -> CommitState {
    let Some(commit) = commit else {
        return CommitState::NotGit;
    };
    if !valid_oid(commit) {
        return CommitState::Missing;
    }
    let exists = match run(
        root,
        &["cat-file", "-e", &format!("{commit}^{{commit}}")],
        None,
    )
    .await
    {
        Ok(output) => output.ok(),
        Err(_) => return CommitState::NotGit,
    };
    if !exists {
        return CommitState::Missing;
    }
    match run(root, &["merge-base", "--is-ancestor", commit, "HEAD"], None).await {
        Ok(output) if output.ok() => CommitState::Present,
        Ok(_) => CommitState::Orphaned,
        Err(GitError::Unavailable | GitError::NotARepo) => CommitState::NotGit,
        Err(_) => CommitState::Unknown,
    }
}

/// True when the repository has a `refs/notes/receipts` ref.
pub async fn has_notes_ref(root: &Path) -> bool {
    run(root, &["rev-parse", "--verify", NOTES_REF], None)
        .await
        .is_ok_and(|output| output.ok())
}

/// The note attached to `commit`, if any (the raw bytes).
pub async fn read_note(root: &Path, commit: &str) -> Result<Option<Vec<u8>>, GitError> {
    if !valid_oid(commit) {
        return Err(GitError::Refused(
            "the commit is not a hex object id".to_string(),
        ));
    }
    let output = run(root, &["notes", "--ref=receipts", "show", commit], None).await?;
    if output.ok() {
        Ok(Some(output.stdout))
    } else if String::from_utf8_lossy(&output.stderr).contains("no note found") {
        Ok(None)
    } else {
        Err(failure("notes show", &output))
    }
}

/// Append one JSONL record to the note on `commit` (`--no-separator` keeps strict JSONL).
pub async fn append_note(root: &Path, commit: &str, line: &[u8]) -> Result<(), GitError> {
    if !valid_oid(commit) {
        return Err(GitError::Refused(
            "the commit is not a hex object id".to_string(),
        ));
    }
    let output = run(
        root,
        &[
            "notes",
            "--ref=receipts",
            "append",
            "--no-separator",
            "-F",
            "-",
            commit,
        ],
        Some(line),
    )
    .await?;
    if output.ok() {
        Ok(())
    } else {
        Err(failure("notes append", &output))
    }
}

/// How many notes the receipts ref carries.
pub async fn notes_count(root: &Path) -> u64 {
    match run(root, &["notes", "--ref=receipts", "list"], None).await {
        Ok(output) if output.ok() => {
            u64::try_from(output.stdout.iter().filter(|b| **b == b'\n').count()).unwrap_or(u64::MAX)
        }
        _ => 0,
    }
}

/// Fetch the receipts notes ref into a **temp** ref (never over the local one), then merge with the
/// built-in `cat_sort_uniq` strategy so concurrent JSONL lines all survive.
pub async fn fetch_and_merge_notes(root: &Path) -> Result<String, GitError> {
    let fetch = run(
        root,
        &[
            "fetch",
            "origin",
            &format!("{NOTES_REF}:{NOTES_REMOTE_REF}"),
        ],
        None,
    )
    .await?;
    if !fetch.ok() {
        return Err(failure("fetch notes", &fetch));
    }
    let merge = run(
        root,
        &[
            "-c",
            "notes.mergeStrategy=cat_sort_uniq",
            "notes",
            "--ref=receipts",
            "merge",
            NOTES_REMOTE_REF,
        ],
        None,
    )
    .await?;
    if !merge.ok() {
        return Err(failure("notes merge", &merge));
    }
    Ok(
        "fetched refs/notes/receipts into refs/notes/receipts.remote and merged with cat_sort_uniq"
            .to_string(),
    )
}

/// Push the receipts notes ref explicitly (never on save; the push is its own action).
pub async fn push_notes(root: &Path) -> Result<String, GitError> {
    let output = run(root, &["push", "--no-verify", "origin", NOTES_REF], None).await?;
    if output.ok() {
        Ok("pushed refs/notes/receipts to origin".to_string())
    } else {
        let detail = String::from_utf8_lossy(&output.stderr);
        if detail.contains("rejected")
            || detail.contains("fetch first")
            || detail.contains("non-fast-forward")
        {
            Err(GitError::Refused(
                "the remote notes ref moved; fetch + merge + push (receipt_notes_conflict)"
                    .to_string(),
            ))
        } else {
            Err(failure("push notes", &output))
        }
    }
}

/// Whether the remote fetch configuration already includes the notes ref.
pub async fn fetch_refspec_configured(root: &Path) -> bool {
    match run(root, &["config", "--get-all", "remote.origin.fetch"], None).await {
        Ok(output) if output.ok() => String::from_utf8_lossy(&output.stdout)
            .lines()
            .any(|line| line.contains("refs/notes")),
        _ => false,
    }
}

/// The notes-head signature state: `unsigned`, `valid`, or `unverifiable`.
///
/// Measured fact (research §6.1/§6.4): without `gpg.ssh.allowedSignersFile`, a signed commit reports
/// `%G?=N` and `verify-commit` exits 1 with **no output** — indistinguishable from unsigned by exit
/// code alone. The raw commit object is read to tell "present but unverifiable" from "absent".
pub async fn notes_head_signature(root: &Path) -> String {
    let head = match run(root, &["rev-parse", "--verify", NOTES_REF], None).await {
        Ok(output) if output.ok() => output.stdout_text(),
        _ => return "unsigned".to_string(),
    };
    let raw = match run(root, &["cat-file", "-p", &head], None).await {
        Ok(output) if output.ok() => output.stdout,
        _ => return "unsigned".to_string(),
    };
    let has_signature = raw.windows(7).any(|window| window == b"gpgsig ");
    if !has_signature {
        return "unsigned".to_string();
    }
    let verify = run(root, &["verify-commit", &head], None).await;
    match verify {
        Ok(output) if output.ok() => "valid".to_string(),
        _ => "unverifiable".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::{GitError, NOTES_REF, valid_oid};

    #[test]
    fn object_ids_are_validated_before_they_reach_an_argv() {
        assert!(valid_oid(&"a".repeat(40)));
        assert!(valid_oid(&"0123456789abcdef".repeat(4)));
        assert!(!valid_oid("HEAD"));
        assert!(!valid_oid("--exec=evil"));
        assert!(!valid_oid(&"g".repeat(40)));
        assert!(!valid_oid(""));
    }

    #[test]
    fn the_notes_ref_is_pinned() {
        assert_eq!(NOTES_REF, "refs/notes/receipts");
    }

    #[test]
    fn a_refused_argument_is_a_typed_error() {
        let error = GitError::Refused("x".to_string());
        assert!(error.to_string().contains("x"));
    }
}
