//! `/v1/lsp/*` handlers (schema revision 5, scaffold step 8).
//!
//! The engine owns the pool and the edit plans ([`crate::services::LspService`]); this layer
//! validates the wire request and maps the typed result onto the closed error vocabulary.

use std::sync::Arc;

use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::response::Response;
use codedon_api::{
    ErrorCode, LspCodeLensesRequest, LspCodeLensesResponse, LspConfigDetectRequest,
    LspConfigImportRequest, LspConfigImportResponse, LspConfigResponse, LspConfigUpdateRequest,
    LspDebugLensStartRequest, LspDebugLensStartResponse, LspDebugLensStatusResponse,
    LspDidChangeRequest, LspDidCloseRequest, LspDidOpenRequest, LspEditApplyRequest,
    LspEditPreviewRequest, LspExecuteCommandRequest, LspExecuteCommandResponse,
    LspInlayHintsRequest, LspInlayHintsResponse, LspPullDiagnosticsRequest,
    LspPullDiagnosticsResponse, LspRequest, LspRestartResponse, LspSemanticTokensRequest,
    LspSemanticTokensResponse, LspServersQuery, LspServersResponse, LspWorkspaceSymbolsRequest,
    LspWorkspaceSymbolsResponse,
};
use codedon_model::JobId;

use crate::http::AppState;
use crate::http::error;
use crate::http::extract::{ApiJson, ApiQuery};

/// `GET /v1/lsp/servers`.
pub const LSP_SERVERS_PATH: &str = "/v1/lsp/servers";
/// `POST /v1/lsp/servers/{id}/restart`.
pub const LSP_RESTART_PATH: &str = "/v1/lsp/servers/{id}/restart";
/// `POST /v1/lsp/request`.
pub const LSP_REQUEST_PATH: &str = "/v1/lsp/request";
/// `POST /v1/lsp/did_open`.
pub const LSP_DID_OPEN_PATH: &str = "/v1/lsp/did_open";
/// `POST /v1/lsp/did_change`.
pub const LSP_DID_CHANGE_PATH: &str = "/v1/lsp/did_change";
/// `POST /v1/lsp/did_close`.
pub const LSP_DID_CLOSE_PATH: &str = "/v1/lsp/did_close";
/// `POST /v1/lsp/edit/preview`.
pub const LSP_EDIT_PREVIEW_PATH: &str = "/v1/lsp/edit/preview";
/// `POST /v1/lsp/edit/apply`.
pub const LSP_EDIT_APPLY_PATH: &str = "/v1/lsp/edit/apply";
/// `POST /v1/lsp/workspace_symbols`.
pub const LSP_WORKSPACE_SYMBOLS_PATH: &str = "/v1/lsp/workspace_symbols";
/// `POST /v1/lsp/inlay_hints`.
pub const LSP_INLAY_HINTS_PATH: &str = "/v1/lsp/inlay_hints";
/// `POST /v1/lsp/semantic_tokens`.
pub const LSP_SEMANTIC_TOKENS_PATH: &str = "/v1/lsp/semantic_tokens";
/// `GET | PUT /v1/lsp/config`.
pub const LSP_CONFIG_PATH: &str = "/v1/lsp/config";
/// `POST /v1/lsp/config/import`.
pub const LSP_CONFIG_IMPORT_PATH: &str = "/v1/lsp/config/import";
/// `POST /v1/lsp/config/detect`.
pub const LSP_CONFIG_DETECT_PATH: &str = "/v1/lsp/config/detect";
/// `POST /v1/lsp/code_lenses`.
pub const LSP_CODE_LENSES_PATH: &str = "/v1/lsp/code_lenses";
/// `POST /v1/lsp/execute_command`.
pub const LSP_EXECUTE_COMMAND_PATH: &str = "/v1/lsp/execute_command";
/// `POST /v1/lsp/diagnostics`.
pub const LSP_PULL_DIAGNOSTICS_PATH: &str = "/v1/lsp/diagnostics";
/// `POST /v1/lsp/code_lens/debug/start` (schema revision 44).
pub const LSP_DEBUG_LENS_START_PATH: &str = "/v1/lsp/code_lens/debug/start";
/// `GET /v1/lsp/code_lens/debug/{id}` (schema revision 44).
pub const LSP_DEBUG_LENS_STATUS_PATH: &str = "/v1/lsp/code_lens/debug/{id}";

