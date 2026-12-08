//! Git commands — thin proxies to `/v1/git` (phase B8.1).
//!
//! The engine's `codedon-core::git` module owns argv-only execution, confinement, secret refusal,
//! caps and the stale guards; the shell never resolves a repository path and never re-implements a
//! git rule. Mutations hold an activity lease so a supervisor restart cannot interrupt an in-flight
//! stage/commit/checkout.
//!
//! Reads are plain typed proxies. Every request carries the typed query/body from
//! `codedon-api`; the webview cannot express an absolute path (`RootRelativePath` refuses one at
//! the contract boundary).

use tauri::State;

use codedon_api::{
    GitBlameQuery, GitBlameResponse, GitBranchCreateRequest, GitBranchCreateResponse,
    GitBranchDeleteRequest, GitBranchDeleteResponse, GitBranchRenameRequest,
    GitBranchRenameResponse, GitBranchUpstreamRequest, GitBranchUpstreamResponse, GitBranchesQuery,
    GitBranchesResponse, GitCheckoutRequest, GitCheckoutResponse, GitCommitCompareQuery,
    GitCommitCompareResponse, GitCommitDetailResponse, GitCommitQuery, GitCommitRequest,
    GitCommitResponse, GitConflictAbortRequest, GitConflictAbortResponse, GitConflictActionRequest,
    GitConflictActionResponse, GitConflictContinueRequest, GitConflictContinueResponse,
    GitConflictDataQuery, GitConflictDataResponse, GitConflictResolveRequest,
    GitConflictResolveResponse, GitConflictsQuery, GitConflictsResponse, GitDiffQuery,
    GitDiffResponse, GitFileInfoResponse, GitHistoryQuery, GitHistoryResponse,
    GitHunkDecisionRequest, GitHunkDecisionResponse, GitHunksQuery, GitHunksResponse, GitInfoQuery,
    GitLineDecisionRequest, GitLineDecisionResponse, GitLogQuery, GitLogResponse,
    GitOperationRequest, GitOperationResponse, GitOutlineQuery, GitOutlineResponse,
    GitRemoteJobResponse, GitRemoteJobResultResponse, GitRemoteRequest, GitRemotesQuery,
    GitRemotesResponse, GitRevertRequest, GitRevertResponse, GitShowQuery, GitShowResponse,
    GitStageRequest, GitStageResponse, GitStatusQuery, GitStatusResponse,
    GitSubmoduleActionRequest, GitSubmoduleJobResponse, GitSubmodulesQuery, GitSubmodulesResponse,
    GitTagCreateRequest, GitTagCreateResponse, GitTagDeleteRequest, GitTagDeleteResponse,
    GitTagsQuery, GitTagsResponse, GitUnstageRequest, GitUnstageResponse, GitWorktreeAddRequest,
    GitWorktreeAddResponse, GitWorktreePruneRequest, GitWorktreePruneResponse,
    GitWorktreeRemoveRequest, GitWorktreeRemoveResponse, GitWorktreesQuery, GitWorktreesResponse,
};

use crate::commands::CommandResult;
use crate::commands::app::AppState;
use crate::error::ShellError;

fn workspace_pair(workspace: &codedon_model::WorkspaceId) -> (String, String) {
    ("workspace".to_string(), workspace.as_str().to_string())
}

/// `git_status` — the branch, the two-sided rows and the stale-guard digests.
#[tauri::command]
pub async fn git_status(
    state: State<'_, AppState>,
    query: GitStatusQuery,
) -> CommandResult<GitStatusResponse> {
    let client = state.client().await?;
    client
        .get_json("/v1/git/status", &[workspace_pair(&query.workspace)])
        .await
        .map_err(ShellError::from)
}

/// `git_diff` — one file's unified patch on one side.
#[tauri::command]
pub async fn git_diff(
    state: State<'_, AppState>,
    query: GitDiffQuery,
) -> CommandResult<GitDiffResponse> {
    let client = state.client().await?;
    let mut pairs = vec![
        workspace_pair(&query.workspace),
        ("path".to_string(), query.path.as_str().to_string()),
        ("staged".to_string(), query.staged.to_string()),
    ];
    if let Some(context) = query.context {
        pairs.push(("context".to_string(), context.to_string()));
    }
    client
        .get_json("/v1/git/diff", &pairs)
        .await
        .map_err(ShellError::from)
}

