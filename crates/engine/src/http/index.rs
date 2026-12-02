//! `/v1/index/*` and `/v1/search/*` handlers (schema revision 5, scaffold step 8).
//!
//! The blocking work (SQLite + tree-sitter) lives in [`crate::services::IndexService`]; this layer
//! only validates the wire request, maps the typed result and maps failures to the one envelope.

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use codedon_api::{
    ContentSearchRequest, ContentSearchResponse, IndexRebuildRequest, IndexRebuildResponse,
    IndexStatusQuery, PathSearchQuery, PathSearchResponse, SymbolSearchQuery, SymbolSearchResponse,
};

use crate::http::AppState;
use crate::http::error;
use crate::http::extract::{ApiJson, ApiQuery};

/// `GET /v1/index/status`.
pub const INDEX_STATUS_PATH: &str = "/v1/index/status";
/// `POST /v1/index/rebuild`.
pub const INDEX_REBUILD_PATH: &str = "/v1/index/rebuild";
/// `POST /v1/search/content`.
pub const SEARCH_CONTENT_PATH: &str = "/v1/search/content";
/// `GET /v1/search/symbols`.
pub const SEARCH_SYMBOLS_PATH: &str = "/v1/search/symbols";
/// `GET /v1/search/paths`.
pub const SEARCH_PATHS_PATH: &str = "/v1/search/paths";

/// `GET /v1/index/status`.
pub async fn status(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<IndexStatusQuery>,
) -> Response {
    let service = Arc::clone(&state.index);
    match service.status(&query.workspace).await {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(service_error) => error::service_error(service_error),
    }
}

/// `POST /v1/index/rebuild` (`202`, idempotent).
pub async fn rebuild(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<IndexRebuildRequest>,
) -> Response {
    let service = Arc::clone(&state.index);
    match service.rebuild(&request.workspace).await {
        Ok((state, coalesced)) => error::json_response(
            StatusCode::ACCEPTED,
            &IndexRebuildResponse {
                workspace: request.workspace,
                state,
                coalesced,
            },
        ),
        Err(service_error) => error::service_error(service_error),
    }
}

/// `POST /v1/search/content`.
pub async fn content(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<ContentSearchRequest>,
) -> Response {
    let service = Arc::clone(&state.index);
    match service.content_search(&request.workspace, &request).await {
        Ok(response) => error::json_response(StatusCode::OK, &ContentSearchResponse { ..response }),
        Err(service_error) => error::service_error(service_error),
    }
}

/// `GET /v1/search/symbols`.
pub async fn symbols(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<SymbolSearchQuery>,
) -> Response {
    let service = Arc::clone(&state.index);
    match service.symbol_search(&query).await {
        Ok(response) => error::json_response(StatusCode::OK, &SymbolSearchResponse { ..response }),
        Err(service_error) => error::service_error(service_error),
    }
}

/// `GET /v1/search/paths`.
pub async fn paths(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<PathSearchQuery>,
) -> Response {
    let service = Arc::clone(&state.index);
    match service.path_search(&query).await {
        Ok(response) => error::json_response(StatusCode::OK, &PathSearchResponse { ..response }),
        Err(service_error) => error::service_error(service_error),
    }
}

#[cfg(test)]
mod tests {
    use codedon_api::ROUTES;

    #[test]
    fn every_index_route_is_in_the_contract_table() {
        for path in [
            super::INDEX_STATUS_PATH,
            super::INDEX_REBUILD_PATH,
            super::SEARCH_CONTENT_PATH,
            super::SEARCH_SYMBOLS_PATH,
            super::SEARCH_PATHS_PATH,
        ] {
            assert!(
                ROUTES.iter().any(|route| route.path == path),
                "{path} is not a contract route"
            );
        }
    }
}
