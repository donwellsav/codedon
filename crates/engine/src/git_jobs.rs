//! Durable remote jobs: the engine-side composition for `POST /v1/git/fetch|pull|push`.
//!
//! The remote verbs used to occupy one bounded request. They are now **B3 jobs** (schema revision
//! 31): the route preflights the plan (no network), submits the exact argv to the durable
//! `JobRunner` and answers `202 Accepted` with the `JobView`. From then on the ordinary job
//! machinery owns the work:
//!
//! * the **log** is git's own progress (`GET /v1/jobs/{id}/log`), so a slow remote streams instead
//!   of blocking a request;
//! * **cancel** kills the child tree, **retry** re-runs the same argv with the same prompt-free
//!   environment, and a crash mid-verb recovers as `interrupted` — never as success;
//! * after the row settles this module **scrubs the log** of credentials, derives the typed
//!   refusal the synchronous verb used to return (`git_auth_failed`, `git_diverged`,
//!   `git_non_fast_forward`, …), publishes `git.changed` on a successful ref move and writes the
//!   audit row.
//!
//! The hook is attached to every settled `git` kind row (not only the ones this request
//! submitted), so a retried remote job is finalized by the same rules. It parses the stored
//! redacted argv, which is the only fact a retry carries.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use codedon_api::{
    ErrorCode, GitRemoteJobResponse, GitRemoteJobResultResponse, GitRemoteOperationView,
    GitRemoteRefusalView, GitRemoteResponse, GitRemoteStepView,
};
use codedon_core::git::{self, GitErrorKind, GitRepo, RemoteOperation, RemotePlan};
use codedon_jobs::log::{self, LogCache};
use codedon_jobs::runner::{JobRow, JobSpec};
use codedon_model::{
    EventPayload, EventType, GitChangedEventPayload, JobPhase, Workspace, WorkspaceId,
};
use codedon_storage::{AuditRecord, Write, WriteHandle};

use crate::http::registry::now_timestamp;

/// The B3 job kind every remote verb is submitted under (interactive admission class).
pub const REMOTE_JOB_KIND: &str = "git";

/// The operation and targets parsed back out of a stored git argv.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteArg {
    /// The verb.
    pub operation: RemoteOperation,
    /// The remote name.
    pub remote: String,
    /// The branch, for a pull/push.
    pub branch: Option<String>,
}

/// The job spec for one resolved remote plan: `git <plan argv>` with the prompt-free environment
/// and the network clock the synchronous verb used.
#[must_use]
pub fn spec(workspace: &Workspace, plan: &RemotePlan) -> JobSpec {
    let mut argv: Vec<String> = Vec::with_capacity(plan.argv.len() + 1);
    argv.push("git".to_string());
    argv.extend(plan.argv.iter().cloned());
    JobSpec::task(
        Some(workspace.id.clone()),
        argv,
        PathBuf::from(workspace.root.path().as_str()),
        format!("workspace:{}", workspace.id),
    )
    .with_kind(REMOTE_JOB_KIND)
    .with_label(format!("git {} {}", plan.operation.as_str(), plan.remote))
    .with_env(git::network_env())
    .with_timeout(git::REMOTE_TIMEOUT)
}

/// Parse the operation/remote/branch back out of a stored git argv.
///
/// The argv is `git` + the plan's argv (or a retried copy of it), so this is exact — it never
/// guesses for an arbitrary git command and returns `None` for anything that is not one of the
/// three network verbs.
#[must_use]
pub fn parse_remote_argv(argv: &[String]) -> Option<RemoteArg> {
    let mut rest = argv;
    if rest
        .first()
        .is_some_and(|program| program == "git" || program.ends_with("git.exe"))
    {
        rest = &rest[1..];
    }
    let operation = RemoteOperation::parse(rest.first()?).ok()?;
    let positional: Vec<&str> = rest
        .iter()
        .skip(1)
        .filter(|arg| !arg.starts_with('-'))
        .map(String::as_str)
        .collect();
    match operation {
        RemoteOperation::Fetch => Some(RemoteArg {
            operation,
            remote: positional.last()?.to_string(),
            branch: None,
        }),
        RemoteOperation::Pull => {
            if positional.len() < 2 {
                return None;
            }
            Some(RemoteArg {
                operation,
                remote: positional[positional.len() - 2].to_string(),
                branch: positional.last().map(|branch| (*branch).to_string()),
            })
        }
        RemoteOperation::Push => {
            let remote = positional.first()?;
            let spec = positional.last()?;
            let branch = spec
                .strip_prefix("HEAD:")
                .or_else(|| spec.strip_prefix("refs/heads/"))
                .map(str::to_string);
            Some(RemoteArg {
                operation,
                remote: (*remote).to_string(),
                branch,
            })
        }
    }
}

