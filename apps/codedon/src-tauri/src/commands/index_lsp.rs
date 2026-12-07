//! Index/search and language-server commands (phases B8.4/B8.5).
//!
//! Thin proxies only: the engine owns the index and the LSP pool, every rule (caps, capabilities,
//! edit-plan safety, UTF-16 positions) lives there. The webview never sees a language-server socket
//! or a position encoding; it sends `LspRequest` and receives the engine's UTF-16 projection.
//!
//! The depth verbs are the documented generic-request table on the engine (`method` names
//! `hover`/`completion`/`definition`/`references`/`documentSymbol`/`formatting`/`signature` +
//! the `context` passthrough), which is why there is one `lsp_request` command rather than one per
//! verb: the method table is the contract and it grows without a shell change.

use tauri::State;

use codedon_api::{
    ContentSearchRequest, ContentSearchResponse, LspCodeLensesRequest, LspCodeLensesResponse,
    LspConfigDetectRequest, LspConfigImportRequest, LspConfigImportResponse, LspConfigResponse,
    LspConfigUpdateRequest, LspDebugLensStartRequest, LspDebugLensStartResponse,
    LspDebugLensStatusResponse, LspDidChangeRequest, LspDidCloseRequest, LspDidOpenRequest,
    LspEditApplyRequest, LspEditApplyResponse, LspEditPlanView, LspEditPreviewRequest,
    LspExecuteCommandRequest, LspExecuteCommandResponse, LspInlayHintsRequest,
    LspInlayHintsResponse, LspPullDiagnosticsRequest, LspPullDiagnosticsResponse, LspRequest,
    LspRequestResponse, LspSemanticTokensRequest, LspSemanticTokensResponse, LspServersQuery,
    LspServersResponse, LspWorkspaceSymbolsRequest, LspWorkspaceSymbolsResponse,
};

use crate::commands::CommandResult;
use crate::commands::app::AppState;
use crate::error::ShellError;

/// `search_content` — the engine's FTS5 content search (phase B8.4).
#[tauri::command]
pub async fn search_content(
    state: State<'_, AppState>,
    request: ContentSearchRequest,
) -> CommandResult<ContentSearchResponse> {
    let client = state.client().await?;
    client
        .post_json("/v1/search/content", &request)
        .await
        .map_err(ShellError::from)
}

/// `lsp_servers` — registry status for the Problems panel and the server picker.
#[tauri::command]
pub async fn lsp_servers(
    state: State<'_, AppState>,
    query: LspServersQuery,
) -> CommandResult<LspServersResponse> {
    let client = state.client().await?;
    let mut pairs = vec![(
        "workspace".to_string(),
        query.workspace.as_str().to_string(),
    )];
    if let Some(language) = &query.language {
        pairs.push(("language".to_string(), language.clone()));
    }
    client
        .get_json("/v1/lsp/servers", &pairs)
        .await
        .map_err(ShellError::from)
}

/// `lsp_request` — one depth verb (`hover`, `completion`, `definition`, …) with its position.
#[tauri::command]
pub async fn lsp_request(
    state: State<'_, AppState>,
    request: LspRequest,
) -> CommandResult<LspRequestResponse> {
    let client = state.client().await?;
    client
        .post_json("/v1/lsp/request", &request)
        .await
        .map_err(ShellError::from)
}

/// `lsp_did_open` — tell the server the editor opened a document.
#[tauri::command]
pub async fn lsp_did_open(
    state: State<'_, AppState>,
    request: LspDidOpenRequest,
) -> CommandResult<()> {
    let client = state.client().await?;
    client
        .post_unit("/v1/lsp/did_open", &request)
        .await
        .map_err(ShellError::from)
}

/// `lsp_did_change` — coalesced full-document sync after an edit.
#[tauri::command]
pub async fn lsp_did_change(
    state: State<'_, AppState>,
    request: LspDidChangeRequest,
) -> CommandResult<()> {
    let client = state.client().await?;
    client
        .post_unit("/v1/lsp/did_change", &request)
        .await
        .map_err(ShellError::from)
}

/// `lsp_did_close` — tell the server the editor closed a document.
#[tauri::command]
pub async fn lsp_did_close(
    state: State<'_, AppState>,
    request: LspDidCloseRequest,
) -> CommandResult<()> {
    let client = state.client().await?;
    client
        .post_unit("/v1/lsp/did_close", &request)
        .await
        .map_err(ShellError::from)
}

/// `lsp_edit_preview` — a rename/format/code-action plan (nothing is written).
#[tauri::command]
pub async fn lsp_edit_preview(
    state: State<'_, AppState>,
    request: LspEditPreviewRequest,
) -> CommandResult<LspEditPlanView> {
    let client = state.client().await?;
    client
        .post_json("/v1/lsp/edit/preview", &request)
        .await
        .map_err(ShellError::from)
}

/// `lsp_edit_apply` — apply one previewed plan by id (the engine re-checks staleness).
#[tauri::command]
pub async fn lsp_edit_apply(
    state: State<'_, AppState>,
    request: LspEditApplyRequest,
) -> CommandResult<LspEditApplyResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/lsp/edit/apply", &request)
        .await
        .map_err(ShellError::from)
}

/// `lsp_workspace_symbols` — the server's `workspace/symbol` results, projected to workspace paths.
#[tauri::command]
pub async fn lsp_workspace_symbols(
    state: State<'_, AppState>,
    request: LspWorkspaceSymbolsRequest,
) -> CommandResult<LspWorkspaceSymbolsResponse> {
    let client = state.client().await?;
    client
        .post_json("/v1/lsp/workspace_symbols", &request)
        .await
        .map_err(ShellError::from)
}

