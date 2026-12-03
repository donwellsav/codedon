//! Phase B8.7's HTTP handlers: projects, clones/repos and scrapbooks.
//!
//! Thin by design: every rule lives in [`crate::b8`]. A handler parses a body, calls the service
//! and maps a typed refusal onto the closed error envelope; the two artifact routes answer bytes
//! with a deterministic file name. No handler resolves a client path: `root` is a registered
//! workspace id.

use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{StatusCode, header};
use axum::response::Response;
use codedon_api::{
    CloneCheckoutRequest, CloneCreateRequest, ClonePullRequest, ErrorCode, ProjectActionRequest,
    ProjectCreateRequest, ProjectLicenceBundleRequest, ProjectSpecRequest, ProjectUpdateRequest,
    RepoImportRequest, RepoIndexCreateRequest, RepoIndexQuery, ScrapbookAddRequest,
    ScrapbookCreateRequest, ScrapbookImportRequest, ScrapbookRemoveRequest,
};

use crate::http::AppState;
use crate::http::error;
use crate::http::extract::ApiJson;

/// `GET|POST /v1/projects`.
pub const PROJECTS_PATH: &str = "/v1/projects";
/// `GET|DELETE /v1/projects/{id}`.
pub const PROJECT_PATH: &str = "/v1/projects/{id}";
/// `POST /v1/projects/{id}/rebuild`.
pub const PROJECT_REBUILD_PATH: &str = "/v1/projects/{id}/rebuild";
/// `POST /v1/projects/{id}/update`.
pub const PROJECT_UPDATE_PATH: &str = "/v1/projects/{id}/update";
/// `GET|POST /v1/projects/{id}/spec`.
pub const PROJECT_SPEC_PATH: &str = "/v1/projects/{id}/spec";
/// `GET /v1/projects/{id}/download`.
pub const PROJECT_DOWNLOAD_PATH: &str = "/v1/projects/{id}/download";
/// `GET /v1/projects/{id}/bundle`.
pub const PROJECT_BUNDLE_PATH: &str = "/v1/projects/{id}/bundle";
/// `POST /v1/projects/{id}/licence-bundle`.
pub const PROJECT_LICENCE_BUNDLE_PATH: &str = "/v1/projects/{id}/licence-bundle";
/// `POST /v1/repos`.
pub const REPOS_PATH: &str = "/v1/repos";
/// `GET|POST /v1/repos/index`.
pub const REPO_INDEX_PATH: &str = "/v1/repos/index";
/// `GET|DELETE /v1/repos/index/{id}`.
pub const REPO_INDEX_ID_PATH: &str = "/v1/repos/index/{id}";
/// `GET|POST /v1/clones`.
pub const CLONES_PATH: &str = "/v1/clones";
/// `DELETE /v1/clones/{name}`.
pub const CLONE_PATH: &str = "/v1/clones/{name}";
/// `POST /v1/clones/{name}/pull`.
pub const CLONE_PULL_PATH: &str = "/v1/clones/{name}/pull";
/// `POST /v1/clones/{name}/checkout`.
pub const CLONE_CHECKOUT_PATH: &str = "/v1/clones/{name}/checkout";
/// `GET|POST /v1/scrapbooks`.
pub const SCRAPBOOKS_PATH: &str = "/v1/scrapbooks";
/// `GET|DELETE /v1/scrapbooks/{id}`.
pub const SCRAPBOOK_PATH: &str = "/v1/scrapbooks/{id}";
/// `POST /v1/scrapbooks/{id}/add`.
pub const SCRAPBOOK_ADD_PATH: &str = "/v1/scrapbooks/{id}/add";
/// `POST /v1/scrapbooks/{id}/import`.
pub const SCRAPBOOK_IMPORT_PATH: &str = "/v1/scrapbooks/{id}/import";
/// `POST /v1/scrapbooks/{id}/remove`.
pub const SCRAPBOOK_REMOVE_PATH: &str = "/v1/scrapbooks/{id}/remove";
/// `GET /v1/scrapbooks/{id}/report.md`.
pub const SCRAPBOOK_REPORT_MD_PATH: &str = "/v1/scrapbooks/{id}/report.md";
/// `GET /v1/scrapbooks/{id}/report.pdf`.
pub const SCRAPBOOK_REPORT_PDF_PATH: &str = "/v1/scrapbooks/{id}/report.pdf";
/// `GET /v1/scrapbooks/{id}/bundle.zip`.
pub const SCRAPBOOK_BUNDLE_PATH: &str = "/v1/scrapbooks/{id}/bundle.zip";

