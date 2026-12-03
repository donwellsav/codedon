//! Keymap commands (phase B6): the shell is the only writer of `keymap.json`.
//!
//! The TS layer records a chord event into a canonical chord string; this module validates it
//! through `codedon-config` (reserved chords, unknown keys, conflicts), writes the file atomically
//! and returns the new resolved snapshot. The native menu is rebuilt from that snapshot so a rebind
//! is visible in the menu (research §5.7).
//!
//! The snapshot is the *only* thing the webview sees; it never parses `keymap.json`.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::State;

use codedon_config::KEYMAP_FILE;
use codedon_config::keymap::{self, KeymapSnapshot};

use crate::commands::CommandResult;
use crate::commands::app::AppState;
use crate::error::{ShellError, codes};

/// `<data>/keymap.json`.
fn keymap_file(state: &AppState) -> PathBuf {
    state.data_dir().join(KEYMAP_FILE)
}

/// Read the user keymap text from a data directory (a missing/empty file means "only defaults").
pub fn snapshot_for_data_dir(data_dir: &std::path::Path) -> Result<KeymapSnapshot, ShellError> {
    let path = data_dir.join(KEYMAP_FILE);
    let text = match std::fs::read(&path) {
        Ok(bytes) => Some(String::from_utf8(bytes).map_err(|_| {
            ShellError::new("keymap_must_be_utf8", "keymap.json is not valid UTF-8")
        })?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            return Err(ShellError::new(
                codes::INTERNAL,
                format!("cannot read keymap.json: {error}"),
            ));
        }
    };
    let resolved = keymap::resolve(text.as_deref(), codedon_config::Platform::current())?;
    let digest = if path.exists() {
        codedon_config::write::digest_of_file(&path).map_err(ShellError::from)?
    } else {
        None
    };
    Ok(keymap::with_user_source(
        resolved,
        Some(path.to_string_lossy().to_string()),
        digest,
        text.is_some(),
    ))
}

/// Read the user keymap text (a missing or empty file means "only defaults").
fn read_text(state: &AppState) -> Result<Option<String>, ShellError> {
    let path = keymap_file(state);
    match std::fs::read(&path) {
        Ok(bytes) => {
            let text = String::from_utf8(bytes).map_err(|_| {
                ShellError::new("keymap_must_be_utf8", "keymap.json is not valid UTF-8")
            })?;
            Ok(Some(text))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(ShellError::new(
            codes::INTERNAL,
            format!("cannot read keymap.json: {error}"),
        )),
    }
}

/// Resolve the live snapshot for the current data directory.
fn snapshot(state: &AppState) -> Result<KeymapSnapshot, ShellError> {
    snapshot_for_data_dir(state.data_dir())
}

fn snapshot_value(snapshot: &KeymapSnapshot) -> Result<Value, ShellError> {
    serde_json::to_value(snapshot).map_err(|error| {
        ShellError::new(
            codes::INTERNAL,
            format!("cannot serialize the keymap: {error}"),
        )
    })
}

/// `keymap_get` — the resolved snapshot.
#[tauri::command]
pub fn keymap_get(state: State<'_, AppState>) -> CommandResult<Value> {
    snapshot_value(&snapshot(&state)?)
}

/// `keymap_set_binding` — bind one command to one chord sequence in one context.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct KeymapSetBindingRequest {
    /// The command id (`command.palette`).
    pub command: String,
    /// The canonical chord sequence (`Mod+Shift+K`).
    pub sequence: String,
    /// The context (`global`, `editor`, …).
    pub context: String,
    /// The digest the caller last read.
    #[serde(default)]
    #[ts(optional)]
    pub expected_digest: Option<String>,
}

