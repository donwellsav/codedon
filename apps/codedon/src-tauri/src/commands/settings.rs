//! Settings commands (phase B6): the shell is the only writer of `settings.json` (research
//! `docs/research/phase-b6-settings.md` §4.1/§4.7).
//!
//! The webview never parses or writes settings: it asks for a snapshot, sets one dotted id, removes
//! an override, resets, and receives the new snapshot. Files are the truth; a malformed file is
//! reported in the snapshot and is never rewritten. Writes are user-initiated only.
//!
//! Workspace scoping: the caller passes the workspace whose file should be edited (the active tab's
//! workspace) and whether it is trusted. The shell resolves `<workspace>/.codedon/settings.json`; it
//! never accepts an absolute path from the webview.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::State;

use codedon_config::SETTINGS_FILE;
use codedon_config::settings::{self, LayersInput, SettingsSnapshot};
use codedon_config::write;

use crate::commands::CommandResult;
use crate::commands::app::AppState;
use crate::error::{ShellError, codes};

/// The user settings file path inside the shell-resolved data directory.
fn user_path(state: &AppState) -> PathBuf {
    state.data_dir().join(SETTINGS_FILE)
}

/// Resolve the active workspace's settings file. The workspace root comes from the engine's
/// registration list; a caller-provided `workspace` id is only a *selector*, never a path.
async fn workspace_path(
    state: &AppState,
    workspace: Option<&str>,
) -> Result<Option<PathBuf>, ShellError> {
    let Some(workspace) = workspace else {
        return Ok(None);
    };
    let client = state.client().await?;
    let response = client
        .get_json::<codedon_api::WorkspaceResponse>(&format!("/v1/workspaces/{workspace}"), &[])
        .await
        .map_err(ShellError::from)?;
    let root = PathBuf::from(response.workspace.root.path.as_str());
    Ok(Some(root.join(".codedon").join(SETTINGS_FILE)))
}

/// One resolved snapshot plus the paths the UI shows.
fn snapshot_for(
    user: Option<&codedon_config::settings::ParsedSettings>,
    user_path: &std::path::Path,
    workspace: Option<&codedon_config::settings::ParsedSettings>,
    workspace_path: Option<&PathBuf>,
    trusted: bool,
) -> SettingsSnapshot {
    settings::load_layers(LayersInput {
        user,
        user_path: Some(user_path.to_string_lossy().to_string()),
        workspace,
        workspace_path: workspace_path.map(|path| path.to_string_lossy().to_string()),
        workspace_trusted: trusted,
    })
}

/// Read both files and resolve the snapshot (the read path used by every other command).
async fn read_snapshot(
    state: &AppState,
    workspace: Option<&str>,
    trusted: bool,
) -> Result<SettingsSnapshot, ShellError> {
    let user_file = write::read_settings(&user_path(state)).map_err(ShellError::from)?;
    let workspace_file_path = workspace_path(state, workspace).await?;
    let workspace_file = match &workspace_file_path {
        Some(path) => {
            let parsed = write::read_settings(path).map_err(ShellError::from)?;
            Some(parsed)
        }
        None => None,
    };
    Ok(snapshot_for(
        Some(&user_file),
        &user_path(state),
        workspace_file.as_ref(),
        workspace_file_path.as_ref(),
        trusted,
    ))
}

/// `settings_get` — the resolved snapshot with per-leaf provenance.
#[tauri::command]
pub async fn settings_get(
    state: State<'_, AppState>,
    workspace: Option<String>,
    workspace_trusted: Option<bool>,
) -> CommandResult<Value> {
    let snapshot = read_snapshot(
        &state,
        workspace.as_deref(),
        workspace_trusted.unwrap_or(false),
    )
    .await?;
    serde_json::to_value(&snapshot).map_err(ShellError::from)
}

/// `settings_set` — set one dotted id in the user or workspace file, then return the new snapshot.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SettingsSetRequest {
    /// The catalog/schema id (`editor.tabSize`).
    pub id: String,
    /// The new value (a JSON scalar for every shipped row).
    #[ts(type = "unknown")]
    pub value: Value,
    /// `user` or `workspace`.
    pub scope: String,
    /// The workspace selector for the workspace scope.
    #[serde(default)]
    #[ts(optional)]
    pub workspace: Option<String>,
    /// Whether the selected workspace is trusted.
    #[serde(default)]
    pub workspace_trusted: bool,
    /// The digest the caller last read (a conflicting external edit is refused).
    #[serde(default)]
    #[ts(optional)]
    pub expected_digest: Option<String>,
}

/// `settings_set`.
#[tauri::command]
pub async fn settings_set(
    state: State<'_, AppState>,
    request: SettingsSetRequest,
) -> CommandResult<Value> {
    let _lease = state.supervisor().lease();
    let path = if request.scope == "workspace" {
        workspace_path(&state, request.workspace.as_deref())
            .await?
            .ok_or_else(|| {
                ShellError::new(
                    codes::INVALID_ARGUMENT,
                    "the workspace scope needs an open workspace",
                )
            })?
    } else {
        user_path(&state)
    };
    if request.scope == "workspace" && !request.workspace_trusted {
        return Err(ShellError::new(
            "workspace_untrusted",
            "workspace settings are ignored until the workspace is trusted; trust it first",
        ));
    }
    write::write_setting(
        &path,
        &request.id,
        &request.value,
        request.expected_digest.as_deref(),
    )
    .map_err(ShellError::from)?;
    let snapshot = read_snapshot(
        &state,
        request.workspace.as_deref(),
        request.workspace_trusted,
    )
    .await?;
    serde_json::to_value(&snapshot).map_err(ShellError::from)
}

