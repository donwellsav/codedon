//! The native repository scraper's HTTP handlers (gap phase reposcrap, schema revision 28).
//!
//! Thin by design: every rule lives in [`crate::reposcrap`]. A handler parses a path/query/body,
//! calls the runtime and maps a typed refusal onto the closed error envelope. Long operations
//! (`add`, `scan`, `extract`, `refresh`) answer `202`-style rows plus a durable job id, exactly like
//! the B8.7 clone jobs; `list`, `get`, `search`, `context` and the two report routes are reads.

use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Path as AxumPath, State};
use axum::http::{StatusCode, header};
use axum::response::Response;
use codedon_api::{
    ErrorCode, ReposcrapAddRequest, ReposcrapContextQuery, ReposcrapExtractRequest,
    ReposcrapRefreshRequest, ReposcrapSearchQuery,
};

use crate::http::AppState;
use crate::http::error;
use crate::http::extract::{ApiJson, ApiQuery};

/// `GET|POST /v1/repos/scrap`.
pub const SCRAP_PATH: &str = "/v1/repos/scrap";
/// `GET /v1/repos/scrap/search`.
pub const SCRAP_SEARCH_PATH: &str = "/v1/repos/scrap/search";
/// `GET|DELETE /v1/repos/scrap/{name}`.
pub const SCRAP_BOOK_PATH: &str = "/v1/repos/scrap/{name}";
/// `POST /v1/repos/scrap/{name}/scan`.
pub const SCRAP_SCAN_PATH: &str = "/v1/repos/scrap/{name}/scan";
/// `POST /v1/repos/scrap/{name}/extract`.
pub const SCRAP_EXTRACT_PATH: &str = "/v1/repos/scrap/{name}/extract";
/// `POST /v1/repos/scrap/{name}/refresh`.
pub const SCRAP_REFRESH_PATH: &str = "/v1/repos/scrap/{name}/refresh";
/// `POST /v1/repos/scrap/{name}/reindex` (schema revision 30: the persisted per-book index).
pub const SCRAP_REINDEX_PATH: &str = "/v1/repos/scrap/{name}/reindex";
/// `POST /v1/repos/scrap/{name}/check` (schema revision 30: the watcher's manual check).
pub const SCRAP_CHECK_PATH: &str = "/v1/repos/scrap/{name}/check";
/// `POST /v1/repos/scrap/{name}/watch` (schema revision 30: the auto-refresh preference).
pub const SCRAP_WATCH_PATH: &str = "/v1/repos/scrap/{name}/watch";
/// `GET /v1/repos/scrap/{name}/context/{id}`.
pub const SCRAP_CONTEXT_PATH: &str = "/v1/repos/scrap/{name}/context/{id}";
/// `GET /v1/repos/scrap/{name}/report.md`.
pub const SCRAP_REPORT_MD_PATH: &str = "/v1/repos/scrap/{name}/report.md";
/// `GET /v1/repos/scrap/{name}/report.pdf`.
pub const SCRAP_REPORT_PDF_PATH: &str = "/v1/repos/scrap/{name}/report.pdf";

/// The refusal sentence for a typed code (the fallback is the stable code name, never a guess).
fn refused(code: ErrorCode) -> Response {
    let message = match code {
        ErrorCode::ReposcrapNotFound => "no scrapbook with that name",
        ErrorCode::ReposcrapExists => {
            "the scrapbook (or its clone) already exists; send `force: true` to replace it"
        }
        ErrorCode::ReposcrapDiverged => {
            "the clone HEAD is not an ancestor of its upstream: refresh is a fast-forward, never a \
             rebase or a reset, so nothing was merged"
        }
        ErrorCode::ReposcrapCandidateNotFound => "no candidate with that id in the catalogue",
        ErrorCode::ConfirmationRequired => "send `confirm: \"call\"` to run this write",
        ErrorCode::GitUnavailable => "git is not installed or not on PATH",
        ErrorCode::GitTimeout => "a git command exceeded its deadline",
        ErrorCode::GitError => "git refused the command; the clone may be dirty or the ref missing",
        ErrorCode::GitOutputLimit => "a git command's output exceeded the 8 MiB cap",
        ErrorCode::FileNotFound => "the scrapbook's clone directory is missing; re-add it",
        ErrorCode::InvalidRequest => {
            "the request is invalid: a name, URL, branch, policy, depth or payload budget"
        }
        ErrorCode::FileTooLarge => "the tree exceeds the bounded extract/archive cap",
        ErrorCode::PathEscapesRoot => "a path tried to leave the confined scrapbook directory",
        ErrorCode::Unavailable => {
            "this build's SQLite has no FTS5, so the persisted index cannot be written; the linear \
             scan still answers searches"
        }
        other => other.as_str(),
    };
    error::error_response(code, message.to_string())
}

/// `GET /v1/repos/scrap` — every scrapbook.
pub async fn list(State(state): State<Arc<AppState>>) -> Response {
    error::json_response(StatusCode::OK, &state.reposcrap.list())
}

/// `POST /v1/repos/scrap` — clone a git URL into a new scrapbook.
pub async fn add(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<ReposcrapAddRequest>,
) -> Response {
    match state.reposcrap.add(&request).await {
        Ok(response) => error::json_response(StatusCode::ACCEPTED, &response),
        Err(code) => refused(code),
    }
}

