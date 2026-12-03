//! Diagnostics commands: the data-dir writability probe and the two thin proxies the quick-open feed
//! needs (`/v1/search/paths`, `/v1/search/symbols`).
//!
//! The doctor itself is **shell-composed** in the webview from existing commands (research §9.2);
//! there is no `/v1/doctor` route. The update status moved to [`crate::commands::update`] in phase
//! B7, where it reflects the real updater state.

use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;
use tauri::State;

use codedon_api::{
    PathSearchQuery, PathSearchResponse, RecentFilesQuery, RecentFilesResponse, SymbolSearchQuery,
    SymbolSearchResponse,
};

use crate::commands::CommandResult;
use crate::commands::app::AppState;
use crate::error::{ShellError, codes};

/// `diagnostics_probe` — write a temp file in the data directory and remove it.
#[tauri::command]
pub async fn diagnostics_probe(state: State<'_, AppState>) -> CommandResult<Value> {
    let directory = state.data_dir().to_path_buf();
    let name = format!(
        "diagnostics-probe-{}.tmp",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_millis())
            .unwrap_or(0)
    );
    let path = directory.join(name);
    let outcome = tokio::task::spawn_blocking(move || {
        let result = std::fs::write(&path, b"codedon diagnostics probe\n");
        let removed = std::fs::remove_file(&path).is_ok();
        (result, removed)
    })
    .await
    .map_err(|error| {
        ShellError::new(
            codes::INTERNAL,
            format!("the diagnostics probe task failed: {error}"),
        )
    })?;
    Ok(match outcome {
        (Ok(()), true) => serde_json::json!({
            "writable": true,
            "directory": directory.to_string_lossy(),
            "detail": "wrote and removed a probe file",
        }),
        (Ok(()), false) => serde_json::json!({
            "writable": true,
            "directory": directory.to_string_lossy(),
            "detail": "wrote a probe file but could not remove it",
        }),
        (Err(error), _) => serde_json::json!({
            "writable": false,
            "directory": directory.to_string_lossy(),
            "detail": format!("cannot write the data directory: {error}"),
        }),
    })
}

/// `recent_files` — the engine's `GET /v1/recent/files` (quick open and Home).
#[tauri::command]
pub async fn recent_files(
    state: State<'_, AppState>,
    query: RecentFilesQuery,
) -> CommandResult<RecentFilesResponse> {
    let client = state.client().await?;
    let mut pairs = vec![(
        "workspace".to_string(),
        query.workspace.as_str().to_string(),
    )];
    if let Some(limit) = query.limit {
        pairs.push(("limit".to_string(), limit.to_string()));
    }
    client
        .get_json("/v1/recent/files", &pairs)
        .await
        .map_err(ShellError::from)
}

/// `search_paths` — the engine's path candidates (the UI owns the ranking).
#[tauri::command]
pub async fn search_paths(
    state: State<'_, AppState>,
    query: PathSearchQuery,
) -> CommandResult<PathSearchResponse> {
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
        .get_json("/v1/search/paths", &pairs)
        .await
        .map_err(ShellError::from)
}

/// `search_symbols` — the engine's symbol search.
#[tauri::command]
pub async fn search_symbols(
    state: State<'_, AppState>,
    query: SymbolSearchQuery,
) -> CommandResult<SymbolSearchResponse> {
    let client = state.client().await?;
    let mut pairs = vec![
        (
            "workspace".to_string(),
            query.workspace.as_str().to_string(),
        ),
        ("q".to_string(), query.q.clone()),
    ];
    if let Some(kinds) = &query.kinds {
        pairs.push(("kinds".to_string(), kinds.clone()));
    }
    if let Some(limit) = query.limit {
        pairs.push(("limit".to_string(), limit.to_string()));
    }
    client
        .get_json("/v1/search/symbols", &pairs)
        .await
        .map_err(ShellError::from)
}
