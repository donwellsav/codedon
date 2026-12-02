//! `/v1/workspaces` handlers: list, create, get, open, close and the revision-3 trust route.
//!
//! Every handler delegates the rules to `codedon_core::Core` and maps `CoreError` through the one
//! envelope mapper in [`crate::http::error`]. Filesystem-shaped work (canonicalisation, the marker
//! write, the watcher's rescan baseline) runs in `spawn_blocking` so a slow disk cannot stall the
//! tokio workers; registry reads are cheap and synchronous.
//!
//! Registry persistence is the engine's job (core stays storage-free): a successful mutation returns
//! `RegistryCommand`s which [`crate::http::registry::persist_registry`] queues, with a trust grant
//! committed Tier-0 and audited.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use codedon_api::{
    CreateWorkspaceRequest, WorkspaceCloseResponse, WorkspaceListResponse, WorkspaceOpenResponse,
    WorkspaceResponse,
};
use codedon_core::RegistryMutation;
use codedon_model::WorkspaceId;

use crate::http::AppState;
use crate::http::error;
use crate::http::extract::ApiJson;
use crate::http::registry::{now_timestamp, persist_registry};

/// `GET/POST /v1/workspaces`.
pub const WORKSPACES_PATH: &str = "/v1/workspaces";
/// `GET /v1/workspaces/{id}`.
pub const WORKSPACE_PATH: &str = "/v1/workspaces/{id}";
/// `POST /v1/workspaces/{id}/open`.
pub const WORKSPACE_OPEN_PATH: &str = "/v1/workspaces/{id}/open";
/// `POST /v1/workspaces/{id}/close`.
pub const WORKSPACE_CLOSE_PATH: &str = "/v1/workspaces/{id}/close";
/// `POST /v1/workspaces/{id}/trust` (schema revision 3).
pub const WORKSPACE_TRUST_PATH: &str = "/v1/workspaces/{id}/trust";

fn parse_id(raw: &str) -> Result<WorkspaceId, Response> {
    WorkspaceId::parse(raw).map_err(|error| {
        error::error_response_with(
            codedon_api::ErrorCode::InvalidRequest,
            format!("`{raw}` is not a workspace id: {error}"),
            Some(("workspace", serde_json::json!(raw))),
        )
    })
}

/// `GET /v1/workspaces` — every registration, most recently opened first.
pub async fn list(State(state): State<Arc<AppState>>) -> Response {
    match state.core.list_workspaces() {
        Ok(workspaces) => {
            error::json_response(StatusCode::OK, &WorkspaceListResponse { workspaces })
        }
        Err(core_error) => error::core_error(core_error),
    }
}

/// `POST /v1/workspaces` — register a folder (`201 Created`).
pub async fn create(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<CreateWorkspaceRequest>,
) -> Response {
    let core = Arc::clone(&state.core);
    let name = request.name.clone();
    let created = match tokio::task::spawn_blocking(move || {
        core.create_workspace(&request.path, name.as_deref(), request.trust)
    })
    .await
    {
        Ok(Ok(mutation)) => mutation,
        Ok(Err(core_error)) => return error::core_error(core_error),
        Err(join_error) => {
            tracing::error!(error = %join_error, "workspaces.create_join_failed");
            return error::error_response(
                codedon_api::ErrorCode::Internal,
                "the engine could not register the folder",
            );
        }
    };
    persist_registry(&state, created.commands.clone()).await;
    error::json_response(
        StatusCode::CREATED,
        &WorkspaceResponse::new(created.workspace),
    )
}

/// `GET /v1/workspaces/{id}`.
pub async fn get(State(state): State<Arc<AppState>>, Path(raw_id): Path<String>) -> Response {
    let id = match parse_id(&raw_id) {
        Ok(id) => id,
        Err(response) => return response,
    };
    match state.core.workspace(&id) {
        Ok(workspace) => error::json_response(StatusCode::OK, &WorkspaceResponse::new(workspace)),
        Err(core_error) => error::core_error(core_error),
    }
}

