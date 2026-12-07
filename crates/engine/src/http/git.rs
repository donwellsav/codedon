//! `/v1/git` handlers (schema revision 15, phase B8.1): the SCM panel's engine surface.
//!
//! Every handler resolves a registered workspace to a real folder, opens it as a git work tree
//! through `codedon-core`'s argv-only [`codedon_core::git`] module, and runs the blocking git call
//! on `spawn_blocking`. The request deadline and the 64-request concurrency cap bound how many of
//! those can be in flight; the module's own 30 s per-invocation clock bounds each one.
//!
//! Reads (`status`, `diff`, `hunks`, `log`, `branches`, `info`, `outline`, `blame`, `history`,
//! `commit`, `show`, `remotes`) need only a registered workspace. Writes (`hunks`/line decisions,
//! stage, unstage, commit, checkout) and the network verbs (`fetch`, `pull`, `push`) need **trust**,
//! like every other mutation, and are audited as a `git.changed` event (the UI's refresh signal)
//! after they succeed. The network verbs get their own 120 s clock (core's `REMOTE_TIMEOUT`).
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
    GitAttributionConfidenceView, GitAttributionView, GitBlameLineView, GitBlameQuery,
    GitBlameResponse, GitBranchCreateRequest, GitBranchCreateResponse, GitBranchDeleteRequest,
    GitBranchDeleteResponse, GitBranchRenameRequest, GitBranchRenameResponse,
    GitBranchUpstreamRequest, GitBranchUpstreamResponse, GitBranchView, GitBranchesQuery,
    GitBranchesResponse, GitCheckoutRequest, GitCheckoutResponse, GitCommitCompareFileView,
    GitCommitCompareQuery, GitCommitCompareResponse, GitCommitDetailResponse, GitCommitFileView,
    GitCommitQuery, GitCommitRequest, GitCommitResponse, GitCommitView, GitConflictAbortRequest,
    GitConflictAbortResponse, GitConflictActionRequest, GitConflictActionResponse,
    GitConflictActionView, GitConflictCodeView, GitConflictContinueRequest,
    GitConflictContinueResponse, GitConflictDataQuery, GitConflictDataResponse, GitConflictEolView,
    GitConflictFileView, GitConflictKindView, GitConflictOperationView, GitConflictRegionView,
    GitConflictResolveRequest, GitConflictResolveResponse, GitConflictSideView,
    GitConflictWorktreeView, GitConflictsQuery, GitConflictsResponse, GitDecisionTargetView,
    GitDiffQuery, GitDiffResponse, GitFileEncodingView, GitFileInfoResponse, GitFileStatusView,
    GitHistoryCommitView, GitHistoryEdgeView, GitHistoryQuery, GitHistoryResponse,
    GitHunkDecisionRequest, GitHunkDecisionResponse, GitHunkDecisionView, GitHunkFileView,
    GitHunkLineKindView, GitHunkLineView, GitHunkView, GitHunksLimitsView, GitHunksQuery,
    GitHunksResponse, GitInfoQuery, GitLineDecisionRequest, GitLineDecisionResponse, GitLogQuery,
    GitLogResponse, GitOperationRequest, GitOperationResponse, GitOperationStateView,
    GitOutlineQuery, GitOutlineResponse, GitOutlineSymbolView, GitPathTarget, GitRemoteBranchView,
    GitRemoteRequest, GitRemoteTagView, GitRemoteView, GitRemotesQuery, GitRemotesResponse,
    GitRevertRequest, GitRevertResponse, GitShowQuery, GitShowResponse, GitSideInfoView,
    GitStageRequest, GitStageResponse, GitStartOperationView, GitStatusFileView, GitStatusQuery,
    GitStatusResponse, GitStatusSummaryView, GitSubmoduleActionRequest, GitSubmoduleStateView,
    GitSubmoduleView, GitSubmodulesQuery, GitSubmodulesResponse, GitTagCreateRequest,
    GitTagCreateResponse, GitTagDeleteRequest, GitTagDeleteResponse, GitTagView, GitTagsQuery,
    GitTagsResponse, GitUnstageRequest, GitUnstageResponse, GitWorktreeAddRequest,
    GitWorktreeAddResponse, GitWorktreePruneRequest, GitWorktreePruneResponse,
    GitWorktreeRemoveRequest, GitWorktreeRemoveResponse, GitWorktreeView, GitWorktreesQuery,
    GitWorktreesResponse,
};
use codedon_core::git::{
    self, CONFLICT_RESOLUTION_MAX_BYTES, ConflictAction, ConflictCode, ConflictEol, ConflictKind,
    ConflictOperation, ConflictRegion, ConflictWorktree, ContinueOutcome, DecisionTarget,
    FileEncoding, FileSideInfo, GitConflictFile, GitConflictSide, GitError, GitFileStatus,
    GitOperationOutcome, GitRepo, HunkDecision, HunkLineKind, LineSelection, RemoteOperation,
    RepoPath, ReviewFile, ReviewHunk, StartOperation,
};
use codedon_jobs::log;
use codedon_model::{
    EventPayload, EventType, FileDigest, GitChangedEventPayload, JobId, RootRelativePath,
    Workspace, WorkspaceId,
};

use crate::git_jobs;
use crate::http::AppState;
use crate::http::error;
use crate::http::extract::{ApiJson, ApiQuery};

/// `GET /v1/git/status`.
pub const GIT_STATUS_PATH: &str = "/v1/git/status";
/// `GET /v1/git/diff`.
pub const GIT_DIFF_PATH: &str = "/v1/git/diff";
/// `GET /v1/git/compare`.
pub const GIT_COMPARE_PATH: &str = "/v1/git/compare";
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
/// `GET /v1/git/blame` (gap phase git-history, schema revision 29): structured blame rows.
pub const GIT_BLAME_PATH: &str = "/v1/git/blame";
/// `GET /v1/git/history` (schema revision 29): the bounded history page and its graph.
pub const GIT_HISTORY_PATH: &str = "/v1/git/history";
/// `GET /v1/git/commit` (schema revision 29): one commit's detail and changed files.
pub const GIT_COMMIT_DETAIL_PATH: &str = "/v1/git/commit";
/// `GET /v1/git/show` (schema revision 29): one file at one commit, read-only.
pub const GIT_SHOW_PATH: &str = "/v1/git/show";
/// `GET /v1/git/remotes` (schema revision 29): the remotes and upstream state.
pub const GIT_REMOTES_PATH: &str = "/v1/git/remotes";
/// `POST /v1/git/fetch` (schema revision 29): fetch, argv-only and prompt-free.
pub const GIT_FETCH_PATH: &str = "/v1/git/fetch";
/// `POST /v1/git/pull` (schema revision 29): fetch + fast-forward only.
pub const GIT_PULL_PATH: &str = "/v1/git/pull";
/// `POST /v1/git/push` (schema revision 31): push, never forced; now a durable job (202).
pub const GIT_PUSH_PATH: &str = "/v1/git/push";
/// `POST /v1/git/branches` (schema revision 31): create one local branch.
pub const GIT_BRANCH_CREATE_PATH: &str = "/v1/git/branches";
/// `POST /v1/git/branches/rename` (schema revision 31): rename one local branch.
pub const GIT_BRANCH_RENAME_PATH: &str = "/v1/git/branches/rename";
/// `POST /v1/git/branches/delete` (schema revision 31): delete one local/remote-tracking branch.
pub const GIT_BRANCH_DELETE_PATH: &str = "/v1/git/branches/delete";
/// `POST /v1/git/branches/upstream` (schema revision 31): set/unset a branch's upstream.
pub const GIT_BRANCH_UPSTREAM_PATH: &str = "/v1/git/branches/upstream";
/// `GET /v1/git/remote-jobs/{id}` (schema revision 31): a durable remote job's typed result.
pub const GIT_REMOTE_JOB_PATH: &str = "/v1/git/remote-jobs/{id}";
/// `GET /v1/git/tags` (gap phase tags/worktrees/submodules): local tags and one remote's tags.
pub const GIT_TAGS_PATH: &str = "/v1/git/tags";
/// `POST /v1/git/tags`: create one lightweight or annotated tag.
pub const GIT_TAG_CREATE_PATH: &str = "/v1/git/tags";
/// `POST /v1/git/tags/delete`: delete one local tag.
pub const GIT_TAG_DELETE_PATH: &str = "/v1/git/tags/delete";
/// `GET /v1/git/worktrees`: the registered worktrees.
pub const GIT_WORKTREES_PATH: &str = "/v1/git/worktrees";
/// `POST /v1/git/worktrees`: add one linked worktree under the configured root.
pub const GIT_WORKTREE_ADD_PATH: &str = "/v1/git/worktrees";
/// `POST /v1/git/worktrees/remove`: remove one clean, unlocked, non-current worktree.
pub const GIT_WORKTREE_REMOVE_PATH: &str = "/v1/git/worktrees/remove";
/// `POST /v1/git/worktrees/prune`: reap stale administrative records.
pub const GIT_WORKTREE_PRUNE_PATH: &str = "/v1/git/worktrees/prune";
/// `GET /v1/git/submodules`: the declared submodules and their pins.
pub const GIT_SUBMODULES_PATH: &str = "/v1/git/submodules";
/// `POST /v1/git/submodules/init`: register submodule URLs.
pub const GIT_SUBMODULE_INIT_PATH: &str = "/v1/git/submodules/init";
/// `POST /v1/git/submodules/update`: safe checkout at the pins.
pub const GIT_SUBMODULE_UPDATE_PATH: &str = "/v1/git/submodules/update";
/// `POST /v1/git/submodules/sync`: copy configured URLs into the submodules.
pub const GIT_SUBMODULE_SYNC_PATH: &str = "/v1/git/submodules/sync";
/// `GET /v1/git/conflicts` (gap phase merge-conflict editor): the conflicted files and the
/// in-progress operation.
pub const GIT_CONFLICTS_PATH: &str = "/v1/git/conflicts";
/// `GET /v1/git/conflict`: one file's stage blobs, work-tree copy and parsed marker regions.
pub const GIT_CONFLICT_PATH: &str = "/v1/git/conflict";
/// `POST /v1/git/conflict/resolve`: write a resolution through the conditional file write, then
/// `git add` the path.
pub const GIT_CONFLICT_RESOLVE_PATH: &str = "/v1/git/conflict/resolve";
/// `POST /v1/git/conflict/action`: resolve a conflict by choosing a whole side or deleting the path
/// (schema revision 34).
pub const GIT_CONFLICT_ACTION_PATH: &str = "/v1/git/conflict/action";
/// `POST /v1/git/conflicts/abort`: `git merge|rebase|cherry-pick|am --abort`, only for the matching
/// operation.
pub const GIT_CONFLICT_ABORT_PATH: &str = "/v1/git/conflicts/abort";
/// `POST /v1/git/conflicts/continue`: continue the in-progress operation with the editor disabled.
pub const GIT_CONFLICT_CONTINUE_PATH: &str = "/v1/git/conflicts/continue";
/// `POST /v1/git/operation` (schema revision 43): start a merge, rebase or cherry-pick in-app.
pub const GIT_OPERATION_PATH: &str = "/v1/git/operation";
/// `POST /v1/git/revert` (schema revision 43): revert one commit (`git revert --no-edit`).
pub const GIT_REVERT_PATH: &str = "/v1/git/revert";

