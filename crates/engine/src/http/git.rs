//! `/v1/git` handlers (schema revision 15, phase B8.1): the SCM panel's engine surface.
//!
//! Every handler resolves a registered workspace to a real folder, opens it as a git work tree
//! through `codedon-core`'s argv-only [`codedon_core::git`] module, and runs the blocking git call
//! on `spawn_blocking`. The request deadline and the 64-request concurrency cap bound how many of
//! those can be in flight; the module's own 30 s per-invocation clock bounds each one.
//!
//! Reads (`status`, `diff`, `hunks`, `log`, `branches`) need only a registered workspace. Writes
//! (`hunks` decisions, stage, unstage, commit, checkout) need **trust**, like every other mutation,
//! and are audited as a `git.changed` event (the UI's refresh signal) after they succeed.
//!
//! The stale guards, confinement, secret refusal and caps are core's (see the module docs); this
//! file only maps them to the one error envelope and to the contract types.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use codedon_api::ErrorCode;
use codedon_api::git::{
    GitAttributionConfidenceView, GitAttributionView, GitBranchView, GitBranchesQuery,
    GitBranchesResponse, GitCheckoutRequest, GitCheckoutResponse, GitCommitRequest,
    GitCommitResponse, GitCommitView, GitDecisionTargetView, GitDiffQuery, GitDiffResponse,
    GitFileEncodingView, GitFileInfoResponse, GitFileStatusView, GitHunkDecisionRequest,
    GitHunkDecisionResponse, GitHunkDecisionView, GitHunkFileView, GitHunkLineKindView,
    GitHunkLineView, GitHunkView, GitHunksLimitsView, GitHunksQuery, GitHunksResponse,
    GitInfoQuery, GitLineDecisionRequest, GitLineDecisionResponse, GitLogQuery, GitLogResponse,
    GitOutlineQuery, GitOutlineResponse, GitOutlineSymbolView, GitPathTarget, GitSideInfoView,
    GitStageRequest, GitStageResponse, GitStatusFileView, GitStatusQuery, GitStatusResponse,
    GitStatusSummaryView, GitUnstageRequest, GitUnstageResponse,
};
use codedon_core::git::{
    self, DecisionTarget, FileEncoding, FileSideInfo, GitError, GitErrorKind, GitFileStatus,
    GitRepo, HunkDecision, HunkLineKind, LineSelection, RepoPath, ReviewFile, ReviewHunk,
};
use codedon_model::{
    EventPayload, EventType, FileDigest, GitChangedEventPayload, RootRelativePath, Workspace,
    WorkspaceId,
};

use crate::http::AppState;
use crate::http::error;
use crate::http::extract::{ApiJson, ApiQuery};

/// `GET /v1/git/status`.
pub const GIT_STATUS_PATH: &str = "/v1/git/status";
/// `GET /v1/git/diff`.
pub const GIT_DIFF_PATH: &str = "/v1/git/diff";
/// `GET /v1/git/hunks`.
pub const GIT_HUNKS_PATH: &str = "/v1/git/hunks";
/// `POST /v1/git/hunks`.
pub const GIT_HUNK_DECISION_PATH: &str = "/v1/git/hunks";
/// `POST /v1/git/stage`.
pub const GIT_STAGE_PATH: &str = "/v1/git/stage";
/// `POST /v1/git/unstage`.
pub const GIT_UNSTAGE_PATH: &str = "/v1/git/unstage";
/// `POST /v1/git/commit`.
pub const GIT_COMMIT_PATH: &str = "/v1/git/commit";
/// `POST /v1/git/checkout`.
pub const GIT_CHECKOUT_PATH: &str = "/v1/git/checkout";
/// `GET /v1/git/log`.
pub const GIT_LOG_PATH: &str = "/v1/git/log";
/// `GET /v1/git/branches`.
pub const GIT_BRANCHES_PATH: &str = "/v1/git/branches";
/// `GET /v1/git/info` (gap phase, schema revision 27): the SCM inspector's Info tab.
pub const GIT_INFO_PATH: &str = "/v1/git/info";
/// `POST /v1/git/lines` (gap phase, schema revision 27): per-line stage/unstage/discard.
pub const GIT_LINE_DECISION_PATH: &str = "/v1/git/lines";
/// `GET /v1/git/outline` (gap phase, schema revision 27): the tree-sitter fallback outline.
pub const GIT_OUTLINE_PATH: &str = "/v1/git/outline";