/// `GET /v1/lsp/servers`.
pub async fn servers(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<LspServersQuery>,
) -> Response {
    match state
        .lsp
        .servers(&query.workspace, query.language.as_deref())
        .await
    {
        Ok(response) => error::json_response(StatusCode::OK, &LspServersResponse { ..response }),
        Err(service_error) => error::service_error(service_error),
    }
}

/// `POST /v1/lsp/servers/{id}/restart`.
pub async fn restart(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiJson(query): ApiJson<LspServersQuery>,
) -> Response {
    match state.lsp.restart(&query.workspace, &id).await {
        Ok(response) => error::json_response(StatusCode::OK, &LspRestartResponse { ..response }),
        Err(service_error) => error::service_error(service_error),
    }
}

/// `POST /v1/lsp/request`.
pub async fn request(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<LspRequest>,
) -> Response {
    match state.lsp.request(&request).await {
        Ok(response) => error::json_response(
            StatusCode::OK,
            &codedon_api::LspRequestResponse { ..response },
        ),
        Err(service_error) => error::service_error(service_error),
    }
}

/// `POST /v1/lsp/did_open`.
pub async fn did_open(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<LspDidOpenRequest>,
) -> Response {
    match state.lsp.did_open(&request).await {
        Ok(()) => error::json_response(StatusCode::NO_CONTENT, &serde_json::json!({})),
        Err(service_error) => error::service_error(service_error),
    }
}

/// `POST /v1/lsp/did_change`.
pub async fn did_change(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<LspDidChangeRequest>,
) -> Response {
    match state.lsp.did_change(&request).await {
        Ok(()) => error::json_response(StatusCode::NO_CONTENT, &serde_json::json!({})),
        Err(service_error) => error::service_error(service_error),
    }
}

/// `POST /v1/lsp/did_close`.
pub async fn did_close(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<LspDidCloseRequest>,
) -> Response {
    match state.lsp.did_close(&request).await {
        Ok(()) => error::json_response(StatusCode::NO_CONTENT, &serde_json::json!({})),
        Err(service_error) => error::service_error(service_error),
    }
}

/// `POST /v1/lsp/edit/preview`.
pub async fn edit_preview(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<LspEditPreviewRequest>,
) -> Response {
    match state.lsp.preview(&request).await {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(service_error) => error::service_error(service_error),
    }
}

/// `POST /v1/lsp/edit/apply`.
pub async fn edit_apply(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<LspEditApplyRequest>,
) -> Response {
    match state.lsp.apply(&request).await {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(service_error) => error::service_error(service_error),
    }
}

/// `POST /v1/lsp/workspace_symbols`.
pub async fn workspace_symbols(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<LspWorkspaceSymbolsRequest>,
) -> Response {
    match state.lsp.workspace_symbols(&request).await {
        Ok(response) => {
            error::json_response(StatusCode::OK, &LspWorkspaceSymbolsResponse { ..response })
        }
        Err(service_error) => error::service_error(service_error),
    }
}

/// `POST /v1/lsp/inlay_hints`.
pub async fn inlay_hints(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<LspInlayHintsRequest>,
) -> Response {
    match state.lsp.inlay_hints(&request).await {
        Ok(response) => error::json_response(StatusCode::OK, &LspInlayHintsResponse { ..response }),
        Err(service_error) => error::service_error(service_error),
    }
}

/// `POST /v1/lsp/semantic_tokens`.
pub async fn semantic_tokens(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<LspSemanticTokensRequest>,
) -> Response {
    match state.lsp.semantic_tokens(&request).await {
        Ok(response) => {
            error::json_response(StatusCode::OK, &LspSemanticTokensResponse { ..response })
        }
        Err(service_error) => error::service_error(service_error),
    }
}

/// `GET /v1/lsp/config`.
pub async fn config(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<LspServersQuery>,
) -> Response {
    match state
        .lsp
        .config(&query.workspace, query.language.as_deref())
        .await
    {
        Ok(response) => error::json_response(StatusCode::OK, &LspConfigResponse { ..response }),
        Err(service_error) => error::service_error(service_error),
    }
}

/// `PUT /v1/lsp/config`.
pub async fn set_config(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<LspConfigUpdateRequest>,
) -> Response {
    match state.lsp.set_config(&request).await {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(service_error) => error::service_error(service_error),
    }
}