/// The 202 body for a submitted remote job.
#[must_use]
pub fn accepted(
    workspace: &WorkspaceId,
    plan: &RemotePlan,
    job: codedon_api::JobView,
) -> GitRemoteJobResponse {
    GitRemoteJobResponse {
        workspace: workspace.clone(),
        operation: operation_view(plan.operation),
        remote: plan.remote.clone(),
        branch: plan.branch.clone(),
        ahead: plan.ahead,
        behind: plan.behind,
        job,
    }
}

/// Map a `GitErrorKind` onto its wire error code (the one place both the synchronous preflight
/// and the settled-job classification use).
#[must_use]
pub fn error_code(kind: GitErrorKind) -> ErrorCode {
    match kind {
        GitErrorKind::Unavailable => ErrorCode::GitUnavailable,
        GitErrorKind::NotRepository => ErrorCode::GitNotRepository,
        GitErrorKind::InvalidPath => ErrorCode::InvalidPath,
        GitErrorKind::ProtectedPath => ErrorCode::GitProtectedPath,
        GitErrorKind::SecretPath => ErrorCode::FileSecretRefused,
        GitErrorKind::PathNotFound => ErrorCode::FileNotFound,
        GitErrorKind::InvalidRequest => ErrorCode::InvalidRequest,
        GitErrorKind::InvalidBranch => ErrorCode::GitInvalidBranch,
        GitErrorKind::EmptyMessage => ErrorCode::GitEmptyMessage,
        GitErrorKind::MessageTooLong => ErrorCode::GitInvalidMessage,
        GitErrorKind::NothingToCommit => ErrorCode::GitNothingToCommit,
        GitErrorKind::HunkConflict => ErrorCode::GitHunkConflict,
        GitErrorKind::InvalidDecision => ErrorCode::GitInvalidDecision,
        GitErrorKind::InvalidHunkDecision => ErrorCode::GitInvalidHunk,
        GitErrorKind::BinaryFile => ErrorCode::BinaryFile,
        GitErrorKind::PatchTooLarge => ErrorCode::GitPatchTooLarge,
        GitErrorKind::Stale => ErrorCode::GitStale,
        GitErrorKind::Timeout => ErrorCode::GitTimeout,
        GitErrorKind::Failed => ErrorCode::GitError,
        GitErrorKind::CheckoutFailed => ErrorCode::GitCheckoutFailed,
        GitErrorKind::OutputLimit => ErrorCode::GitOutputLimit,
        GitErrorKind::NoRemote => ErrorCode::GitNoRemote,
        GitErrorKind::NoUpstream => ErrorCode::GitNoUpstream,
        GitErrorKind::DetachedHead => ErrorCode::GitDetachedHead,
        GitErrorKind::AuthFailed => ErrorCode::GitAuthFailed,
        GitErrorKind::Diverged => ErrorCode::GitDiverged,
        GitErrorKind::NonFastForward => ErrorCode::GitNonFastForward,
        GitErrorKind::RemoteRejected => ErrorCode::GitRemoteRejected,
        GitErrorKind::InvalidRevision => ErrorCode::GitInvalidRevision,
        GitErrorKind::InvalidRemote => ErrorCode::GitInvalidRemote,
        GitErrorKind::BranchNotFound => ErrorCode::GitBranchNotFound,
        GitErrorKind::BranchExists => ErrorCode::GitBranchExists,
        GitErrorKind::BranchCheckedOut => ErrorCode::GitBranchCheckedOut,
        GitErrorKind::BranchNotMerged => ErrorCode::GitBranchNotMerged,
        GitErrorKind::InvalidTag => ErrorCode::GitInvalidTag,
        GitErrorKind::TagExists => ErrorCode::GitTagExists,
        GitErrorKind::TagNotFound => ErrorCode::GitTagNotFound,
        GitErrorKind::InvalidWorktreePath => ErrorCode::GitWorktreeInvalidPath,
        GitErrorKind::WorktreeExists => ErrorCode::GitWorktreeExists,
        GitErrorKind::WorktreeNotFound => ErrorCode::GitWorktreeNotFound,
        GitErrorKind::WorktreeLocked => ErrorCode::GitWorktreeLocked,
        GitErrorKind::WorktreeDirty => ErrorCode::GitWorktreeDirty,
        GitErrorKind::WorktreeCurrent => ErrorCode::GitWorktreeCurrent,
        GitErrorKind::SubmoduleUnavailable => ErrorCode::GitSubmoduleUnavailable,
        GitErrorKind::SubmoduleNotFound => ErrorCode::GitSubmoduleNotFound,
        GitErrorKind::NoOperationInProgress => ErrorCode::GitNoOperation,
        GitErrorKind::OperationMismatch => ErrorCode::GitOperationMismatch,
        GitErrorKind::NotConflicted => ErrorCode::GitNotConflicted,
        GitErrorKind::ConflictMarkers => ErrorCode::GitConflictMarkers,
        GitErrorKind::ConflictUnresolved => ErrorCode::GitConflictUnresolved,
        GitErrorKind::ConflictUnsupported => ErrorCode::GitConflictUnsupported,
        GitErrorKind::ConflictTooLarge => ErrorCode::GitConflictTooLarge,
    }
}

