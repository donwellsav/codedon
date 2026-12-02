//! `/v1/receipts/*` handlers (schema revision 6): the receipt/1 evidence surface.
//!
//! The engine owns the file store and maps the crate's failures onto the closed vocabulary; the
//! receipt/1 model and the derived verdict are `codedon-receipt`'s. The one engine-specific rule is
//! here: a receipt is created from an **agent turn's T4 evidence**, never from prose — the turn
//! draft is fetched from the live session and its limitation sentence is carried into the receipt.

use std::sync::Arc;

use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::response::Response;
use codedon_api::{ErrorCode, ReceiptCreateRequest, ReceiptSignRequest};
use codedon_model::{ReceiptId, WorkspaceId};

use crate::http::AppState;
use crate::http::error;
use crate::http::extract::ApiJson;
use crate::receipts::ReceiptStoreError;

/// `GET/POST /v1/receipts`.
pub const RECEIPTS_PATH: &str = "/v1/receipts";
/// `GET /v1/receipts/{id}`.
pub const RECEIPT_PATH: &str = "/v1/receipts/{id}";
/// `POST /v1/receipts/{id}/verify`.
pub const RECEIPT_VERIFY_PATH: &str = "/v1/receipts/{id}/verify";
/// `POST /v1/receipts/{id}/export`.
pub const RECEIPT_EXPORT_PATH: &str = "/v1/receipts/{id}/export";
/// `POST /v1/receipts/{id}/sign`.
pub const RECEIPT_SIGN_PATH: &str = "/v1/receipts/{id}/sign";

fn store_error(failure: ReceiptStoreError) -> Response {
    let code = failure.code();
    tracing::info!(code = %code, error = %failure.message(), "receipts.request_refused");
    error::error_response(code, failure.message())
}

fn receipt_id(id: &str) -> Result<ReceiptId, Response> {
    ReceiptId::parse(id).map_err(|error| {
        error::error_response_with(
            ErrorCode::InvalidRequest,
            format!("`{id}` is not a receipt id: {error}"),
            Some(("field", serde_json::json!("id"))),
        )
    })
}

/// `GET /v1/receipts`.
pub async fn list(State(state): State<Arc<AppState>>) -> Response {
    match state.receipts.list().await {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(failure) => store_error(failure),
    }
}

/// `POST /v1/receipts` — build a draft from the session's most recent settled turn.
pub async fn create(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<ReceiptCreateRequest>,
) -> Response {
    let workspace_id = match WorkspaceId::parse(&request.workspace) {
        Ok(workspace_id) => workspace_id,
        Err(error) => {
            return error::error_response_with(
                ErrorCode::InvalidRequest,
                format!("`workspace` is not a workspace id: {error}"),
                Some(("field", serde_json::json!("workspace"))),
            );
        }
    };
    let workspace = match state.core.workspace(&workspace_id) {
        Ok(workspace) => workspace,
        Err(failure) => return error::core_error(failure),
    };
    let Some(session) = request.session.as_deref() else {
        return error::error_response(
            ErrorCode::ReceiptMalformed,
            "a receipt needs a settled agent turn (`session` and optionally `turn`); prose is \
             never evidence",
        );
    };
    let evidence = match state.agents.service().turn_evidence(session).await {
        Ok(Some(evidence)) => evidence,
        Ok(None) => {
            return error::error_response(
                ErrorCode::ReceiptMalformed,
                format!(
                    "session `{session}` has no settled turn; a receipt cannot be created from \
                     a session that has not completed a turn"
                ),
            );
        }
        Err(failure) => return crate::http::agents::agent_error(failure),
    };
    match state.receipts.create(&request, &workspace, evidence).await {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(failure) => store_error(failure),
    }
}

/// `GET /v1/receipts/{id}`.
pub async fn get(State(state): State<Arc<AppState>>, AxumPath(id): AxumPath<String>) -> Response {
    let id = match receipt_id(&id) {
        Ok(id) => id,
        Err(response) => return response,
    };
    match state.receipts.get(&id).await {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(failure) => store_error(failure),
    }
}

/// `POST /v1/receipts/{id}/verify`.
pub async fn verify(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let id = match receipt_id(&id) {
        Ok(id) => id,
        Err(response) => return response,
    };
    match state.receipts.verify(&id).await {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(failure) => store_error(failure),
    }
}

/// `POST /v1/receipts/{id}/export`.
pub async fn export(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let id = match receipt_id(&id) {
        Ok(id) => id,
        Err(response) => return response,
    };
    match state.receipts.export(&id).await {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(failure) => store_error(failure),
    }
}

/// `POST /v1/receipts/{id}/sign`.
pub async fn sign(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiJson(request): ApiJson<ReceiptSignRequest>,
) -> Response {
    let id = match receipt_id(&id) {
        Ok(id) => id,
        Err(response) => return response,
    };
    match state.receipts.sign(&id, &request).await {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(failure) => store_error(failure),
    }
}

#[cfg(test)]
mod tests {
    use codedon_api::ROUTES;

    #[test]
    fn every_receipt_route_is_in_the_contract_table() {
        for path in [
            super::RECEIPTS_PATH,
            super::RECEIPT_PATH,
            super::RECEIPT_VERIFY_PATH,
            super::RECEIPT_EXPORT_PATH,
            super::RECEIPT_SIGN_PATH,
        ] {
            assert!(
                ROUTES.iter().any(|route| route.path == path),
                "{path} is not a contract route"
            );
        }
    }
}