/// The fixed attribution note (the reference product's wording, kept verbatim so the labelled
/// heuristic reads the same in both products).
pub const GIT_ATTRIBUTION_NOTE: &str = "a path is linked to an agent session when the engine wrote it (confirmed) or when a reported write-tool location changed during that session's turn (likely); the agent runs as the user, so this is a hint, not proof";

fn git_refused(failure: GitError) -> Response {
    let code = match failure.kind() {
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
    };
    let mut details: BTreeMap<String, serde_json::Value> = BTreeMap::new();
    if let Some(path) = failure.path() {
        details.insert("path".to_string(), serde_json::json!(path));
    }
    if let Some(hunk_id) = failure.hunk_id() {
        details.insert("hunk_id".to_string(), serde_json::json!(hunk_id));
    }
    if let Some(exit_code) = failure.exit_code() {
        details.insert("exit_code".to_string(), serde_json::json!(exit_code));
    }
    if let Some(stderr) = failure.stderr() {
        details.insert("stderr".to_string(), serde_json::json!(stderr));
    }
    if let Some(expected) = failure.expected() {
        details.insert("expected".to_string(), serde_json::json!(expected));
    }
    if let Some(current) = failure.current() {
        details.insert("current".to_string(), serde_json::json!(current));
    }
    if matches!(code, ErrorCode::GitError | ErrorCode::GitUnavailable) {
        tracing::warn!(
            code = %code,
            error = %failure,
            "git.request_failed"
        );
    } else {
        tracing::info!(
            code = %code,
            error = %failure,
            "git.request_refused"
        );
    }
    error::error_response_details(code, failure.message(), details)
}

/// Resolve a workspace id to its registered summary (unknown → `workspace_not_found`).
fn resolve_workspace(state: &AppState, workspace: &WorkspaceId) -> Result<Workspace, Response> {
    state.core.workspace(workspace).map_err(error::core_error)
}

/// Open the workspace root as a git work tree (blocking).
fn open_repo(workspace: &Workspace) -> Result<GitRepo, GitError> {
    let root = PathBuf::from(workspace.root.path().as_str());
    GitRepo::open(&root)
}

/// Run one blocking git call, flattening a panicking worker into a typed 500.
async fn run_blocking<T, F>(work: F) -> Result<T, Response>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, GitError> + Send + 'static,
{
    match tokio::task::spawn_blocking(work).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(failure)) => Err(git_refused(failure)),
        Err(join_error) => {
            tracing::error!(error = %join_error, "git.worker_join_failed");
            Err(error::error_response(
                ErrorCode::Internal,
                "the git worker did not finish cleanly",
            ))
        }
    }
}

/// Mutations need trust, exactly like every other write path.
fn require_trust(workspace: &Workspace) -> Result<(), Response> {
    if workspace.trusted {
        return Ok(());
    }
    Err(error::error_response(
        ErrorCode::WorkspaceNotTrusted,
        format!(
            "workspace {} is not trusted; git mutations are refused until it is",
            workspace.id
        ),
    ))
}

/// Publish the UI's refresh signal after a successful mutation. A publish failure is logged, never
/// turned into a failed mutation (the mutation already happened; the poll still recovers).
fn publish_changed(
    state: &AppState,
    workspace: &WorkspaceId,
    operation: &str,
    path: Option<&RepoPath>,
) {
    let event = EventPayload::Git(GitChangedEventPayload {
        workspace: Some(workspace.clone()),
        operation: operation.to_string(),
        path: path.map(|path| path.as_str().to_string()),
    });
    if let Err(error) =
        state
            .core
            .bus()
            .publish_event(EventType::GitChanged, Some(workspace.clone()), event)
    {
        tracing::warn!(
            error = %error,
            operation,
            "git.changed_event_failed"
        );
    }
}

