//! `/v1/stages` handlers (schema revision 10, phase B3): the staged workspace behind Changes.
//!
//! `stage.json` is truth and the SQLite row is the index; every route loads the manifest through
//! [`crate::b3::stages`], which measures the tier with a real probe instead of configuring it.

use std::sync::Arc;

use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::response::Response;
use codedon_api::{ErrorCode, StageApplyRequest, StageCreateRequest, StageDiffQuery};

use crate::http::AppState;
use crate::http::error;
use crate::http::extract::{ApiJson, ApiQuery};

/// `GET|POST /v1/stages`.
pub const STAGES_PATH: &str = "/v1/stages";
/// `GET|DELETE /v1/stages/{id}`.
pub const STAGE_PATH: &str = "/v1/stages/{id}";
/// `GET /v1/stages/{id}/diff`.
pub const STAGE_DIFF_PATH: &str = "/v1/stages/{id}/diff";
/// `POST /v1/stages/{id}/apply`.
pub const STAGE_APPLY_PATH: &str = "/v1/stages/{id}/apply";
/// `POST /v1/stages/{id}/discard`.
pub const STAGE_DISCARD_PATH: &str = "/v1/stages/{id}/discard";
/// `POST /v1/stages/{id}/refresh`.
pub const STAGE_REFRESH_PATH: &str = "/v1/stages/{id}/refresh";
/// `POST /v1/stages/{id}/probe`.
pub const STAGE_PROBE_PATH: &str = "/v1/stages/{id}/probe";

fn refused(code: ErrorCode) -> Response {
    let message = match code {
        ErrorCode::StageNotFound => "no stage with that id".to_string(),
        ErrorCode::StageTooLarge => {
            "the staged tree exceeds the 200 MiB / 50,000-file cap".to_string()
        }
        ErrorCode::StageCreateFailed => "the stage could not be created".to_string(),
        ErrorCode::StageStaleRoot => {
            "the root changed since staging; nothing was written".to_string()
        }
        ErrorCode::StageApplying => "the stage is already applying".to_string(),
        ErrorCode::StageApplyRollback => {
            "the apply failed and its pre-images were restored".to_string()
        }
        ErrorCode::StageSensitiveFile => {
            "a selected file looks like a credential store".to_string()
        }
        ErrorCode::StageBinaryFile => "a selected file is binary or not UTF-8".to_string(),
        ErrorCode::StageFileTooLarge => "a selected file exceeds the 8 MiB apply cap".to_string(),
        ErrorCode::StageApplyRefused | ErrorCode::StageInvalidPath => {
            "the apply was refused before any write".to_string()
        }
        ErrorCode::StageRefreshUnsupported => "refresh is not supported for this stage".to_string(),
        ErrorCode::WorkspaceNotTrusted => {
            "the workspace is not trusted; staging a workspace needs trust".to_string()
        }
        ErrorCode::WorkspaceNotFound => "no registered workspace with that id".to_string(),
        other => other.as_str().to_string(),
    };
    error::error_response(code, message)
}

/// `GET /v1/stages`.
pub async fn list(State(state): State<Arc<AppState>>) -> Response {
    match state.b3.stages.list().await {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(code) => refused(code),
    }
}

/// `POST /v1/stages`.
pub async fn create(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<StageCreateRequest>,
) -> Response {
    match state.b3.stages.create(&request).await {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(code) => refused(code),
    }
}

/// `GET /v1/stages/{id}`.
pub async fn get(State(state): State<Arc<AppState>>, AxumPath(id): AxumPath<String>) -> Response {
    match state.b3.stages.get(&id).await {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(code) => refused(code),
    }
}

/// `DELETE /v1/stages/{id}`.
pub async fn delete(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.b3.stages.discard(&id).await {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(code) => refused(code),
    }
}

/// `GET /v1/stages/{id}/diff`.
pub async fn diff(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiQuery(query): ApiQuery<StageDiffQuery>,
) -> Response {
    match state.b3.stages.diff(&id, &query).await {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(code) => refused(code),
    }
}

/// `POST /v1/stages/{id}/apply`.
pub async fn apply(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiJson(request): ApiJson<StageApplyRequest>,
) -> Response {
    match state.b3.stages.apply(&id, &request).await {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(code) => refused(code),
    }
}

/// `POST /v1/stages/{id}/discard`.
pub async fn discard(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.b3.stages.discard(&id).await {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(code) => refused(code),
    }
}

/// `POST /v1/stages/{id}/refresh`.
pub async fn refresh(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.b3.stages.refresh(&id).await {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(code) => refused(code),
    }
}

/// `POST /v1/stages/{id}/probe`.
pub async fn probe(State(state): State<Arc<AppState>>) -> Response {
    match state.b3.stages.probe().await {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(code) => refused(code),
    }
}