fn default_groups(document: &Value) -> Vec<Value> {
    document
        .get("groups")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn as_document(text: Option<&str>) -> Result<Value, ShellError> {
    match text {
        None => Ok(serde_json::json!({"groups": []})),
        Some(text) if text.trim().is_empty() => Ok(serde_json::json!({"groups": []})),
        Some(text) => codedon_config::parse_jsonc_value(text).map_err(ShellError::from),
    }
}

fn render_document(document: &Value) -> String {
    format!(
        "// Your key overrides. Groups are evaluated in order; a later group wins at the same\n// context. Chords use Mod (Ctrl on Windows, Cmd on macOS) or an explicit Ctrl/Alt/Shift/Meta.\n{}\n",
        serde_json::to_string_pretty(document).unwrap_or_else(|_| "{\"groups\":[]}".to_string())
    )
}

/// `keymap_set_binding` — validated, conflict-checked, atomic.
#[tauri::command]
pub fn keymap_set_binding(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    request: KeymapSetBindingRequest,
) -> CommandResult<Value> {
    let _lease = state.supervisor().lease();
    if !codedon_config::CommandId::ALL
        .iter()
        .any(|command| command.as_str() == request.command)
    {
        return Err(ShellError::new(
            codes::INVALID_ARGUMENT,
            format!("`{}` is not a known command id", request.command),
        ));
    }
    let text = read_text(&state)?;
    let mut document = as_document(text.as_deref())?;
    let groups = default_groups(&document);
    let mut groups: Vec<Value> = groups;
    let mut found = false;
    for group in &mut groups {
        if group.get("context").and_then(Value::as_str) == Some(request.context.as_str()) {
            found = true;
            if let Some(bindings) = group.get_mut("bindings").and_then(Value::as_object_mut) {
                // Remove a previous binding of the same command so the editor is a real rebind.
                let stale: Vec<String> = bindings
                    .iter()
                    .filter(|(_, value)| value.as_str() == Some(request.command.as_str()))
                    .map(|(key, _)| key.clone())
                    .collect();
                for key in stale {
                    bindings.remove(&key);
                }
                bindings.insert(
                    request.sequence.clone(),
                    Value::String(request.command.clone()),
                );
            }
        }
    }
    if !found {
        let mut bindings = serde_json::Map::new();
        bindings.insert(
            request.sequence.clone(),
            Value::String(request.command.clone()),
        );
        groups.push(serde_json::json!({
            "context": request.context,
            "bindings": Value::Object(bindings),
        }));
    }
    document["groups"] = Value::Array(groups);
    let new_text = render_document(&document);
    codedon_config::write::write_keymap(
        &keymap_file(&state),
        &new_text,
        request.expected_digest.as_deref(),
    )
    .map_err(ShellError::from)?;
    let resolved = snapshot(&state)?;
    // Rebuild the native menu so the new chord is visible there too (one keypress, one command).
    crate::menu::install(&app, &resolved).map_err(|error| {
        ShellError::new(
            codes::INTERNAL,
            format!("the keymap was written but the menu could not be rebuilt: {error}"),
        )
    })?;
    snapshot_value(&resolved)
}

/// `keymap_remove_binding` — remove every user binding of one command.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct KeymapRemoveBindingRequest {
    /// The command id to unbind.
    pub command: String,
    /// The digest the caller last read.
    #[serde(default)]
    #[ts(optional)]
    pub expected_digest: Option<String>,
}

/// `keymap_remove_binding`.
#[tauri::command]
pub fn keymap_remove_binding(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    request: KeymapRemoveBindingRequest,
) -> CommandResult<Value> {
    let _lease = state.supervisor().lease();
    let text = read_text(&state)?;
    let mut document = as_document(text.as_deref())?;
    let groups: Vec<Value> = default_groups(&document);
    let groups: Vec<Value> = groups
        .into_iter()
        .map(|mut group| {
            if let Some(bindings) = group.get_mut("bindings").and_then(Value::as_object_mut) {
                bindings.retain(|_, value| value.as_str() != Some(request.command.as_str()));
            }
            group
        })
        .collect();
    document["groups"] = Value::Array(groups);
    let new_text = render_document(&document);
    codedon_config::write::write_keymap(
        &keymap_file(&state),
        &new_text,
        request.expected_digest.as_deref(),
    )
    .map_err(ShellError::from)?;
    let resolved = snapshot(&state)?;
    crate::menu::install(&app, &resolved).map_err(|error| {
        ShellError::new(
            codes::INTERNAL,
            format!("the keymap was written but the menu could not be rebuilt: {error}"),
        )
    })?;
    snapshot_value(&resolved)
}

