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
    ContentSearchRequest, ContentSearchResponse, LspDidChangeRequest, LspDidCloseRequest,
    LspDidOpenRequest, LspEditApplyRequest, LspEditApplyResponse, LspEditPreviewRequest,
    LspEditPlanView, LspRequest, LspRequestResponse, LspServersQuery, LspServersResponse,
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
    let mut pairs = vec![
        (
            "workspace".to_string(),
            query.workspace.as_str().to_string(),
        ),
    ];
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
