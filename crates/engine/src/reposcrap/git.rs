//! The argv-only git child boundary for one scrapbook.
//!
//! Every git invocation is a `tokio::process::Command` with an explicit argv (never a shell), a
//! cleared prompt (`GIT_TERMINAL_PROMPT=0`), and a bounded wall clock / captured output. The
//! caller supplies the repository directory; no path ever comes from a request body, so a request
//! can only reach the clone the scrapbook owns.
//!
//! Errors map onto the contract vocabulary: a missing `git` is [`ErrorCode::GitUnavailable`], a
//! timeout is [`ErrorCode::GitTimeout`], an over-budget capture is [`ErrorCode::GitOutputLimit`],
//! and a non-zero exit is [`ErrorCode::GitError`] (its stderr is returned in the value, so the job
//! result can carry the honest last line).

use std::path::Path;
use std::time::Duration;

use codedon_api::ErrorCode;
use tokio::process::Command;

/// The most bytes captured from one git command (8 MiB, the same cap the SCM routes use).
pub const MAX_GIT_OUTPUT: usize = 8 * 1024 * 1024;

/// One finished git command.
#[derive(Debug, Clone)]
pub struct GitOutput {
    /// The command's exit code (`None` when it was killed by a signal).
    pub code: Option<i32>,
    /// stdout (bounded by [`MAX_GIT_OUTPUT`]).
    pub stdout: Vec<u8>,
    /// stderr (lossy UTF-8, bounded).
    pub stderr: String,
}

impl GitOutput {
    /// True when git exited 0.
    #[must_use]
    pub fn success(&self) -> bool {
        self.code == Some(0)
    }

    /// stdout as lossy UTF-8, trimmed.
    #[must_use]
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).trim().to_string()
    }

    /// The last non-empty stderr line (the honest failure sentence for a job result).
    #[must_use]
    pub fn last_error_line(&self) -> String {
        self.stderr
            .lines()
            .map(str::trim)
            .rfind(|line| !line.is_empty())
            .unwrap_or("git exited non-zero")
            .to_string()
    }
}

/// Run one git command in `cwd` with a wall-clock deadline.
///
/// The output is read on a blocking task and capped; a command that exceeds the deadline is
/// killed and reported as [`ErrorCode::GitTimeout`]. A missing binary is
/// [`ErrorCode::GitUnavailable`].
pub async fn run(
    arguments: &[String],
    cwd: Option<&Path>,
    timeout: Duration,
) -> Result<GitOutput, ErrorCode> {
    let mut command = Command::new("git");
    command
        .args(arguments)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_LFS_SKIP_SMUDGE", "1")
        .env_remove("GIT_ASKPASS")
        .env_remove("SSH_ASKPASS")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    codedon_core::process::hide_console_tokio(&mut command);
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    let child = command.spawn().map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            ErrorCode::GitUnavailable
        } else {
            ErrorCode::GitError
        }
    })?;
    let collected = tokio::time::timeout(timeout, child.wait_with_output()).await;
    let output = match collected {
        Ok(Ok(output)) => output,
        Ok(Err(_)) => return Err(ErrorCode::GitError),
        Err(_) => return Err(ErrorCode::GitTimeout),
    };
    if output.stdout.len() > MAX_GIT_OUTPUT || output.stderr.len() > MAX_GIT_OUTPUT {
        return Err(ErrorCode::GitOutputLimit);
    }
    Ok(GitOutput {
        code: output.status.code(),
        stdout: output.stdout,
        stderr: String::from_utf8_lossy(&output.stderr).to_string(),
    })
}

/// `git rev-parse HEAD` in `repo`.
pub async fn head_commit(repo: &Path) -> Result<String, ErrorCode> {
    let output = run(
        &[
            "-C".to_string(),
            display(repo),
            "rev-parse".to_string(),
            "HEAD".to_string(),
        ],
        None,
        Duration::from_secs(30),
    )
    .await?;
    if !output.success() {
        return Err(ErrorCode::GitError);
    }
    let sha = output.text();
    if sha.is_empty() || !sha.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(ErrorCode::GitError);
    }
    Ok(sha)
}

/// The commit's committer date as a canonical RFC 3339 UTC string.
pub async fn commit_date(repo: &Path, commit: &str) -> Result<String, ErrorCode> {
    let output = run(
        &[
            "-C".to_string(),
            display(repo),
            "log".to_string(),
            "-1".to_string(),
            "--format=%ct".to_string(),
            commit.to_string(),
            "--".to_string(),
        ],
        None,
        Duration::from_secs(30),
    )
    .await?;
    if !output.success() {
        return Err(ErrorCode::GitError);
    }
    let seconds = output
        .text()
        .parse::<i64>()
        .map_err(|_| ErrorCode::GitError)?;
    let stamp =
        codedon_model::Timestamp::from_unix_seconds(seconds).map_err(|_| ErrorCode::GitError)?;
    Ok(stamp.format())
}