/// `git_compare` — a bounded diff between two revisions.
#[tauri::command]
pub async fn git_compare(
    state: State<'_, AppState>,
    query: GitCommitCompareQuery,
) -> CommandResult<GitCommitCompareResponse> {
    let client = state.client().await?;
    client
        .get_json(
            "/v1/git/compare",
            &[
                workspace_pair(&query.workspace),
                ("from".to_string(), query.from),
                ("to".to_string(), query.to),
            ],
        )
        .await
        .map_err(ShellError::from)
}

/// `git_hunks` — both sides of every change, hunk-id-keyed, with heuristic attribution.
#[tauri::command]
pub async fn git_hunks(
    state: State<'_, AppState>,
    query: GitHunksQuery,
) -> CommandResult<GitHunksResponse> {
    let client = state.client().await?;
    client
        .get_json("/v1/git/hunks", &[workspace_pair(&query.workspace)])
        .await
        .map_err(ShellError::from)
}

/// `git_hunk_decision` — stage, unstage or discard exactly one hunk.
#[tauri::command]
pub async fn git_hunk_decision(
    state: State<'_, AppState>,
    request: GitHunkDecisionRequest,
) -> CommandResult<GitHunkDecisionResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/git/hunks", &request)
        .await
        .map_err(ShellError::from)
}

/// `git_stage` — `git add -- <paths>`.
#[tauri::command]
pub async fn git_stage(
    state: State<'_, AppState>,
    request: GitStageRequest,
) -> CommandResult<GitStageResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/git/stage", &request)
        .await
        .map_err(ShellError::from)
}

/// `git_unstage` — `git restore --staged -- <paths>`.
#[tauri::command]
pub async fn git_unstage(
    state: State<'_, AppState>,
    request: GitUnstageRequest,
) -> CommandResult<GitUnstageResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/git/unstage", &request)
        .await
        .map_err(ShellError::from)
}

/// `git_commit` — commit the index (optionally staging paths first).
#[tauri::command]
pub async fn git_commit(
    state: State<'_, AppState>,
    request: GitCommitRequest,
) -> CommandResult<GitCommitResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/git/commit", &request)
        .await
        .map_err(ShellError::from)
}

/// `git_checkout` — switch to or create one local branch.
#[tauri::command]
pub async fn git_checkout(
    state: State<'_, AppState>,
    request: GitCheckoutRequest,
) -> CommandResult<GitCheckoutResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/git/checkout", &request)
        .await
        .map_err(ShellError::from)
}

/// `git_log` — the last N commits.
#[tauri::command]
pub async fn git_log(
    state: State<'_, AppState>,
    query: GitLogQuery,
) -> CommandResult<GitLogResponse> {
    let client = state.client().await?;
    let mut pairs = vec![workspace_pair(&query.workspace)];
    if let Some(limit) = query.limit {
        pairs.push(("limit".to_string(), limit.to_string()));
    }
    client
        .get_json("/v1/git/log", &pairs)
        .await
        .map_err(ShellError::from)
}

/// `git_branches` — the local branches with their upstream drift.
#[tauri::command]
pub async fn git_branches(
    state: State<'_, AppState>,
    query: GitBranchesQuery,
) -> CommandResult<GitBranchesResponse> {
    let client = state.client().await?;
    client
        .get_json("/v1/git/branches", &[workspace_pair(&query.workspace)])
        .await
        .map_err(ShellError::from)
}

/// `git_info` — the SCM inspector's Info tab for one changed file (schema revision 27).
#[tauri::command]
pub async fn git_info(
    state: State<'_, AppState>,
    query: GitInfoQuery,
) -> CommandResult<GitFileInfoResponse> {
    let client = state.client().await?;
    let pairs = [
        workspace_pair(&query.workspace),
        ("path".to_string(), query.path.as_str().to_string()),
    ];
    client
        .get_json("/v1/git/info", &pairs)
        .await
        .map_err(ShellError::from)
}

/// `git_outline` — the tree-sitter outline fallback for the SCM inspector (schema revision 27).
#[tauri::command]
pub async fn git_outline(
    state: State<'_, AppState>,
    query: GitOutlineQuery,
) -> CommandResult<GitOutlineResponse> {
    let client = state.client().await?;
    let pairs = [
        workspace_pair(&query.workspace),
        ("path".to_string(), query.path.as_str().to_string()),
    ];
    client
        .get_json("/v1/git/outline", &pairs)
        .await
        .map_err(ShellError::from)
}

/// `git_line_decision` — stage, unstage or discard the selected lines (schema revision 27).
#[tauri::command]
pub async fn git_line_decision(
    state: State<'_, AppState>,
    request: GitLineDecisionRequest,
) -> CommandResult<GitLineDecisionResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/git/lines", &request)
        .await
        .map_err(ShellError::from)
}