/// `lsp_inlay_hints` — the server's inlay hints for one document (UTF-16 positions).
#[tauri::command]
pub async fn lsp_inlay_hints(
    state: State<'_, AppState>,
    request: LspInlayHintsRequest,
) -> CommandResult<LspInlayHintsResponse> {
    let client = state.client().await?;
    client
        .post_json("/v1/lsp/inlay_hints", &request)
        .await
        .map_err(ShellError::from)
}

/// `lsp_semantic_tokens` — the decoded semantic-token overlay for one document.
#[tauri::command]
pub async fn lsp_semantic_tokens(
    state: State<'_, AppState>,
    request: LspSemanticTokensRequest,
) -> CommandResult<LspSemanticTokensResponse> {
    let client = state.client().await?;
    client
        .post_json("/v1/lsp/semantic_tokens", &request)
        .await
        .map_err(ShellError::from)
}

/// `lsp_config` — the effective per-server configuration and its observed states.
#[tauri::command]
pub async fn lsp_config(
    state: State<'_, AppState>,
    query: LspServersQuery,
) -> CommandResult<LspConfigResponse> {
    let client = state.client().await?;
    let mut pairs = vec![(
        "workspace".to_string(),
        query.workspace.as_str().to_string(),
    )];
    if let Some(language) = &query.language {
        pairs.push(("language".to_string(), language.clone()));
    }
    client
        .get_json("/v1/lsp/config", &pairs)
        .await
        .map_err(ShellError::from)
}

/// `lsp_config_set` — apply per-server changes (enable/disable, path, args, env, init options).
#[tauri::command]
pub async fn lsp_config_set(
    state: State<'_, AppState>,
    request: LspConfigUpdateRequest,
) -> CommandResult<LspConfigResponse> {
    let client = state.client().await?;
    client
        .put_json("/v1/lsp/config", &request)
        .await
        .map_err(ShellError::from)
}

/// `lsp_config_import` — import an old LSP configuration document.
#[tauri::command]
pub async fn lsp_config_import(
    state: State<'_, AppState>,
    request: LspConfigImportRequest,
) -> CommandResult<LspConfigImportResponse> {
    let client = state.client().await?;
    client
        .post_json("/v1/lsp/config/import", &request)
        .await
        .map_err(ShellError::from)
}

/// `lsp_config_detect` — invalidate the detection cache and re-probe the known servers.
#[tauri::command]
pub async fn lsp_config_detect(
    state: State<'_, AppState>,
    request: LspConfigDetectRequest,
) -> CommandResult<LspServersResponse> {
    let client = state.client().await?;
    client
        .post_json("/v1/lsp/config/detect", &request)
        .await
        .map_err(ShellError::from)
}

/// `lsp_code_lenses` — the document's lenses with resolved (or explicitly refused) commands.
#[tauri::command]
pub async fn lsp_code_lenses(
    state: State<'_, AppState>,
    request: LspCodeLensesRequest,
) -> CommandResult<LspCodeLensesResponse> {
    let client = state.client().await?;
    client
        .post_json("/v1/lsp/code_lenses", &request)
        .await
        .map_err(ShellError::from)
}

/// `lsp_execute_command` — run one server-advertised code-lens command. A mutating command needs
/// `confirm: "run"`; its `WorkspaceEdit` result comes back as a preview plan, never applied here.
#[tauri::command]
pub async fn lsp_execute_command(
    state: State<'_, AppState>,
    request: LspExecuteCommandRequest,
) -> CommandResult<LspExecuteCommandResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/lsp/execute_command", &request)
        .await
        .map_err(ShellError::from)
}

/// `lsp_debug_lens_start` — start the code-lens Debug action's bounded cargo build as a durable
/// B3 job (`202`; the request returns immediately). The eventual DAP session (or typed refusal) is
/// read through `lsp_debug_lens_status`; the job's phase through `job_get` and its log through
/// `job_log_chunk`.
#[tauri::command]
pub async fn lsp_debug_lens_start(
    state: State<'_, AppState>,
    request: LspDebugLensStartRequest,
) -> CommandResult<LspDebugLensStartResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/lsp/code_lens/debug/start", &request)
        .await
        .map_err(ShellError::from)
}

/// `lsp_debug_lens_status` — the engine's mapping of one started Debug-lens job: `pending`,
/// `started` (with the real DAP session), a typed `refused`/`failed` token, `cancelled` or
/// `interrupted`. Idempotent: polling after a success returns the same session id.
#[tauri::command]
pub async fn lsp_debug_lens_status(
    state: State<'_, AppState>,
    id: String,
) -> CommandResult<LspDebugLensStatusResponse> {
    let client = state.client().await?;
    client
        .get_json(&format!("/v1/lsp/code_lens/debug/{id}"), &[])
        .await
        .map_err(ShellError::from)
}

/// `lsp_pull_diagnostics` — one `textDocument/diagnostic` pull (a push-only server answers
/// `supported:false` and the editor keeps the push stream).
#[tauri::command]
pub async fn lsp_pull_diagnostics(
    state: State<'_, AppState>,
    request: LspPullDiagnosticsRequest,
) -> CommandResult<LspPullDiagnosticsResponse> {
    let client = state.client().await?;
    client
        .post_json("/v1/lsp/diagnostics", &request)
        .await
        .map_err(ShellError::from)
}