/// The refusal sentence for a typed code (the fallback is the stable code name, never a guess).
fn refused(code: ErrorCode) -> Response {
    let message = match code {
        ErrorCode::ProjectNotFound => "no project with that id",
        ErrorCode::ProjectBuilding => {
            "the project already has a build running; wait for it or cancel"
        }
        ErrorCode::ProjectArtifactMissing => "the project has no artifact yet; run a build first",
        ErrorCode::CloneNotFound => "no clone with that name",
        ErrorCode::ScrapbookNotFound => "no scrapbook with that id",
        ErrorCode::RepoIndexNotFound => "no repository index with that id",
        ErrorCode::ConfirmationRequired => "send `confirm: \"call\"` to run this write",
        ErrorCode::WorkspaceNotFound => "no registered workspace with that id",
        ErrorCode::WorkspaceNotTrusted => "the workspace is not trusted; writes need trust",
        ErrorCode::WorkspacePathMissing => "the workspace's root no longer exists on disk",
        ErrorCode::LibraryNotConfigured => {
            "no library root is configured; pick a library folder before building a project"
        }
        ErrorCode::LibraryScaffoldFailed => {
            "the scaffold failed; the durable job carries the error and the last log lines"
        }
        ErrorCode::FileExists => "the destination or row already exists",
        ErrorCode::FileTooLarge => "the imported catalogue exceeds the 16 MiB cap",
        ErrorCode::FileNotFound => "the requested path does not exist below the workspace",
        ErrorCode::InvalidRequest => "the request is invalid: a name, pick, url or revision",
        ErrorCode::InvalidJson => "the imported catalogue is not valid JSON",
        ErrorCode::InvalidPath => "the path is not a workspace-relative path",
        ErrorCode::PathEscapesRoot => "the path leaves the workspace",
        ErrorCode::GitUnavailable => "git is not installed or not on PATH",
        ErrorCode::GitError => "the git invocation failed",
        ErrorCode::GitCheckoutFailed => "git refused the checkout (dirty tree or missing ref)",
        other => other.as_str(),
    };
    error::error_response(code, message.to_string())
}

fn bytes_response(bytes: Vec<u8>, content_type: &'static str, filename: &str) -> Response {
    bytes_response_with_digest(bytes, content_type, filename, None)
}

/// A byte artifact response, optionally publishing its SHA-256 as the `ETag`.
fn bytes_response_with_digest(
    bytes: Vec<u8>,
    content_type: &'static str,
    filename: &str,
    digest: Option<&str>,
) -> Response {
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
    if let Some(digest) = digest
        && let Ok(etag) = header::HeaderValue::from_str(&format!("\"{digest}\""))
    {
        response.headers_mut().insert(header::ETAG, etag);
    }
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    response
}

/// Lowercase SHA-256 hex of a byte artifact (its `ETag`).
fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest as _, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

// ── projects ────────────────────────────────────────────────────────────────────────────────

/// `GET /v1/projects`.
pub async fn list_projects(State(state): State<Arc<AppState>>) -> Response {
    error::json_response(StatusCode::OK, &state.b8.list_projects())
}

/// `POST /v1/projects`.
pub async fn create_project(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<ProjectCreateRequest>,
) -> Response {
    match state.b8.create_project(&request).await {
        Ok(body) => error::json_response(StatusCode::ACCEPTED, &body),
        Err(code) => refused(code),
    }
}

/// `GET /v1/projects/{id}`.
pub async fn get_project(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.b8.get_project(&id) {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(code) => refused(code),
    }
}

/// `DELETE /v1/projects/{id}`.
pub async fn delete_project(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.b8.delete_project(&id) {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(code) => refused(code),
    }
}