// ── history, blame and the remote verbs (gap phase git-history, schema revision 29) ──────────

/// `git_blame` — `git blame --porcelain` as structured rows for one file.
#[tauri::command]
pub async fn git_blame(
    state: State<'_, AppState>,
    query: GitBlameQuery,
) -> CommandResult<GitBlameResponse> {
    let client = state.client().await?;
    let mut pairs = vec![
        workspace_pair(&query.workspace),
        ("path".to_string(), query.path.as_str().to_string()),
    ];
    if let Some(rev) = &query.rev {
        pairs.push(("rev".to_string(), rev.clone()));
    }
    client
        .get_json("/v1/git/blame", &pairs)
        .await
        .map_err(ShellError::from)
}

/// `git_history` — a bounded `git log` page with the computed graph.
#[tauri::command]
pub async fn git_history(
    state: State<'_, AppState>,
    query: GitHistoryQuery,
) -> CommandResult<GitHistoryResponse> {
    let client = state.client().await?;
    let mut pairs = vec![workspace_pair(&query.workspace)];
    if let Some(branch) = &query.branch {
        pairs.push(("branch".to_string(), branch.clone()));
    }
    if let Some(path) = &query.path {
        pairs.push(("path".to_string(), path.as_str().to_string()));
    }
    if let Some(limit) = query.limit {
        pairs.push(("limit".to_string(), limit.to_string()));
    }
    if let Some(since) = &query.since {
        pairs.push(("since".to_string(), since.clone()));
    }
    if let Some(until) = &query.until {
        pairs.push(("until".to_string(), until.clone()));
    }
    client
        .get_json("/v1/git/history", &pairs)
        .await
        .map_err(ShellError::from)
}

/// `git_commit_detail` — one commit's identity, body and changed files.
#[tauri::command]
pub async fn git_commit_detail(
    state: State<'_, AppState>,
    query: GitCommitQuery,
) -> CommandResult<GitCommitDetailResponse> {
    let client = state.client().await?;
    let pairs = [
        workspace_pair(&query.workspace),
        ("sha".to_string(), query.sha.clone()),
    ];
    client
        .get_json("/v1/git/commit", &pairs)
        .await
        .map_err(ShellError::from)
}

/// `git_show` — one file's text at one commit (read-only).
#[tauri::command]
pub async fn git_show(
    state: State<'_, AppState>,
    query: GitShowQuery,
) -> CommandResult<GitShowResponse> {
    let client = state.client().await?;
    let pairs = [
        workspace_pair(&query.workspace),
        ("sha".to_string(), query.sha.clone()),
        ("path".to_string(), query.path.as_str().to_string()),
    ];
    client
        .get_json("/v1/git/show", &pairs)
        .await
        .map_err(ShellError::from)
}

/// `git_remotes` — the configured remotes and the upstream state.
#[tauri::command]
pub async fn git_remotes(
    state: State<'_, AppState>,
    query: GitRemotesQuery,
) -> CommandResult<GitRemotesResponse> {
    let client = state.client().await?;
    client
        .get_json("/v1/git/remotes", &[workspace_pair(&query.workspace)])
        .await
        .map_err(ShellError::from)
}

/// `git_fetch` — fetch one remote as a durable B3 job (202 + `JobView`; argv-only, no prompt).
#[tauri::command]
pub async fn git_fetch(
    state: State<'_, AppState>,
    request: GitRemoteRequest,
) -> CommandResult<GitRemoteJobResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/git/fetch", &request)
        .await
        .map_err(ShellError::from)
}

/// `git_pull` — fetch + fast-forward only, as a durable B3 job.
#[tauri::command]
pub async fn git_pull(
    state: State<'_, AppState>,
    request: GitRemoteRequest,
) -> CommandResult<GitRemoteJobResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/git/pull", &request)
        .await
        .map_err(ShellError::from)
}

/// `git_push` — push the current branch (never forced), as a durable B3 job.
#[tauri::command]
pub async fn git_push(
    state: State<'_, AppState>,
    request: GitRemoteRequest,
) -> CommandResult<GitRemoteJobResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/git/push", &request)
        .await
        .map_err(ShellError::from)
}

