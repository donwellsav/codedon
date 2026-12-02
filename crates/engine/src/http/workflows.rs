//! `/v1/workflows` handlers (schema revision 10, phase B3).
//!
//! Definitions are files under `<data>/workflows/definitions/`; no route accepts an operator
//! definition (the loader returns every validation error with a stable code). The handlers only
//! resolve ids and map [`WorkflowRefusal`] onto the error envelope; the driver lives in
//! [`crate::b3::workflows`].

use std::sync::Arc;

use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::response::Response;
use codedon_api::{
    WorkflowGateDecisionRequest, WorkflowResumeRequest, WorkflowRunRequest, WorkflowRunsQuery,
};

use crate::b3::workflows::WorkflowRefusal;
use crate::http::AppState;
use crate::http::error;
use crate::http::extract::{ApiJson, ApiQuery};

/// `GET /v1/workflows`.
pub const WORKFLOWS_PATH: &str = "/v1/workflows";
/// `POST /v1/workflows/{id}/run`.
pub const WORKFLOW_RUN_PATH: &str = "/v1/workflows/{id}/run";
/// `GET /v1/workflows/runs`.
pub const WORKFLOW_RUNS_PATH: &str = "/v1/workflows/runs";
/// `GET /v1/workflows/runs/{id}`, `POST /v1/workflows/runs/{id}/cancel|resume`.
pub const WORKFLOW_RUN_DETAIL_PATH: &str = "/v1/workflows/runs/{id}";
/// `POST /v1/workflows/runs/{id}/cancel`.
pub const WORKFLOW_RUN_CANCEL_PATH: &str = "/v1/workflows/runs/{id}/cancel";
/// `POST /v1/workflows/runs/{id}/resume`.
pub const WORKFLOW_RUN_RESUME_PATH: &str = "/v1/workflows/runs/{id}/resume";
/// `POST /v1/workflows/runs/{id}/gates/{gate}`.
pub const WORKFLOW_GATE_PATH: &str = "/v1/workflows/runs/{id}/gates/{gate}";

/// Map a workflow refusal onto the closed error envelope (its details are contract data).
pub fn refusal(failure: WorkflowRefusal) -> Response {
    let details: std::collections::BTreeMap<String, serde_json::Value> =
        failure.details.into_iter().collect();
    error::error_response_details(failure.code, failure.message, details)
}

/// `GET /v1/workflows`.
pub async fn list(State(state): State<Arc<AppState>>) -> Response {
    error::json_response(StatusCode::OK, &state.b3.workflows.definitions())
}

/// `POST /v1/workflows/{id}/run`.
pub async fn run(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiJson(request): ApiJson<WorkflowRunRequest>,
) -> Response {
    match state.b3.workflows.run(&id, &request).await {
        Ok(body) => error::json_response(StatusCode::ACCEPTED, &body),
        Err(failure) => refusal(failure),
    }
}

/// `GET /v1/workflows/runs`.
pub async fn runs(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<WorkflowRunsQuery>,
) -> Response {
    match state.b3.workflows.runs(&query) {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(failure) => refusal(failure),
    }
}

/// `GET /v1/workflows/runs/{id}`.
pub async fn get_run(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.b3.workflows.run_view(&id).await {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(failure) => refusal(failure),
    }
}

/// `POST /v1/workflows/runs/{id}/cancel`.
pub async fn cancel_run(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.b3.workflows.cancel(&id).await {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(failure) => refusal(failure),
    }
}

/// `POST /v1/workflows/runs/{id}/resume`.
pub async fn resume_run(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiJson(request): ApiJson<WorkflowResumeRequest>,
) -> Response {
    match state.b3.workflows.resume(&id, &request).await {
        Ok(body) => error::json_response(StatusCode::ACCEPTED, &body),
        Err(failure) => refusal(failure),
    }
}

/// `POST /v1/workflows/runs/{id}/gates/{gate}`.
pub async fn decide_gate(
    State(state): State<Arc<AppState>>,
    AxumPath((id, gate)): AxumPath<(String, String)>,
    ApiJson(request): ApiJson<WorkflowGateDecisionRequest>,
) -> Response {
    match state.b3.workflows.decide_gate(&id, &gate, &request).await {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(failure) => refusal(failure),
    }
}
