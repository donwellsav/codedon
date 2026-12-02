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
    FileListQuery, FileListResponse, FileReadQuery, FileReadResponse, FileStatQuery,
    FileStatResponse, FileWriteRequest, FileWriteResponse,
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