/// `git_remote_job` — a durable remote job's state and, once settled, its typed result.
#[tauri::command]
pub async fn git_remote_job(
    state: State<'_, AppState>,
    id: String,
) -> CommandResult<GitRemoteJobResultResponse> {
    let client = state.client().await?;
    client
        .get_json(&format!("/v1/git/remote-jobs/{id}"), &[])
        .await
        .map_err(ShellError::from)
}

/// `git_branch_create` — create one local branch without checking it out.
#[tauri::command]
pub async fn git_branch_create(
    state: State<'_, AppState>,
    request: GitBranchCreateRequest,
) -> CommandResult<GitBranchCreateResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/git/branches", &request)
        .await
        .map_err(ShellError::from)
}

/// `git_branch_rename` — rename one local branch.
#[tauri::command]
pub async fn git_branch_rename(
    state: State<'_, AppState>,
    request: GitBranchRenameRequest,
) -> CommandResult<GitBranchRenameResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/git/branches/rename", &request)
        .await
        .map_err(ShellError::from)
}

/// `git_branch_delete` — delete one local branch or remote-tracking ref (never forced).
#[tauri::command]
pub async fn git_branch_delete(
    state: State<'_, AppState>,
    request: GitBranchDeleteRequest,
) -> CommandResult<GitBranchDeleteResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/git/branches/delete", &request)
        .await
        .map_err(ShellError::from)
}

/// `git_branch_upstream` — set or unset one branch's upstream.
#[tauri::command]
pub async fn git_branch_upstream(
    state: State<'_, AppState>,
    request: GitBranchUpstreamRequest,
) -> CommandResult<GitBranchUpstreamResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/git/branches/upstream", &request)
        .await
        .map_err(ShellError::from)
}

// ── tags, worktrees and submodules (gap phase tags/worktrees/submodules) ─────────────────────

/// `git_tags` — the local tags (and one remote's tags when `remote` is given).
#[tauri::command]
pub async fn git_tags(
    state: State<'_, AppState>,
    query: GitTagsQuery,
) -> CommandResult<GitTagsResponse> {
    let client = state.client().await?;
    let mut pairs = vec![workspace_pair(&query.workspace)];
    if let Some(remote) = &query.remote {
        pairs.push(("remote".to_string(), remote.clone()));
    }
    client
        .get_json("/v1/git/tags", &pairs)
        .await
        .map_err(ShellError::from)
}

/// `git_tag_create` — create one lightweight or annotated tag.
#[tauri::command]
pub async fn git_tag_create(
    state: State<'_, AppState>,
    request: GitTagCreateRequest,
) -> CommandResult<GitTagCreateResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/git/tags", &request)
        .await
        .map_err(ShellError::from)
}

/// `git_tag_delete` — delete one local tag (never a remote one).
#[tauri::command]
pub async fn git_tag_delete(
    state: State<'_, AppState>,
    request: GitTagDeleteRequest,
) -> CommandResult<GitTagDeleteResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/git/tags/delete", &request)
        .await
        .map_err(ShellError::from)
}

/// `git_worktrees` — the registered worktrees and the configured root.
#[tauri::command]
pub async fn git_worktrees(
    state: State<'_, AppState>,
    query: GitWorktreesQuery,
) -> CommandResult<GitWorktreesResponse> {
    let client = state.client().await?;
    client
        .get_json("/v1/git/worktrees", &[workspace_pair(&query.workspace)])
        .await
        .map_err(ShellError::from)
}

/// `git_worktree_add` — add one linked worktree under the configured root.
#[tauri::command]
pub async fn git_worktree_add(
    state: State<'_, AppState>,
    request: GitWorktreeAddRequest,
) -> CommandResult<GitWorktreeAddResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/git/worktrees", &request)
        .await
        .map_err(ShellError::from)
}

/// `git_worktree_remove` — remove one clean, unlocked, non-current worktree.
#[tauri::command]
pub async fn git_worktree_remove(
    state: State<'_, AppState>,
    request: GitWorktreeRemoveRequest,
) -> CommandResult<GitWorktreeRemoveResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/git/worktrees/remove", &request)
        .await
        .map_err(ShellError::from)
}

/// `git_worktree_prune` — reap stale worktree administrative records.
#[tauri::command]
pub async fn git_worktree_prune(
    state: State<'_, AppState>,
    request: GitWorktreePruneRequest,
) -> CommandResult<GitWorktreePruneResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/git/worktrees/prune", &request)
        .await
        .map_err(ShellError::from)
}

