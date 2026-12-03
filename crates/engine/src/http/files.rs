//! `/v1/files` handlers: list, stat, read, write and rename inside one workspace.
//!
//! All bodies are model types from `codedon-api`; every path is a `RootRelativePath`, so absolute
//! paths and `..` are unrepresentable at the contract boundary. The confinement itself (canonical
//! containment, symlink/junction refusal, VCS/secret policy, caps, atomic writes) is
//! `codedon-core`'s boundary, and its `CoreError`s are mapped by [`crate::http::error`].
//!
//! The blocking filesystem calls run in `spawn_blocking`; the step-3 body deadline and the 64-request
//! concurrency limit bound how many of those can be in flight.

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use codedon_api::{
    FileDeleteRequest, FileDeleteResponse, FileFindQuery, FileListQuery, FileListResponse,
    FileMkdirRequest, FileMkdirResponse, FileReadQuery, FileReadResponse, FileRenameBatchRequest,
    FileRenameRequest, FileRenameResponse, FileReplaceRequest, FileStatQuery, FileStatResponse,
    FileWriteRequest, FileWriteResponse,
};
use codedon_core::CoreError;
use codedon_model::WorkspaceId;

use crate::http::AppState;
use crate::http::error;
use crate::http::extract::{ApiJson, ApiQuery};

/// `GET /v1/files`.
pub const FILES_PATH: &str = "/v1/files";
/// `GET /v1/files/stat`.
pub const FILES_STAT_PATH: &str = "/v1/files/stat";
/// `GET /v1/files/read`.
pub const FILES_READ_PATH: &str = "/v1/files/read";
/// `PUT /v1/files/write`.
pub const FILES_WRITE_PATH: &str = "/v1/files/write";
/// `POST /v1/files/rename`.
pub const FILES_RENAME_PATH: &str = "/v1/files/rename";
/// `POST /v1/files/mkdir` (phase B8.3).
pub const FILES_MKDIR_PATH: &str = "/v1/files/mkdir";
/// `POST /v1/files/delete` (phase B8.3).
pub const FILES_DELETE_PATH: &str = "/v1/files/delete";
/// `POST /v1/files/replace` (phases B8.3/B8.4).
pub const FILES_REPLACE_PATH: &str = "/v1/files/replace";
/// `POST /v1/files/rename_batch` (phase B8.3).
pub const FILES_RENAME_BATCH_PATH: &str = "/v1/files/rename_batch";
/// `GET /v1/files/find` (phase B8.3).
pub const FILES_FIND_PATH: &str = "/v1/files/find";

/// Spawn a blocking core call and flatten the join error into a typed envelope.
async fn run_blocking<F>(work: F) -> Result<Result<Response, CoreError>, Response>
where
    F: FnOnce() -> Result<Response, CoreError> + Send + 'static,
{
    match tokio::task::spawn_blocking(work).await {
        Ok(result) => Ok(result),
        Err(join_error) => {
            tracing::error!(error = %join_error, "files.worker_join_failed");
            Err(error::error_response(
                codedon_api::ErrorCode::Internal,
                "the filesystem worker did not finish cleanly",
            ))
        }
    }
}

/// `GET /v1/files` — one directory level.
pub async fn list(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<FileListQuery>,
) -> Response {
    let core = Arc::clone(&state.core);
    let workspace = query.workspace.clone();
    let path = query.path.clone();
    let max_entries = query.max_entries;
    let work = move || -> Result<Response, CoreError> {
        let listing = core.list(&workspace, &path, max_entries)?;
        Ok(error::json_response(
            StatusCode::OK,
            &FileListResponse {
                workspace,
                path,
                entries: listing.entries,
                truncated: listing.truncated,
            },
        ))
    };
    match run_blocking(work).await {
        Ok(Ok(response)) => response,
        Ok(Err(core_error)) => error::core_error(core_error),
        Err(response) => response,
    }
}

