//! Phase B4 commands — thin proxies to `/v1/dap/*`.
//!
//! The engine owns every rule (the trust gate, the session cap, the adapter process, the DAP
//! session). This layer validates nothing about the data: it forwards ids/queries and maps the
//! engine's error envelope into [`ShellError`]. The webview never sees the bearer token, the
//! adapter socket or a raw DAP message.

use serde::Serialize;
use tauri::State;

use codedon_api::{
    DapAdaptersResponse, DapBreakpointsRequest, DapBreakpointsResponse, DapCloseResponse,
    DapCompoundStartRequest, DapCompoundStartResponse, DapConfigImportRequest,
    DapConfigImportResponse, DapConfigQuery, DapConfigResponse, DapConfigSetRequest,
    DapCreateRequest, DapEvaluateRequest, DapEvaluateResponse, DapExceptionBreakpointsRequest,
    DapExceptionBreakpointsResponse, DapFunctionBreakpointsRequest, DapFunctionBreakpointsResponse,
    DapInlineValuesRequest, DapInlineValuesResponse, DapProcessesQuery, DapProcessesResponse,
    DapRestartResponse, DapRunToCursorRequest, DapRunToCursorResponse, DapScopesQuery,
    DapScopesResponse, DapSessionView, DapSessionsQuery, DapSessionsResponse,
    DapSetVariableRequest, DapSetVariableResponse, DapSourceRequest, DapSourceResponse,
    DapStackQuery, DapStackResponse, DapStepRequest, DapStepResponse, DapThreadsResponse,
    DapVariablesQuery, DapVariablesResponse,
};

use crate::commands::CommandResult;
use crate::commands::app::AppState;
use crate::error::ShellError;