/// `keymap_reset` — remove every user binding.
#[tauri::command]
pub fn keymap_reset(state: State<'_, AppState>, app: tauri::AppHandle) -> CommandResult<Value> {
    let _lease = state.supervisor().lease();
    let path = keymap_file(&state);
    let expected = codedon_config::write::digest_of_file(&path).map_err(ShellError::from)?;
    codedon_config::write::write_keymap(
        &path,
        &codedon_config::keymap::keymap_starter(),
        expected.as_deref(),
    )
    .map_err(ShellError::from)?;
    let resolved = snapshot(&state)?;
    crate::menu::install(&app, &resolved).map_err(|error| {
        ShellError::new(
            codes::INTERNAL,
            format!("the keymap was written but the menu could not be rebuilt: {error}"),
        )
    })?;
    snapshot_value(&resolved)
}

/// `keymap_inspect` — "which command runs here?" for a recorded chord.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct KeymapInspectRequest {
    /// The canonical chord sequence.
    pub sequence: String,
    /// The active context stack, deepest last (`["global", "editor"]`).
    #[serde(default)]
    pub contexts: Vec<String>,
}

/// `keymap_inspect`.
#[tauri::command]
pub fn keymap_inspect(
    state: State<'_, AppState>,
    request: KeymapInspectRequest,
) -> CommandResult<Value> {
    let resolved = snapshot(&state)?;
    let mut stack = Vec::new();
    for context in &request.contexts {
        if let Some(context) = codedon_config::Context::parse(context) {
            stack.push(context);
        }
    }
    let inspection = keymap::inspect(&resolved, &request.sequence, &stack)?;
    serde_json::to_value(&inspection)
        .map_err(|error| ShellError::new(codes::INTERNAL, format!("cannot serialize: {error}")))
}

/// `keymap_open_file` — reveal `keymap.json` in the platform's editor.
#[tauri::command]
pub fn keymap_open_file(state: State<'_, AppState>, app: tauri::AppHandle) -> CommandResult<Value> {
    let path = keymap_file(&state);
    codedon_config::write::ensure_keymap(&path).map_err(ShellError::from)?;
    crate::commands::settings::open_in_editor(&app, &path)?;
    Ok(serde_json::json!({"path": path.to_string_lossy()}))
}

/// `keymap_import_old` — import the previous codedon keymap with a backup, once.
#[tauri::command]
pub fn keymap_import_old(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
) -> CommandResult<Value> {
    let _lease = state.supervisor().lease();
    let data_dir = state.data_dir().to_path_buf();
    let legacy = codedon_config::migrate::legacy_dir(&data_dir);
    let plan = codedon_config::migrate::read_legacy(&legacy);
    let path = keymap_file(&state);
    let Some(keymap_text) = plan.keymap_text else {
        return Ok(serde_json::json!({
            "imported": false,
            "reason": "no previous codedon keymap was found",
            "warnings": plan.warnings,
        }));
    };
    let backup_dir = data_dir.join("migration").join("pre-b6");
    let backup = codedon_config::write::backup_file(&legacy.join("keymap.json"), &backup_dir)
        .map_err(ShellError::from)?;
    let expected = codedon_config::write::digest_of_file(&path).map_err(ShellError::from)?;
    codedon_config::write::write_keymap(&path, &keymap_text, expected.as_deref())
        .map_err(ShellError::from)?;
    let resolved = snapshot(&state)?;
    let _ = crate::menu::install(&app, &resolved);
    Ok(serde_json::json!({
        "imported": true,
        "backup": backup.map(|path| path.to_string_lossy().to_string()),
        "warnings": plan.warnings,
        "keymap": snapshot_value(&resolved)?,
    }))
}