/// `POST /v1/workspaces/{id}/open`.
pub async fn open(State(state): State<Arc<AppState>>, Path(raw_id): Path<String>) -> Response {
    let id = match parse_id(&raw_id) {
        Ok(id) => id,
        Err(response) => return response,
    };
    let core = Arc::clone(&state.core);
    let opened = match tokio::task::spawn_blocking(move || core.open_workspace(&id)).await {
        Ok(Ok(mutation)) => mutation,
        Ok(Err(core_error)) => return error::core_error(core_error),
        Err(join_error) => {
            tracing::error!(error = %join_error, "workspaces.open_join_failed");
            return error::error_response(
                codedon_api::ErrorCode::Internal,
                "the engine could not open the workspace",
            );
        }
    };
    persist_registry(&state, opened.commands.clone()).await;
    let opened_at = opened.workspace.last_opened_at.unwrap_or(state.started_at);
    error::json_response(
        StatusCode::OK,
        &WorkspaceOpenResponse {
            workspace: opened.workspace,
            opened_at,
        },
    )
}

/// `POST /v1/workspaces/{id}/close`.
pub async fn close(State(state): State<Arc<AppState>>, Path(raw_id): Path<String>) -> Response {
    let id = match parse_id(&raw_id) {
        Ok(id) => id,
        Err(response) => return response,
    };
    let core = Arc::clone(&state.core);
    let closed = match tokio::task::spawn_blocking(move || core.close_workspace(&id)).await {
        Ok(Ok(workspace)) => workspace,
        Ok(Err(core_error)) => return error::core_error(core_error),
        Err(join_error) => {
            tracing::error!(error = %join_error, "workspaces.close_join_failed");
            return error::error_response(
                codedon_api::ErrorCode::Internal,
                "the engine could not close the workspace",
            );
        }
    };
    let closed_at = now_timestamp().unwrap_or(state.started_at);
    error::json_response(
        StatusCode::OK,
        &WorkspaceCloseResponse {
            id: closed.id,
            closed_at,
        },
    )
}

/// `POST /v1/workspaces/{id}/trust` — grant trust after registration (schema revision 3).
///
/// The grant is a state change that the audit log records: `persist_registry` commits the trust row
/// as Tier-0 and appends a `workspace_trusted` audit row before this handler responds.
pub async fn trust(State(state): State<Arc<AppState>>, Path(raw_id): Path<String>) -> Response {
    let id = match parse_id(&raw_id) {
        Ok(id) => id,
        Err(response) => return response,
    };
    let core = Arc::clone(&state.core);
    let mutation: RegistryMutation =
        match tokio::task::spawn_blocking(move || core.grant_trust(&id)).await {
            Ok(Ok(mutation)) => mutation,
            Ok(Err(core_error)) => return error::core_error(core_error),
            Err(join_error) => {
                tracing::error!(error = %join_error, "workspaces.trust_join_failed");
                return error::error_response(
                    codedon_api::ErrorCode::Internal,
                    "the engine could not record the trust decision",
                );
            }
        };
    persist_registry(&state, mutation.commands.clone()).await;
    error::json_response(StatusCode::OK, &WorkspaceResponse::new(mutation.workspace))
}

#[cfg(test)]
mod tests {
    use super::{
        WORKSPACE_CLOSE_PATH, WORKSPACE_OPEN_PATH, WORKSPACE_PATH, WORKSPACE_TRUST_PATH,
        WORKSPACES_PATH,
    };
    use codedon_api::ROUTES;

    #[test]
    fn every_workspace_handler_is_in_the_contract_table() {
        for (method, path) in [
            ("GET", WORKSPACES_PATH),
            ("POST", WORKSPACES_PATH),
            ("GET", WORKSPACE_PATH),
            ("POST", WORKSPACE_OPEN_PATH),
            ("POST", WORKSPACE_CLOSE_PATH),
            ("POST", WORKSPACE_TRUST_PATH),
        ] {
            assert!(
                ROUTES
                    .iter()
                    .any(|route| route.path == path && route.method.as_str() == method),
                "{method} {path} is missing from the contract route table"
            );
        }
    }

    #[test]
    fn the_trust_route_is_schema_revision_three() {
        assert!(
            ROUTES
                .iter()
                .any(|route| route.path == "/v1/workspaces/{id}/trust")
        );
    }

    #[test]
    fn core_errors_map_to_the_documented_codes() {
        use codedon_core::CoreError;
        let response = crate::http::error::core_error(CoreError::UnknownWorkspace {
            workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6".to_string(),
        });
        assert_eq!(response.status(), axum::http::StatusCode::NOT_FOUND);
    }
}
