//! Phase B5 commands — thin proxies to `/v1/tasks`, `/v1/tools`, `/v1/convert`,
//! `/v1/security/scan` and `/v1/recipes`.
//!
//! Like every other command module, this layer validates nothing about the domain: the engine owns
//! detection, consent, the caps and the confirmation tokens. It forwards typed queries/bodies and
//! maps the engine's error envelope into [`ShellError`]; the webview never sees the bearer token.

use tauri::State;

use codedon_api::{
    ConvertCapabilitiesResponse, ConvertRequest, ConvertResponse, RecipeDetailResponse,
    RecipeListQuery, RecipeListResponse, RecipeRunRequest, RecipeRunResponse, SecurityScanQuery,
    SecurityScanResponse, TaskListQuery, TaskListResponse, TaskRunRequest, TaskStartResponse,
    ToolConsentRequest, ToolConsentResponse, ToolRunRequest, ToolRunResponse, ToolView, ToolsQuery,
    ToolsResponse,
};

use crate::commands::CommandResult;
use crate::commands::app::AppState;
use crate::error::ShellError;

/// `tasks_list` — detection for one registered root (30 s cache; `refresh` bypasses it).
#[tauri::command]
pub async fn tasks_list(
    state: State<'_, AppState>,
    query: TaskListQuery,
) -> CommandResult<TaskListResponse> {
    let client = state.client().await?;
    let mut params = vec![("root".to_string(), query.root)];
    if query.refresh == Some(true) {
        params.push(("refresh".to_string(), "true".to_string()));
    }
    client
        .get_json("/v1/tasks", &params)
        .await
        .map_err(ShellError::from)
}

/// `task_run` — resolve a task id + argument values; the engine re-detects and submits a job.
#[tauri::command]
pub async fn task_run(
    state: State<'_, AppState>,
    request: TaskRunRequest,
) -> CommandResult<TaskStartResponse> {
    let client = state.client().await?;
    client
        .post_json("/v1/tasks/run", &request)
        .await
        .map_err(ShellError::from)
}

/// `tools_list` — the four detection cards (30 s cache; `refresh` bypasses it).
#[tauri::command]
pub async fn tools_list(
    state: State<'_, AppState>,
    query: ToolsQuery,
) -> CommandResult<ToolsResponse> {
    let client = state.client().await?;
    let mut params: Vec<(String, String)> = Vec::new();
    if query.refresh == Some(true) {
        params.push(("refresh".to_string(), "true".to_string()));
    }
    client
        .get_json("/v1/tools", &params)
        .await
        .map_err(ShellError::from)
}

/// `tool_get` — one card.
#[tauri::command]
pub async fn tool_get(state: State<'_, AppState>, id: String) -> CommandResult<ToolView> {
    let client = state.client().await?;
    client
        .get_json(&format!("/v1/tools/{id}"), &[])
        .await
        .map_err(ShellError::from)
}

/// `tool_run` — one typed action; the answer is always the durable job.
#[tauri::command]
pub async fn tool_run(
    state: State<'_, AppState>,
    id: String,
    request: ToolRunRequest,
) -> CommandResult<ToolRunResponse> {
    let client = state.client().await?;
    client
        .post_json(&format!("/v1/tools/{id}/run"), &request)
        .await
        .map_err(ShellError::from)
}

/// `tool_consent` — grant or revoke the mutating/network tier (a Tier-0 engine row).
#[tauri::command]
pub async fn tool_consent(
    state: State<'_, AppState>,
    request: ToolConsentRequest,
) -> CommandResult<ToolConsentResponse> {
    let client = state.client().await?;
    client
        .post_json("/v1/tools/consent", &request)
        .await
        .map_err(ShellError::from)
}

/// `convert_capabilities` — the sidecar's own capability document, projected.
#[tauri::command]
pub async fn convert_capabilities(
    state: State<'_, AppState>,
) -> CommandResult<ConvertCapabilitiesResponse> {
    let client = state.client().await?;
    client
        .get_json("/v1/convert/capabilities", &[])
        .await
        .map_err(ShellError::from)
}

/// `convert` — a format conversion of in-memory bytes (never a client path).
#[tauri::command]
pub async fn convert(
    state: State<'_, AppState>,
    request: ConvertRequest,
) -> CommandResult<ConvertResponse> {
    let client = state.client().await?;
    client
        .post_json("/v1/convert", &request)
        .await
        .map_err(ShellError::from)
}

/// `security_scan` — credential-shaped findings for one root (path/kind/line only).
#[tauri::command]
pub async fn security_scan(
    state: State<'_, AppState>,
    query: SecurityScanQuery,
) -> CommandResult<SecurityScanResponse> {
    let client = state.client().await?;
    client
        .get_json("/v1/security/scan", &[("root".to_string(), query.root)])
        .await
        .map_err(ShellError::from)
}

/// `recipes_list` — the crates under the library root's `recipes/` directory.
#[tauri::command]
pub async fn recipes_list(
    state: State<'_, AppState>,
    query: RecipeListQuery,
) -> CommandResult<RecipeListResponse> {
    let client = state.client().await?;
    let mut params: Vec<(String, String)> = Vec::new();
    if query.refresh == Some(true) {
        params.push(("refresh".to_string(), "true".to_string()));
    }
    client
        .get_json("/v1/recipes", &params)
        .await
        .map_err(ShellError::from)
}

/// `recipe_get` — one recipe card plus its bounded README.
#[tauri::command]
pub async fn recipe_get(
    state: State<'_, AppState>,
    id: String,
) -> CommandResult<RecipeDetailResponse> {
    let client = state.client().await?;
    client
        .get_json(&format!("/v1/recipes/{id}"), &[])
        .await
        .map_err(ShellError::from)
}

/// `recipe_run` — a `recipe` job (offline by default; evidence records the network flag).
#[tauri::command]
pub async fn recipe_run(
    state: State<'_, AppState>,
    id: String,
    request: RecipeRunRequest,
) -> CommandResult<RecipeRunResponse> {
    let client = state.client().await?;
    client
        .post_json(&format!("/v1/recipes/{id}/run"), &request)
        .await
        .map_err(ShellError::from)
}
