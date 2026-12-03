//! Diagnostics commands (phase B6): update status, the data-dir writability probe, and the two
//! thin proxies the quick-open feed needs (`/v1/search/paths`, `/v1/search/symbols`).
//!
//! The doctor itself is **shell-composed** in the webview from existing commands (research §9.2);
//! there is no `/v1/doctor` route. `update_status` is honestly `unconfigured` until B7 wires the
//! updater, and its type is designed now so B7 does not change the UI shape (§9.3).

use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::State;

use codedon_api::{
    PathSearchQuery, PathSearchResponse, RecentFilesQuery, RecentFilesResponse, SymbolSearchQuery,
    SymbolSearchResponse,
};

use crate::commands::CommandResult;
use crate::commands::app::AppState;
use crate::error::{ShellError, codes};

/// The update status the About row renders (research §9.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(
    tag = "state",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum UpdateStatus {
    /// The updater is not configured in this build (B6's only state).
    Unconfigured {
        /// The running shell version.
        current_version: String,
        /// Why updates are not configured.
        reason: String,
    },
    /// Idle/checking/downloading (B7).
    Idle {
        /// The running shell version.
        current_version: String,
        /// The available version, when known.
        #[serde(skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        available_version: Option<String>,
    },
    /// An update is available (B7).
    Available {
        /// The running shell version.
        current_version: String,
        /// The available version.
        available_version: String,
        /// Release notes.
        #[serde(skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        notes: Option<String>,
    },
    /// Downloaded and both signatures verified (B7).
    Ready {
        /// The running shell version.
        current_version: String,
        /// The version on disk.
        available_version: String,
    },
    /// A check failed (B7).
    Error {
        /// The running shell version.
        current_version: String,
        /// The typed failure code.
        code: String,
        /// The failure message.
        message: String,
    },
}

/// `update_status` — `unconfigured` in B6, honestly.
#[tauri::command]
pub fn update_status() -> CommandResult<UpdateStatus> {
    Ok(UpdateStatus::Unconfigured {
        current_version: env!("CARGO_PKG_VERSION").to_string(),
        reason:
            "the updater is wired by the packaging phase (B7); this build has no update channel"
                .to_string(),
    })
}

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

#[cfg(test)]
mod tests {
    use super::UpdateStatus;

    #[test]
    fn the_update_status_is_honestly_unconfigured() {
        let status = super::update_status().expect("status");
        let json = serde_json::to_value(&status).expect("json");
        assert_eq!(json["state"], "unconfigured");
        assert!(json["reason"].as_str().expect("reason").contains("B7"));
        // The tag is explicit for the TS discriminated union.
        let typed = serde_json::to_value(UpdateStatus::Ready {
            current_version: "0.1.0".to_string(),
            available_version: "0.2.0".to_string(),
        })
        .expect("json");
        assert_eq!(typed["state"], "ready");
        assert_eq!(typed["availableVersion"], "0.2.0");
    }
}