/// `GET /v1/repos/scrap/{name}` — the row plus the recorded candidates.
pub async fn get(State(state): State<Arc<AppState>>, AxumPath(name): AxumPath<String>) -> Response {
    match state.reposcrap.get(&name) {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(code) => refused(code),
    }
}

/// `DELETE /v1/repos/scrap/{name}` — remove the scrapbook and its clone.
pub async fn delete(
    State(state): State<Arc<AppState>>,
    AxumPath(name): AxumPath<String>,
) -> Response {
    match state.reposcrap.delete(&name) {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(code) => refused(code),
    }
}

/// `POST /v1/repos/scrap/{name}/scan` — static detection as a durable job.
pub async fn scan(
    State(state): State<Arc<AppState>>,
    AxumPath(name): AxumPath<String>,
) -> Response {
    match state.reposcrap.scan(&name).await {
        Ok(response) => error::json_response(StatusCode::ACCEPTED, &response),
        Err(code) => refused(code),
    }
}

/// `POST /v1/repos/scrap/{name}/extract` — the licence gate and the scrapbook write, as a job.
pub async fn extract(
    State(state): State<Arc<AppState>>,
    AxumPath(name): AxumPath<String>,
    ApiJson(request): ApiJson<ReposcrapExtractRequest>,
) -> Response {
    match state.reposcrap.extract(&name, &request).await {
        Ok(response) => error::json_response(StatusCode::ACCEPTED, &response),
        Err(code) => refused(code),
    }
}

/// `POST /v1/repos/scrap/{name}/refresh` — a synchronous plan, then the apply job.
pub async fn refresh(
    State(state): State<Arc<AppState>>,
    AxumPath(name): AxumPath<String>,
    ApiJson(request): ApiJson<ReposcrapRefreshRequest>,
) -> Response {
    match state.reposcrap.refresh(&name, &request).await {
        Ok(response) => {
            // A dry run and an immediate no-op have no job: they answer the plan with `200`; an
            // applied refresh answers `202` with its durable job.
            let status = if response.job.is_none() {
                StatusCode::OK
            } else {
                StatusCode::ACCEPTED
            };
            error::json_response(status, &response)
        }
        Err(code) => refused(code),
    }
}

/// `GET /v1/repos/scrap/search` — one code-search document.
pub async fn search(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<ReposcrapSearchQuery>,
) -> Response {
    match state.reposcrap.search(&query).await {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(code) => refused(code),
    }
}

/// `POST /v1/repos/scrap/{name}/reindex` — rebuild the persisted index as a durable job.
pub async fn reindex(
    State(state): State<Arc<AppState>>,
    AxumPath(name): AxumPath<String>,
) -> Response {
    match state.reposcrap.reindex(&name).await {
        Ok(response) => error::json_response(StatusCode::ACCEPTED, &response),
        Err(code) => refused(code),
    }
}

/// `POST /v1/repos/scrap/{name}/check` — fetch and record whether a refresh would change anything.
pub async fn check(
    State(state): State<Arc<AppState>>,
    AxumPath(name): AxumPath<String>,
) -> Response {
    match state.reposcrap.check(&name).await {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(code) => refused(code),
    }
}

/// `POST /v1/repos/scrap/{name}/watch` — persist the auto-refresh preference.
pub async fn watch(
    State(state): State<Arc<AppState>>,
    AxumPath(name): AxumPath<String>,
    ApiJson(request): ApiJson<codedon_api::ReposcrapWatchRequest>,
) -> Response {
    match state.reposcrap.set_watch(&name, &request) {
        Ok(book) => error::json_response(StatusCode::OK, &book),
        Err(code) => refused(code),
    }
}

/// `GET /v1/repos/scrap/{name}/context/{id}` — one bounded context pack.
pub async fn context(
    State(state): State<Arc<AppState>>,
    AxumPath((name, id)): AxumPath<(String, String)>,
    ApiQuery(query): ApiQuery<ReposcrapContextQuery>,
) -> Response {
    match state.reposcrap.context(&name, &id, &query).await {
        Ok(response) => error::json_response(StatusCode::OK, &response),
        Err(code) => refused(code),
    }
}

/// `GET /v1/repos/scrap/{name}/report.md` — the Markdown report bytes.
pub async fn report_md(
    State(state): State<Arc<AppState>>,
    AxumPath(name): AxumPath<String>,
) -> Response {
    match state.reposcrap.report_markdown(&name) {
        Ok(markdown) => artifact_response(
            markdown.into_bytes(),
            "text/markdown; charset=utf-8",
            &format!("{name}-REPORT.md"),
        ),
        Err(code) => refused(code),
    }
}

/// `GET /v1/repos/scrap/{name}/report.pdf` — the deterministic PDF report bytes.
pub async fn report_pdf(
    State(state): State<Arc<AppState>>,
    AxumPath(name): AxumPath<String>,
) -> Response {
    match state.reposcrap.report_pdf(&name) {
        Ok(bytes) => artifact_response(bytes, "application/pdf", &format!("{name}-REPORT.pdf")),
        Err(code) => refused(code),
    }
}

/// A byte artifact response with a deterministic file name and `no-store`.
fn artifact_response(bytes: Vec<u8>, content_type: &'static str, filename: &str) -> Response {
    let mut response = Response::new(Body::from(bytes));
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static(content_type),
    );
    if let Ok(value) =
        header::HeaderValue::from_str(&format!("attachment; filename=\"{filename}\""))
    {
        response
            .headers_mut()
            .insert(header::CONTENT_DISPOSITION, value);
    }
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    response
}
