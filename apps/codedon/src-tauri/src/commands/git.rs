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
    GitBranchesQuery, GitBranchesResponse, GitCheckoutRequest, GitCheckoutResponse,
    GitCommitRequest, GitCommitResponse, GitDiffQuery, GitDiffResponse, GitFileInfoResponse,
    GitHunkDecisionRequest, GitHunkDecisionResponse, GitHunksQuery, GitHunksResponse, GitInfoQuery,
    GitLineDecisionRequest, GitLineDecisionResponse, GitLogQuery, GitLogResponse, GitOutlineQuery,
    GitOutlineResponse, GitStageRequest, GitStageResponse, GitStatusQuery, GitStatusResponse,
    GitUnstageRequest, GitUnstageResponse,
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