fn status_view(status: GitFileStatus) -> GitFileStatusView {
    match status {
        GitFileStatus::Added => GitFileStatusView::Added,
        GitFileStatus::Modified => GitFileStatusView::Modified,
        GitFileStatus::Deleted => GitFileStatusView::Deleted,
        GitFileStatus::Renamed => GitFileStatusView::Renamed,
        GitFileStatus::Copied => GitFileStatusView::Copied,
        GitFileStatus::TypeChanged => GitFileStatusView::TypeChanged,
        GitFileStatus::Unmerged => GitFileStatusView::Unmerged,
        GitFileStatus::Untracked => GitFileStatusView::Untracked,
        GitFileStatus::Ignored => GitFileStatusView::Ignored,
        GitFileStatus::Unknown => GitFileStatusView::Unknown,
    }
}

fn line_kind_view(kind: HunkLineKind) -> GitHunkLineKindView {
    match kind {
        HunkLineKind::Context => GitHunkLineKindView::Context,
        HunkLineKind::Added => GitHunkLineKindView::Added,
        HunkLineKind::Removed => GitHunkLineKindView::Removed,
    }
}

fn hunk_view(hunk: &ReviewHunk) -> GitHunkView {
    GitHunkView {
        id: hunk.id.clone(),
        header: hunk.header.clone(),
        old_start: hunk.old_start,
        old_lines: hunk.old_lines,
        new_start: hunk.new_start,
        new_lines: hunk.new_lines,
        lines: hunk
            .lines
            .iter()
            .map(|line| GitHunkLineView {
                kind: line_kind_view(line.kind),
                text: line.text.clone(),
                no_newline: line.no_newline,
            })
            .collect(),
    }
}

fn decision_view(decision: HunkDecision) -> GitHunkDecisionView {
    match decision {
        HunkDecision::Stage => GitHunkDecisionView::Stage,
        HunkDecision::Unstage => GitHunkDecisionView::Unstage,
        HunkDecision::Discard => GitHunkDecisionView::Discard,
    }
}

fn decision_from_view(view: GitHunkDecisionView) -> HunkDecision {
    match view {
        GitHunkDecisionView::Stage => HunkDecision::Stage,
        GitHunkDecisionView::Unstage => HunkDecision::Unstage,
        GitHunkDecisionView::Discard => HunkDecision::Discard,
    }
}

fn target_view(target: DecisionTarget) -> GitDecisionTargetView {
    match target {
        DecisionTarget::Index => GitDecisionTargetView::Index,
        DecisionTarget::Worktree => GitDecisionTargetView::Worktree,
    }
}

fn encoding_view(encoding: FileEncoding) -> GitFileEncodingView {
    match encoding {
        FileEncoding::Utf8 => GitFileEncodingView::Utf8,
        FileEncoding::Utf16Le => GitFileEncodingView::Utf16le,
        FileEncoding::Utf16Be => GitFileEncodingView::Utf16be,
        FileEncoding::Binary => GitFileEncodingView::Binary,
        FileEncoding::Unknown => GitFileEncodingView::Unknown,
        FileEncoding::Absent => GitFileEncodingView::Absent,
    }
}

fn side_info_view(side: FileSideInfo) -> GitSideInfoView {
    GitSideInfoView {
        changed: side.changed,
        status: status_view(side.status),
        added: side.added,
        removed: side.removed,
    }
}

fn repo_paths(targets: &[GitPathTarget]) -> Result<Vec<RepoPath>, Response> {
    targets
        .iter()
        .map(|target| {
            RepoPath::parse(target.path.as_str()).map_err(|failure| {
                // The contract type already refused `..`/absolute; this catches VCS/secret names.
                git_refused(failure)
            })
        })
        .collect()
}

/// Attach the heuristic agent attribution to one hunk file, when a live session links it.
async fn attribution_for(
    state: &AppState,
    workspace: &Workspace,
    file: &ReviewFile,
) -> Option<codedon_agents::AttributionRecord> {
    let root = PathBuf::from(workspace.root.path().as_str());
    let absolute = root.join(file.path.as_str());
    state.agents.service().attribution_for(&absolute).await
}