/// The fixed attribution note (the reference product's wording, kept verbatim so the labelled
/// heuristic reads the same in both products).
pub const GIT_ATTRIBUTION_NOTE: &str = "a path is linked to an agent session when the engine wrote it (confirmed) or when a reported write-tool location changed during that session's turn (likely); the agent runs as the user, so this is a hint, not proof";

fn git_refused(failure: GitError) -> Response {
    let code = git_jobs::error_code(failure.kind());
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

/// `GET /v1/git/compare` — a bounded diff between two revisions.
pub async fn compare(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<GitCommitCompareQuery>,
) -> Response {
    let workspace = match resolve_workspace(&state, &query.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    let workspace_id = workspace.id.clone();
    let from = query.from.clone();
    let to = query.to.clone();
    let work = move || -> Result<GitCommitCompareResponse, GitError> {
        let repo = open_repo(&workspace)?;
        let compare = repo.compare_commits(&from, &to)?;
        let files = compare
            .files
            .into_iter()
            .filter_map(|file| {
                let path = RootRelativePath::parse(&file.path).ok()?;
                let old_path = file
                    .old_path
                    .and_then(|old| RootRelativePath::parse(&old).ok());
                Some(GitCommitCompareFileView {
                    path,
                    old_path,
                    status: status_view(file.status),
                })
            })
            .collect();
        Ok(GitCommitCompareResponse {
            workspace: workspace_id,
            from: compare.from,
            to: compare.to,
            files,
            files_truncated: compare.files_truncated,
            patch: compare.patch,
            truncated: compare.truncated,
            bytes: u64::try_from(compare.bytes).unwrap_or(u64::MAX),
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
                    upstream: row.upstream,
                    ahead: row.ahead,
                    behind: row.behind,
                    current: row.current,
                })
                .collect(),
            remotes: branches
                .remotes
                .into_iter()
                .map(|row| GitRemoteBranchView {
                    name: row.name,
                    remote: row.remote,
                    branch: row.branch,
                    ahead: row.ahead,
                    behind: row.behind,
                })
                .collect(),
        })
    };
    match run_blocking(work).await {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(response) => response,
    }
}

// ── branch management (gap phase remote jobs & branches, schema revision 31) ───────────────

/// Append one branch-mutation audit row (best effort: a failed audit never changes the outcome).
async fn audit_branch(state: &AppState, kind: &str, detail: serde_json::Value) {
    let Some(writer) = state.writer.as_ref() else {
        return;
    };
    let Some(at) = crate::http::registry::now_timestamp().ok() else {
        return;
    };
    let record = codedon_storage::AuditRecord {
        at,
        kind: kind.to_string(),
        detail: Some(detail),
        session_id: None,
    };
    if let Err(error) = writer
        .execute(codedon_storage::Write::AppendAudit(record))
        .await
    {
        tracing::warn!(kind, code = error.code(), "git.branch.audit_failed");
    }
}

