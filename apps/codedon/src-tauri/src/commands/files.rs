//! File commands — thin proxies to `/v1/files`.
//!
//! The engine's confined-filesystem layer (step 5) is the only thing that touches disk. The shell
//! never resolves a path, never re-implements containment, and never widens the engine's caps: it
//! forwards the typed query and returns the typed response. The webview cannot even express an
//! absolute path — `RootRelativePath` refuses one at the contract boundary.
//!
//! Writes are a mutation and therefore hold an activity lease: a supervisor restart cannot interrupt
//! an in-flight write (the idle gate, architecture §2.4).

use tauri::State;

use codedon_api::{
    FileDeleteRequest, FileDeleteResponse, FileFindQuery, FileFindResponse, FileListQuery,
    FileListResponse, FileMkdirRequest, FileMkdirResponse, FileReadQuery, FileReadResponse,
    FileRenameBatchRequest, FileRenameBatchResponse, FileRenameRequest, FileRenameResponse,
    FileReplaceRequest, FileReplaceResponse, FileStatQuery, FileStatResponse, FileWriteRequest,
    FileWriteResponse,
};

use crate::commands::CommandResult;
use crate::commands::app::AppState;
use crate::error::ShellError;

/// `files_list` — one directory level.
#[tauri::command]
pub async fn files_list(
    state: State<'_, AppState>,
    query: FileListQuery,
) -> CommandResult<FileListResponse> {
    let client = state.client().await?;
    let mut pairs = vec![
        (
            "workspace".to_string(),
            query.workspace.as_str().to_string(),
        ),
        ("path".to_string(), query.path.as_str().to_string()),
    ];
    if let Some(max_entries) = query.max_entries {
        pairs.push(("max_entries".to_string(), max_entries.to_string()));
    }
    client
        .get_json("/v1/files", &pairs)
        .await
        .map_err(ShellError::from)
}

/// `files_stat` — metadata for one entry.
#[tauri::command]
pub async fn files_stat(
    state: State<'_, AppState>,
    query: FileStatQuery,
) -> CommandResult<FileStatResponse> {
    let client = state.client().await?;
    let pairs = vec![
        (
            "workspace".to_string(),
            query.workspace.as_str().to_string(),
        ),
        ("path".to_string(), query.path.as_str().to_string()),
    ];
    client
        .get_json("/v1/files/stat", &pairs)
        .await
        .map_err(ShellError::from)
}

/// `files_read` — a UTF-8 text body (the engine refuses binary/unsupported encodings).
#[tauri::command]
pub async fn files_read(
    state: State<'_, AppState>,
    query: FileReadQuery,
) -> CommandResult<FileReadResponse> {
    let client = state.client().await?;
    let mut pairs = vec![
        (
            "workspace".to_string(),
            query.workspace.as_str().to_string(),
        ),
        ("path".to_string(), query.path.as_str().to_string()),
    ];
    if let Some(max_bytes) = query.max_bytes {
        pairs.push(("max_bytes".to_string(), max_bytes.to_string()));
    }
    client
        .get_json("/v1/files/read", &pairs)
        .await
        .map_err(ShellError::from)
}

/// `files_write` — create or replace a file, conditional on `base_digest` when supplied.
#[tauri::command]
pub async fn files_write(
    state: State<'_, AppState>,
    request: FileWriteRequest,
) -> CommandResult<FileWriteResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .put_json("/v1/files/write", &request)
        .await
        .map_err(ShellError::from)
}

/// `files_rename` — rename/move one entry (phase B8.3; a mutation, so it holds a lease).
#[tauri::command]
pub async fn files_rename(
    state: State<'_, AppState>,
    request: FileRenameRequest,
) -> CommandResult<FileRenameResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/files/rename", &request)
        .await
        .map_err(ShellError::from)
}

/// `files_mkdir` — create a directory (phase B8.3).
#[tauri::command]
pub async fn files_mkdir(
    state: State<'_, AppState>,
    request: FileMkdirRequest,
) -> CommandResult<FileMkdirResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/files/mkdir", &request)
        .await
        .map_err(ShellError::from)
}

/// `files_delete` — delete a file or directory (phase B8.3).
#[tauri::command]
pub async fn files_delete(
    state: State<'_, AppState>,
    request: FileDeleteRequest,
) -> CommandResult<FileDeleteResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/files/delete", &request)
        .await
        .map_err(ShellError::from)
}

/// `files_replace` — search/replace with a dry run by default (phases B8.3/B8.4).
#[tauri::command]
pub async fn files_replace(
    state: State<'_, AppState>,
    request: FileReplaceRequest,
) -> CommandResult<FileReplaceResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/files/replace", &request)
        .await
        .map_err(ShellError::from)
}

/// `files_rename_batch` — validate/preview/apply a swap-safe bulk rename (phase B8.3).
#[tauri::command]
pub async fn files_rename_batch(
    state: State<'_, AppState>,
    request: FileRenameBatchRequest,
) -> CommandResult<FileRenameBatchResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/files/rename_batch", &request)
        .await
        .map_err(ShellError::from)
}

/// `files_find` — the bounded path finder behind the Explorer's filter box (phase B8.3).
#[tauri::command]
pub async fn files_find(
    state: State<'_, AppState>,
    query: FileFindQuery,
) -> CommandResult<FileFindResponse> {
    let client = state.client().await?;
    let mut pairs = vec![
        (
            "workspace".to_string(),
            query.workspace.as_str().to_string(),
        ),
        ("q".to_string(), query.q.clone()),
    ];
    if let Some(limit) = query.limit {
        pairs.push(("limit".to_string(), limit.to_string()));
    }
    client
        .get_json("/v1/files/find", &pairs)
        .await
        .map_err(ShellError::from)
}
