//! `/v1/dap/*` handlers (schema revision 11, phase B4).
//!
//! The engine owns the adapter process and the DAP session ([`crate::dap::DapService`]); this layer
//! validates the wire request, calls the typed service method and maps the result onto the closed
//! error vocabulary. No handler accepts a DAP message, a command name, a seq, a pid or a socket.
//!
//! The adapter probes and the configuration file reads/writes are blocking: they run on the
//! blocking pool (`spawn_blocking`) so a 3 s adapter probe can never stall an unrelated request.

use std::sync::Arc;

use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::response::Response;
use codedon_api::{
    DapAdaptersResponse, DapBreakpointsRequest, DapCompoundStartRequest, DapConfigImportRequest,
    DapConfigQuery, DapConfigSetRequest, DapCreateRequest, DapEvaluateRequest,
    DapExceptionBreakpointsRequest, DapFunctionBreakpointsRequest, DapInlineValuesRequest,
    DapProcessesQuery, DapRunToCursorRequest, DapScopesQuery, DapSessionsQuery,
    DapSessionsResponse, DapSetVariableRequest, DapSourceRequest, DapStackQuery, DapStepRequest,
    DapVariablesQuery,
};
use codedon_model::DapSessionId;

use crate::dap::DapServiceError;
use crate::http::AppState;
use crate::http::error;
use crate::http::extract::{ApiJson, ApiQuery};

/// `GET /v1/dap/adapters`.
pub const DAP_ADAPTERS_PATH: &str = "/v1/dap/adapters";
/// `GET /v1/dap/processes`.
pub const DAP_PROCESSES_PATH: &str = "/v1/dap/processes";
/// `GET /v1/dap/config`.
pub const DAP_CONFIG_PATH: &str = "/v1/dap/config";
/// `POST /v1/dap/config/import`.
pub const DAP_CONFIG_IMPORT_PATH: &str = "/v1/dap/config/import";
/// `POST /v1/dap/compounds/start` (schema revision 45): start every member of a stored compound.
pub const DAP_COMPOUND_START_PATH: &str = "/v1/dap/compounds/start";
/// `POST /v1/dap/sessions` and `GET /v1/dap/sessions`.
pub const DAP_SESSIONS_PATH: &str = "/v1/dap/sessions";
/// `GET`/`DELETE /v1/dap/sessions/{id}`.
pub const DAP_SESSION_PATH: &str = "/v1/dap/sessions/{id}";
/// `POST /v1/dap/sessions/{id}/breakpoints`.
pub const DAP_BREAKPOINTS_PATH: &str = "/v1/dap/sessions/{id}/breakpoints";
/// `GET`/`POST /v1/dap/sessions/{id}/variables` (the page read and the `setVariable` write).
pub const DAP_VARIABLES_PATH: &str = "/v1/dap/sessions/{id}/variables";
/// `POST /v1/dap/sessions/{id}/exception_breakpoints`.
pub const DAP_EXCEPTION_BREAKPOINTS_PATH: &str = "/v1/dap/sessions/{id}/exception_breakpoints";
/// `POST /v1/dap/sessions/{id}/function_breakpoints`.
pub const DAP_FUNCTION_BREAKPOINTS_PATH: &str = "/v1/dap/sessions/{id}/function_breakpoints";
/// `GET /v1/dap/sessions/{id}/threads`.
pub const DAP_THREADS_PATH: &str = "/v1/dap/sessions/{id}/threads";
/// `GET /v1/dap/sessions/{id}/stack`.
pub const DAP_STACK_PATH: &str = "/v1/dap/sessions/{id}/stack";
/// `GET /v1/dap/sessions/{id}/scopes`.
pub const DAP_SCOPES_PATH: &str = "/v1/dap/sessions/{id}/scopes";
/// `POST /v1/dap/sessions/{id}/evaluate`.
pub const DAP_EVALUATE_PATH: &str = "/v1/dap/sessions/{id}/evaluate";
/// `POST /v1/dap/sessions/{id}/step`.
pub const DAP_STEP_PATH: &str = "/v1/dap/sessions/{id}/step";
/// `POST /v1/dap/sessions/{id}/restart`.
pub const DAP_RESTART_PATH: &str = "/v1/dap/sessions/{id}/restart";
/// `POST /v1/dap/sessions/{id}/source`.
pub const DAP_SOURCE_PATH: &str = "/v1/dap/sessions/{id}/source";
/// `POST /v1/dap/sessions/{id}/inline_values`.
pub const DAP_INLINE_VALUES_PATH: &str = "/v1/dap/sessions/{id}/inline_values";
/// `POST /v1/dap/sessions/{id}/run_to_cursor`.
pub const DAP_RUN_TO_CURSOR_PATH: &str = "/v1/dap/sessions/{id}/run_to_cursor";

/// Parse a session id from the path (a malformed id is a `404 dap_session_not_found`, not a 400:
/// the id namespace is closed and an unparseable id names no session).
fn session_id(raw: &str) -> Result<DapSessionId, DapServiceError> {
    DapSessionId::parse(raw).map_err(|_| DapServiceError::SessionNotFound)
}