/// `POST /v1/lsp/config/import`.
pub async fn import_config(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<LspConfigImportRequest>,
) -> Response {
    match state.lsp.import_config(&request).await {
        Ok(response) => {
            error::json_response(StatusCode::OK, &LspConfigImportResponse { ..response })
        }
        Err(service_error) => error::service_error(service_error),
    }
}

/// `POST /v1/lsp/config/detect`.
pub async fn detect(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<LspConfigDetectRequest>,
) -> Response {
    match state.lsp.detect(&request).await {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(service_error) => error::service_error(service_error),
    }
}

/// `POST /v1/lsp/code_lenses`.
pub async fn code_lenses(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<LspCodeLensesRequest>,
) -> Response {
    match state.lsp.code_lenses(&request).await {
        Ok(response) => error::json_response(StatusCode::OK, &LspCodeLensesResponse { ..response }),
        Err(service_error) => error::service_error(service_error),
    }
}

/// `POST /v1/lsp/execute_command`.
pub async fn execute_command(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<LspExecuteCommandRequest>,
) -> Response {
    match state.lsp.execute_command(&request).await {
        Ok(response) => {
            error::json_response(StatusCode::OK, &LspExecuteCommandResponse { ..response })
        }
        Err(service_error) => error::service_error(service_error),
    }
}

/// `POST /v1/lsp/code_lens/debug/start`: submit the Debug lens's bounded build as a durable job.
///
/// The build is **not** run inside this request: `202 Accepted` carries the job row and the plan,
/// and the eventual DAP session (or typed refusal) is read from the status route below.
pub async fn debug_lens_start(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<LspDebugLensStartRequest>,
) -> Response {
    match state.lsp.start_debug_lens(&request).await {
        Ok(response) => error::json_response(
            StatusCode::ACCEPTED,
            &LspDebugLensStartResponse { ..response },
        ),
        Err(service_error) => error::service_error(service_error),
    }
}

/// `GET /v1/lsp/code_lens/debug/{id}`: the engine's mapping of one `debug_lens` job.
pub async fn debug_lens_status(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let job = match JobId::parse(&id) {
        Ok(job) => job,
        Err(error) => {
            return error::error_response_with(
                ErrorCode::InvalidRequest,
                format!("`{id}` is not a job id: {error}"),
                Some(("field", serde_json::json!("id"))),
            );
        }
    };
    match state.lsp.debug_lens_status(&job) {
        Ok(Some(response)) => {
            error::json_response(StatusCode::OK, &LspDebugLensStatusResponse { ..response })
        }
        Ok(None) => error::error_response(
            ErrorCode::JobNotFound,
            "no debug-lens job with that id (the status route reads only `kind:\"debug_lens\"` jobs)",
        ),
        Err(service_error) => error::service_error(service_error),
    }
}

/// `POST /v1/lsp/diagnostics`.
pub async fn pull_diagnostics(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<LspPullDiagnosticsRequest>,
) -> Response {
    match state.lsp.pull_diagnostics(&request).await {
        Ok(response) => {
            error::json_response(StatusCode::OK, &LspPullDiagnosticsResponse { ..response })
        }
        Err(service_error) => error::service_error(service_error),
    }
}

#[cfg(test)]
mod tests {
    use codedon_api::ROUTES;

    #[test]
    fn every_lsp_route_is_in_the_contract_table() {
        for path in [
            super::LSP_SERVERS_PATH,
            super::LSP_RESTART_PATH,
            super::LSP_REQUEST_PATH,
            super::LSP_DID_OPEN_PATH,
            super::LSP_DID_CHANGE_PATH,
            super::LSP_DID_CLOSE_PATH,
            super::LSP_EDIT_PREVIEW_PATH,
            super::LSP_EDIT_APPLY_PATH,
            super::LSP_WORKSPACE_SYMBOLS_PATH,
            super::LSP_INLAY_HINTS_PATH,
            super::LSP_SEMANTIC_TOKENS_PATH,
            super::LSP_CONFIG_PATH,
            super::LSP_CONFIG_IMPORT_PATH,
            super::LSP_CONFIG_DETECT_PATH,
            super::LSP_CODE_LENSES_PATH,
            super::LSP_EXECUTE_COMMAND_PATH,
            super::LSP_PULL_DIAGNOSTICS_PATH,
            super::LSP_DEBUG_LENS_START_PATH,
            super::LSP_DEBUG_LENS_STATUS_PATH,
        ] {
            assert!(
                ROUTES.iter().any(|route| route.path == path),
                "{path} is not a contract route"
            );
        }
    }
}
