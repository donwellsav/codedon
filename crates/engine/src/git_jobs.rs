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
    GitRemoteRefusalView, GitRemoteResponse, GitRemoteStepView, GitSubmoduleActionView,
    GitSubmoduleJobResponse,
};
use codedon_core::git::{
    self, GitErrorKind, GitRepo, RemoteOperation, RemotePlan, SubmoduleAction, SubmoduleActionPlan,
};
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

/// The submodule action and path parsed back out of a stored git argv.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubmoduleArg {
    /// The verb.
    pub action: SubmoduleAction,
    /// The scoped submodule path, when the argv named one.
    pub path: Option<String>,
}

/// The job spec for one resolved submodule plan: `git <plan argv>` with the prompt-free environment
/// (an update initializes and fetches submodules) and the wall clock the synchronous verb used.
#[must_use]
pub fn submodule_spec(workspace: &Workspace, plan: &SubmoduleActionPlan) -> JobSpec {
    let mut argv: Vec<String> = Vec::with_capacity(plan.argv.len() + 1);
    argv.push("git".to_string());
    argv.extend(plan.argv.iter().cloned());
    let label = match &plan.path {
        Some(path) => format!("git submodule {} -- {path}", plan.action.as_str()),
        None => format!("git submodule {}", plan.action.as_str()),
    };
    JobSpec::task(
        Some(workspace.id.clone()),
        argv,
        PathBuf::from(workspace.root.path().as_str()),
        format!("workspace:{}", workspace.id),
    )
    .with_kind(REMOTE_JOB_KIND)
    .with_label(label)
    .with_env(git::network_env())
    .with_timeout(match plan.action {
        // An update may fetch for an uninitialized submodule; init/sync are local config writes.
        SubmoduleAction::Update => git::REMOTE_TIMEOUT,
        SubmoduleAction::Init | SubmoduleAction::Sync => git::GIT_TIMEOUT,
    })
}

/// Parse a submodule action/path back out of a stored git argv.
///
/// The argv is `git submodule <action> [flags] [-- <path>]`, so this is exact: it returns `None`
/// for any other git command and never guesses for a path that was not after `--`.
#[must_use]
pub fn parse_submodule_argv(argv: &[String]) -> Option<SubmoduleArg> {
    let mut rest = argv;
    if rest
        .first()
        .is_some_and(|program| program == "git" || program.ends_with("git.exe"))
    {
        rest = &rest[1..];
    }
    if rest.first()? != "submodule" {
        return None;
    }
    let action = SubmoduleAction::parse(rest.get(1)?).ok()?;
    let path = rest
        .iter()
        .position(|arg| arg == "--")
        .and_then(|index| rest.get(index + 1))
        .cloned();
    Some(SubmoduleArg { action, path })
}

/// The 202 body for a submitted submodule job.
#[must_use]
pub fn accepted_submodule(
    workspace: &WorkspaceId,
    plan: &SubmoduleActionPlan,
    job: codedon_api::JobView,
) -> GitSubmoduleJobResponse {
    GitSubmoduleJobResponse {
        workspace: workspace.clone(),
        action: submodule_action_view(plan.action),
        path: plan.path.clone(),
        job,
    }
}

/// The wire word for a submodule action.
#[must_use]
pub fn submodule_action_view(action: SubmoduleAction) -> GitSubmoduleActionView {
    match action {
        SubmoduleAction::Init => GitSubmoduleActionView::Init,
        SubmoduleAction::Update => GitSubmoduleActionView::Update,
        SubmoduleAction::Sync => GitSubmoduleActionView::Sync,
    }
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
/// rewrites the phase. The stored argv is the only fact a retried job carries, so the hook parses
/// it and dispatches: a network verb gets the typed outcome, a submodule action gets its audit and
/// refresh signal (schema revision 45 — the submodule verbs are durable jobs too).
pub async fn after_settle(
    core: Arc<codedon_core::Core>,
    writer: Option<WriteHandle>,
    data_dir: PathBuf,
    log_cache: Arc<Mutex<LogCache>>,
    row: JobRow,
) {
    if let Some(arg) = parse_remote_argv(&row.argv_redacted) {
        finalize_remote(core, writer, data_dir, log_cache, row, arg).await;
    } else if let Some(arg) = parse_submodule_argv(&row.argv_redacted) {
        finalize_submodule(core, writer, data_dir, log_cache, row, arg).await;
    }
}

/// The remote-verb half of [`after_settle`]: scrub, classify the typed refusal, audit, publish.
async fn finalize_remote(
    core: Arc<codedon_core::Core>,
    writer: Option<WriteHandle>,
    data_dir: PathBuf,
    log_cache: Arc<Mutex<LogCache>>,
    row: JobRow,
    arg: RemoteArg,
) {
    let log_text = scrubbed_log(&data_dir, &log_cache, &row).await;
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

/// The submodule-action half of [`after_settle`]: scrub, audit and publish `git.changed`.
///
/// There is no typed refusal here: a failed/cancelled `git submodule` job reports its real phase,
/// exit code and log, and the repository truth is the listing (`GET /v1/git/submodules`), never a
/// guessed code. A successful action publishes the refresh signal; a cancelled or failed one does
/// not claim the repository changed in a known way.
async fn finalize_submodule(
    core: Arc<codedon_core::Core>,
    writer: Option<WriteHandle>,
    data_dir: PathBuf,
    log_cache: Arc<Mutex<LogCache>>,
    row: JobRow,
    arg: SubmoduleArg,
) {
    let _log_text = scrubbed_log(&data_dir, &log_cache, &row).await;
    let timed_out = row
        .result
        .as_ref()
        .and_then(|result| result.get("timed_out"))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    if let Some(writer) = writer {
        let Some(at) = now_timestamp().ok() else {
            return;
        };
        let record = AuditRecord {
            at,
            kind: "git.submodule".to_string(),
            detail: Some(serde_json::json!({
                "workspace": row.workspace.as_ref().map(ToString::to_string),
                "action": arg.action.as_str(),
                "path": arg.path.clone(),
                "job": row.id.as_str(),
                "phase": row.phase.as_str(),
                "exit_code": row.exit_code,
                "timed_out": timed_out,
            })),
            session_id: None,
        };
        if let Err(error) = writer.execute(Write::AppendAudit(record)).await {
            tracing::warn!(code = error.code(), "git.submodule.audit_failed");
        }
    }
    if row.phase == JobPhase::Succeeded {
        let event = EventPayload::Git(GitChangedEventPayload {
            workspace: row.workspace.clone(),
            operation: format!("submodule-{}", arg.action.as_str()),
            path: arg.path,
        });
        if let Err(error) =
            core.bus()
                .publish_event(EventType::GitChanged, row.workspace.clone(), event)
        {
            tracing::warn!(error = %error, "git.submodule.changed_event_failed");
        }
    }
}

/// Read a settled job's log, redact credentials from every line and write it back when it changed.
async fn scrubbed_log(data_dir: &Path, log_cache: &Arc<Mutex<LogCache>>, row: &JobRow) -> String {
    let path = log::log_path(data_dir, &row.id);
    let cache = Arc::clone(log_cache);
    tokio::task::spawn_blocking(move || scrub_log(&path, &cache))
        .await
        .unwrap_or_default()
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