/// `POST /v1/git/branches` — create one local branch without switching to it.
pub async fn branch_create(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<GitBranchCreateRequest>,
) -> Response {
    let workspace = match resolve_workspace(&state, &request.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    if let Err(response) = require_trust(&workspace) {
        return response;
    }
    let workspace_id = workspace.id.clone();
    let name = request.name.clone();
    let start_point = request.start_point.clone();
    let work = move || -> Result<GitBranchCreateResponse, GitError> {
        let repo = open_repo(&workspace)?;
        let outcome = repo.create_branch(&name, start_point.as_deref())?;
        Ok(GitBranchCreateResponse {
            workspace: workspace_id,
            branch: outcome.branch,
            current: outcome.current,
        })
    };
    match run_blocking(work).await {
        Ok(response) => {
            publish_changed(&state, &request.workspace, "branch-create", None);
            audit_branch(
                &state,
                "git.branch.create",
                serde_json::json!({
                    "workspace": request.workspace,
                    "branch": response.branch,
                    "start_point": request.start_point,
                }),
            )
            .await;
            error::json_response(StatusCode::OK, &response)
        }
        Err(response) => response,
    }
}

/// `POST /v1/git/branches/rename` — rename one local branch (the current one may be renamed).
pub async fn branch_rename(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<GitBranchRenameRequest>,
) -> Response {
    let workspace = match resolve_workspace(&state, &request.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    if let Err(response) = require_trust(&workspace) {
        return response;
    }
    let workspace_id = workspace.id.clone();
    let from = request.from.clone();
    let to = request.to.clone();
    let work = move || -> Result<GitBranchRenameResponse, GitError> {
        let repo = open_repo(&workspace)?;
        let outcome = repo.rename_branch(&from, &to)?;
        Ok(GitBranchRenameResponse {
            workspace: workspace_id,
            from,
            to: outcome.branch,
            current: outcome.current,
        })
    };
    match run_blocking(work).await {
        Ok(response) => {
            publish_changed(&state, &request.workspace, "branch-rename", None);
            audit_branch(
                &state,
                "git.branch.rename",
                serde_json::json!({
                    "workspace": request.workspace,
                    "from": response.from,
                    "to": response.to,
                }),
            )
            .await;
            error::json_response(StatusCode::OK, &response)
        }
        Err(response) => response,
    }
}

/// `POST /v1/git/branches/delete` — delete a local branch, or one remote-tracking ref locally.
///
/// Never forced: an unmerged branch is a typed `git_branch_not_merged`, and the checked-out branch
/// is a typed `git_branch_checked_out` before git runs.
pub async fn branch_delete(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<GitBranchDeleteRequest>,
) -> Response {
    let workspace = match resolve_workspace(&state, &request.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    if let Err(response) = require_trust(&workspace) {
        return response;
    }
    let workspace_id = workspace.id.clone();
    let name = request.name.clone();
    let remote_tracking = request.remote_tracking;
    let work = move || -> Result<GitBranchDeleteResponse, GitError> {
        let repo = open_repo(&workspace)?;
        let deleted = if remote_tracking {
            let Some((remote, branch)) = name.split_once('/') else {
                return Err(GitError::invalid_request(
                    "a remote-tracking branch name must be \"<remote>/<branch>\"",
                ));
            };
            repo.delete_remote_branch(remote, branch)?.branch
        } else {
            repo.delete_branch(&name)?.branch
        };
        Ok(GitBranchDeleteResponse {
            workspace: workspace_id,
            name: deleted,
            remote_tracking,
        })
    };
    match run_blocking(work).await {
        Ok(response) => {
            publish_changed(&state, &request.workspace, "branch-delete", None);
            audit_branch(
                &state,
                "git.branch.delete",
                serde_json::json!({
                    "workspace": request.workspace,
                    "branch": response.name,
                    "remote_tracking": response.remote_tracking,
                }),
            )
            .await;
            error::json_response(StatusCode::OK, &response)
        }
        Err(response) => response,
    }
}

/// `POST /v1/git/branches/upstream` — set (`upstream`) or unset (absent) one branch's upstream.
pub async fn branch_upstream(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<GitBranchUpstreamRequest>,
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
    let upstream = request.upstream.clone();
    let work = move || -> Result<GitBranchUpstreamResponse, GitError> {
        let repo = open_repo(&workspace)?;
        let outcome = repo.set_upstream(branch.as_deref(), upstream.as_deref())?;
        Ok(GitBranchUpstreamResponse {
            workspace: workspace_id,
            branch: outcome.branch,
            upstream: outcome.upstream,
            current: outcome.current,
        })
    };
    match run_blocking(work).await {
        Ok(response) => {
            publish_changed(&state, &request.workspace, "branch-upstream", None);
            audit_branch(
                &state,
                "git.branch.upstream",
                serde_json::json!({
                    "workspace": request.workspace,
                    "branch": response.branch,
                    "upstream": response.upstream,
                }),
            )
            .await;
            error::json_response(StatusCode::OK, &response)
        }
        Err(response) => response,
    }
}

// ── tags, worktrees and submodules (gap phase tags/worktrees/submodules) ─────────────────────

fn tag_view(tag: git::GitTag) -> GitTagView {
    GitTagView {
        name: tag.name,
        target: tag.target,
        short: tag.short,
        date: tag.date,
        annotated: tag.annotated,
        subject: tag.subject,
    }
}

fn worktree_view(row: git::GitWorktree) -> GitWorktreeView {
    GitWorktreeView {
        path: row.path,
        head: row.head,
        short: row.short,
        branch: row.branch,
        detached: row.detached,
        bare: row.bare,
        locked: row.locked,
        lock_reason: row.lock_reason,
        prunable: row.prunable,
        prune_reason: row.prune_reason,
        main: row.main,
        current: row.current,
    }
}

fn submodule_state_view(state: git::SubmoduleState) -> GitSubmoduleStateView {
    match state {
        git::SubmoduleState::Uninitialized => GitSubmoduleStateView::Uninitialized,
        git::SubmoduleState::Initialized => GitSubmoduleStateView::Initialized,
        git::SubmoduleState::Modified => GitSubmoduleStateView::Modified,
    }
}

fn submodule_view(row: git::GitSubmodule) -> GitSubmoduleView {
    GitSubmoduleView {
        path: row.path,
        url: row.url,
        pin: row.pin,
        short: row.short,
        commit: row.commit,
        dirty: row.dirty,
        state: submodule_state_view(row.state),
        branch: row.branch,
    }
}

/// The engine's per-workspace worktrees root: `<data>/worktrees/<workspace-id>`.
fn worktrees_root(state: &AppState, workspace: &WorkspaceId) -> PathBuf {
    PathBuf::from(state.data_dir.as_str())
        .join("worktrees")
        .join(workspace.as_str())
}

/// Resolve the add route's optional relative path under the worktrees root, or derive a
/// deterministic directory name from the branch. Confinement is lexical: absolute paths, `..`,
/// empty segments, VCS/`.codedon` names and Windows reserved names are refused by the same
/// `validate_relative` the file boundary uses, so nothing outside the root can be named.
fn resolve_worktree_path(
    root: &std::path::Path,
    requested: Option<&str>,
    branch: Option<&str>,
) -> Result<PathBuf, GitError> {
    if let Some(requested) = requested {
        codedon_core::confine::validate_relative(requested).map_err(|error| {
            GitError::invalid_request(format!(
                "{requested:?} is not a path under the worktrees root: {error}"
            ))
        })?;
        let resolved = root.join(requested.replace('\\', "/"));
        if resolved == root {
            return Err(GitError::invalid_request(
                "a worktree path cannot be the worktrees root itself",
            ));
        }
        return Ok(resolved);
    }
    let mut name: String = branch
        .unwrap_or("worktree")
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.') {
                character
            } else {
                '-'
            }
        })
        .collect();
    name = name.trim_matches('-').to_string();
    if name.is_empty() {
        name = "worktree".to_string();
    }
    let mut candidate = root.join(&name);
    let mut suffix = 2_u32;
    while candidate.exists() && suffix <= 100 {
        candidate = root.join(format!("{name}-{suffix}"));
        suffix += 1;
    }
    Ok(candidate)
}

