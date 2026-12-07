//! Phase B5's HTTP handlers: tasks, tools, convert, the security scan, recipes and the
//! scaffold/vend jobs.
//!
//! Thin by design: every rule lives in [`crate::b5`] (and the crates below it). A handler parses a
//! query/body, calls the service and maps a typed refusal onto the closed error envelope. No
//! handler resolves a client-supplied path: `root` is a registered workspace id.

use std::sync::Arc;

use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::response::Response;
use codedon_api::{
    ConvertFileRequest, ConvertFileTargetRequest, ConvertRequest, ErrorCode, RecipeListQuery,
    RecipeRunRequest, ScaffoldRequest, SecurityScanQuery, SecurityScanRequest, TaskListQuery,
    TaskRunRequest, ToolConsentRequest, ToolRunRequest, ToolsQuery, VendRequest,
};

use crate::http::AppState;
use crate::http::error;
use crate::http::extract::{ApiJson, ApiQuery};

/// `GET /v1/tasks`.
pub const TASKS_PATH: &str = "/v1/tasks";
/// `POST /v1/tasks/run`.
pub const TASK_RUN_PATH: &str = "/v1/tasks/run";
/// `GET /v1/tools`.
pub const TOOLS_PATH: &str = "/v1/tools";
/// `POST /v1/tools/consent`.
pub const TOOLS_CONSENT_PATH: &str = "/v1/tools/consent";
/// `GET /v1/tools/{id}`.
pub const TOOL_PATH: &str = "/v1/tools/{id}";
/// `POST /v1/tools/{id}/run`.
pub const TOOL_RUN_PATH: &str = "/v1/tools/{id}/run";
/// `GET /v1/convert/capabilities`.
pub const CONVERT_CAPABILITIES_PATH: &str = "/v1/convert/capabilities";
/// `POST /v1/convert`.
pub const CONVERT_PATH: &str = "/v1/convert";
/// `POST /v1/convert/detect`.
pub const CONVERT_DETECT_PATH: &str = "/v1/convert/detect";
/// `POST /v1/convert/inspect`.
pub const CONVERT_INSPECT_PATH: &str = "/v1/convert/inspect";
/// `POST /v1/convert/extract`.
pub const CONVERT_EXTRACT_PATH: &str = "/v1/convert/extract";
/// `POST /v1/convert/file`.
pub const CONVERT_FILE_PATH: &str = "/v1/convert/file";
/// `GET|POST /v1/security/scan`.
pub const SECURITY_SCAN_PATH: &str = "/v1/security/scan";
/// `GET /v1/recipes`.
pub const RECIPES_PATH: &str = "/v1/recipes";
/// `GET /v1/recipes/{id}`.
pub const RECIPE_PATH: &str = "/v1/recipes/{id}";
/// `POST /v1/recipes/{id}/run`.
pub const RECIPE_RUN_PATH: &str = "/v1/recipes/{id}/run";
/// `POST /v1/library/scaffold` (compiled with the library feature).
pub const LIBRARY_SCAFFOLD_PATH: &str = "/v1/library/scaffold";
/// `POST /v1/library/entries/{id}/vend` (compiled with the library feature).
pub const LIBRARY_VEND_PATH: &str = "/v1/library/entries/{id}/vend";