/// The wire word for a verb.
#[must_use]
pub fn operation_view(operation: RemoteOperation) -> GitRemoteOperationView {
    match operation {
        RemoteOperation::Fetch => GitRemoteOperationView::Fetch,
        RemoteOperation::Pull => GitRemoteOperationView::Pull,
        RemoteOperation::Push => GitRemoteOperationView::Push,
    }
}

/// The typed refusal of a **failed** settled remote job, discovered from its log.
///
/// A cancelled or interrupted job has no refusal: its phase already says the work is not known to
/// have failed for a remote reason, and `interrupted` must never be dressed up as a code.
#[must_use]
pub fn refusal(row: &JobRow, log: &str) -> Option<GitRemoteRefusalView> {
    if row.phase != JobPhase::Failed {
        return None;
    }
    let arg = parse_remote_argv(&row.argv_redacted)?;
    let timed_out = row
        .result
        .as_ref()
        .and_then(|result| result.get("timed_out"))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let failure = git::classify_remote_failure(arg.operation, row.exit_code, log, timed_out)?;
    Some(GitRemoteRefusalView {
        code: error_code(failure.kind()),
        message: failure.message().to_string(),
        exit_code: failure.exit_code(),
        stderr: failure.stderr().map(str::to_string),
    })
}

/// The successful outcome of a settled remote job.
///
/// `ahead`/`behind` are read **now** (after the operation) from the repository; they are the
/// observed drift, not a replay of the preflight. The progress lines are the job log's own lines
/// with credentials redacted.
#[must_use]
pub fn outcome(workspace: &Workspace, row: &JobRow, log: &str) -> Option<GitRemoteResponse> {
    if row.phase != JobPhase::Succeeded {
        return None;
    }
    let arg = parse_remote_argv(&row.argv_redacted)?;
    let repo = GitRepo::open(Path::new(workspace.root.path().as_str())).ok();
    let position = repo
        .as_ref()
        .and_then(|repo| repo.remote_position(&arg.remote).ok());
    let (up_to_date, updated) = git::remote_progress_from_log(arg.operation, log);
    let (steps, steps_truncated) = git::remote_steps_from_log(arg.operation, log);
    Some(GitRemoteResponse {
        workspace: workspace.id.clone(),
        operation: operation_view(arg.operation),
        remote: arg.remote,
        branch: arg.branch,
        ahead: position.as_ref().map_or(0, |position| position.ahead),
        behind: position.as_ref().map_or(0, |position| position.behind),
        up_to_date,
        updated,
        steps: steps
            .into_iter()
            .map(|step| GitRemoteStepView {
                stage: step.stage,
                line: step.line,
            })
            .collect(),
        steps_truncated,
        duration_ms: row.elapsed_ms().unwrap_or(0),
    })
}

/// Build the `GET /v1/git/remote-jobs/{id}` body for one persisted/live job.
#[must_use]
pub fn result(
    workspace: &Workspace,
    job: codedon_api::JobView,
    row: &JobRow,
    log: &str,
) -> Option<GitRemoteJobResultResponse> {
    let arg = parse_remote_argv(&job.argv)?;
    let settled = job.phase != "queued" && job.phase != "running";
    let mut response = GitRemoteJobResultResponse {
        workspace: workspace.id.clone(),
        operation: operation_view(arg.operation),
        remote: arg.remote,
        branch: arg.branch,
        job,
        settled,
        outcome: None,
        refusal: None,
    };
    if settled {
        response.outcome = outcome(workspace, row, log);
        response.refusal = refusal(row, log);
    }
    Some(response)
}