/// `GET /v1/git/tags`.
pub async fn tags(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<GitTagsQuery>,
) -> Response {
    let workspace = match resolve_workspace(&state, &query.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    let workspace_id = workspace.id.clone();
    let remote = query.remote.clone();
    let work = move || -> Result<GitTagsResponse, GitError> {
        let repo = open_repo(&workspace)?;
        let listing = repo.tags(remote.as_deref())?;
        let (remote_name, remote_tags, remote_truncated) = match listing.remote {
            Some(remote) => (
                Some(remote.remote),
                remote
                    .tags
                    .into_iter()
                    .map(|row| GitRemoteTagView {
                        remote: row.remote,
                        name: row.name,
                        target: row.target,
                        annotated: row.annotated,
                    })
                    .collect(),
                remote.truncated,
            ),
            None => (None, Vec::new(), false),
        };
        Ok(GitTagsResponse {
            workspace: workspace_id,
            tags: listing.local.into_iter().map(tag_view).collect(),
            remote: remote_name,
            remote_tags,
            remote_truncated,
        })
    };
    match run_blocking(work).await {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(response) => response,
    }
}

/// `POST /v1/git/tags` — create one lightweight (`message` absent) or annotated tag.
pub async fn tag_create(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<GitTagCreateRequest>,
) -> Response {
    let workspace = match resolve_workspace(&state, &request.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    if let Err(response) = require_trust(&workspace) {
        return response;
    }
    let workspace_id = workspace.id.clone();
    let name = request.name.clone();
    let target = request.target.clone();
    let message = request.message.clone();
    let work = move || -> Result<GitTagCreateResponse, GitError> {
        let repo = open_repo(&workspace)?;
        let outcome = repo.create_tag(&name, target.as_deref(), message.as_deref())?;
        Ok(GitTagCreateResponse {
            workspace: workspace_id,
            tag: tag_view(outcome.tag),
            annotated: outcome.annotated,
        })
    };
    match run_blocking(work).await {
        Ok(response) => {
            publish_changed(&state, &request.workspace, "tag-create", None);
            audit_branch(
                &state,
                "git.tag.create",
                serde_json::json!({
                    "workspace": request.workspace,
                    "tag": response.tag.name,
                    "annotated": response.annotated,
                    "target": request.target,
                }),
            )
            .await;
            error::json_response(StatusCode::OK, &response)
        }
        Err(response) => response,
    }
}

/// `POST /v1/git/tags/delete` — delete one local tag; a remote tag is never touched.
pub async fn tag_delete(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<GitTagDeleteRequest>,
) -> Response {
    let workspace = match resolve_workspace(&state, &request.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    if let Err(response) = require_trust(&workspace) {
        return response;
    }
    let workspace_id = workspace.id.clone();
    let name = request.name.clone();
    let work = move || -> Result<GitTagDeleteResponse, GitError> {
        let repo = open_repo(&workspace)?;
        let deleted = repo.delete_tag(&name)?;
        Ok(GitTagDeleteResponse {
            workspace: workspace_id,
            name: deleted.name,
        })
    };
    match run_blocking(work).await {
        Ok(response) => {
            publish_changed(&state, &request.workspace, "tag-delete", None);
            audit_branch(
                &state,
                "git.tag.delete",
                serde_json::json!({
                    "workspace": request.workspace,
                    "tag": response.name,
                }),
            )
            .await;
            error::json_response(StatusCode::OK, &response)
        }
        Err(response) => response,
    }
}

/// `GET /v1/git/worktrees`.
pub async fn worktrees(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<GitWorktreesQuery>,
) -> Response {
    let workspace = match resolve_workspace(&state, &query.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    let workspace_id = workspace.id.clone();
    let root = worktrees_root(&state, &query.workspace);
    let root_text = root.to_string_lossy().to_string();
    let work = move || -> Result<GitWorktreesResponse, GitError> {
        let repo = open_repo(&workspace)?;
        Ok(GitWorktreesResponse {
            workspace: workspace_id,
            root: root_text,
            worktrees: repo.worktrees()?.into_iter().map(worktree_view).collect(),
        })
    };
    match run_blocking(work).await {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(response) => response,
    }
}

/// `POST /v1/git/worktrees` — add one linked worktree under the configured root.
pub async fn worktree_add(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<GitWorktreeAddRequest>,
) -> Response {
    let workspace = match resolve_workspace(&state, &request.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    if let Err(response) = require_trust(&workspace) {
        return response;
    }
    let workspace_id = workspace.id.clone();
    let root = worktrees_root(&state, &request.workspace);
    let resolved =
        match resolve_worktree_path(&root, request.path.as_deref(), request.branch.as_deref()) {
            Ok(resolved) => resolved,
            Err(failure) => return git_refused(failure),
        };
    if let Err(error) = std::fs::create_dir_all(&root) {
        return error::error_response(
            ErrorCode::Internal,
            format!(
                "cannot create the worktrees root {}: {error}",
                root.display()
            ),
        );
    }
    if let Some(parent) = resolved.parent()
        && let Err(error) = std::fs::create_dir_all(parent)
    {
        return error::error_response(
            ErrorCode::Internal,
            format!(
                "cannot create the worktree parent {}: {error}",
                parent.display()
            ),
        );
    }
    let branch = request.branch.clone();
    let create_branch = request.create_branch;
    let start_point = request.start_point.clone();
    let work = move || -> Result<GitWorktreeAddResponse, GitError> {
        let repo = open_repo(&workspace)?;
        let added = repo.add_worktree(
            &resolved,
            branch.as_deref(),
            create_branch,
            start_point.as_deref(),
        )?;
        let row = repo
            .worktrees()?
            .into_iter()
            .find(|row| row.path == added.path)
            .ok_or_else(|| {
                GitError::invalid_request("the worktree was created but git did not list it")
            })?;
        Ok(GitWorktreeAddResponse {
            workspace: workspace_id,
            worktree: worktree_view(row),
        })
    };
    match run_blocking(work).await {
        Ok(response) => {
            publish_changed(&state, &request.workspace, "worktree-add", None);
            audit_branch(
                &state,
                "git.worktree.add",
                serde_json::json!({
                    "workspace": request.workspace,
                    "path": response.worktree.path,
                    "branch": response.worktree.branch,
                    "created_branch": request.create_branch,
                }),
            )
            .await;
            error::json_response(StatusCode::OK, &response)
        }
        Err(response) => response,
    }
}

/// `POST /v1/git/worktrees/remove` — remove one clean, unlocked, non-current worktree.
pub async fn worktree_remove(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<GitWorktreeRemoveRequest>,
) -> Response {
    let workspace = match resolve_workspace(&state, &request.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    if let Err(response) = require_trust(&workspace) {
        return response;
    }
    let workspace_id = workspace.id.clone();
    let path = PathBuf::from(&request.path);
    let work = move || -> Result<GitWorktreeRemoveResponse, GitError> {
        let repo = open_repo(&workspace)?;
        let removed = repo.remove_worktree(&path)?;
        Ok(GitWorktreeRemoveResponse {
            workspace: workspace_id,
            path: removed.path,
        })
    };
    match run_blocking(work).await {
        Ok(response) => {
            publish_changed(&state, &request.workspace, "worktree-remove", None);
            audit_branch(
                &state,
                "git.worktree.remove",
                serde_json::json!({
                    "workspace": request.workspace,
                    "path": response.path,
                }),
            )
            .await;
            error::json_response(StatusCode::OK, &response)
        }
        Err(response) => response,
    }
}

/// `POST /v1/git/worktrees/prune` — reap administrative records of deleted worktrees.
pub async fn worktree_prune(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<GitWorktreePruneRequest>,
) -> Response {
    let workspace = match resolve_workspace(&state, &request.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    if let Err(response) = require_trust(&workspace) {
        return response;
    }
    let workspace_id = workspace.id.clone();
    let work = move || -> Result<GitWorktreePruneResponse, GitError> {
        let repo = open_repo(&workspace)?;
        let pruned = repo.prune_worktrees()?;
        Ok(GitWorktreePruneResponse {
            workspace: workspace_id,
            pruned: pruned.pruned,
        })
    };
    match run_blocking(work).await {
        Ok(response) => {
            publish_changed(&state, &request.workspace, "worktree-prune", None);
            audit_branch(
                &state,
                "git.worktree.prune",
                serde_json::json!({
                    "workspace": request.workspace,
                    "pruned": response.pruned,
                }),
            )
            .await;
            error::json_response(StatusCode::OK, &response)
        }
        Err(response) => response,
    }
}

/// `GET /v1/git/submodules`.
pub async fn submodules(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<GitSubmodulesQuery>,
) -> Response {
    let workspace = match resolve_workspace(&state, &query.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    let workspace_id = workspace.id.clone();
    let work = move || -> Result<GitSubmodulesResponse, GitError> {
        let repo = open_repo(&workspace)?;
        let listing = repo.submodules()?;
        Ok(GitSubmodulesResponse {
            workspace: workspace_id,
            available: listing.available,
            submodules: listing.submodules.into_iter().map(submodule_view).collect(),
        })
    };
    match run_blocking(work).await {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(response) => response,
    }
}

/// Run one submodule action for the three routes (`init`, `update --init --checkout`, `sync`).
///
/// Schema revision 45: the action is a durable B3 job. The route preflights the plan (local reads
/// only: `.gitmodules` present, the path declared), submits the exact argv to the runner and
/// answers `202 Accepted` with the job. From then on the ordinary job machinery owns the work:
/// the log is git's own output, cancel kills the child tree, and a settled failure/cancellation is
/// reported by the job's phase — never as a success. The repository truth is
/// `GET /v1/git/submodules`.
async fn run_submodule_action(
    state: Arc<AppState>,
    request: GitSubmoduleActionRequest,
    action: git::SubmoduleAction,
) -> Response {
    let workspace = match resolve_workspace(&state, &request.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    if let Err(response) = require_trust(&workspace) {
        return response;
    }
    let path = request.path.clone();
    let plan_workspace = workspace.clone();
    let work = move || -> Result<codedon_core::git::SubmoduleActionPlan, GitError> {
        let repo = open_repo(&plan_workspace)?;
        repo.submodule_action_plan(action, path.as_deref())
    };
    let plan = match run_blocking(work).await {
        Ok(plan) => plan,
        Err(response) => return response,
    };
    let spec = git_jobs::submodule_spec(&workspace, &plan);
    let submitted = match state.b3.jobs.submit(&spec).await {
        Ok(row) => row,
        Err(code) => {
            return error::error_response(
                code,
                "the submodule job was not accepted by the job runner",
            );
        }
    };
    let job = match state.b3.jobs.get(&submitted.id) {
        Ok(job) => job,
        Err(code) => {
            return error::error_response(code, "the accepted submodule job was not readable");
        }
    };
    error::json_response(
        StatusCode::ACCEPTED,
        &git_jobs::accepted_submodule(&request.workspace, &plan, job),
    )
}

/// `POST /v1/git/submodules/init`.
pub async fn submodule_init(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<GitSubmoduleActionRequest>,
) -> Response {
    run_submodule_action(state, request, git::SubmoduleAction::Init).await
}

/// `POST /v1/git/submodules/update` — safe checkout at the pins (`--init --checkout`, never forced).
pub async fn submodule_update(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<GitSubmoduleActionRequest>,
) -> Response {
    run_submodule_action(state, request, git::SubmoduleAction::Update).await
}

/// `POST /v1/git/submodules/sync`.
pub async fn submodule_sync(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<GitSubmoduleActionRequest>,
) -> Response {
    run_submodule_action(state, request, git::SubmoduleAction::Sync).await
}

// ── merge-conflict editor (gap phase merge-conflict editor, schema revision 33) ─────────────────

/// The two failure domains the resolve handler composes: an argv-only git refusal, or the ordinary
/// conditional file write's refusal (a stale base, a trust/secret/cap rule).
enum ResolveFailure {
    Git(GitError),
    Core(codedon_core::CoreError),
}

/// The wire word for an operation.
fn conflict_operation_view(operation: ConflictOperation) -> GitConflictOperationView {
    match operation {
        ConflictOperation::Merge => GitConflictOperationView::Merge,
        ConflictOperation::Rebase => GitConflictOperationView::Rebase,
        ConflictOperation::CherryPick => GitConflictOperationView::CherryPick,
        ConflictOperation::Revert => GitConflictOperationView::Revert,
        ConflictOperation::Am => GitConflictOperationView::Am,
    }
}

/// The core operation behind a wire word.
fn conflict_operation(requested: GitConflictOperationView) -> ConflictOperation {
    match requested {
        GitConflictOperationView::Merge => ConflictOperation::Merge,
        GitConflictOperationView::Rebase => ConflictOperation::Rebase,
        GitConflictOperationView::CherryPick => ConflictOperation::CherryPick,
        GitConflictOperationView::Revert => ConflictOperation::Revert,
        GitConflictOperationView::Am => ConflictOperation::Am,
    }
}

/// The wire word for a whole-side action.
fn conflict_action_view(action: ConflictAction) -> GitConflictActionView {
    match action {
        ConflictAction::KeepOurs => GitConflictActionView::KeepOurs,
        ConflictAction::KeepTheirs => GitConflictActionView::KeepTheirs,
        ConflictAction::Delete => GitConflictActionView::Delete,
    }
}

/// The core action behind a wire word.
fn conflict_action_of(requested: GitConflictActionView) -> ConflictAction {
    match requested {
        GitConflictActionView::KeepOurs => ConflictAction::KeepOurs,
        GitConflictActionView::KeepTheirs => ConflictAction::KeepTheirs,
        GitConflictActionView::Delete => ConflictAction::Delete,
    }
}

/// The wire code for an unmerged status pair.
fn conflict_code_view(code: ConflictCode) -> GitConflictCodeView {
    match code {
        ConflictCode::BothModified => GitConflictCodeView::BothModified,
        ConflictCode::BothAdded => GitConflictCodeView::BothAdded,
        ConflictCode::DeletedByUs => GitConflictCodeView::DeletedByUs,
        ConflictCode::DeletedByThem => GitConflictCodeView::DeletedByThem,
        ConflictCode::AddedByUs => GitConflictCodeView::AddedByUs,
        ConflictCode::AddedByThem => GitConflictCodeView::AddedByThem,
        ConflictCode::BothDeleted => GitConflictCodeView::BothDeleted,
        ConflictCode::Unknown => GitConflictCodeView::Unknown,
    }
}

/// The wire kind for an index mode class.
fn conflict_kind_view(kind: ConflictKind) -> GitConflictKindView {
    match kind {
        ConflictKind::Text => GitConflictKindView::Text,
        ConflictKind::Symlink => GitConflictKindView::Symlink,
        ConflictKind::Submodule => GitConflictKindView::Submodule,
        ConflictKind::Unknown => GitConflictKindView::Unknown,
    }
}

/// The wire EOL for the observed line-ending style.
fn conflict_eol_view(eol: ConflictEol) -> GitConflictEolView {
    match eol {
        ConflictEol::Lf => GitConflictEolView::Lf,
        ConflictEol::Crlf => GitConflictEolView::Crlf,
        ConflictEol::Cr => GitConflictEolView::Cr,
        ConflictEol::Mixed => GitConflictEolView::Mixed,
    }
}

/// A core path as the wire's root-relative type (a `RepoPath` already passed that validation).
fn conflict_wire_path(path: &RepoPath) -> Result<RootRelativePath, GitError> {
    RootRelativePath::parse(path.as_str())
        .map_err(|_| GitError::invalid_request("the conflicted path is not a root-relative path"))
}

/// One stage blob as the wire side.
fn conflict_side_view(side: GitConflictSide) -> GitConflictSideView {
    GitConflictSideView {
        stage: side.stage,
        mode: side.mode,
        oid: side.oid,
        bytes: side.bytes,
        text: side.text,
        readable: side.readable,
        binary: side.binary,
        digest: side.digest,
        target: side.target,
    }
}

/// The work-tree copy as the wire view.
fn conflict_worktree_view(worktree: ConflictWorktree) -> GitConflictWorktreeView {
    GitConflictWorktreeView {
        bytes: worktree.bytes,
        sha256: worktree.sha256,
        text: worktree.text,
        readable: worktree.readable,
        binary: worktree.binary,
        bom: worktree.bom,
        eol: conflict_eol_view(worktree.eol),
        trailing_newline: worktree.trailing_newline,
        has_markers: worktree.markers,
    }
}

/// One marker region as the wire view.
fn conflict_region_view(region: ConflictRegion) -> GitConflictRegionView {
    GitConflictRegionView {
        index: region.index,
        start: region.start,
        end: region.end,
        start_line: region.start_line,
        end_line: region.end_line,
        ours_text: region.ours_text,
        base_text: region.base_text,
        theirs_text: region.theirs_text,
    }
}

/// One listing row as the wire view.
fn conflict_file_view(file: GitConflictFile) -> Result<GitConflictFileView, GitError> {
    Ok(GitConflictFileView {
        path: conflict_wire_path(&file.path)?,
        code: conflict_code_view(file.code),
        kind: conflict_kind_view(file.kind),
        worktree_present: file.worktree_present,
    })
}

/// `GET /v1/git/conflicts` — the conflicted files and the operation that owns them.
pub async fn conflicts(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<GitConflictsQuery>,
) -> Response {
    let workspace = match resolve_workspace(&state, &query.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    let workspace_id = workspace.id.clone();
    let work = move || -> Result<GitConflictsResponse, GitError> {
        let repo = open_repo(&workspace)?;
        let listing = repo.conflicts()?;
        let files = listing
            .files
            .into_iter()
            .map(conflict_file_view)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(GitConflictsResponse {
            workspace: workspace_id,
            operation: listing.operation.map(conflict_operation_view),
            files,
            truncated: listing.truncated,
        })
    };
    match run_blocking(work).await {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(response) => response,
    }
}

/// `GET /v1/git/conflict` — one file's three stage blobs, work-tree copy and marker regions.
pub async fn conflict_data(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<GitConflictDataQuery>,
) -> Response {
    let workspace = match resolve_workspace(&state, &query.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    let workspace_id = workspace.id.clone();
    let wire_path = query.path.clone();
    let repo_path = match RepoPath::parse(query.path.as_str()) {
        Ok(path) => path,
        Err(failure) => return git_refused(failure),
    };
    let work = move || -> Result<GitConflictDataResponse, GitError> {
        let repo = open_repo(&workspace)?;
        let data = repo.conflict_file(&repo_path)?;
        Ok(GitConflictDataResponse {
            workspace: workspace_id,
            path: wire_path,
            code: conflict_code_view(data.code),
            kind: conflict_kind_view(data.kind),
            operation: data.operation.map(conflict_operation_view),
            base: data.base.map(conflict_side_view),
            ours: data.ours.map(conflict_side_view),
            theirs: data.theirs.map(conflict_side_view),
            worktree: data.worktree.map(conflict_worktree_view),
            regions: data.regions.into_iter().map(conflict_region_view).collect(),
            marker_size: data.marker_size,
            marker_attribute: data.marker_attribute,
            merge_attribute: data.merge_attribute,
            marker_note: data.marker_note,
            note: data.note,
        })
    };
    match run_blocking(work).await {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(response) => response,
    }
}

/// `POST /v1/git/conflict/resolve` — write the resolution through the ordinary conditional file
/// write (`base_sha256` + `confirm`), then `git add` the path.
pub async fn conflict_resolve(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<GitConflictResolveRequest>,
) -> Response {
    let workspace = match resolve_workspace(&state, &request.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    if let Err(response) = require_trust(&workspace) {
        return response;
    }
    if !request.confirm {
        return error::error_response(
            ErrorCode::InvalidRequest,
            "writing a conflict resolution requires confirm:true; nothing was written",
        );
    }
    let repo_path = match RepoPath::parse(request.path.as_str()) {
        Ok(path) => path,
        Err(failure) => return git_refused(failure),
    };
    let text = request.text.clone();
    if text.len() > CONFLICT_RESOLUTION_MAX_BYTES {
        return git_refused(GitError::conflict_too_large(
            repo_path.as_str(),
            format!(
                "the resolution is {} bytes, above the {CONFLICT_RESOLUTION_MAX_BYTES} byte cap",
                text.len()
            ),
        ));
    }
    let workspace_id = workspace.id.clone();
    let root_path = request.path.clone();
    let base = request.base_sha256.clone();
    let root = PathBuf::from(workspace.root.path().as_str());
    let core = Arc::clone(&state.core);
    let staged_path = repo_path.clone();
    let work = move || -> Result<GitConflictResolveResponse, ResolveFailure> {
        let repo = GitRepo::open(&root).map_err(ResolveFailure::Git)?;
        repo.ensure_conflicted(&staged_path)
            .map_err(ResolveFailure::Git)?;
        // The client composed the resolution against this work-tree copy; a changed copy is stale.
        let stamp = core
            .file_stamp(&workspace_id, &root_path)
            .map_err(ResolveFailure::Core)?;
        let Some(stamp) = stamp else {
            return Err(ResolveFailure::Git(GitError::conflict_unsupported(
                staged_path.as_str(),
                "the work-tree copy is gone; resolve this conflict in the terminal",
            )));
        };
        if stamp.digest != base {
            return Err(ResolveFailure::Git(GitError::stale_worktree(
                staged_path.as_str(),
                &base,
                Some(&stamp.digest),
            )));
        }
        let written = core
            .write(&workspace_id, &root_path, &text, Some(&base), false)
            .map_err(ResolveFailure::Core)?;
        let digest = written
            .entry
            .meta
            .digest
            .clone()
            .unwrap_or_else(|| codedon_core::digest::digest_bytes(text.as_bytes()));
        repo.stage(std::slice::from_ref(&staged_path))
            .map_err(ResolveFailure::Git)?;
        let remaining = repo.unmerged_count().map_err(ResolveFailure::Git)?;
        Ok(GitConflictResolveResponse {
            workspace: workspace_id,
            path: root_path,
            digest,
            staged: true,
            remaining: u32::try_from(remaining).unwrap_or(u32::MAX),
        })
    };
    match tokio::task::spawn_blocking(work).await {
        Ok(Ok(response)) => {
            publish_changed(
                &state,
                &request.workspace,
                "conflict-resolve",
                Some(&repo_path),
            );
            audit_branch(
                &state,
                "git.conflict.resolve",
                serde_json::json!({
                    "workspace": request.workspace,
                    "path": request.path,
                    "remaining": response.remaining,
                }),
            )
            .await;
            error::json_response(StatusCode::OK, &response)
        }
        Ok(Err(ResolveFailure::Git(failure))) => git_refused(failure),
        Ok(Err(ResolveFailure::Core(failure))) => error::core_error(failure),
        Err(join_error) => {
            tracing::error!(error = %join_error, "git.conflict_resolve_worker_join_failed");
            error::error_response(
                ErrorCode::Internal,
                "the conflict resolve worker panicked; nothing is claimed about the write"
                    .to_string(),
            )
        }
    }
}

/// `POST /v1/git/conflict/action` — resolve a conflict by choosing a whole side
/// (`git checkout --ours|--theirs` then stage; a gitlink through the index) or deleting the path
/// (`git rm -f`). Nothing is decoded: a binary or symlink side is chosen whole.
pub async fn conflict_action(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<GitConflictActionRequest>,
) -> Response {
    let workspace = match resolve_workspace(&state, &request.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    if let Err(response) = require_trust(&workspace) {
        return response;
    }
    if !request.confirm {
        return error::error_response(
            ErrorCode::InvalidRequest,
            "resolving a conflict by choosing a side or deleting the path requires confirm:true; nothing was changed",
        );
    }
    let repo_path = match RepoPath::parse(request.path.as_str()) {
        Ok(path) => path,
        Err(failure) => return git_refused(failure),
    };
    let action = conflict_action_of(request.action);
    let workspace_id = workspace.id.clone();
    let wire_path = request.path.clone();
    let work_path = repo_path.clone();
    let work = move || -> Result<GitConflictActionResponse, GitError> {
        let repo = open_repo(&workspace)?;
        let outcome = repo.resolve_conflict_action(&work_path, action)?;
        Ok(GitConflictActionResponse {
            workspace: workspace_id,
            path: wire_path,
            action: conflict_action_view(outcome.action),
            staged: outcome.staged,
            deleted: outcome.deleted,
            remaining: u32::try_from(outcome.remaining).unwrap_or(u32::MAX),
        })
    };
    match run_blocking(work).await {
        Ok(response) => {
            publish_changed(
                &state,
                &request.workspace,
                "conflict-action",
                Some(&repo_path),
            );
            audit_branch(
                &state,
                "git.conflict.action",
                serde_json::json!({
                    "workspace": request.workspace,
                    "path": request.path,
                    "action": response.action,
                    "deleted": response.deleted,
                    "remaining": response.remaining,
                }),
            )
            .await;
            error::json_response(StatusCode::OK, &response)
        }
        Err(response) => response,
    }
}

/// `POST /v1/git/conflicts/abort` — abort only the operation the request names.
pub async fn conflict_abort(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<GitConflictAbortRequest>,
) -> Response {
    let workspace = match resolve_workspace(&state, &request.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    if let Err(response) = require_trust(&workspace) {
        return response;
    }
    let requested = conflict_operation(request.operation);
    let workspace_id = workspace.id.clone();
    let work = move || -> Result<GitConflictAbortResponse, GitError> {
        let repo = open_repo(&workspace)?;
        let aborted = repo.abort_conflict(requested)?;
        Ok(GitConflictAbortResponse {
            workspace: workspace_id,
            operation: conflict_operation_view(aborted),
            aborted: true,
        })
    };
    match run_blocking(work).await {
        Ok(response) => {
            publish_changed(&state, &request.workspace, "conflict-abort", None);
            audit_branch(
                &state,
                "git.conflict.abort",
                serde_json::json!({
                    "workspace": request.workspace,
                    "operation": response.operation,
                }),
            )
            .await;
            error::json_response(StatusCode::OK, &response)
        }
        Err(response) => response,
    }
}

/// `POST /v1/git/conflicts/continue` — commit/step the operation with the editor disabled; every
/// unmerged file must be resolved and staged first.
pub async fn conflict_continue(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<GitConflictContinueRequest>,
) -> Response {
    let workspace = match resolve_workspace(&state, &request.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    if let Err(response) = require_trust(&workspace) {
        return response;
    }
    let workspace_id = workspace.id.clone();
    let work = move || -> Result<GitConflictContinueResponse, GitError> {
        let repo = open_repo(&workspace)?;
        let outcome: ContinueOutcome = repo.continue_conflict()?;
        Ok(GitConflictContinueResponse {
            workspace: workspace_id,
            operation: conflict_operation_view(outcome.operation),
            next_operation: outcome.next.map(conflict_operation_view),
            remaining: u32::try_from(outcome.remaining).unwrap_or(u32::MAX),
        })
    };
    match run_blocking(work).await {
        Ok(response) => {
            publish_changed(&state, &request.workspace, "conflict-continue", None);
            audit_branch(
                &state,
                "git.conflict.continue",
                serde_json::json!({
                    "workspace": request.workspace,
                    "operation": response.operation,
                    "next_operation": response.next_operation,
                    "remaining": response.remaining,
                }),
            )
            .await;
            error::json_response(StatusCode::OK, &response)
        }
        Err(response) => response,
    }
}

// ── history operations (schema revision 43): start merge/rebase/cherry-pick, revert ────────────

/// The core start verb behind a wire word.
fn start_operation_of(kind: GitStartOperationView) -> StartOperation {
    match kind {
        GitStartOperationView::Merge => StartOperation::Merge,
        GitStartOperationView::Rebase => StartOperation::Rebase,
        GitStartOperationView::CherryPick => StartOperation::CherryPick,
    }
}

/// The wire word for a core start verb.
fn start_operation_view(operation: StartOperation) -> GitStartOperationView {
    match operation {
        StartOperation::Merge => GitStartOperationView::Merge,
        StartOperation::Rebase => GitStartOperationView::Rebase,
        StartOperation::CherryPick => GitStartOperationView::CherryPick,
    }
}

/// The wire state of one outcome: completed only when nothing is left in progress.
fn operation_state_view(outcome: &GitOperationOutcome) -> GitOperationStateView {
    if outcome.completed() {
        GitOperationStateView::Completed
    } else {
        GitOperationStateView::Conflicted
    }
}

/// `POST /v1/git/operation` — start a merge, rebase or cherry-pick against one revision in-app.
///
/// A conflict is a **successful** typed `conflicted` response carrying the operation and the
/// unmerged count (never an error envelope): the UI opens the merge-conflict editor on it. A git
/// failure that left nothing in progress is the ordinary typed git error.
pub async fn operation(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<GitOperationRequest>,
) -> Response {
    let workspace = match resolve_workspace(&state, &request.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    if let Err(response) = require_trust(&workspace) {
        return response;
    }
    let workspace_id = workspace.id.clone();
    let kind = start_operation_of(request.kind);
    let target = request.target.clone();
    let work = move || -> Result<GitOperationResponse, GitError> {
        let repo = open_repo(&workspace)?;
        let outcome = repo.start_operation(kind, &target)?;
        Ok(GitOperationResponse {
            workspace: workspace_id,
            kind: start_operation_view(kind),
            state: operation_state_view(&outcome),
            head: outcome.head,
            in_progress: outcome.in_progress.map(conflict_operation_view),
            conflicts: u32::try_from(outcome.conflicts).unwrap_or(u32::MAX),
            summary: outcome.summary,
            duration_ms: outcome.duration_ms,
        })
    };
    match run_blocking(work).await {
        Ok(response) => {
            publish_changed(&state, &request.workspace, "operation", None);
            audit_branch(
                &state,
                "git.operation",
                serde_json::json!({
                    "workspace": request.workspace,
                    "kind": request.kind,
                    "target": request.target,
                    "state": response.state,
                    "in_progress": response.in_progress,
                    "conflicts": response.conflicts,
                }),
            )
            .await;
            error::json_response(StatusCode::OK, &response)
        }
        Err(response) => response,
    }
}

/// `POST /v1/git/revert` — revert one commit; a conflict is the same typed `conflicted` response,
/// with the in-progress `revert` operation the conflict editor resolves.
pub async fn revert(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<GitRevertRequest>,
) -> Response {
    let workspace = match resolve_workspace(&state, &request.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    if let Err(response) = require_trust(&workspace) {
        return response;
    }
    let workspace_id = workspace.id.clone();
    let commit = request.commit.clone();
    let work = move || -> Result<GitRevertResponse, GitError> {
        let repo = open_repo(&workspace)?;
        let outcome = repo.revert(&commit)?;
        Ok(GitRevertResponse {
            workspace: workspace_id,
            state: operation_state_view(&outcome),
            head: outcome.head,
            in_progress: outcome.in_progress.map(conflict_operation_view),
            conflicts: u32::try_from(outcome.conflicts).unwrap_or(u32::MAX),
            summary: outcome.summary,
            duration_ms: outcome.duration_ms,
        })
    };
    match run_blocking(work).await {
        Ok(response) => {
            publish_changed(&state, &request.workspace, "revert", None);
            audit_branch(
                &state,
                "git.revert",
                serde_json::json!({
                    "workspace": request.workspace,
                    "commit": request.commit,
                    "state": response.state,
                    "in_progress": response.in_progress,
                    "conflicts": response.conflicts,
                }),
            )
            .await;
            error::json_response(StatusCode::OK, &response)
        }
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

// ── history, blame and the remote verbs (gap phase git-history, schema revision 29) ────────

/// `GET /v1/git/blame`: `git blame --porcelain` as structured rows.
pub async fn blame(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<GitBlameQuery>,
) -> Response {
    let workspace = match resolve_workspace(&state, &query.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    let workspace_id = workspace.id.clone();
    let path = query.path.clone();
    let rev = query.rev.clone();
    let work = move || -> Result<GitBlameResponse, GitError> {
        let repo = open_repo(&workspace)?;
        let repo_path = RepoPath::parse(path.as_str())?;
        let blames = repo.blame(&repo_path, rev.as_deref())?;
        Ok(GitBlameResponse {
            workspace: workspace_id,
            path,
            rev: blames.rev,
            lines: blames
                .lines
                .into_iter()
                .map(|line| GitBlameLineView {
                    line: line.line,
                    commit: line.commit,
                    short: line.short,
                    author: line.author,
                    author_time: line.author_time,
                    summary: line.summary,
                    boundary: line.boundary,
                })
                .collect(),
            total_lines: blames.total_lines as u64,
            truncated: blames.truncated,
            binary: blames.binary,
        })
    };
    match run_blocking(work).await {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(response) => response,
    }
}

/// `GET /v1/git/history`: a bounded `git log` page with computed lanes and parent edges.
pub async fn history(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<GitHistoryQuery>,
) -> Response {
    let workspace = match resolve_workspace(&state, &query.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    let workspace_id = workspace.id.clone();
    let branch = query.branch.clone();
    let path = query.path.clone();
    let limit = query.limit.unwrap_or(git::HISTORY_LIMIT_DEFAULT);
    let since = query.since.clone();
    let until = query.until.clone();
    let work = move || -> Result<GitHistoryResponse, GitError> {
        let repo = open_repo(&workspace)?;
        let repo_path = match path.as_ref() {
            Some(path) => Some(RepoPath::parse(path.as_str())?),
            None => None,
        };
        let history = repo.history_window(
            branch.as_deref(),
            repo_path.as_ref(),
            limit,
            since.as_deref(),
            until.as_deref(),
        )?;
        Ok(GitHistoryResponse {
            workspace: workspace_id,
            branch: history.branch,
            path,
            commits: history
                .commits
                .into_iter()
                .map(|commit| GitHistoryCommitView {
                    sha: commit.sha,
                    short: commit.short,
                    parents: commit.parents,
                    refs: commit.refs,
                    author: commit.author,
                    author_email: commit.author_email,
                    author_time: commit.author_time,
                    subject: commit.subject,
                    lane: commit.lane,
                })
                .collect(),
            edges: history
                .edges
                .into_iter()
                .map(|edge| GitHistoryEdgeView {
                    from: edge.from,
                    to: edge.to,
                })
                .collect(),
            lanes: history.lanes,
            truncated: history.truncated,
        })
    };
    match run_blocking(work).await {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(response) => response,
    }
}

/// `GET /v1/git/commit`: one commit's identity, body and changed files.
pub async fn commit_detail(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<GitCommitQuery>,
) -> Response {
    let workspace = match resolve_workspace(&state, &query.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    let workspace_id = workspace.id.clone();
    let sha = query.sha.clone();
    let work = move || -> Result<GitCommitDetailResponse, GitError> {
        let repo = open_repo(&workspace)?;
        let detail = repo.commit_detail(&sha)?;
        let mut files = Vec::with_capacity(detail.files.len());
        let mut files_skipped = 0_u32;
        for file in detail.files {
            let Ok(path) = RootRelativePath::parse(&file.path) else {
                files_skipped = files_skipped.saturating_add(1);
                continue;
            };
            let old_path = file
                .old_path
                .as_deref()
                .and_then(|old| RootRelativePath::parse(old).ok());
            files.push(GitCommitFileView {
                path,
                old_path,
                status: status_view(file.status),
                added: file.added,
                removed: file.removed,
                binary: file.binary,
            });
        }
        Ok(GitCommitDetailResponse {
            workspace: workspace_id,
            sha: detail.sha,
            short: detail.short,
            parents: detail.parents,
            refs: detail.refs,
            author: detail.author,
            author_email: detail.author_email,
            author_time: detail.author_time,
            subject: detail.subject,
            body: detail.body,
            files,
            files_truncated: detail.files_truncated,
            files_skipped,
        })
    };
    match run_blocking(work).await {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(response) => response,
    }
}

/// `GET /v1/git/show`: one file's text at one commit (read-only; binary reported, never decoded).
pub async fn show(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<GitShowQuery>,
) -> Response {
    let workspace = match resolve_workspace(&state, &query.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    let workspace_id = workspace.id.clone();
    let sha = query.sha.clone();
    let path = query.path.clone();
    let work = move || -> Result<GitShowResponse, GitError> {
        let repo = open_repo(&workspace)?;
        let repo_path = RepoPath::parse(path.as_str())?;
        let shown = repo.show(&sha, &repo_path)?;
        Ok(GitShowResponse {
            workspace: workspace_id,
            sha: shown.sha,
            path,
            text: shown.text,
            truncated: shown.truncated,
            binary: shown.binary,
        })
    };
    match run_blocking(work).await {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(response) => response,
    }
}

/// `GET /v1/git/remotes`: the configured remotes and the checked-out branch's upstream state.
pub async fn remotes(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<GitRemotesQuery>,
) -> Response {
    let workspace = match resolve_workspace(&state, &query.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    let workspace_id = workspace.id.clone();
    let work = move || -> Result<GitRemotesResponse, GitError> {
        let repo = open_repo(&workspace)?;
        let remotes = repo.remotes()?;
        Ok(GitRemotesResponse {
            workspace: workspace_id,
            current: remotes.current,
            remotes: remotes
                .remotes
                .into_iter()
                .map(|remote| GitRemoteView {
                    name: remote.name,
                    url: remote.url,
                    upstream: remote.upstream,
                    ahead: remote.ahead,
                    behind: remote.behind,
                    tracking: remote.tracking,
                })
                .collect(),
        })
    };
    match run_blocking(work).await {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(response) => response,
    }
}

/// The shared body of the three network verbs: trust-gated, preflighted, then run as a durable
/// B3 job that answers `202 Accepted` with the job row.
///
/// The preflight ([`codedon_core::git::GitRepo::remote_plan`]) is local reads only: it resolves the
/// remote/upstream/detached state and refuses a known divergence before any work starts. Once the
/// argv is submitted, the request is done — progress is the job log, cancellation/retry are the
/// job routes, and the typed refusal discovered while it ran is read from
/// `GET /v1/git/remote-jobs/{id}` (and audited by the settle hook).
async fn run_remote_verb(
    state: Arc<AppState>,
    request: GitRemoteRequest,
    operation: RemoteOperation,
) -> Response {
    let workspace = match resolve_workspace(&state, &request.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    if let Err(response) = require_trust(&workspace) {
        return response;
    }
    let operation_label = match operation {
        RemoteOperation::Fetch => "git.fetch",
        RemoteOperation::Pull => "git.pull",
        RemoteOperation::Push => "git.push",
    };
    if let Err(refusal) = state
        .egress
        .check(operation_label, request.remote.as_deref())
    {
        return error::error_response(ErrorCode::OfflineMode, refusal.message);
    }
    let remote = request.remote.clone();
    let branch = request.branch.clone();
    let plan_workspace = workspace.clone();
    let work = move || -> Result<codedon_core::git::RemotePlan, GitError> {
        let repo = open_repo(&plan_workspace)?;
        repo.remote_plan(operation, remote.as_deref(), branch.as_deref())
    };
    let plan = match run_blocking(work).await {
        Ok(plan) => plan,
        Err(response) => return response,
    };
    let spec = git_jobs::spec(&workspace, &plan);
    let submitted = match state.b3.jobs.submit(&spec).await {
        Ok(row) => row,
        Err(code) => {
            return error::error_response(
                code,
                "the remote job was not accepted by the job runner",
            );
        }
    };
    let job = match state.b3.jobs.get(&submitted.id) {
        Ok(job) => job,
        Err(code) => {
            return error::error_response(code, "the accepted remote job was not readable");
        }
    };
    error::json_response(
        StatusCode::ACCEPTED,
        &git_jobs::accepted(&request.workspace, &plan, job),
    )
}

/// `GET /v1/git/remote-jobs/{id}`: the durable job's state and, once it settled, its typed result.
///
/// A still-running job answers `settled: false` (poll it, or watch `job.phase` on the SSE stream);
/// a failed one carries the same typed refusal the synchronous verb used to return; an
/// `interrupted` job carries neither, because its work is genuinely unknown.
pub async fn remote_job(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Response {
    let job_id = match JobId::parse(&id) {
        Ok(job_id) => job_id,
        Err(error) => {
            return error::error_response(
                ErrorCode::InvalidRequest,
                format!("`{id}` is not a job id: {error}"),
            );
        }
    };
    let job = match state.b3.jobs.get(&job_id) {
        Ok(job) => job,
        Err(code) => return error::error_response(code, "no remote job with that id"),
    };
    let Some(workspace) = git_jobs::job_workspace(&state.core, &job) else {
        return error::error_response(
            ErrorCode::InvalidRequest,
            "the job does not belong to a registered workspace, so there is no repository to read",
        );
    };
    // The durable row carries what the view does not (exit code, `timed_out`, elapsed time); the
    // log is read directly so the same scrubbed text is both classified and shown.
    let record = match state.b3.jobs.record(&job_id) {
        Ok(Some(record)) => record,
        _ => {
            return error::error_response(
                ErrorCode::JobNotFound,
                "the job row is no longer retained",
            );
        }
    };
    let row = crate::b3::jobs::row_from_record(&record);
    let log_path = state.b3.jobs.log_file(&job_id);
    let log_text = tokio::task::spawn_blocking(move || read_bounded_log(&log_path))
        .await
        .unwrap_or_default();
    let Some(result) = git_jobs::result(&workspace, job, &row, &log_text) else {
        return error::error_response(
            ErrorCode::InvalidRequest,
            "the job is not a durable remote job (its argv is not a fetch/pull/push)",
        );
    };
    error::json_response(StatusCode::OK, &result)
}

/// Read at most the log's useful tail directly (the result route only needs the captured output).
fn read_bounded_log(path: &std::path::Path) -> String {
    let Ok(bytes) = std::fs::read(path) else {
        return String::new();
    };
    let text = String::from_utf8_lossy(&bytes).to_string();
    if text.len() <= log::TAIL_MAX_BYTES {
        return text;
    }
    let start = text.len() - log::TAIL_MAX_BYTES;
    let start = (start..text.len())
        .find(|index| text.is_char_boundary(*index))
        .unwrap_or(text.len());
    text[start..].to_string()
}

/// `POST /v1/git/fetch`.
pub async fn fetch(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<GitRemoteRequest>,
) -> Response {
    run_remote_verb(state, request, RemoteOperation::Fetch).await
}

/// `POST /v1/git/pull` — fetch + fast-forward only; a divergence is a typed refusal.
pub async fn pull(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<GitRemoteRequest>,
) -> Response {
    run_remote_verb(state, request, RemoteOperation::Pull).await
}

/// `POST /v1/git/push` — never forced; a non-fast-forward is a typed refusal.
pub async fn push(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<GitRemoteRequest>,
) -> Response {
    run_remote_verb(state, request, RemoteOperation::Push).await
}

#[cfg(test)]
mod tests {
    use super::{
        GIT_BLAME_PATH, GIT_BRANCH_CREATE_PATH, GIT_BRANCH_DELETE_PATH, GIT_BRANCH_RENAME_PATH,
        GIT_BRANCH_UPSTREAM_PATH, GIT_BRANCHES_PATH, GIT_CHECKOUT_PATH, GIT_COMMIT_DETAIL_PATH,
        GIT_COMMIT_PATH, GIT_CONFLICT_ABORT_PATH, GIT_CONFLICT_CONTINUE_PATH, GIT_CONFLICT_PATH,
        GIT_CONFLICT_RESOLVE_PATH, GIT_CONFLICTS_PATH, GIT_DIFF_PATH, GIT_FETCH_PATH,
        GIT_HISTORY_PATH, GIT_HUNK_DECISION_PATH, GIT_HUNKS_PATH, GIT_INFO_PATH,
        GIT_LINE_DECISION_PATH, GIT_LOG_PATH, GIT_OPERATION_PATH, GIT_OUTLINE_PATH, GIT_PULL_PATH,
        GIT_PUSH_PATH, GIT_REMOTE_JOB_PATH, GIT_REMOTES_PATH, GIT_REVERT_PATH, GIT_SHOW_PATH,
        GIT_STAGE_PATH, GIT_STATUS_PATH, GIT_SUBMODULE_INIT_PATH, GIT_SUBMODULE_SYNC_PATH,
        GIT_SUBMODULE_UPDATE_PATH, GIT_SUBMODULES_PATH, GIT_TAG_CREATE_PATH, GIT_TAG_DELETE_PATH,
        GIT_TAGS_PATH, GIT_UNSTAGE_PATH, GIT_WORKTREE_ADD_PATH, GIT_WORKTREE_PRUNE_PATH,
        GIT_WORKTREE_REMOVE_PATH, GIT_WORKTREES_PATH,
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
            ("GET", GIT_BLAME_PATH),
            ("GET", GIT_HISTORY_PATH),
            ("GET", GIT_COMMIT_DETAIL_PATH),
            ("GET", GIT_SHOW_PATH),
            ("GET", GIT_REMOTES_PATH),
            ("POST", GIT_FETCH_PATH),
            ("POST", GIT_PULL_PATH),
            ("POST", GIT_PUSH_PATH),
            ("POST", GIT_BRANCH_CREATE_PATH),
            ("POST", GIT_BRANCH_RENAME_PATH),
            ("POST", GIT_BRANCH_DELETE_PATH),
            ("POST", GIT_BRANCH_UPSTREAM_PATH),
            ("GET", GIT_REMOTE_JOB_PATH),
            ("GET", GIT_TAGS_PATH),
            ("POST", GIT_TAG_CREATE_PATH),
            ("POST", GIT_TAG_DELETE_PATH),
            ("GET", GIT_WORKTREES_PATH),
            ("POST", GIT_WORKTREE_ADD_PATH),
            ("POST", GIT_WORKTREE_REMOVE_PATH),
            ("POST", GIT_WORKTREE_PRUNE_PATH),
            ("GET", GIT_SUBMODULES_PATH),
            ("POST", GIT_SUBMODULE_INIT_PATH),
            ("POST", GIT_SUBMODULE_UPDATE_PATH),
            ("POST", GIT_SUBMODULE_SYNC_PATH),
            ("GET", GIT_CONFLICTS_PATH),
            ("GET", GIT_CONFLICT_PATH),
            ("POST", GIT_CONFLICT_RESOLVE_PATH),
            ("POST", GIT_CONFLICT_ABORT_PATH),
            ("POST", GIT_CONFLICT_CONTINUE_PATH),
            ("POST", GIT_OPERATION_PATH),
            ("POST", GIT_REVERT_PATH),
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
