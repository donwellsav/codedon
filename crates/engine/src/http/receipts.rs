//! `/v1/receipts/*` handlers (schema revision 9, phase B2): the evidence lifecycle surface.
//!
//! The engine owns the file store, the collect runner, the git-notes channel and the key store;
//! `codedon-receipt` owns the schema, the verdict and the export. Every handler resolves the
//! workspace through the core registry (never a path from the body) and maps the store's typed
//! failures onto the closed error vocabulary.

use std::sync::Arc;

use axum::extract::{Path as AxumPath, Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use codedon_api::{
    ErrorCode, ReceiptAttachRequest, ReceiptCollectRequest, ReceiptCreateRequest,
    ReceiptExportRequest, ReceiptKeyGenerateRequest, ReceiptKeyTrustRequest, ReceiptListQuery,
    ReceiptNotesQuery, ReceiptRecheckRequest, ReceiptSignRequest, ReceiptVerifyRequest,
};
use codedon_model::{ReceiptId, Workspace, WorkspaceId};

use crate::http::AppState;
use crate::http::error;
use crate::http::extract::ApiJson;
use crate::receipts::ReceiptStoreError;

/// `GET/POST /v1/receipts`.
pub const RECEIPTS_PATH: &str = "/v1/receipts";
/// `GET /v1/receipts/keys`, `POST /v1/receipts/keys`.
pub const KEYS_PATH: &str = "/v1/receipts/keys";
/// `POST /v1/receipts/keys/{id}/trust`.
pub const KEY_TRUST_PATH: &str = "/v1/receipts/keys/{id}/trust";
/// `DELETE /v1/receipts/keys/{id}`.
pub const KEY_PATH: &str = "/v1/receipts/keys/{id}";
/// `GET /v1/receipts/notes`.
pub const NOTES_PATH: &str = "/v1/receipts/notes";
/// `POST /v1/receipts/notes/fetch`.
pub const NOTES_FETCH_PATH: &str = "/v1/receipts/notes/fetch";
/// `POST /v1/receipts/notes/push`.
pub const NOTES_PUSH_PATH: &str = "/v1/receipts/notes/push";
/// `GET|DELETE /v1/receipts/{id}`.
pub const RECEIPT_PATH: &str = "/v1/receipts/{id}";
/// `POST /v1/receipts/{id}/collect`.
pub const RECEIPT_COLLECT_PATH: &str = "/v1/receipts/{id}/collect";
/// `POST /v1/receipts/{id}/recheck`.
pub const RECEIPT_RECHECK_PATH: &str = "/v1/receipts/{id}/recheck";
/// `POST /v1/receipts/{id}/verify`.
pub const RECEIPT_VERIFY_PATH: &str = "/v1/receipts/{id}/verify";
/// `POST /v1/receipts/{id}/export`.
pub const RECEIPT_EXPORT_PATH: &str = "/v1/receipts/{id}/export";
/// `POST /v1/receipts/{id}/sign`.
pub const RECEIPT_SIGN_PATH: &str = "/v1/receipts/{id}/sign";
/// `GET|POST /v1/receipts/{id}/attachments`.
pub const RECEIPT_ATTACHMENTS_PATH: &str = "/v1/receipts/{id}/attachments";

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

fn workspace_id(value: &str) -> Result<WorkspaceId, Response> {
    WorkspaceId::parse(value).map_err(|error| {
        error::error_response_with(
            ErrorCode::InvalidRequest,
            format!("`{value}` is not a workspace id: {error}"),
            Some(("field", serde_json::json!("workspace"))),
        )
    })
}

fn workspace(state: &AppState, value: &str) -> Result<Workspace, Response> {
    let id = workspace_id(value)?;
    state.core.workspace(&id).map_err(error::core_error)
}

/// Resolve a receipt's workspace through the core registry (never from a request path or body).
async fn workspace_of(state: &AppState, id: &ReceiptId) -> Result<Workspace, Response> {
    let view = state.receipts.get(id).await.map_err(store_error)?;
    let value = view
        .document
        .get("workspace")
        .and_then(|workspace| workspace.get("id"))
        .and_then(|id| id.as_str())
        .unwrap_or_default();
    let Ok(workspace_id) = WorkspaceId::parse(value) else {
        return Err(error::error_response(
            ErrorCode::ReceiptRecheckUnavailable,
            "the receipt's workspace is not a registered workspace; re-open it before re-checking \
             or attaching",
        ));
    };
    state
        .core
        .workspace(&workspace_id)
        .map_err(error::core_error)
}

/// `GET /v1/receipts`.
pub async fn list(
    State(state): State<Arc<AppState>>,
    Query(query): Query<ReceiptListQuery>,
) -> Response {
    match state.receipts.list(&query).await {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(failure) => store_error(failure),
    }
}

/// `POST /v1/receipts` — dispatch: capture the subject and derive a draft.
pub async fn create(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<ReceiptCreateRequest>,
) -> Response {
    let workspace = match workspace(&state, &request.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    let turn = match request.session.as_deref() {
        Some(session) => match state.agents.service().turn_evidence(session).await {
            Ok(Some(evidence)) => {
                if let Some(turn) = &request.turn
                    && turn != &evidence.turn_id
                {
                    return error::error_response(
                        ErrorCode::ReceiptMalformed,
                        format!(
                            "the requested turn `{turn}` is not the session's most recent settled \
                             turn (`{}`)",
                            evidence.turn_id
                        ),
                    );
                }
                Some(evidence)
            }
            Ok(None) => {
                return error::error_response(
                    ErrorCode::ReceiptMalformed,
                    format!("session `{session}` has no settled turn"),
                );
            }
            Err(failure) => return crate::http::agents::agent_error(failure),
        },
        None => None,
    };
    match state.receipts.create(&request, &workspace, turn).await {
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
        Ok(mut response) => {
            response.linked_verifications = crate::http::verifications::for_receipt(&state, &id);
            error::json_response(StatusCode::OK, &response)
        }
        Err(failure) => store_error(failure),
    }
}

/// `DELETE /v1/receipts/{id}`.
pub async fn delete(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let id = match receipt_id(&id) {
        Ok(id) => id,
        Err(response) => return response,
    };
    match state.receipts.delete(&id).await {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(failure) => store_error(failure),
    }
}

/// `POST /v1/receipts/{id}/collect`.
pub async fn collect(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiJson(request): ApiJson<ReceiptCollectRequest>,
) -> Response {
    let id = match receipt_id(&id) {
        Ok(id) => id,
        Err(response) => return response,
    };
    let workspace = match workspace_of(&state, &id).await {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    if !workspace.trusted {
        return error::error_response(
            ErrorCode::AgentPolicyDenied,
            "collect runs commands; the workspace must be trusted first",
        );
    }
    match state.receipts.collect(&id, &workspace, &request).await {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(failure) => store_error(failure),
    }
}

/// `POST /v1/receipts/{id}/recheck`.
pub async fn recheck(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiJson(_request): ApiJson<ReceiptRecheckRequest>,
) -> Response {
    let id = match receipt_id(&id) {
        Ok(id) => id,
        Err(response) => return response,
    };
    let workspace = match workspace_of(&state, &id).await {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    match state.receipts.recheck(&id, &workspace).await {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(failure) => store_error(failure),
    }
}

/// `POST /v1/receipts/{id}/verify`.
pub async fn verify(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiJson(request): ApiJson<ReceiptVerifyRequest>,
) -> Response {
    let id = match receipt_id(&id) {
        Ok(id) => id,
        Err(response) => return response,
    };
    let workspace = if request.recheck {
        workspace_of(&state, &id).await.ok()
    } else {
        None
    };
    match state
        .receipts
        .verify(&id, &request, workspace.as_ref())
        .await
    {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(failure) => store_error(failure),
    }
}

/// `POST /v1/receipts/{id}/export`.
pub async fn export(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiJson(request): ApiJson<ReceiptExportRequest>,
) -> Response {
    let id = match receipt_id(&id) {
        Ok(id) => id,
        Err(response) => return response,
    };
    match state.receipts.export(&id, &request).await {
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

/// `GET /v1/receipts/{id}/attachments`.
pub async fn attachments_get(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let id = match receipt_id(&id) {
        Ok(id) => id,
        Err(response) => return response,
    };
    let workspace = workspace_of(&state, &id).await.ok();
    match state.receipts.attachments(&id, workspace.as_ref()).await {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(failure) => store_error(failure),
    }
}

/// `POST /v1/receipts/{id}/attachments`.
pub async fn attachments_post(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiJson(request): ApiJson<ReceiptAttachRequest>,
) -> Response {
    let id = match receipt_id(&id) {
        Ok(id) => id,
        Err(response) => return response,
    };
    let workspace = match workspace_of(&state, &id).await {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    match state.receipts.attach(&id, &request, Some(&workspace)).await {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(failure) => store_error(failure),
    }
}

/// `GET /v1/receipts/keys`.
pub async fn keys_list(State(state): State<Arc<AppState>>) -> Response {
    match state.receipts.list_keys() {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(failure) => store_error(failure),
    }
}

/// `POST /v1/receipts/keys`.
pub async fn keys_generate(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<ReceiptKeyGenerateRequest>,
) -> Response {
    match state.receipts.generate_key(request.label.as_deref()) {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(failure) => store_error(failure),
    }
}

/// `POST /v1/receipts/keys/{id}/trust`.
pub async fn keys_trust(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiJson(request): ApiJson<ReceiptKeyTrustRequest>,
) -> Response {
    match state.receipts.trust_key(&id, request.trusted) {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(failure) => store_error(failure),
    }
}

/// `DELETE /v1/receipts/keys/{id}`.
pub async fn keys_remove(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.receipts.remove_key(&id) {
        Ok(()) => error::json_response(StatusCode::OK, &serde_json::json!({"removed": id})),
        Err(failure) => store_error(failure),
    }
}

/// `GET /v1/receipts/notes`.
pub async fn notes_status(
    State(state): State<Arc<AppState>>,
    Query(query): Query<ReceiptNotesQuery>,
) -> Response {
    let workspace = match workspace(&state, &query.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    match state.receipts.notes_status(&workspace).await {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(failure) => store_error(failure),
    }
}

/// `POST /v1/receipts/notes/fetch`.
pub async fn notes_fetch(
    State(state): State<Arc<AppState>>,
    Query(query): Query<ReceiptNotesQuery>,
) -> Response {
    let workspace = match workspace(&state, &query.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    match state.receipts.notes_fetch(&workspace).await {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(failure) => store_error(failure),
    }
}

/// `POST /v1/receipts/notes/push`.
pub async fn notes_push(
    State(state): State<Arc<AppState>>,
    Query(query): Query<ReceiptNotesQuery>,
) -> Response {
    let workspace = match workspace(&state, &query.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    match state.receipts.notes_push(&workspace).await {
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
            super::KEYS_PATH,
            super::KEY_TRUST_PATH,
            super::KEY_PATH,
            super::NOTES_PATH,
            super::NOTES_FETCH_PATH,
            super::NOTES_PUSH_PATH,
            super::RECEIPT_PATH,
            super::RECEIPT_COLLECT_PATH,
            super::RECEIPT_RECHECK_PATH,
            super::RECEIPT_VERIFY_PATH,
            super::RECEIPT_EXPORT_PATH,
            super::RECEIPT_SIGN_PATH,
            super::RECEIPT_ATTACHMENTS_PATH,
        ] {
            assert!(
                ROUTES.iter().any(|route| route.path == path),
                "{path} is not a contract route"
            );
        }
    }
}
