//! Workspace commands — thin proxies to `/v1/workspaces`.
//!
//! The engine owns every rule here (containment, duplicates, limits, trust durable state); the
//! shell validates only what it can validate without duplicating those rules: that the arguments
//! are well-formed ids/paths, and that the engine is ready. No path is ever "resolved" in the shell.

use tauri::State;

use codedon_api::{
    CreateWorkspaceRequest, WorkspaceCloseResponse, WorkspaceListResponse, WorkspaceOpenResponse,
    WorkspaceResponse,
};
use codedon_model::WorkspaceId;

use crate::commands::CommandResult;
use crate::commands::app::AppState;
use crate::error::{ShellError, codes};

fn parse_workspace_id(workspace: &str) -> CommandResult<WorkspaceId> {
    WorkspaceId::parse(workspace).map_err(|error| {
        ShellError::new(
            codes::INVALID_ARGUMENT,
            format!("`workspace` is not a workspace id: {error}"),
        )
        .with_details(serde_json::json!({ "field": "workspace" }))
    })
}

/// `workspace_list` — every registered workspace, most recently opened first.
#[tauri::command]
pub async fn workspace_list(state: State<'_, AppState>) -> CommandResult<WorkspaceListResponse> {
    let client = state.client().await?;
    client
        .get_json("/v1/workspaces", &[])
        .await
        .map_err(ShellError::from)
}

/// `workspace_create` — register a folder (the engine canonicalises and validates it).
#[tauri::command]
pub async fn workspace_create(
    state: State<'_, AppState>,
    request: CreateWorkspaceRequest,
) -> CommandResult<WorkspaceResponse> {
    // A create is a durable state change: hold an activity lease so a supervisor restart cannot
    // interrupt it mid-flight (the idle gate).
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/workspaces", &request)
        .await
        .map_err(ShellError::from)
}

/// `workspace_open` — mark a workspace open (starts its watcher engine-side).
#[tauri::command]
pub async fn workspace_open(
    state: State<'_, AppState>,
    workspace: String,
) -> CommandResult<WorkspaceOpenResponse> {
    let id = parse_workspace_id(&workspace)?;
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json(&format!("/v1/workspaces/{}/open", id.as_str()), &())
        .await
        .map_err(ShellError::from)
}

/// `workspace_close` — forget the open state (never the registration).
#[tauri::command]
pub async fn workspace_close(
    state: State<'_, AppState>,
    workspace: String,
) -> CommandResult<WorkspaceCloseResponse> {
    let id = parse_workspace_id(&workspace)?;
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json(&format!("/v1/workspaces/{}/close", id.as_str()), &())
        .await
        .map_err(ShellError::from)
}

/// `workspace_trust` — grant trust to a registered folder.
///
/// Trust is a **grant** on the wire (`POST /v1/workspaces/{id}/trust`); there is no revoke route in
/// the v1 contract. The command therefore cannot be used to *lower* trust: the UI's trust toggle is
/// one-way at step 6, and the engine's durable row is the authority.
#[tauri::command]
pub async fn workspace_trust(
    state: State<'_, AppState>,
    workspace: String,
) -> CommandResult<WorkspaceResponse> {
    let id = parse_workspace_id(&workspace)?;
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json(&format!("/v1/workspaces/{}/trust", id.as_str()), &())
        .await
        .map_err(ShellError::from)
}