async fn blocking<T, F>(job: F) -> Result<T, DapServiceError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, DapServiceError> + Send + 'static,
{
    tokio::task::spawn_blocking(job)
        .await
        .map_err(|error| DapServiceError::Internal(error.to_string()))?
}

/// `GET /v1/dap/adapters`.
pub async fn adapters(State(state): State<Arc<AppState>>) -> Response {
    let response: DapAdaptersResponse = state.dap.adapters().await;
    error::json_response(StatusCode::OK, &response)
}

/// `GET /v1/dap/processes`: the bounded attach process browser (read-only, unprivileged).
pub async fn processes(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<DapProcessesQuery>,
) -> Response {
    match state.dap.processes(&query).await {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(service_error) => error::dap_error(service_error),
    }
}

/// `GET /v1/dap/config`.
pub async fn config(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<DapConfigQuery>,
) -> Response {
    let dap = Arc::clone(&state.dap);
    match blocking(move || dap.config(&query)).await {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(service_error) => error::dap_error(service_error),
    }
}

/// `PUT /v1/dap/config`.
pub async fn set_config(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<DapConfigSetRequest>,
) -> Response {
    let dap = Arc::clone(&state.dap);
    match blocking(move || dap.set_config(&request)).await {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(service_error) => error::dap_error(service_error),
    }
}

/// `POST /v1/dap/config/import`.
pub async fn import_config(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<DapConfigImportRequest>,
) -> Response {
    let dap = Arc::clone(&state.dap);
    match blocking(move || dap.import_config(&request)).await {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(service_error) => error::dap_error(service_error),
    }
}

/// `POST /v1/dap/compounds/start` (schema revision 45).
///
/// The handler forwards the batch; the service owns trust, the per-member start and the honest
/// per-member results. A member's failure is part of the `200` body, not the envelope.
pub async fn start_compound(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<DapCompoundStartRequest>,
) -> Response {
    match state.dap.start_compound(&request).await {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(service_error) => error::dap_error(service_error),
    }
}

/// `POST /v1/dap/sessions`.
pub async fn create(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<DapCreateRequest>,
) -> Response {
    match state.dap.create(&request).await {
        Ok(session) => error::json_response(StatusCode::CREATED, &session),
        Err(service_error) => error::dap_error(service_error),
    }
}

/// `GET /v1/dap/sessions`.
pub async fn sessions(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<DapSessionsQuery>,
) -> Response {
    let response: DapSessionsResponse = state.dap.sessions(&query);
    error::json_response(StatusCode::OK, &response)
}

/// `GET /v1/dap/sessions/{id}`.
pub async fn get(State(state): State<Arc<AppState>>, AxumPath(id): AxumPath<String>) -> Response {
    match session_id(&id).and_then(|id| state.dap.view(&id)) {
        Ok(session) => error::json_response(StatusCode::OK, &session),
        Err(service_error) => error::dap_error(service_error),
    }
}

/// `DELETE /v1/dap/sessions/{id}`.
pub async fn close(State(state): State<Arc<AppState>>, AxumPath(id): AxumPath<String>) -> Response {
    match session_id(&id).and_then(|id| state.dap.close(&id)) {
        Ok(response) => error::json_response(StatusCode::ACCEPTED, &response),
        Err(service_error) => error::dap_error(service_error),
    }
}

/// `POST /v1/dap/sessions/{id}/breakpoints`.
pub async fn breakpoints(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiJson(request): ApiJson<DapBreakpointsRequest>,
) -> Response {
    let result = match session_id(&id) {
        Ok(id) => state.dap.set_breakpoints(&id, &request).await,
        Err(error) => Err(error),
    };
    match result {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(service_error) => error::dap_error(service_error),
    }
}

/// `POST /v1/dap/sessions/{id}/variables`: the DAP `setVariable` write.
pub async fn set_variable(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiJson(request): ApiJson<DapSetVariableRequest>,
) -> Response {
    let result = match session_id(&id) {
        Ok(id) => state.dap.set_variable(&id, &request).await,
        Err(error) => Err(error),
    };
    match result {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(service_error) => error::dap_error(service_error),
    }
}

/// `POST /v1/dap/sessions/{id}/exception_breakpoints`.
pub async fn exception_breakpoints(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiJson(request): ApiJson<DapExceptionBreakpointsRequest>,
) -> Response {
    let result = match session_id(&id) {
        Ok(id) => state.dap.set_exception_breakpoints(&id, &request).await,
        Err(error) => Err(error),
    };
    match result {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(service_error) => error::dap_error(service_error),
    }
}

/// `POST /v1/dap/sessions/{id}/function_breakpoints`.
pub async fn function_breakpoints(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiJson(request): ApiJson<DapFunctionBreakpointsRequest>,
) -> Response {
    let result = match session_id(&id) {
        Ok(id) => state.dap.set_function_breakpoints(&id, &request).await,
        Err(error) => Err(error),
    };
    match result {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(service_error) => error::dap_error(service_error),
    }
}

