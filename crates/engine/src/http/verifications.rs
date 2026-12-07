//! `/v1/verifications` handlers. The trusted workspace and its root are resolved here; the store
//! and command runner live in [`crate::verification`].

use std::path::PathBuf;
use std::sync::Arc;

use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::response::Response;
use codedon_api::{
    ErrorCode, VerificationAttachRequest, VerificationListQuery, VerificationRequest,
    VerificationResponse,
};
use codedon_model::{ReceiptId, WorkspaceId};

use crate::http::AppState;
use crate::http::error;
use crate::http::extract::{ApiJson, ApiQuery};
use crate::verification::{VerificationError, VerificationStore};

/// `GET/POST /v1/verifications`.
pub const VERIFICATIONS_PATH: &str = "/v1/verifications";
/// `GET /v1/verifications/{id}`.
pub const VERIFICATION_PATH: &str = "/v1/verifications/{id}";
/// `POST /v1/verifications/{id}/attach`.
pub const VERIFICATION_ATTACH_PATH: &str = "/v1/verifications/{id}/attach";

fn store_error(error: VerificationError) -> Response {
    error::error_response(error.code, error.message)
}

fn resolve_workspace(
    state: &AppState,
    workspace: &str,
) -> Result<(codedon_model::Workspace, PathBuf), VerificationError> {
    let id = WorkspaceId::parse(workspace).map_err(|error| VerificationError {
        code: ErrorCode::InvalidRequest,
        message: format!("`workspace` is not a workspace id: {error}"),
    })?;
    let workspace = state
        .core
        .workspace(&id)
        .map_err(|error| VerificationError {
            code: ErrorCode::WorkspaceNotFound,
            message: error.to_string(),
        })?;
    if !workspace.trusted {
        return Err(VerificationError {
            code: ErrorCode::WorkspaceNotTrusted,
            message: "the workspace is not trusted; trust it before running verification checks"
                .to_string(),
        });
    }
    let root = PathBuf::from(workspace.root.path.as_str());
    Ok((workspace, root))
}

fn store(state: &AppState) -> &VerificationStore {
    &state.verifications
}

/// `POST /v1/verifications`.
pub async fn run(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<VerificationRequest>,
) -> Response {
    let (workspace, root) = match resolve_workspace(&state, &request.workspace) {
        Ok(resolved) => resolved,
        Err(error) => return store_error(error),
    };
    match crate::verification::run(store(&state), workspace.id.as_str(), &root, &request).await {
        Ok(verification) => {
            error::json_response(StatusCode::OK, &VerificationResponse { verification })
        }
        Err(error) => store_error(error),
    }
}

/// `GET /v1/verifications`.
pub async fn list(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<VerificationListQuery>,
) -> Response {
    match store(&state).list(&query) {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(error) => store_error(error),
    }
}

/// `GET /v1/verifications/{id}`.
pub async fn get(State(state): State<Arc<AppState>>, AxumPath(id): AxumPath<String>) -> Response {
    match store(&state).load(&id) {
        Ok(verification) => {
            error::json_response(StatusCode::OK, &VerificationResponse { verification })
        }
        Err(error) => store_error(error),
    }
}

/// `POST /v1/verifications/{id}/attach`.
pub async fn attach(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiJson(request): ApiJson<VerificationAttachRequest>,
) -> Response {
    let receipt = match ReceiptId::parse(&request.receipt) {
        Ok(receipt) => receipt,
        Err(error) => {
            return error::error_response(
                ErrorCode::VerificationInvalid,
                format!("`receipt` is not a receipt id: {error}"),
            );
        }
    };
    if state.receipts.get(&receipt).await.is_err() {
        return error::error_response(
            ErrorCode::ReceiptNotFound,
            format!("no receipt `{receipt}` to attach the verification to"),
        );
    }
    match store(&state).attach(&id, receipt.as_str()) {
        Ok(verification) => {
            error::json_response(StatusCode::OK, &VerificationResponse { verification })
        }
        Err(error) => store_error(error),
    }
}

/// The verifications linked to one receipt (used by the receipt detail route).
pub fn for_receipt(state: &AppState, receipt: &ReceiptId) -> Vec<codedon_api::VerificationView> {
    state.verifications.for_receipt(receipt.as_str())
}

#[cfg(test)]
mod tests {
    use codedon_api::ROUTES;

    #[test]
    fn every_verification_route_is_in_the_contract_table() {
        for path in [
            super::VERIFICATIONS_PATH,
            super::VERIFICATION_PATH,
            super::VERIFICATION_ATTACH_PATH,
        ] {
            assert!(
                ROUTES.iter().any(|route| route.path == path),
                "{path} is not a contract route"
            );
        }
    }

    #[test]
    fn the_route_paths_do_not_collide() {
        assert_ne!(super::VERIFICATIONS_PATH, super::VERIFICATION_PATH);
        assert!(super::VERIFICATION_PATH.contains("{id}"));
    }
}