/// `POST /v1/projects/{id}/rebuild`.
pub async fn rebuild_project(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiJson(request): ApiJson<ProjectActionRequest>,
) -> Response {
    match state.b8.rebuild_project(&id, &request).await {
        Ok(body) => error::json_response(StatusCode::ACCEPTED, &body),
        Err(code) => refused(code),
    }
}

/// `POST /v1/projects/{id}/update`.
pub async fn update_project(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiJson(request): ApiJson<ProjectUpdateRequest>,
) -> Response {
    match state.b8.update_project(&id, &request).await {
        Ok(body) => error::json_response(StatusCode::ACCEPTED, &body),
        Err(code) => refused(code),
    }
}

/// `GET /v1/projects/{id}/spec`.
pub async fn get_project_spec(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.b8.project_spec(&id) {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(code) => refused(code),
    }
}

/// `POST /v1/projects/{id}/spec`.
pub async fn set_project_spec(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiJson(request): ApiJson<ProjectSpecRequest>,
) -> Response {
    match state.b8.set_project_spec(&id, &request) {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(code) => refused(code),
    }
}

/// `GET /v1/projects/{id}/download`.
pub async fn download_project(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.b8.project_download(&id) {
        Ok((bytes, filename)) => bytes_response(bytes, "application/zip", &filename),
        Err(code) => refused(code),
    }
}

/// `GET /v1/projects/{id}/bundle`.
pub async fn project_bundle(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.b8.project_bundle(&id) {
        Ok((bytes, filename)) => bytes_response(bytes, "application/zip", &filename),
        Err(code) => refused(code),
    }
}

/// `POST /v1/projects/{id}/licence-bundle`.
pub async fn project_licence_bundle(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiJson(request): ApiJson<ProjectLicenceBundleRequest>,
) -> Response {
    match state.b8.licence_bundle(&id, &request) {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(code) => refused(code),
    }
}

// ── clones and repos ────────────────────────────────────────────────────────────────────────

/// `GET /v1/clones`.
pub async fn list_clones(State(state): State<Arc<AppState>>) -> Response {
    error::json_response(StatusCode::OK, &state.b8.list_clones())
}

/// `POST /v1/clones`.
pub async fn create_clone(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<CloneCreateRequest>,
) -> Response {
    match state.b8.create_clone(&request).await {
        Ok(body) => error::json_response(StatusCode::ACCEPTED, &body),
        Err(code) => refused(code),
    }
}

/// `POST /v1/clones/{name}/pull`.
pub async fn pull_clone(
    State(state): State<Arc<AppState>>,
    AxumPath(name): AxumPath<String>,
    ApiJson(request): ApiJson<ClonePullRequest>,
) -> Response {
    match state.b8.pull_clone(&name, &request).await {
        Ok(body) => error::json_response(StatusCode::ACCEPTED, &body),
        Err(code) => refused(code),
    }
}

/// `POST /v1/clones/{name}/checkout`.
pub async fn checkout_clone(
    State(state): State<Arc<AppState>>,
    AxumPath(name): AxumPath<String>,
    ApiJson(request): ApiJson<CloneCheckoutRequest>,
) -> Response {
    match state.b8.checkout_clone(&name, &request).await {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(code) => refused(code),
    }
}

/// `DELETE /v1/clones/{name}`.
pub async fn delete_clone(
    State(state): State<Arc<AppState>>,
    AxumPath(name): AxumPath<String>,
) -> Response {
    match state.b8.delete_clone(&name) {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(code) => refused(code),
    }
}

/// `POST /v1/repos`.
pub async fn import_repo(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<RepoImportRequest>,
) -> Response {
    match state.b8.import_repo(&request).await {
        Ok(body) => error::json_response(StatusCode::ACCEPTED, &body),
        Err(code) => refused(code),
    }
}

// ── repository index (schema revision 20, phase B1b) ─────────────────────────────────────────

/// `GET /v1/repos/index`.
pub async fn list_repo_indexes(State(state): State<Arc<AppState>>) -> Response {
    error::json_response(StatusCode::OK, &state.b8.list_repo_indexes())
}

