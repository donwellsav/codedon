//! Computer-use commands — thin proxies to `/v1/computer/*` (schema revision 22).
//!
//! The engine owns the driver (`codedon-computer`), the engine-side safety/consent re-check and the
//! append-only action log; the shell never links a driver and never opens a window handle. Reads are
//! plain typed proxies; `computer_action`/`computer_type`/`computer_key` are mutations that hold the
//! supervisor activity lease so an engine restart cannot interrupt an in-flight action. The tier-T2
//! consent flag is passed through exactly as the UI collected it — the engine refuses without it.

use tauri::State;

use codedon_api::{
    ComputerActionRequest, ComputerActionResponse, ComputerAppsResponse, ComputerAuditQuery,
    ComputerAuditResponse, ComputerKeyRequest, ComputerKeyResponse, ComputerScreenshotQuery,
    ComputerScreenshotResponse, ComputerStatusResponse, ComputerTreeQuery, ComputerTreeResponse,
    ComputerTypeRequest, ComputerTypeResponse, ComputerWaitRequest, ComputerWaitResponse,
    ComputerWindowsResponse,
};

use crate::commands::CommandResult;
use crate::commands::app::AppState;
use crate::error::ShellError;

/// `computer_status` — driver capabilities and the safety policy.
#[tauri::command]
pub async fn computer_status(state: State<'_, AppState>) -> CommandResult<ComputerStatusResponse> {
    let client = state.client().await?;
    client
        .get_json("/v1/computer/status", &[])
        .await
        .map_err(ShellError::from)
}

/// `computer_list_apps` — the desktop application inventory.
#[tauri::command]
pub async fn computer_list_apps(state: State<'_, AppState>) -> CommandResult<ComputerAppsResponse> {
    let client = state.client().await?;
    client
        .get_json("/v1/computer/apps", &[])
        .await
        .map_err(ShellError::from)
}

/// `computer_list_windows` — the top-level window inventory with its safety flags.
#[tauri::command]
pub async fn computer_list_windows(
    state: State<'_, AppState>,
) -> CommandResult<ComputerWindowsResponse> {
    let client = state.client().await?;
    client
        .get_json("/v1/computer/windows", &[])
        .await
        .map_err(ShellError::from)
}

/// `computer_tree` — a bounded accessibility-tree snapshot.
#[tauri::command]
pub async fn computer_tree(
    state: State<'_, AppState>,
    query: ComputerTreeQuery,
) -> CommandResult<ComputerTreeResponse> {
    let client = state.client().await?;
    client
        .post_json("/v1/computer/tree", &query)
        .await
        .map_err(ShellError::from)
}

/// `computer_screenshot` — one window as a PNG data payload plus its digest.
#[tauri::command]
pub async fn computer_screenshot(
    state: State<'_, AppState>,
    query: ComputerScreenshotQuery,
) -> CommandResult<ComputerScreenshotResponse> {
    let client = state.client().await?;
    client
        .get_json(
            "/v1/computer/screenshot",
            &[("window".to_string(), query.window.to_string())],
        )
        .await
        .map_err(ShellError::from)
}

/// `computer_action` — one tier-T1 semantic UI Automation action.
#[tauri::command]
pub async fn computer_action(
    state: State<'_, AppState>,
    request: ComputerActionRequest,
) -> CommandResult<ComputerActionResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/computer/action", &request)
        .await
        .map_err(ShellError::from)
}

/// `computer_type` — tier-T2 text input (the engine requires `consent: true`).
#[tauri::command]
pub async fn computer_type(
    state: State<'_, AppState>,
    request: ComputerTypeRequest,
) -> CommandResult<ComputerTypeResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/computer/type", &request)
        .await
        .map_err(ShellError::from)
}

/// `computer_key` — tier-T2 key input (the engine requires `consent: true`).
#[tauri::command]
pub async fn computer_key(
    state: State<'_, AppState>,
    request: ComputerKeyRequest,
) -> CommandResult<ComputerKeyResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/computer/key", &request)
        .await
        .map_err(ShellError::from)
}

/// `computer_wait` — a bounded poll for text/enabled/window-title.
#[tauri::command]
pub async fn computer_wait(
    state: State<'_, AppState>,
    request: ComputerWaitRequest,
) -> CommandResult<ComputerWaitResponse> {
    let client = state.client().await?;
    client
        .post_json("/v1/computer/wait", &request)
        .await
        .map_err(ShellError::from)
}

/// `computer_audit` — the append-only action log, newest first.
#[tauri::command]
pub async fn computer_audit(
    state: State<'_, AppState>,
    query: ComputerAuditQuery,
) -> CommandResult<ComputerAuditResponse> {
    let client = state.client().await?;
    let mut pairs: Vec<(String, String)> = Vec::new();
    if let Some(window) = query.window {
        pairs.push(("window".to_string(), window.to_string()));
    }
    if let Some(limit) = query.limit {
        pairs.push(("limit".to_string(), limit.to_string()));
    }
    if let Some(offset) = query.offset {
        pairs.push(("offset".to_string(), offset.to_string()));
    }
    client
        .get_json("/v1/computer/audit", &pairs)
        .await
        .map_err(ShellError::from)
}