/// The sentence for a typed refusal.
fn refused(code: ErrorCode) -> Response {
    let message = match code {
        ErrorCode::TaskNotFound => "no task with that id was detected in this root",
        ErrorCode::TaskInvalid => "the task request is invalid: an argument, the cwd or the id",
        ErrorCode::TaskRootKind => {
            "a scrapbook is data, not a project; open the clone or workspace instead"
        }
        ErrorCode::ToolMissing => "the tool is not installed or configured on this machine",
        ErrorCode::ToolNotReady => "the tool exists but is not ready for that action",
        ErrorCode::ToolFailed => "the tool action failed; the job carries the log",
        ErrorCode::ToolOutputTooLarge => "the tool result exceeded the returned-content cap",
        ErrorCode::ToolConsentRequired => {
            "the mutating/network tier is not granted for this tool; grant consent first"
        }
        ErrorCode::ToolProtocolMismatch => "the tool speaks a protocol this build does not",
        ErrorCode::ReaNotInstalled => "REA is not installed; install it (network) first",
        ErrorCode::ReaUnreachable => "the REA MCP endpoint is not listening",
        ErrorCode::ReaTimeout => "the REA call timed out",
        ErrorCode::ReaUnauthorized => "the REA endpoint refused the token",
        ErrorCode::ReaMcpError => "the REA server returned a JSON-RPC error",
        ErrorCode::ReaToolDenied => "that REA tool is not on the read-only allowlist",
        ErrorCode::ConfirmationRequired => "send `confirm: \"call\"` to run this action",
        ErrorCode::ConvertInvalidInput => {
            "the conversion request is invalid (filename/target/base64)"
        }
        ErrorCode::ConvertUnsupportedPair => "the sidecar does not support that conversion pair",
        ErrorCode::ConversionTooLarge => "the conversion input exceeds the 5 MiB cap",
        ErrorCode::RecipeNotFound => "no recipe with that id exists under the library root",
        ErrorCode::RecipeFailed => "the recipe run failed; the job carries the exit code",
        ErrorCode::SecurityScanFailed => "the content scan could not walk the root",
        ErrorCode::WorkspaceNotFound => "no registered workspace with that id",
        ErrorCode::WorkspaceNotTrusted => {
            "the workspace is not trusted; task runs and writes need trust"
        }
        ErrorCode::WorkspacePathMissing => "the workspace's root no longer exists on disk",
        ErrorCode::InvalidRequest => "invalid request",
        other => other.as_str(),
    };
    error::error_response(code, message.to_string())
}

/// `GET /v1/tasks`.
pub async fn tasks(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<TaskListQuery>,
) -> Response {
    match state.b5.tasks(&query.root, query.refresh.unwrap_or(false)) {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(code) => refused(code),
    }
}

/// `POST /v1/tasks/run`.
pub async fn run_task(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<TaskRunRequest>,
) -> Response {
    match state.b5.run_task(&request).await {
        Ok(body) => error::json_response(StatusCode::ACCEPTED, &body),
        Err(code) => refused(code),
    }
}

/// `GET /v1/tools`.
pub async fn tools(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<ToolsQuery>,
) -> Response {
    match state.b5.tools(query.refresh.unwrap_or(false)).await {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(code) => refused(code),
    }
}

/// `GET /v1/tools/{id}`.
pub async fn tool(State(state): State<Arc<AppState>>, AxumPath(id): AxumPath<String>) -> Response {
    match state.b5.tool(&id).await {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(code) => refused(code),
    }
}

/// `POST /v1/tools/{id}/run`.
pub async fn run_tool(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiJson(request): ApiJson<ToolRunRequest>,
) -> Response {
    match state.b5.run_tool(&id, &request).await {
        Ok(body) => error::json_response(StatusCode::ACCEPTED, &body),
        Err(code) => refused(code),
    }
}

/// `POST /v1/tools/consent`.
pub async fn consent(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<ToolConsentRequest>,
) -> Response {
    match state.b5.consent(&request).await {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(code) => refused(code),
    }
}

/// `GET /v1/convert/capabilities`.
pub async fn convert_capabilities(State(state): State<Arc<AppState>>) -> Response {
    match state.b5.convert_capabilities().await {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(code) => refused(code),
    }
}

/// `POST /v1/convert`.
pub async fn convert(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<ConvertRequest>,
) -> Response {
    match state.b5.convert(&request).await {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(code) => refused(code),
    }
}

