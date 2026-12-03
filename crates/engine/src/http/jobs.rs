//! `/v1/jobs` and `/v1/checks` handlers (schema revision 10, phase B3).
//!
//! Thin on purpose: every rule lives in [`crate::b3::jobs`] / [`crate::b3::checks`] and
//! `codedon-jobs`. The handlers parse ids and queries, call the service, and map a typed refusal
//! onto the closed error envelope. They never resolve a path from the body: a job/check request
//! names a registered workspace id, which the core registry resolves.

use std::sync::Arc;

use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::response::Response;
use codedon_api::{CheckListQuery, CheckRequest, ErrorCode, JobListQuery, JobLogQuery};
use codedon_model::JobId;

use crate::b3::checks::CheckService;
use crate::http::AppState;
use crate::http::error;
use crate::http::extract::{ApiJson, ApiQuery};

/// `GET /v1/jobs`.
pub const JOBS_PATH: &str = "/v1/jobs";
/// `GET /v1/jobs/{id}`, `POST /v1/jobs/{id}/cancel|retry`, `GET /v1/jobs/{id}/log`.
pub const JOB_PATH: &str = "/v1/jobs/{id}";
/// `POST /v1/jobs/{id}/cancel`.
pub const JOB_CANCEL_PATH: &str = "/v1/jobs/{id}/cancel";
/// `POST /v1/jobs/{id}/retry`.
pub const JOB_RETRY_PATH: &str = "/v1/jobs/{id}/retry";
/// `GET /v1/jobs/{id}/log`.
pub const JOB_LOG_PATH: &str = "/v1/jobs/{id}/log";
/// `GET|POST /v1/checks`.
pub const CHECKS_PATH: &str = "/v1/checks";
/// `GET /v1/checks/{id}`.
pub const CHECK_PATH: &str = "/v1/checks/{id}";

/// Parse a job id or refuse with `invalid_request` (the path segment is not a wire field).
fn job_id(raw: &str) -> Result<JobId, Response> {
    JobId::parse(raw).map_err(|error| {
        error::error_response_with(
            ErrorCode::InvalidRequest,
            format!("`{raw}` is not a job id: {error}"),
            Some(("field", serde_json::json!("id"))),
        )
    })
}

/// The sentence for a service refusal (the service owns the code; the handler adds the prose).
fn refused(code: ErrorCode, context: &str) -> Response {
    let message = match code {
        ErrorCode::JobNotFound => "no job with that id".to_string(),
        ErrorCode::JobNotCancellable => {
            "the job has settled or already requested cancellation".to_string()
        }
        ErrorCode::JobNotRetryable => {
            "this job cannot be retried (native work, an unsettled row, or an interrupted job)"
                .to_string()
        }
        ErrorCode::JobArgvRedacted => {
            "the stored argv was redacted; retry would need the secret retyped".to_string()
        }
        ErrorCode::CheckNotFound => "no check with that id".to_string(),
        ErrorCode::CheckNotCargo => {
            "no Cargo project was found under the requested directory, so there is no test command \
             to run; B3 checks are Cargo-only (a project directory needs a Cargo.toml)"
                .to_string()
        }
        ErrorCode::CheckInvalidKind => "kind must be check, test or clippy".to_string(),
        ErrorCode::CheckLimit => {
            "the check queue is full (8 pending); wait for one to finish".to_string()
        }
        ErrorCode::WorkspaceNotTrusted => {
            "the workspace is not trusted; checks run project code and need trust".to_string()
        }
        ErrorCode::WorkspaceNotFound => "no registered workspace with that id".to_string(),
        ErrorCode::InvalidRequest => format!("invalid request: {context}"),
        other => other.as_str().to_string(),
    };
    error::error_response(code, message)
}

/// `GET /v1/jobs`.
pub async fn list(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<JobListQuery>,
) -> Response {
    match state.b3.jobs.list(&query) {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(code) => refused(code, "job list query"),
    }
}

/// `GET /v1/jobs/{id}`.
pub async fn get(State(state): State<Arc<AppState>>, AxumPath(id): AxumPath<String>) -> Response {
    let id = match job_id(&id) {
        Ok(id) => id,
        Err(response) => return response,
    };
    match state.b3.jobs.get(&id) {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(code) => refused(code, "job id"),
    }
}

/// `POST /v1/jobs/{id}/cancel`.
pub async fn cancel(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let id = match job_id(&id) {
        Ok(id) => id,
        Err(response) => return response,
    };
    match state.b3.jobs.cancel(&id).await {
        Ok(body) => error::json_response(StatusCode::ACCEPTED, &body),
        Err(code) => refused(code, "job cancel"),
    }
}

/// `POST /v1/jobs/{id}/retry`.
pub async fn retry(State(state): State<Arc<AppState>>, AxumPath(id): AxumPath<String>) -> Response {
    let id = match job_id(&id) {
        Ok(id) => id,
        Err(response) => return response,
    };
    match state.b3.jobs.retry(&id).await {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(code) => refused(code, "job retry"),
    }
}

/// `GET /v1/jobs/{id}/log`.
pub async fn log(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiQuery(query): ApiQuery<JobLogQuery>,
) -> Response {
    let id = match job_id(&id) {
        Ok(id) => id,
        Err(response) => return response,
    };
    match state.b3.jobs.log_chunk(&id, &query) {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(code) => refused(code, "job log"),
    }
}

/// `POST /v1/checks`: submit a cargo check (or answer from the 30 s cache).
pub async fn start_check(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<CheckRequest>,
) -> Response {
    match state.b3.checks.start(&request).await {
        Ok(body) => error::json_response(StatusCode::ACCEPTED, &body),
        Err(code) => refused(code, "check request"),
    }
}

/// `GET /v1/checks`.
pub async fn list_checks(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<CheckListQuery>,
) -> Response {
    match state.b3.checks.list(&query) {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(code) => refused(code, "check list query"),
    }
}

/// `GET /v1/checks/{id}`.
pub async fn get_check(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.b3.checks.get(&id) {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(code) => refused(code, "check id"),
    }
}

/// The check service's cache TTL, for the route-level docs and tests.
#[must_use]
pub fn cache_ttl_s(checks: &CheckService) -> u64 {
    checks.cache_ttl_s()
}