/// `GET /v1/files/stat`.
pub async fn stat(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<FileStatQuery>,
) -> Response {
    let core = Arc::clone(&state.core);
    let workspace = query.workspace.clone();
    let path = query.path.clone();
    let work = move || -> Result<Response, CoreError> {
        let entry = core.stat(&workspace, &path)?;
        Ok(error::json_response(
            StatusCode::OK,
            &FileStatResponse { workspace, entry },
        ))
    };
    match run_blocking(work).await {
        Ok(Ok(response)) => response,
        Ok(Err(core_error)) => error::core_error(core_error),
        Err(response) => response,
    }
}

/// `GET /v1/files/read` — a UTF-8 text body with a digest of the returned content.
pub async fn read(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<FileReadQuery>,
) -> Response {
    let core = Arc::clone(&state.core);
    let workspace = query.workspace.clone();
    let path = query.path.clone();
    let max_bytes = query.max_bytes;
    let work = move || -> Result<Response, CoreError> {
        let read = core.read(&workspace, &path, max_bytes)?;
        Ok(error::json_response(
            StatusCode::OK,
            &FileReadResponse {
                workspace,
                entry: read.entry,
                content: read.content,
                truncated: read.truncated,
            },
        ))
    };
    match run_blocking(work).await {
        Ok(Ok(response)) => response,
        Ok(Err(core_error)) => error::core_error(core_error),
        Err(response) => response,
    }
}

/// `PUT /v1/files/write` — create or replace atomically; `base_digest` turns it into a conditional
/// save that refuses a file changed since the client read it.
pub async fn write(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<FileWriteRequest>,
) -> Response {
    let core = Arc::clone(&state.core);
    let workspace = request.workspace.clone();
    let path = request.path.clone();
    let content = request.content;
    let base_digest = request.base_digest.clone();
    let create = request.create;
    let work = move || -> Result<Response, CoreError> {
        let written = core.write(&workspace, &path, &content, base_digest.as_ref(), create)?;
        Ok(error::json_response(
            StatusCode::OK,
            &FileWriteResponse {
                entry: written.entry,
                created: written.created,
                changed: written.changed,
            },
        ))
    };
    match run_blocking(work).await {
        Ok(Ok(response)) => response,
        Ok(Err(core_error)) => error::core_error(core_error),
        Err(response) => response,
    }
}

/// `POST /v1/files/rename`.
pub async fn rename(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<FileRenameRequest>,
) -> Response {
    let core = Arc::clone(&state.core);
    let workspace = request.workspace.clone();
    let from = request.from.clone();
    let to = request.to.clone();
    let overwrite = request.overwrite;
    let work = move || -> Result<Response, CoreError> {
        let renamed = core.rename(&workspace, &from, &to, overwrite)?;
        Ok(error::json_response(
            StatusCode::OK,
            &FileRenameResponse {
                from,
                to,
                entry: renamed.entry,
            },
        ))
    };
    match run_blocking(work).await {
        Ok(Ok(response)) => response,
        Ok(Err(core_error)) => error::core_error(core_error),
        Err(response) => response,
    }
}

/// The workspace ids used by tests; kept private.
#[allow(dead_code)]
fn workspace(_state: &AppState) -> Option<WorkspaceId> {
    None
}

/// Spawn a blocking engine-operation task and flatten the join error.
async fn run_task<T, E, F>(work: F) -> Result<Result<T, E>, Response>
where
    T: Send + 'static,
    E: Send + 'static,
    F: FnOnce() -> Result<T, E> + Send + 'static,
{
    match tokio::task::spawn_blocking(work).await {
        Ok(result) => Ok(result),
        Err(join_error) => {
            tracing::error!(error = %join_error, "files.worker_join_failed");
            Err(error::error_response(
                codedon_api::ErrorCode::Internal,
                "the filesystem worker did not finish cleanly",
            ))
        }
    }
}

/// `POST /v1/files/mkdir` — create one directory (phase B8.3).
pub async fn mkdir(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<FileMkdirRequest>,
) -> Response {
    let core = Arc::clone(&state.core);
    let workspace = request.workspace.clone();
    let path = request.path.clone();
    let parents = request.parents;
    let work = move || -> Result<Response, CoreError> {
        let entry = core.mkdir(&workspace, &path, parents)?;
        Ok(error::json_response(
            StatusCode::OK,
            &FileMkdirResponse { entry },
        ))
    };
    match run_blocking(work).await {
        Ok(Ok(response)) => response,
        Ok(Err(core_error)) => error::core_error(core_error),
        Err(response) => response,
    }
}