/// `POST /v1/convert/detect` — the sidecar's `fmt_detect`.
pub async fn convert_detect(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<ConvertFileRequest>,
) -> Response {
    match state.b5.convert_detect(&request).await {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(code) => refused(code),
    }
}

/// `POST /v1/convert/inspect` — the sidecar's `fmt_inspect`.
pub async fn convert_inspect(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<ConvertFileRequest>,
) -> Response {
    match state.b5.convert_inspect(&request).await {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(code) => refused(code),
    }
}

/// `POST /v1/convert/extract` — the sidecar's `fmt_extract_text`.
pub async fn convert_extract(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<ConvertFileRequest>,
) -> Response {
    match state.b5.convert_extract(&request).await {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(code) => refused(code),
    }
}

/// `POST /v1/convert/file` — convert one workspace file by path.
pub async fn convert_file(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<ConvertFileTargetRequest>,
) -> Response {
    match state.b5.convert_file(&request).await {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(code) => refused(code),
    }
}

/// `GET /v1/security/scan`.
pub async fn scan_get(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<SecurityScanQuery>,
) -> Response {
    match state.b5.scan(&query.root).await {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(code) => refused(code),
    }
}

/// `POST /v1/security/scan` (the additive form).
pub async fn scan_post(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<SecurityScanRequest>,
) -> Response {
    match state.b5.scan(&request.root).await {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(code) => refused(code),
    }
}

/// `GET /v1/recipes`.
pub async fn recipes(
    State(state): State<Arc<AppState>>,
    ApiQuery(_query): ApiQuery<RecipeListQuery>,
) -> Response {
    match state.b5.recipes() {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(code) => refused(code),
    }
}

/// `GET /v1/recipes/{id}`.
pub async fn recipe(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.b5.recipe(&id) {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(code) => refused(code),
    }
}

/// `POST /v1/recipes/{id}/run`.
pub async fn run_recipe(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiJson(request): ApiJson<RecipeRunRequest>,
) -> Response {
    if request.allow_network {
        if let Err(refusal) = state.egress.check("recipe.run", Some(&id)) {
            return error::error_response(ErrorCode::OfflineMode, refusal.message);
        }
    }
    match state.b5.run_recipe(&id, &request).await {
        Ok(body) => error::json_response(StatusCode::ACCEPTED, &body),
        Err(code) => refused(code),
    }
}

/// `POST /v1/library/scaffold` (library feature only).
#[cfg(feature = "library")]
pub async fn scaffold(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<ScaffoldRequest>,
) -> Response {
    let Some(library) = state.library.library().ok() else {
        return error::error_response(
            ErrorCode::LibraryNotConfigured,
            "no library root is configured; pick a library folder first".to_string(),
        );
    };
    let workspace = match state.b5.tasks(&request.root, true) {
        Ok(task_list) => task_list,
        Err(code) => return refused(code),
    };
    let _ = workspace;
    let root_path = match state.b5.scaffold_root(&request.root) {
        Ok(path) => path,
        Err(code) => return refused(code),
    };
    match crate::b5::scaffold(&state.b5, &library, &root_path, &request).await {
        Ok(body) => error::json_response(StatusCode::ACCEPTED, &body),
        Err(code) => refused(code),
    }
}

/// `POST /v1/library/entries/{id}/vend` (library feature only).
#[cfg(feature = "library")]
pub async fn vend(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiJson(request): ApiJson<VendRequest>,
) -> Response {
    let Some(library) = state.library.library().ok() else {
        return error::error_response(
            ErrorCode::LibraryNotConfigured,
            "no library root is configured; pick a library folder first".to_string(),
        );
    };
    let root_path = match state.b5.scaffold_root(&request.root) {
        Ok(path) => path,
        Err(code) => return refused(code),
    };
    match crate::b5::vend(&state.b5, &library, &root_path, &id, &request).await {
        Ok(body) => error::json_response(StatusCode::ACCEPTED, &body),
        Err(code) => refused(code),
    }
}
