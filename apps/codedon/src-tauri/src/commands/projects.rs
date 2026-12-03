//! Phase B8.7 commands — thin proxies to `/v1/projects`, `/v1/clones`, `/v1/scrapbooks` and the
//! B5 scaffold/vend jobs.
//!
//! The engine owns every rule: a build/clone is a durable job, a write needs the confirmation
//! token, a root is a registered workspace id and the shell never resolves a path. The commands
//! hold an activity lease for the mutating calls so a supervisor restart cannot interrupt an
//! in-flight write; reads are plain typed proxies.

use tauri::State;

use codedon_api::{
    CloneCheckoutRequest, CloneCheckoutResponse, CloneCreateRequest, CloneDeleteResponse,
    CloneJobResponse, CloneListResponse, ClonePullRequest, ProjectActionRequest,
    ProjectBuildResponse, ProjectCreateRequest, ProjectDeleteResponse, ProjectLicenceBundleRequest,
    ProjectLicenceBundleResponse, ProjectListResponse, ProjectUpdateRequest,
    RepoIndexCreateRequest, RepoIndexDeleteResponse, RepoIndexListResponse, RepoIndexQuery,
    RepoIndexResponse, ScaffoldRequest, ScaffoldResponse, ScrapbookCreateRequest,
    ScrapbookDeleteResponse, ScrapbookGetResponse, ScrapbookListResponse, VendRequest, VendResponse,
};

use crate::commands::CommandResult;
use crate::commands::app::AppState;
use crate::error::ShellError;

/// `projects_list` — the project rows, newest first.
#[tauri::command]
pub async fn projects_list(state: State<'_, AppState>) -> CommandResult<ProjectListResponse> {
    let client = state.client().await?;
    client
        .get_json("/v1/projects", &[])
        .await
        .map_err(ShellError::from)
}

/// `project_create` — write the definition and start the scaffold job.
#[tauri::command]
pub async fn project_create(
    state: State<'_, AppState>,
    request: ProjectCreateRequest,
) -> CommandResult<ProjectBuildResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/projects", &request)
        .await
        .map_err(ShellError::from)
}

/// `project_rebuild` — re-run the stored definition as a new durable job.
#[tauri::command]
pub async fn project_rebuild(
    state: State<'_, AppState>,
    id: String,
    request: ProjectActionRequest,
) -> CommandResult<ProjectBuildResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json(&format!("/v1/projects/{id}/rebuild"), &request)
        .await
        .map_err(ShellError::from)
}

/// `project_update` — merge spec fields, then rebuild.
#[tauri::command]
pub async fn project_update(
    state: State<'_, AppState>,
    id: String,
    request: ProjectUpdateRequest,
) -> CommandResult<ProjectBuildResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json(&format!("/v1/projects/{id}/update"), &request)
        .await
        .map_err(ShellError::from)
}

/// `project_delete` — remove the row and the built tree.
#[tauri::command]
pub async fn project_delete(
    state: State<'_, AppState>,
    id: String,
) -> CommandResult<ProjectDeleteResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .delete_json(&format!("/v1/projects/{id}"))
        .await
        .map_err(ShellError::from)
}

/// `project_licence_bundle` — build the attribution bundle and answer its manifest.
#[tauri::command]
pub async fn project_licence_bundle(
    state: State<'_, AppState>,
    id: String,
    request: ProjectLicenceBundleRequest,
) -> CommandResult<ProjectLicenceBundleResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json(&format!("/v1/projects/{id}/licence-bundle"), &request)
        .await
        .map_err(ShellError::from)
}

/// `clones_list` — the clone rows.
#[tauri::command]
pub async fn clones_list(state: State<'_, AppState>) -> CommandResult<CloneListResponse> {
    let client = state.client().await?;
    client
        .get_json("/v1/clones", &[])
        .await
        .map_err(ShellError::from)
}

/// `clone_create` — record the clone and run `git clone` as a durable job.
#[tauri::command]
pub async fn clone_create(
    state: State<'_, AppState>,
    request: CloneCreateRequest,
) -> CommandResult<CloneJobResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/clones", &request)
        .await
        .map_err(ShellError::from)
}

/// `clone_pull` — fetch + fast-forward as a durable job.
#[tauri::command]
pub async fn clone_pull(
    state: State<'_, AppState>,
    name: String,
    request: ClonePullRequest,
) -> CommandResult<CloneJobResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json(&format!("/v1/clones/{name}/pull"), &request)
        .await
        .map_err(ShellError::from)
}