/// `GET /v1/dap/sessions/{id}/threads`.
pub async fn threads(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let result = match session_id(&id) {
        Ok(id) => state.dap.threads(&id).await,
        Err(error) => Err(error),
    };
    match result {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(service_error) => error::dap_error(service_error),
    }
}

/// `GET /v1/dap/sessions/{id}/stack`.
pub async fn stack(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiQuery(query): ApiQuery<DapStackQuery>,
) -> Response {
    let result = match session_id(&id) {
        Ok(id) => state.dap.stack(&id, &query).await,
        Err(error) => Err(error),
    };
    match result {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(service_error) => error::dap_error(service_error),
    }
}

/// `GET /v1/dap/sessions/{id}/scopes`.
pub async fn scopes(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiQuery(query): ApiQuery<DapScopesQuery>,
) -> Response {
    let result = match session_id(&id) {
        Ok(id) => state.dap.scopes(&id, &query).await,
        Err(error) => Err(error),
    };
    match result {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(service_error) => error::dap_error(service_error),
    }
}

/// `GET /v1/dap/sessions/{id}/variables`.
pub async fn variables(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiQuery(query): ApiQuery<DapVariablesQuery>,
) -> Response {
    let result = match session_id(&id) {
        Ok(id) => state.dap.variables(&id, &query).await,
        Err(error) => Err(error),
    };
    match result {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(service_error) => error::dap_error(service_error),
    }
}

/// `POST /v1/dap/sessions/{id}/evaluate`.
pub async fn evaluate(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiJson(request): ApiJson<DapEvaluateRequest>,
) -> Response {
    let result = match session_id(&id) {
        Ok(id) => state.dap.evaluate(&id, &request).await,
        Err(error) => Err(error),
    };
    match result {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(service_error) => error::dap_error(service_error),
    }
}

/// `POST /v1/dap/sessions/{id}/step`.
pub async fn step(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiJson(request): ApiJson<DapStepRequest>,
) -> Response {
    let result = match session_id(&id) {
        Ok(id) => state.dap.step(&id, &request).await,
        Err(error) => Err(error),
    };
    match result {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(service_error) => error::dap_error(service_error),
    }
}

/// `POST /v1/dap/sessions/{id}/restart`.
pub async fn restart(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let result = match session_id(&id) {
        Ok(id) => state.dap.restart(&id).await,
        Err(error) => Err(error),
    };
    match result {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(service_error) => error::dap_error(service_error),
    }
}

/// `POST /v1/dap/sessions/{id}/source`.
pub async fn source(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiJson(request): ApiJson<DapSourceRequest>,
) -> Response {
    let result = match session_id(&id) {
        Ok(id) => state.dap.source(&id, &request).await,
        Err(error) => Err(error),
    };
    match result {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(service_error) => error::dap_error(service_error),
    }
}

/// `POST /v1/dap/sessions/{id}/inline_values`.
pub async fn inline_values(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiJson(request): ApiJson<DapInlineValuesRequest>,
) -> Response {
    let result = match session_id(&id) {
        Ok(id) => state.dap.inline_values(&id, &request).await,
        Err(error) => Err(error),
    };
    match result {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(service_error) => error::dap_error(service_error),
    }
}

/// `POST /v1/dap/sessions/{id}/run_to_cursor`.
pub async fn run_to_cursor(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiJson(request): ApiJson<DapRunToCursorRequest>,
) -> Response {
    let result = match session_id(&id) {
        Ok(id) => state.dap.run_to_cursor(&id, &request).await,
        Err(error) => Err(error),
    };
    match result {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(service_error) => error::dap_error(service_error),
    }
}

#[cfg(test)]
mod tests {
    use codedon_api::ROUTES;

    #[test]
    fn every_dap_route_is_in_the_contract_table() {
        for path in [
            super::DAP_ADAPTERS_PATH,
            super::DAP_PROCESSES_PATH,
            super::DAP_CONFIG_PATH,
            super::DAP_SESSIONS_PATH,
            super::DAP_SESSION_PATH,
            super::DAP_BREAKPOINTS_PATH,
            super::DAP_THREADS_PATH,
            super::DAP_STACK_PATH,
            super::DAP_SCOPES_PATH,
            super::DAP_VARIABLES_PATH,
            super::DAP_EVALUATE_PATH,
            super::DAP_STEP_PATH,
            super::DAP_RESTART_PATH,
            super::DAP_SOURCE_PATH,
            super::DAP_CONFIG_IMPORT_PATH,
            super::DAP_COMPOUND_START_PATH,
            super::DAP_EXCEPTION_BREAKPOINTS_PATH,
            super::DAP_FUNCTION_BREAKPOINTS_PATH,
            super::DAP_INLINE_VALUES_PATH,
            super::DAP_RUN_TO_CURSOR_PATH,
        ] {
            assert!(
                ROUTES.iter().any(|route| route.path == path),
                "{path} is not a contract route"
            );
        }
    }
}
