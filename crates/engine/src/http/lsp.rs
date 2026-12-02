//! `/v1/lsp/*` handlers (schema revision 5, scaffold step 8).
//!
//! The engine owns the pool and the edit plans ([`crate::services::LspService`]); this layer
//! validates the wire request and maps the typed result onto the closed error vocabulary.

use std::sync::Arc;

use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::response::Response;
use codedon_api::{
    LspDidChangeRequest, LspDidCloseRequest, LspDidOpenRequest, LspEditApplyRequest,
    LspEditPreviewRequest, LspRequest, LspRestartResponse, LspServersQuery, LspServersResponse,
};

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
        ] {
            assert!(
                ROUTES.iter().any(|route| route.path == path),
                "{path} is not a contract route"
            );
        }
    }
}