/// `settings_remove` — remove one override (per-row reset), then return the new snapshot.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SettingsRemoveRequest {
    /// The id to remove.
    pub id: String,
    /// `user` or `workspace`.
    pub scope: String,
    /// The workspace selector for the workspace scope.
    #[serde(default)]
    #[ts(optional)]
    pub workspace: Option<String>,
    /// Whether the selected workspace is trusted.
    #[serde(default)]
    pub workspace_trusted: bool,
    /// The digest the caller last read.
    #[serde(default)]
    #[ts(optional)]
    pub expected_digest: Option<String>,
}

/// `settings_remove`.
#[tauri::command]
pub async fn settings_remove(
    state: State<'_, AppState>,
    request: SettingsRemoveRequest,
) -> CommandResult<Value> {
    let _lease = state.supervisor().lease();
    let path = if request.scope == "workspace" {
        workspace_path(&state, request.workspace.as_deref())
            .await?
            .ok_or_else(|| {
                ShellError::new(
                    codes::INVALID_ARGUMENT,
                    "the workspace scope needs an open workspace",
                )
            })?
    } else {
        user_path(&state)
    };
    write::remove_setting(&path, &request.id, request.expected_digest.as_deref())
        .map_err(ShellError::from)?;
    let snapshot = read_snapshot(
        &state,
        request.workspace.as_deref(),
        request.workspace_trusted,
    )
    .await?;
    serde_json::to_value(&snapshot).map_err(ShellError::from)
}

/// `settings_reset` — every setting back to its compiled default.
#[tauri::command]
pub async fn settings_reset(state: State<'_, AppState>) -> CommandResult<Value> {
    let _lease = state.supervisor().lease();
    write::reset_settings(&user_path(&state)).map_err(ShellError::from)?;
    let snapshot = read_snapshot(&state, None, false).await?;
    serde_json::to_value(&snapshot).map_err(ShellError::from)
}

/// `settings_schema` — the JSON Schema, the authored catalog and the defaults.
#[tauri::command]
pub fn settings_schema() -> CommandResult<Value> {
    Ok(settings::settings_schema_document())
}

/// `settings_open_file` — reveal `settings.json` in the platform's editor.
#[tauri::command]
pub async fn settings_open_file(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    workspace: Option<String>,
) -> CommandResult<Value> {
    let path = match workspace.as_deref() {
        Some(workspace) => workspace_path(&state, Some(workspace))
            .await?
            .unwrap_or_else(|| user_path(&state)),
        None => user_path(&state),
    };
    if !path.exists() {
        // Create the file with the schema's defaults omitted (an empty overlay) so the editor has
        // something to open; the file is still the user's.
        write::write_settings_document(&path, &serde_json::json!({})).map_err(ShellError::from)?;
    }
    open_in_editor(&app, &path)?;
    Ok(serde_json::json!({"path": path.to_string_lossy()}))
}

pub(crate) fn open_in_editor(
    app: &tauri::AppHandle,
    path: &std::path::Path,
) -> Result<(), ShellError> {
    use tauri_plugin_opener::OpenerExt;
    app.opener()
        .open_path(path.to_string_lossy().to_string(), None::<&str>)
        .map_err(|error| {
            ShellError::new(
                codes::INTERNAL,
                format!(
                    "cannot open {} in the platform editor: {error}",
                    path.display()
                ),
            )
        })
}

/// `settings_import_old` — the one-time, non-destructive import of the old product's data.
#[tauri::command]
pub async fn settings_import_old(state: State<'_, AppState>) -> CommandResult<Value> {
    let _lease = state.supervisor().lease();
    let data_dir = state.data_dir().to_path_buf();
    let legacy = codedon_config::migrate::legacy_dir(&data_dir);
    let outcome =
        codedon_config::migrate::run_migration(&legacy, &data_dir).map_err(ShellError::from)?;
    let snapshot = read_snapshot(&state, None, false).await?;
    Ok(serde_json::json!({
        "migration": outcome,
        "settings": serde_json::to_value(&snapshot).map_err(ShellError::from)?,
    }))
}

/// The engine data directory's `settings.json` path (used by doctor/About).
#[must_use]
pub fn settings_file(state: &AppState) -> PathBuf {
    user_path(state)
}

#[cfg(test)]
mod tests {
    use super::{SettingsRemoveRequest, SettingsSetRequest};

    #[test]
    fn the_request_payloads_serialize_with_the_field_names_the_webview_sends() {
        let set = serde_json::to_value(SettingsSetRequest {
            id: "editor.tabSize".to_string(),
            value: serde_json::json!(4),
            scope: "user".to_string(),
            workspace: None,
            workspace_trusted: false,
            expected_digest: Some("abc".to_string()),
        })
        .expect("json");
        assert_eq!(set["id"], "editor.tabSize");
        assert_eq!(set["workspaceTrusted"], false);
        assert_eq!(set["expectedDigest"], "abc");
        let remove = serde_json::to_value(SettingsRemoveRequest {
            id: "editor.tabSize".to_string(),
            scope: "workspace".to_string(),
            workspace: Some("ws-1".to_string()),
            workspace_trusted: true,
            expected_digest: None,
        })
        .expect("json");
        assert_eq!(remove["scope"], "workspace");
        assert!(
            remove
                .get("expectedDigest")
                .map(serde_json::Value::is_null)
                .unwrap_or(true)
        );
    }
}