/// `git_submodules` — the declared submodules and their pins.
#[tauri::command]
pub async fn git_submodules(
    state: State<'_, AppState>,
    query: GitSubmodulesQuery,
) -> CommandResult<GitSubmodulesResponse> {
    let client = state.client().await?;
    client
        .get_json("/v1/git/submodules", &[workspace_pair(&query.workspace)])
        .await
        .map_err(ShellError::from)
}

/// `git_submodule_init` — register submodule URLs in `.git/config`.
#[tauri::command]
pub async fn git_submodule_init(
    state: State<'_, AppState>,
    request: GitSubmoduleActionRequest,
) -> CommandResult<GitSubmoduleJobResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/git/submodules/init", &request)
        .await
        .map_err(ShellError::from)
}

/// `git_submodule_update` — safe checkout at the pins (never forced, no remote tip).
#[tauri::command]
pub async fn git_submodule_update(
    state: State<'_, AppState>,
    request: GitSubmoduleActionRequest,
) -> CommandResult<GitSubmoduleJobResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/git/submodules/update", &request)
        .await
        .map_err(ShellError::from)
}

/// `git_submodule_sync` — copy the configured URLs into the submodules.
#[tauri::command]
pub async fn git_submodule_sync(
    state: State<'_, AppState>,
    request: GitSubmoduleActionRequest,
) -> CommandResult<GitSubmoduleJobResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/git/submodules/sync", &request)
        .await
        .map_err(ShellError::from)
}

// ── merge-conflict editor (gap phase merge-conflict editor, schema revision 33) ────────────────

/// `git_conflicts` — the conflicted files and the operation that owns them.
#[tauri::command]
pub async fn git_conflicts(
    state: State<'_, AppState>,
    query: GitConflictsQuery,
) -> CommandResult<GitConflictsResponse> {
    let client = state.client().await?;
    client
        .get_json("/v1/git/conflicts", &[workspace_pair(&query.workspace)])
        .await
        .map_err(ShellError::from)
}

/// `git_conflict` — one file's base/ours/theirs stage blobs, work-tree copy and marker regions.
#[tauri::command]
pub async fn git_conflict(
    state: State<'_, AppState>,
    query: GitConflictDataQuery,
) -> CommandResult<GitConflictDataResponse> {
    let client = state.client().await?;
    client
        .get_json(
            "/v1/git/conflict",
            &[
                workspace_pair(&query.workspace),
                ("path".to_string(), query.path.as_str().to_string()),
            ],
        )
        .await
        .map_err(ShellError::from)
}

/// `git_conflict_resolve` — write the resolution through the conditional file write, then stage it.
#[tauri::command]
pub async fn git_conflict_resolve(
    state: State<'_, AppState>,
    request: GitConflictResolveRequest,
) -> CommandResult<GitConflictResolveResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/git/conflict/resolve", &request)
        .await
        .map_err(ShellError::from)
}

/// `git_conflict_action` — resolve a conflict by keeping a whole side or deleting the path.
#[tauri::command]
pub async fn git_conflict_action(
    state: State<'_, AppState>,
    request: GitConflictActionRequest,
) -> CommandResult<GitConflictActionResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/git/conflict/action", &request)
        .await
        .map_err(ShellError::from)
}

/// `git_conflict_abort` — abort only the operation the request names.
#[tauri::command]
pub async fn git_conflict_abort(
    state: State<'_, AppState>,
    request: GitConflictAbortRequest,
) -> CommandResult<GitConflictAbortResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/git/conflicts/abort", &request)
        .await
        .map_err(ShellError::from)
}

/// `git_conflict_continue` — continue the operation with the editor disabled.
#[tauri::command]
pub async fn git_conflict_continue(
    state: State<'_, AppState>,
    request: GitConflictContinueRequest,
) -> CommandResult<GitConflictContinueResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/git/conflicts/continue", &request)
        .await
        .map_err(ShellError::from)
}

// ── history operations (schema revision 43): start merge/rebase/cherry-pick, revert ──────────

/// `git_operation` — start a merge, rebase or cherry-pick in-app; a conflict is a typed 200.
#[tauri::command]
pub async fn git_operation(
    state: State<'_, AppState>,
    request: GitOperationRequest,
) -> CommandResult<GitOperationResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/git/operation", &request)
        .await
        .map_err(ShellError::from)
}

/// `git_revert` — revert one commit; a conflict is a typed 200 carrying the in-progress revert.
#[tauri::command]
pub async fn git_revert(
    state: State<'_, AppState>,
    request: GitRevertRequest,
) -> CommandResult<GitRevertResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/git/revert", &request)
        .await
        .map_err(ShellError::from)
}