/// Serialize a query struct into the engine client's `(name, value)` pairs, dropping absent
/// optionals (a `null` query parameter is not the same as an absent one for the engine's extractors).
fn query_pairs<T: Serialize>(query: &T) -> Vec<(String, String)> {
    let value = serde_json::to_value(query).unwrap_or(serde_json::Value::Null);
    match value {
        serde_json::Value::Object(map) => map
            .into_iter()
            .filter_map(|(key, value)| match value {
                serde_json::Value::Null => None,
                serde_json::Value::String(text) => Some((key, text)),
                other => Some((key, other.to_string())),
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// `dap_adapters` — the five detected adapters and the pinned protocol identity.
#[tauri::command]
pub async fn dap_adapters(state: State<'_, AppState>) -> CommandResult<DapAdaptersResponse> {
    let client = state.client().await?;
    client
        .get_json("/v1/dap/adapters", &[])
        .await
        .map_err(ShellError::from)
}

/// `dap_processes` — the bounded, read-only attach process browser.
#[tauri::command]
pub async fn dap_processes(
    state: State<'_, AppState>,
    query: DapProcessesQuery,
) -> CommandResult<DapProcessesResponse> {
    let client = state.client().await?;
    client
        .get_json("/v1/dap/processes", &query_pairs(&query))
        .await
        .map_err(ShellError::from)
}

/// `dap_config` — the workspace's launch configs, watches, breakpoints and overrides.
#[tauri::command]
pub async fn dap_config(
    state: State<'_, AppState>,
    query: DapConfigQuery,
) -> CommandResult<DapConfigResponse> {
    let client = state.client().await?;
    client
        .get_json("/v1/dap/config", &query_pairs(&query))
        .await
        .map_err(ShellError::from)
}

/// `dap_config_set` — validate and write the whole per-workspace config atomically.
#[tauri::command]
pub async fn dap_config_set(
    state: State<'_, AppState>,
    request: DapConfigSetRequest,
) -> CommandResult<DapConfigResponse> {
    let client = state.client().await?;
    client
        .put_json("/v1/dap/config", &request)
        .await
        .map_err(ShellError::from)
}

/// `dap_session_create` — trust-gated; spawns no adapter for an untrusted workspace.
#[tauri::command]
pub async fn dap_session_create(
    state: State<'_, AppState>,
    request: DapCreateRequest,
) -> CommandResult<DapSessionView> {
    let client = state.client().await?;
    client
        .post_json("/v1/dap/sessions", &request)
        .await
        .map_err(ShellError::from)
}

/// `dap_sessions` — the live/ended sessions (newest first).
#[tauri::command]
pub async fn dap_sessions(
    state: State<'_, AppState>,
    query: DapSessionsQuery,
) -> CommandResult<DapSessionsResponse> {
    let client = state.client().await?;
    client
        .get_json("/v1/dap/sessions", &query_pairs(&query))
        .await
        .map_err(ShellError::from)
}

/// `dap_session` — one session's state/capabilities (the panel's reload truth).
#[tauri::command]
pub async fn dap_session(state: State<'_, AppState>, id: String) -> CommandResult<DapSessionView> {
    let client = state.client().await?;
    client
        .get_json(&format!("/v1/dap/sessions/{id}"), &[])
        .await
        .map_err(ShellError::from)
}

/// `dap_session_close` — 202 `disconnecting`.
#[tauri::command]
pub async fn dap_session_close(
    state: State<'_, AppState>,
    id: String,
) -> CommandResult<DapCloseResponse> {
    let client = state.client().await?;
    client
        .delete_json(&format!("/v1/dap/sessions/{id}"))
        .await
        .map_err(ShellError::from)
}

/// `dap_breakpoints` — the whole set for one source, with adapter verification.
#[tauri::command]
pub async fn dap_breakpoints(
    state: State<'_, AppState>,
    id: String,
    request: DapBreakpointsRequest,
) -> CommandResult<DapBreakpointsResponse> {
    let client = state.client().await?;
    client
        .post_json(&format!("/v1/dap/sessions/{id}/breakpoints"), &request)
        .await
        .map_err(ShellError::from)
}

/// `dap_threads` — the adapter's threads after a stop.
#[tauri::command]
pub async fn dap_threads(
    state: State<'_, AppState>,
    id: String,
) -> CommandResult<DapThreadsResponse> {
    let client = state.client().await?;
    client
        .get_json(&format!("/v1/dap/sessions/{id}/threads"), &[])
        .await
        .map_err(ShellError::from)
}

/// `dap_stack` — a paged stack trace (20 frames by default).
#[tauri::command]
pub async fn dap_stack(
    state: State<'_, AppState>,
    id: String,
    query: DapStackQuery,
) -> CommandResult<DapStackResponse> {
    let client = state.client().await?;
    client
        .get_json(
            &format!("/v1/dap/sessions/{id}/stack"),
            &query_pairs(&query),
        )
        .await
        .map_err(ShellError::from)
}

/// `dap_scopes` — the scopes of one frame.
#[tauri::command]
pub async fn dap_scopes(
    state: State<'_, AppState>,
    id: String,
    query: DapScopesQuery,
) -> CommandResult<DapScopesResponse> {
    let client = state.client().await?;
    client
        .get_json(
            &format!("/v1/dap/sessions/{id}/scopes"),
            &query_pairs(&query),
        )
        .await
        .map_err(ShellError::from)
}

/// `dap_variables` — a paged, generation-fenced variable page.
#[tauri::command]
pub async fn dap_variables(
    state: State<'_, AppState>,
    id: String,
    query: DapVariablesQuery,
) -> CommandResult<DapVariablesResponse> {
    let client = state.client().await?;
    client
        .get_json(
            &format!("/v1/dap/sessions/{id}/variables"),
            &query_pairs(&query),
        )
        .await
        .map_err(ShellError::from)
}

/// `dap_evaluate` — watch/repl/hover evaluation (the adapter's error is a 200 value).
#[tauri::command]
pub async fn dap_evaluate(
    state: State<'_, AppState>,
    id: String,
    request: DapEvaluateRequest,
) -> CommandResult<DapEvaluateResponse> {
    let client = state.client().await?;
    client
        .post_json(&format!("/v1/dap/sessions/{id}/evaluate"), &request)
        .await
        .map_err(ShellError::from)
}

/// `dap_step` — continue/next/step_in/step_out/pause.
#[tauri::command]
pub async fn dap_step(
    state: State<'_, AppState>,
    id: String,
    request: DapStepRequest,
) -> CommandResult<DapStepResponse> {
    let client = state.client().await?;
    client
        .post_json(&format!("/v1/dap/sessions/{id}/step"), &request)
        .await
        .map_err(ShellError::from)
}

/// `dap_restart` — only when the adapter advertises restart.
#[tauri::command]
pub async fn dap_restart(
    state: State<'_, AppState>,
    id: String,
) -> CommandResult<DapRestartResponse> {
    let client = state.client().await?;
    client
        .post_json(
            &format!("/v1/dap/sessions/{id}/restart"),
            &serde_json::json!({}),
        )
        .await
        .map_err(ShellError::from)
}

/// `dap_source` — a bounded read-only `sourceReference` fetch.
#[tauri::command]
pub async fn dap_source(
    state: State<'_, AppState>,
    id: String,
    request: DapSourceRequest,
) -> CommandResult<DapSourceResponse> {
    let client = state.client().await?;
    client
        .post_json(&format!("/v1/dap/sessions/{id}/source"), &request)
        .await
        .map_err(ShellError::from)
}

/// `dap_variable_set` — the DAP `setVariable` write (the value is an adapter expression).
#[tauri::command]
pub async fn dap_variable_set(
    state: State<'_, AppState>,
    id: String,
    request: DapSetVariableRequest,
) -> CommandResult<DapSetVariableResponse> {
    let client = state.client().await?;
    client
        .post_json(&format!("/v1/dap/sessions/{id}/variables"), &request)
        .await
        .map_err(ShellError::from)
}

/// `dap_exception_breakpoints` — enable adapter-advertised exception filters.
#[tauri::command]
pub async fn dap_exception_breakpoints(
    state: State<'_, AppState>,
    id: String,
    request: DapExceptionBreakpointsRequest,
) -> CommandResult<DapExceptionBreakpointsResponse> {
    let client = state.client().await?;
    client
        .post_json(
            &format!("/v1/dap/sessions/{id}/exception_breakpoints"),
            &request,
        )
        .await
        .map_err(ShellError::from)
}

/// `dap_function_breakpoints` — replace the whole function breakpoint set.
#[tauri::command]
pub async fn dap_function_breakpoints(
    state: State<'_, AppState>,
    id: String,
    request: DapFunctionBreakpointsRequest,
) -> CommandResult<DapFunctionBreakpointsResponse> {
    let client = state.client().await?;
    client
        .post_json(
            &format!("/v1/dap/sessions/{id}/function_breakpoints"),
            &request,
        )
        .await
        .map_err(ShellError::from)
}

/// `dap_inline_values` — the adapter's `inlineValues` at the current stop.
#[tauri::command]
pub async fn dap_inline_values(
    state: State<'_, AppState>,
    id: String,
    request: DapInlineValuesRequest,
) -> CommandResult<DapInlineValuesResponse> {
    let client = state.client().await?;
    client
        .post_json(&format!("/v1/dap/sessions/{id}/inline_values"), &request)
        .await
        .map_err(ShellError::from)
}

/// `dap_run_to_cursor` — a temporary source breakpoint + continue (removed at the next stop).
#[tauri::command]
pub async fn dap_run_to_cursor(
    state: State<'_, AppState>,
    id: String,
    request: DapRunToCursorRequest,
) -> CommandResult<DapRunToCursorResponse> {
    let client = state.client().await?;
    client
        .post_json(&format!("/v1/dap/sessions/{id}/run_to_cursor"), &request)
        .await
        .map_err(ShellError::from)
}

/// `dap_config_import` — merge `.vscode/launch.json` and `.codedon/launch.json` (no execution).
#[tauri::command]
pub async fn dap_config_import(
    state: State<'_, AppState>,
    request: DapConfigImportRequest,
) -> CommandResult<DapConfigImportResponse> {
    let client = state.client().await?;
    client
        .post_json("/v1/dap/config/import", &request)
        .await
        .map_err(ShellError::from)
}

/// `dap_compound_start` — start every member of a stored compound as its own session.
///
/// The route answers one result per referenced configuration (each either a session id or a typed
/// refusal); the engine never pretends a member started.
#[tauri::command]
pub async fn dap_compound_start(
    state: State<'_, AppState>,
    request: DapCompoundStartRequest,
) -> CommandResult<DapCompoundStartResponse> {
    let client = state.client().await?;
    client
        .post_json("/v1/dap/compounds/start", &request)
        .await
        .map_err(ShellError::from)
}