/// `clone_checkout` — switch the clone to one validated ref.
#[tauri::command]
pub async fn clone_checkout(
    state: State<'_, AppState>,
    name: String,
    request: CloneCheckoutRequest,
) -> CommandResult<CloneCheckoutResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json(&format!("/v1/clones/{name}/checkout"), &request)
        .await
        .map_err(ShellError::from)
}

/// `clone_delete` — remove the row and the clone directory.
#[tauri::command]
pub async fn clone_delete(
    state: State<'_, AppState>,
    name: String,
) -> CommandResult<CloneDeleteResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .delete_json(&format!("/v1/clones/{name}"))
        .await
        .map_err(ShellError::from)
}

/// `scrapbooks_list` — the scrapbook rows.
#[tauri::command]
pub async fn scrapbooks_list(state: State<'_, AppState>) -> CommandResult<ScrapbookListResponse> {
    let client = state.client().await?;
    client
        .get_json("/v1/scrapbooks", &[])
        .await
        .map_err(ShellError::from)
}

/// `scrapbook_get` — the row plus the first catalogue page.
#[tauri::command]
pub async fn scrapbook_get(
    state: State<'_, AppState>,
    id: String,
) -> CommandResult<ScrapbookGetResponse> {
    let client = state.client().await?;
    client
        .get_json(&format!("/v1/scrapbooks/{id}"), &[])
        .await
        .map_err(ShellError::from)
}

/// `scrapbook_create` — index one registered workspace directory.
#[tauri::command]
pub async fn scrapbook_create(
    state: State<'_, AppState>,
    request: ScrapbookCreateRequest,
) -> CommandResult<ScrapbookGetResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/scrapbooks", &request)
        .await
        .map_err(ShellError::from)
}

/// `scrapbook_delete` — remove the row and its catalogue directory.
#[tauri::command]
pub async fn scrapbook_delete(
    state: State<'_, AppState>,
    id: String,
) -> CommandResult<ScrapbookDeleteResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .delete_json(&format!("/v1/scrapbooks/{id}"))
        .await
        .map_err(ShellError::from)
}

/// `library_scaffold` — the B5 scaffold job (the RecordView "Use in project" create path).
#[tauri::command]
pub async fn library_scaffold(
    state: State<'_, AppState>,
    request: ScaffoldRequest,
) -> CommandResult<ScaffoldResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/library/scaffold", &request)
        .await
        .map_err(ShellError::from)
}

/// `library_vend` — the B5 vendor job (the RecordView "Use in project" existing-project path).
#[tauri::command]
pub async fn library_vend(
    state: State<'_, AppState>,
    id: String,
    request: VendRequest,
) -> CommandResult<VendResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json(&format!("/v1/library/entries/{id}/vend"), &request)
        .await
        .map_err(ShellError::from)
}

// ── the native repository-scraper index (phase B1b) ─────────────────────────────────────────

/// `repo_index_list` — the indexed repositories, newest first.
#[tauri::command]
pub async fn repo_index_list(
    state: State<'_, AppState>,
) -> CommandResult<RepoIndexListResponse> {
    let client = state.client().await?;
    client
        .get_json("/v1/repos/index", &[])
        .await
        .map_err(ShellError::from)
}

/// `repo_index_create` — bounded scan of an owned clone or a registered workspace directory.
#[tauri::command]
pub async fn repo_index_create(
    state: State<'_, AppState>,
    request: RepoIndexCreateRequest,
) -> CommandResult<RepoIndexResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/repos/index", &request)
        .await
        .map_err(ShellError::from)
}

/// `repo_index_get` — one index plus a filtered catalogue page.
#[tauri::command]
pub async fn repo_index_get(
    state: State<'_, AppState>,
    id: String,
    query: RepoIndexQuery,
) -> CommandResult<RepoIndexResponse> {
    let client = state.client().await?;
    let mut pairs: Vec<(String, String)> = Vec::new();
    if let Some(q) = query.q.filter(|q| !q.is_empty()) {
        pairs.push(("q".to_string(), q));
    }
    if let Some(offset) = query.offset {
        pairs.push(("offset".to_string(), offset.to_string()));
    }
    if let Some(limit) = query.limit {
        pairs.push(("limit".to_string(), limit.to_string()));
    }
    client
        .get_json(&format!("/v1/repos/index/{id}"), &pairs)
        .await
        .map_err(ShellError::from)
}

/// `repo_index_delete` — drop one index (the indexed tree is never written).
#[tauri::command]
pub async fn repo_index_delete(
    state: State<'_, AppState>,
    id: String,
) -> CommandResult<RepoIndexDeleteResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .delete_json(&format!("/v1/repos/index/{id}"))
        .await
        .map_err(ShellError::from)
}