/// `POST /v1/repos/index`.
pub async fn create_repo_index(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<RepoIndexCreateRequest>,
) -> Response {
    match state.b8.create_repo_index(&request).await {
        Ok(body) => error::json_response(StatusCode::CREATED, &body),
        Err(code) => refused(code),
    }
}

/// `GET /v1/repos/index/{id}`.
pub async fn get_repo_index(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Query(query): Query<RepoIndexQuery>,
) -> Response {
    match state.b8.get_repo_index(&id, &query) {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(code) => refused(code),
    }
}

/// `DELETE /v1/repos/index/{id}`.
pub async fn delete_repo_index(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.b8.delete_repo_index(&id) {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(code) => refused(code),
    }
}

// ── scrapbooks ──────────────────────────────────────────────────────────────────────────────

/// `GET /v1/scrapbooks`.
pub async fn list_scrapbooks(State(state): State<Arc<AppState>>) -> Response {
    error::json_response(StatusCode::OK, &state.b8.list_scrapbooks())
}

/// `POST /v1/scrapbooks`.
pub async fn create_scrapbook(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<ScrapbookCreateRequest>,
) -> Response {
    match state.b8.create_scrapbook(&request).await {
        Ok(body) => error::json_response(StatusCode::CREATED, &body),
        Err(code) => refused(code),
    }
}

/// `GET /v1/scrapbooks/{id}`.
pub async fn get_scrapbook(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.b8.get_scrapbook(&id) {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(code) => refused(code),
    }
}

/// `POST /v1/scrapbooks/{id}/add`.
pub async fn add_scrapbook(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiJson(request): ApiJson<ScrapbookAddRequest>,
) -> Response {
    match state.b8.add_scrapbook(&id, &request).await {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(code) => refused(code),
    }
}

/// `POST /v1/scrapbooks/{id}/import`.
pub async fn import_scrapbook(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiJson(request): ApiJson<ScrapbookImportRequest>,
) -> Response {
    match state.b8.import_scrapbook(&id, &request) {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(code) => refused(code),
    }
}

/// `POST /v1/scrapbooks/{id}/remove`.
pub async fn remove_scrapbook(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiJson(request): ApiJson<ScrapbookRemoveRequest>,
) -> Response {
    match state.b8.remove_scrapbook_entries(&id, &request) {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(code) => refused(code),
    }
}

/// `DELETE /v1/scrapbooks/{id}`.
pub async fn delete_scrapbook(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.b8.delete_scrapbook(&id) {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(code) => refused(code),
    }
}

/// `GET /v1/scrapbooks/{id}/report.md`.
pub async fn scrapbook_report_md(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.b8.scrapbook_report(&id) {
        Ok(bytes) => {
            let digest = sha256_hex(&bytes);
            bytes_response_with_digest(
                bytes,
                "text/markdown; charset=utf-8",
                &format!("{id}-report.md"),
                Some(&digest),
            )
        }
        Err(code) => refused(code),
    }
}

/// `GET /v1/scrapbooks/{id}/report.pdf` — the report as a real, deterministic PDF.
///
/// B8.7 answered the dated `report_pdf_unavailable` refusal here; the in-process `pdf-writer`
/// renderer (`src/scrapbook_report.rs`) now serves the same document as the Markdown report. The
/// response publishes the PDF's SHA-256 as its `ETag`, so a caller can verify the bytes.
pub async fn scrapbook_report_pdf(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let runtime = Arc::clone(&state);
    let requested = id.clone();
    let result =
        tokio::task::spawn_blocking(move || runtime.b8.scrapbook_report_pdf(&requested)).await;
    match result {
        Ok(Ok((bytes, digest))) => bytes_response_with_digest(
            bytes,
            "application/pdf",
            &format!("{id}-report.pdf"),
            Some(&digest),
        ),
        Ok(Err(code)) => refused(code),
        Err(error) => error::error_response(
            ErrorCode::Internal,
            format!("the report task failed: {error}"),
        ),
    }
}

/// `GET /v1/scrapbooks/{id}/bundle.zip`.
pub async fn scrapbook_bundle(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.b8.scrapbook_bundle(&id) {
        Ok(bytes) => bytes_response(bytes, "application/zip", &format!("{id}-bundle.zip")),
        Err(code) => refused(code),
    }
}