fn apply_attribution(
    file: &ReviewFile,
    record: Option<&codedon_agents::AttributionRecord>,
) -> GitHunkFileView {
    let base = GitHunkFileView {
        path: RootRelativePath::parse(file.path.as_str()).expect("core git path is root-relative"),
        old_path: file
            .old_path
            .as_ref()
            .and_then(|path| RootRelativePath::parse(path.as_str()).ok()),
        status: status_view(file.status),
        staged: file.staged,
        added: file.added,
        removed: file.removed,
        binary: file.binary,
        truncated: file.truncated,
        base_sha256: file.base_sha256.clone(),
        hunks: file.hunks.iter().map(hunk_view).collect(),
        agent_session: None,
        agent_session_confidence: None,
        agent_session_source: None,
        agent_session_at: None,
    };
    let Some(record) = record else {
        return base;
    };
    GitHunkFileView {
        agent_session: Some(record.session.clone()),
        agent_session_confidence: Some(if record.confidence == "confirmed" {
            GitAttributionConfidenceView::Confirmed
        } else {
            GitAttributionConfidenceView::Likely
        }),
        agent_session_source: Some(record.source.to_string()),
        agent_session_at: Some(record.at.clone()),
        ..base
    }
}

// ── reads ───────────────────────────────────────────────────────────────────────────────────