/// The branch name HEAD points at, falling back to `main`/`master` style detection.
pub async fn current_branch(repo: &Path) -> Result<String, ErrorCode> {
    let output = run(
        &[
            "-C".to_string(),
            display(repo),
            "rev-parse".to_string(),
            "--abbrev-ref".to_string(),
            "HEAD".to_string(),
        ],
        None,
        Duration::from_secs(30),
    )
    .await?;
    if !output.success() {
        return Err(ErrorCode::GitError);
    }
    let branch = output.text();
    if branch.is_empty() || branch == "HEAD" {
        return Err(ErrorCode::GitError);
    }
    Ok(branch)
}

/// The tracked upstream ref (`@{u}`), falling back to `origin/<branch>`.
pub async fn upstream_ref(repo: &Path, branch: &str) -> Option<String> {
    let tracked = run(
        &[
            "-C".to_string(),
            display(repo),
            "rev-parse".to_string(),
            "--abbrev-ref".to_string(),
            "--symbolic-full-name".to_string(),
            "@{u}".to_string(),
        ],
        None,
        Duration::from_secs(30),
    )
    .await
    .ok()?;
    if tracked.success() {
        let reference = tracked.text();
        if !reference.is_empty() {
            return Some(reference);
        }
    }
    let fallback = format!("origin/{branch}");
    let exists = run(
        &[
            "-C".to_string(),
            display(repo),
            "rev-parse".to_string(),
            "--verify".to_string(),
            "--quiet".to_string(),
            fallback.clone(),
        ],
        None,
        Duration::from_secs(30),
    )
    .await
    .ok()?;
    exists.success().then_some(fallback)
}

/// Resolve a ref to a commit sha.
pub async fn resolve(repo: &Path, reference: &str) -> Result<String, ErrorCode> {
    let output = run(
        &[
            "-C".to_string(),
            display(repo),
            "rev-parse".to_string(),
            "--verify".to_string(),
            format!("{reference}^{{commit}}"),
        ],
        None,
        Duration::from_secs(30),
    )
    .await?;
    if !output.success() {
        return Err(ErrorCode::GitError);
    }
    Ok(output.text())
}

/// True when `ancestor` is an ancestor of `descendant` (`git merge-base --is-ancestor`).
pub async fn is_ancestor(repo: &Path, ancestor: &str, descendant: &str) -> Result<bool, ErrorCode> {
    let output = run(
        &[
            "-C".to_string(),
            display(repo),
            "merge-base".to_string(),
            "--is-ancestor".to_string(),
            ancestor.to_string(),
            descendant.to_string(),
        ],
        None,
        Duration::from_secs(60),
    )
    .await?;
    match output.code {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(ErrorCode::GitError),
    }
}

/// `git diff --name-status <old>..<new>` as `(status, path)` pairs (bounded by the output cap).
pub async fn name_status(
    repo: &Path,
    old: &str,
    new: &str,
) -> Result<Vec<(String, String)>, ErrorCode> {
    let output = run(
        &[
            "-C".to_string(),
            display(repo),
            "diff".to_string(),
            "--name-status".to_string(),
            "--no-renames".to_string(),
            format!("{old}..{new}"),
            "--".to_string(),
        ],
        None,
        Duration::from_secs(120),
    )
    .await?;
    if !output.success() {
        return Err(ErrorCode::GitError);
    }
    Ok(output
        .text()
        .lines()
        .filter_map(|line| {
            let mut parts = line.splitn(2, '\t');
            let status = parts.next()?.trim().to_string();
            let path = parts.next()?.trim().to_string();
            (!status.is_empty() && !path.is_empty()).then_some((status, path))
        })
        .collect())
}

/// `git diff --numstat <old>..<new>` as `(insertions, deletions)`.
pub async fn numstat(repo: &Path, old: &str, new: &str) -> Result<(u64, u64), ErrorCode> {
    let output = run(
        &[
            "-C".to_string(),
            display(repo),
            "diff".to_string(),
            "--numstat".to_string(),
            format!("{old}..{new}"),
            "--".to_string(),
        ],
        None,
        Duration::from_secs(120),
    )
    .await?;
    if !output.success() {
        return Err(ErrorCode::GitError);
    }
    let mut insertions = 0u64;
    let mut deletions = 0u64;
    for line in output.text().lines() {
        let mut parts = line.split('\t');
        let added = parts.next().and_then(|value| value.parse::<u64>().ok());
        let removed = parts.next().and_then(|value| value.parse::<u64>().ok());
        if let (Some(added), Some(removed)) = (added, removed) {
            insertions = insertions.saturating_add(added);
            deletions = deletions.saturating_add(removed);
        }
    }
    Ok((insertions, deletions))
}

/// The absolute path of `repo` as a lossy string for an argv element.
fn display(repo: &Path) -> String {
    repo.to_string_lossy().to_string()
}