/// `POST /v1/files/delete` — delete a file or directory (phase B8.3).
pub async fn delete(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<FileDeleteRequest>,
) -> Response {
    let core = Arc::clone(&state.core);
    let workspace = request.workspace.clone();
    let path = request.path.clone();
    let recursive = request.recursive;
    let work = move || -> Result<Response, CoreError> {
        let kind = core.remove(&workspace, &path, recursive)?;
        Ok(error::json_response(
            StatusCode::OK,
            &FileDeleteResponse { path, kind },
        ))
    };
    match run_blocking(work).await {
        Ok(Ok(response)) => response,
        Ok(Err(core_error)) => error::core_error(core_error),
        Err(response) => response,
    }
}

/// `POST /v1/files/replace` — search/replace, dry run by default (phases B8.3/B8.4).
pub async fn replace(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<FileReplaceRequest>,
) -> Response {
    let core = Arc::clone(&state.core);
    let work = move || crate::replace::replace(&core, &request);
    match run_task(work).await {
        Ok(Ok(response)) => error::json_response(StatusCode::OK, &response),
        Ok(Err(crate::replace::ReplaceError::Core(core_error))) => error::core_error(core_error),
        Ok(Err(crate::replace::ReplaceError::Query(message))) => {
            error::error_response(codedon_api::ErrorCode::SearchQueryInvalid, message)
        }
        Err(response) => response,
    }
}

/// `POST /v1/files/rename_batch` — validate/preview/apply a swap-safe batch (phase B8.3).
pub async fn rename_batch(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<FileRenameBatchRequest>,
) -> Response {
    let core = Arc::clone(&state.core);
    let work = move || crate::file_ops::rename_batch(&core, &request);
    match run_task(work).await {
        Ok(Ok(response)) => error::json_response(StatusCode::OK, &response),
        Ok(Err(crate::file_ops::RenameBatchError::Core(core_error))) => {
            error::core_error(core_error)
        }
        Ok(Err(crate::file_ops::RenameBatchError::Invalid(message))) => {
            error::error_response(codedon_api::ErrorCode::InvalidRequest, message)
        }
        Err(response) => response,
    }
}

/// `GET /v1/files/find` — the bounded, ignore-aware path finder (phase B8.3).
pub async fn find(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<FileFindQuery>,
) -> Response {
    let core = Arc::clone(&state.core);
    let work = move || crate::file_ops::find(&core, &query);
    match run_task(work).await {
        Ok(Ok(response)) => error::json_response(StatusCode::OK, &response),
        Ok(Err(core_error)) => error::core_error(core_error),
        Err(response) => response,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        FILES_DELETE_PATH, FILES_FIND_PATH, FILES_MKDIR_PATH, FILES_PATH, FILES_READ_PATH,
        FILES_RENAME_BATCH_PATH, FILES_RENAME_PATH, FILES_REPLACE_PATH, FILES_STAT_PATH,
        FILES_WRITE_PATH,
    };
    use codedon_api::ROUTES;

    #[test]
    fn every_file_handler_is_in_the_contract_table() {
        for (method, path) in [
            ("GET", FILES_PATH),
            ("GET", FILES_STAT_PATH),
            ("GET", FILES_READ_PATH),
            ("PUT", FILES_WRITE_PATH),
            ("POST", FILES_RENAME_PATH),
            ("POST", FILES_MKDIR_PATH),
            ("POST", FILES_DELETE_PATH),
            ("POST", FILES_REPLACE_PATH),
            ("POST", FILES_RENAME_BATCH_PATH),
            ("GET", FILES_FIND_PATH),
        ] {
            assert!(
                ROUTES
                    .iter()
                    .any(|route| route.path == path && route.method.as_str() == method),
                "{method} {path} is missing from the contract route table"
            );
        }
    }
}