/// `GET /v1/git/status`.
pub async fn status(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<GitStatusQuery>,
) -> Response {
    let workspace = match resolve_workspace(&state, &query.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    let workspace_id = workspace.id.clone();
    let work = move || -> Result<GitStatusResponse, GitError> {
        let repo = open_repo(&workspace)?;
        let status = repo.status()?;
        Ok(GitStatusResponse {
            workspace: workspace_id,
            branch: status.branch,
            upstream: status.upstream,
            ahead: status.ahead,
            behind: status.behind,
            clean: status.clean,
            files: status
                .files
                .iter()
                .map(|row| GitStatusFileView {
                    path: RootRelativePath::parse(row.path.as_str())
                        .expect("core git path is root-relative"),
                    old_path: row
                        .old_path
                        .as_ref()
                        .and_then(|path| RootRelativePath::parse(path.as_str()).ok()),
                    status: status_view(row.status),
                    staged: row.staged,
                })
                .collect(),
            summary: GitStatusSummaryView {
                changed: status.summary.changed,
                staged: status.summary.staged,
                untracked: status.summary.untracked,
            },
            state_sha256: status.state_sha256,
            staged_sha256: status.staged_sha256,
        })
    };
    match run_blocking(work).await {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(response) => response,
    }
}

/// `GET /v1/git/diff`.
pub async fn diff(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<GitDiffQuery>,
) -> Response {
    let workspace = match resolve_workspace(&state, &query.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    let workspace_id = workspace.id.clone();
    let path = query.path.clone();
    let staged = query.staged;
    let context = query.context;
    let work = move || -> Result<GitDiffResponse, GitError> {
        let repo = open_repo(&workspace)?;
        let repo_path = RepoPath::parse(path.as_str())?;
        let diff = repo.diff(&repo_path, staged, context)?;
        Ok(GitDiffResponse {
            workspace: workspace_id,
            path: RootRelativePath::parse(diff.path.as_str())
                .expect("core git path is root-relative"),
            staged,
            patch: diff.patch,
            binary: diff.binary,
            truncated: diff.truncated,
            bytes: u64::try_from(diff.bytes).unwrap_or(u64::MAX),
            base_sha256: diff.base_sha256,
            hunks: diff.hunks.iter().map(hunk_view).collect(),
        })
    };
    match run_blocking(work).await {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(response) => response,
    }
}

/// The bounded hunk listing the `/v1/git/hunks` handler projects and attributes.
struct HunkListing {
    branch: Option<String>,
    files: Vec<ReviewFile>,
    total_hunks: usize,
    files_total: usize,
    files_truncated: bool,
    hunks_truncated: bool,
}

/// `GET /v1/git/hunks`.
pub async fn hunks(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<GitHunksQuery>,
) -> Response {
    let workspace = match resolve_workspace(&state, &query.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    let workspace_for_worker = workspace.clone();
    let work = move || -> Result<HunkListing, GitError> {
        let repo = open_repo(&workspace_for_worker)?;
        let listing = repo.hunks()?;
        Ok(HunkListing {
            branch: listing.branch,
            files: listing.files,
            total_hunks: listing.total_hunks,
            files_total: listing.files_total,
            files_truncated: listing.files_truncated,
            hunks_truncated: listing.hunks_truncated,
        })
    };
    let listing = match run_blocking(work).await {
        Ok(value) => value,
        Err(response) => return response,
    };
    let mut attributed = 0_u64;
    let mut rows = Vec::with_capacity(listing.files.len());
    for file in &listing.files {
        let record = attribution_for(&state, &workspace, file).await;
        if record.is_some() {
            attributed = attributed.saturating_add(1);
        }
        rows.push(apply_attribution(file, record.as_ref()));
    }
    let response = GitHunksResponse {
        workspace: workspace.id,
        branch: listing.branch,
        files: rows,
        total_hunks: u64::try_from(listing.total_hunks).unwrap_or(u64::MAX),
        files_total: u64::try_from(listing.files_total).unwrap_or(u64::MAX),
        files_truncated: listing.files_truncated,
        hunks_truncated: listing.hunks_truncated,
        limits: GitHunksLimitsView {
            files: u64::try_from(git::HUNK_FILES_MAX).unwrap_or(u64::MAX),
            hunks: u64::try_from(git::HUNK_ROWS_MAX).unwrap_or(u64::MAX),
            patch_bytes: u64::try_from(git::PATCH_MAX_BYTES).unwrap_or(u64::MAX),
        },
        attribution: GitAttributionView {
            source: "heuristic".to_string(),
            rows: attributed,
            note: GIT_ATTRIBUTION_NOTE.to_string(),
        },
        generated_at: crate::http::registry::now_timestamp().unwrap_or(state.started_at),
    };
    error::json_response(StatusCode::OK, &response)
}

/// `GET /v1/git/log`.
pub async fn log(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<GitLogQuery>,
) -> Response {
    let workspace = match resolve_workspace(&state, &query.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    let workspace_id = workspace.id.clone();
    let limit = query.limit.unwrap_or(git::LOG_LIMIT_DEFAULT);
    let work = move || -> Result<GitLogResponse, GitError> {
        let repo = open_repo(&workspace)?;
        let commits = repo.log(limit)?;
        Ok(GitLogResponse {
            workspace: workspace_id,
            commits: commits
                .into_iter()
                .map(|entry| GitCommitView {
                    sha: entry.sha,
                    short: entry.short,
                    author: entry.author,
                    date: entry.date,
                    subject: entry.subject,
                })
                .collect(),
        })
    };
    match run_blocking(work).await {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(response) => response,
    }
}

/// `GET /v1/git/branches`.
pub async fn branches(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<GitBranchesQuery>,
) -> Response {
    let workspace = match resolve_workspace(&state, &query.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    let workspace_id = workspace.id.clone();
    let work = move || -> Result<GitBranchesResponse, GitError> {
        let repo = open_repo(&workspace)?;
        let branches = repo.branches()?;
        Ok(GitBranchesResponse {
            workspace: workspace_id,
            current: branches.current,
            locals: branches
                .locals
                .into_iter()
                .map(|row| GitBranchView {
                    name: row.name,
                    ahead: row.ahead,
                    behind: row.behind,
                    current: row.current,
                })
                .collect(),
        })
    };
    match run_blocking(work).await {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(response) => response,
    }
}

// ── SCM inspector reads (gap phase, schema revision 27) ─────────────────────────────────────

/// `GET /v1/git/info`: the inspector's Info tab for one changed file.
pub async fn info(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<GitInfoQuery>,
) -> Response {
    let workspace = match resolve_workspace(&state, &query.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    let workspace_id = workspace.id.clone();
    let path = query.path.clone();
    let work = move || -> Result<GitFileInfoResponse, GitError> {
        let repo = open_repo(&workspace)?;
        let repo_path = RepoPath::parse(path.as_str())?;
        let info = repo.file_info(&repo_path)?;
        let language = codedon_index::Language::detect(&path);
        Ok(GitFileInfoResponse {
            workspace: workspace_id,
            path,
            status: status_view(info.status),
            language: if language == codedon_index::Language::Text {
                None
            } else {
                Some(language.id().to_string())
            },
            size: info.size,
            binary: info.binary,
            encoding: encoding_view(info.encoding),
            staged: side_info_view(info.staged),
            unstaged: side_info_view(info.unstaged),
        })
    };
    match run_blocking(work).await {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(response) => response,
    }
}

/// `GET /v1/git/outline`: the tree-sitter document-symbol fallback for the Outline tab.
///
/// The UI asks the language server first (the editor's `documentSymbol`); this route is the honest
/// answer when no server serves the file's language. It is a pure parse of the working copy.
pub async fn outline(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<GitOutlineQuery>,
) -> Response {
    let workspace = match resolve_workspace(&state, &query.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    let workspace_id = workspace.id.clone();
    let path = query.path.clone();
    let work = move || -> Result<GitOutlineResponse, GitError> {
        let repo = open_repo(&workspace)?;
        let repo_path = RepoPath::parse(path.as_str())?;
        let text = repo.read_text(&repo_path)?;
        let language = codedon_index::Language::detect(&path);
        let mut symbols = codedon_index::parser::SyntaxEngine::shared().symbols(language, &text);
        let truncated = symbols.len() > git::OUTLINE_SYMBOLS_MAX;
        symbols.truncate(git::OUTLINE_SYMBOLS_MAX);
        Ok(GitOutlineResponse {
            workspace: workspace_id,
            path,
            symbols: symbols
                .into_iter()
                .map(|symbol| GitOutlineSymbolView {
                    name: symbol.name,
                    kind: symbol.kind.as_str().to_string(),
                    level: u32::from(symbol.container.is_some()),
                    container: symbol.container,
                    line: symbol.line,
                })
                .collect(),
            source: "tree_sitter".to_string(),
            truncated,
        })
    };
    match run_blocking(work).await {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(response) => response,
    }
}

// ── line decisions (gap phase, schema revision 27) ─────────────────────────────────────────

/// `POST /v1/git/lines`: stage, unstage or discard the selected changed lines.
pub async fn decide_lines(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<GitLineDecisionRequest>,
) -> Response {
    let workspace = match resolve_workspace(&state, &request.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    if let Err(response) = require_trust(&workspace) {
        return response;
    }
    let workspace_id = workspace.id.clone();
    let path = request.path.clone();
    let staged = request.staged;
    let decision = decision_from_view(request.decision);
    let base = request.base_sha256.clone();
    let selection: Vec<LineSelection> = request
        .selection
        .iter()
        .map(|entry| LineSelection {
            hunk_id: entry.hunk_id.clone(),
            lines: entry.lines.clone(),
        })
        .collect();
    let work = move || -> Result<GitLineDecisionResponse, GitError> {
        let repo = open_repo(&workspace)?;
        let repo_path = RepoPath::parse(path.as_str())?;
        let outcome = repo.decide_lines(&repo_path, staged, decision, &selection, Some(&base))?;
        Ok(GitLineDecisionResponse {
            workspace: workspace_id,
            path,
            decision: decision_view(decision),
            applied: outcome.applied,
            target: target_view(outcome.target),
            staged: outcome.staged,
            lines: u64::from(outcome.lines),
        })
    };
    match run_blocking(work).await {
        Ok(response) => {
            publish_changed(
                &state,
                &request.workspace,
                &format!("line_{}", decision.as_str()),
                Some(&request_repo_path(&request.path)),
            );
            error::json_response(StatusCode::OK, &response)
        }
        Err(response) => response,
    }
}

// ── hunk decisions ─────────────────────────────────────────────────────────────────────────

/// `POST /v1/git/hunks`.
pub async fn decide_hunk(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<GitHunkDecisionRequest>,
) -> Response {
    let workspace = match resolve_workspace(&state, &request.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    if let Err(response) = require_trust(&workspace) {
        return response;
    }
    let workspace_id = workspace.id.clone();
    let path = request.path.clone();
    let hunk_id = request.hunk_id.clone();
    let decision = decision_from_view(request.decision);
    let base = request.base_sha256.clone();
    let work = move || -> Result<GitHunkDecisionResponse, GitError> {
        let repo = open_repo(&workspace)?;
        let repo_path = RepoPath::parse(path.as_str())?;
        let outcome = repo.decide_hunk(&repo_path, &hunk_id, decision, base.as_ref())?;
        Ok(GitHunkDecisionResponse {
            workspace: workspace_id,
            path,
            hunk_id,
            decision: decision_view(decision),
            applied: outcome.applied,
            already_staged: outcome.already_staged,
            staged: outcome.staged,
            target: target_view(outcome.target),
            hunk: hunk_view(&outcome.hunk),
        })
    };
    match run_blocking(work).await {
        Ok(response) => {
            publish_changed(
                &state,
                &request.workspace,
                decision.event_operation(),
                Some(&request_repo_path(&request.path)),
            );
            error::json_response(StatusCode::OK, &response)
        }
        Err(response) => response,
    }
}

fn request_repo_path(path: &RootRelativePath) -> RepoPath {
    RepoPath::parse(path.as_str()).expect("the contract path is already confined")
}

// ── whole-path mutations ───────────────────────────────────────────────────────────────────

/// `POST /v1/git/stage`.
pub async fn stage(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<GitStageRequest>,
) -> Response {
    let workspace = match resolve_workspace(&state, &request.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    if let Err(response) = require_trust(&workspace) {
        return response;
    }
    let paths = match repo_paths(&request.paths) {
        Ok(paths) => paths,
        Err(response) => return response,
    };
    let guards: Vec<(RepoPath, Option<FileDigest>)> = request
        .paths
        .iter()
        .map(|target| {
            (
                RepoPath::parse(target.path.as_str()).expect("pre-validated path"),
                target.base_sha256.clone(),
            )
        })
        .collect();
    let workspace_id = workspace.id.clone();
    let work = move || -> Result<GitStageResponse, GitError> {
        let repo = open_repo(&workspace)?;
        for (path, expected) in &guards {
            repo.verify_base(path, false, expected.as_ref())?;
        }
        let staged = repo.stage(&paths)?;
        Ok(GitStageResponse {
            workspace: workspace_id,
            staged: staged
                .iter()
                .map(|path| {
                    RootRelativePath::parse(path.as_str()).expect("core git path is root-relative")
                })
                .collect(),
        })
    };
    match run_blocking(work).await {
        Ok(response) => {
            publish_changed(&state, &request.workspace, "stage", None);
            error::json_response(StatusCode::OK, &response)
        }
        Err(response) => response,
    }
}

/// `POST /v1/git/unstage`.
pub async fn unstage(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<GitUnstageRequest>,
) -> Response {
    let workspace = match resolve_workspace(&state, &request.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    if let Err(response) = require_trust(&workspace) {
        return response;
    }
    let paths = match repo_paths(&request.paths) {
        Ok(paths) => paths,
        Err(response) => return response,
    };
    let guards: Vec<(RepoPath, Option<FileDigest>)> = request
        .paths
        .iter()
        .map(|target| {
            (
                RepoPath::parse(target.path.as_str()).expect("pre-validated path"),
                target.base_sha256.clone(),
            )
        })
        .collect();
    let workspace_id = workspace.id.clone();
    let work = move || -> Result<GitUnstageResponse, GitError> {
        let repo = open_repo(&workspace)?;
        for (path, expected) in &guards {
            repo.verify_base(path, true, expected.as_ref())?;
        }
        let unstaged = repo.unstage(&paths)?;
        Ok(GitUnstageResponse {
            workspace: workspace_id,
            unstaged: unstaged
                .iter()
                .map(|path| {
                    RootRelativePath::parse(path.as_str()).expect("core git path is root-relative")
                })
                .collect(),
        })
    };
    match run_blocking(work).await {
        Ok(response) => {
            publish_changed(&state, &request.workspace, "unstage", None);
            error::json_response(StatusCode::OK, &response)
        }
        Err(response) => response,
    }
}

/// `POST /v1/git/commit`.
pub async fn commit(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<GitCommitRequest>,
) -> Response {
    let workspace = match resolve_workspace(&state, &request.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    if let Err(response) = require_trust(&workspace) {
        return response;
    }
    let paths = match repo_paths(&request.paths) {
        Ok(paths) => paths,
        Err(response) => return response,
    };
    let workspace_id = workspace.id.clone();
    let message = request.message.clone();
    let amend = request.amend;
    let base = request.base_sha256.clone();
    let work = move || -> Result<GitCommitResponse, GitError> {
        let repo = open_repo(&workspace)?;
        let outcome = repo.commit(&message, amend, &paths, base.as_ref())?;
        Ok(GitCommitResponse {
            workspace: workspace_id,
            commit: outcome.commit,
            summary: outcome.summary,
            files_changed: outcome.files_changed,
            amended: outcome.amended,
        })
    };
    match run_blocking(work).await {
        Ok(response) => {
            publish_changed(&state, &request.workspace, "commit", None);
            error::json_response(StatusCode::OK, &response)
        }
        Err(response) => response,
    }
}

/// `POST /v1/git/checkout`.
pub async fn checkout(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<GitCheckoutRequest>,
) -> Response {
    let workspace = match resolve_workspace(&state, &request.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    if let Err(response) = require_trust(&workspace) {
        return response;
    }
    let workspace_id = workspace.id.clone();
    let branch = request.branch.clone();
    let create = request.create;
    let base = request.base_sha256.clone();
    let work = move || -> Result<GitCheckoutResponse, GitError> {
        let repo = open_repo(&workspace)?;
        let outcome = repo.checkout(&branch, create, base.as_ref())?;
        Ok(GitCheckoutResponse {
            workspace: workspace_id,
            branch: outcome.branch,
            created: outcome.created,
        })
    };
    match run_blocking(work).await {
        Ok(response) => {
            publish_changed(&state, &request.workspace, "checkout", None);
            error::json_response(StatusCode::OK, &response)
        }
        Err(response) => response,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        GIT_BRANCHES_PATH, GIT_CHECKOUT_PATH, GIT_COMMIT_PATH, GIT_DIFF_PATH,
        GIT_HUNK_DECISION_PATH, GIT_HUNKS_PATH, GIT_INFO_PATH, GIT_LINE_DECISION_PATH,
        GIT_LOG_PATH, GIT_OUTLINE_PATH, GIT_STAGE_PATH, GIT_STATUS_PATH, GIT_UNSTAGE_PATH,
    };

    #[test]
    fn every_git_route_is_in_the_contract_table() {
        let routes = codedon_api::routes::ROUTES;
        for (method, path) in [
            ("GET", GIT_STATUS_PATH),
            ("GET", GIT_DIFF_PATH),
            ("GET", GIT_HUNKS_PATH),
            ("POST", GIT_HUNK_DECISION_PATH),
            ("POST", GIT_STAGE_PATH),
            ("POST", GIT_UNSTAGE_PATH),
            ("POST", GIT_COMMIT_PATH),
            ("POST", GIT_CHECKOUT_PATH),
            ("GET", GIT_LOG_PATH),
            ("GET", GIT_BRANCHES_PATH),
            ("GET", GIT_INFO_PATH),
            ("POST", GIT_LINE_DECISION_PATH),
            ("GET", GIT_OUTLINE_PATH),
        ] {
            assert!(
                routes
                    .iter()
                    .any(|route| route.path == path && route.method.as_str() == method),
                "{method} {path} is not in the contract route table"
            );
        }
    }
}