/// The finalization hook for one settled `git` job: scrub the log, classify, audit and publish.
///
/// Runs after the terminal row was committed and the `job.phase` frame was published (the row and
/// the SSE frame are already consistent); everything here is best-effort observability and never
/// rewrites the phase.
pub async fn after_settle(
    core: Arc<codedon_core::Core>,
    writer: Option<WriteHandle>,
    data_dir: PathBuf,
    log_cache: Arc<Mutex<LogCache>>,
    row: JobRow,
) {
    let Some(arg) = parse_remote_argv(&row.argv_redacted) else {
        return;
    };
    let path = log::log_path(&data_dir, &row.id);
    let log_path = path.clone();
    let log_text = tokio::task::spawn_blocking(move || scrub_log(&log_path, &log_cache))
        .await
        .unwrap_or_default();
    let timed_out = row
        .result
        .as_ref()
        .and_then(|result| result.get("timed_out"))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let failure = if row.phase == JobPhase::Failed {
        git::classify_remote_failure(arg.operation, row.exit_code, &log_text, timed_out)
    } else {
        None
    };
    let (up_to_date, _updated) = git::remote_progress_from_log(arg.operation, &log_text);
    if let Some(writer) = writer {
        let Some(at) = now_timestamp().ok() else {
            return;
        };
        let record = AuditRecord {
            at,
            kind: "git.remote".to_string(),
            detail: Some(serde_json::json!({
                "workspace": row.workspace.as_ref().map(ToString::to_string),
                "operation": arg.operation.as_str(),
                "remote": arg.remote,
                "branch": arg.branch,
                "job": row.id.as_str(),
                "phase": row.phase.as_str(),
                "exit_code": row.exit_code,
                "timed_out": timed_out,
                "up_to_date": up_to_date,
                "refusal": failure.as_ref().map(|failure| error_code(failure.kind()).as_str()),
            })),
            session_id: None,
        };
        if let Err(error) = writer.execute(Write::AppendAudit(record)).await {
            tracing::warn!(code = error.code(), "git.remote.audit_failed");
        }
    }
    if row.phase == JobPhase::Succeeded {
        let event = EventPayload::Git(GitChangedEventPayload {
            workspace: row.workspace.clone(),
            operation: arg.operation.event_operation().to_string(),
            path: None,
        });
        if let Err(error) =
            core.bus()
                .publish_event(EventType::GitChanged, row.workspace.clone(), event)
        {
            tracing::warn!(error = %error, "git.remote.changed_event_failed");
        }
    }
}

/// Read a job log, redact credentials from every line and write it back when anything changed.
///
/// The log cache is invalidated while the file is rewritten, so a later `GET /v1/jobs/{id}/log`
/// reopens the scrubbed file instead of serving the stale handle. Returns the scrubbed text (which
/// is also what the result route classifies).
fn scrub_log(path: &Path, cache: &Arc<Mutex<LogCache>>) -> String {
    let Ok(bytes) = std::fs::read(path) else {
        return String::new();
    };
    let text = String::from_utf8_lossy(&bytes).to_string();
    let scrubbed: String = {
        let mut out = String::with_capacity(text.len());
        for line in text.split_inclusive('\n') {
            let (body, newline) = match line.strip_suffix('\n') {
                Some(body) => (body, true),
                None => (line, false),
            };
            out.push_str(&git::redact_credentials(body));
            if newline {
                out.push('\n');
            }
        }
        out
    };
    if let Ok(mut guard) = cache.lock() {
        guard.invalidate(path);
    }
    if scrubbed != text {
        let temporary = path.with_extension("log.tmp");
        if std::fs::write(&temporary, scrubbed.as_bytes()).is_ok()
            && std::fs::rename(&temporary, path).is_err()
        {
            let _ = std::fs::remove_file(&temporary);
        }
    }
    scrubbed
}

/// The workspace a job belongs to (the result route's only way to find the repository).
#[must_use]
pub fn job_workspace(core: &codedon_core::Core, job: &codedon_api::JobView) -> Option<Workspace> {
    let id = WorkspaceId::parse(job.workspace.as_deref()?).ok()?;
    core.workspace(&id).ok()
}
