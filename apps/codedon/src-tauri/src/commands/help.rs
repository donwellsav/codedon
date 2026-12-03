//! Help commands — thin proxies to the engine's offline Help catalog (`/v1/help`).
//!
//! Schema revision 25 moved the old `GET /api/help` surface into the engine as two authenticated
//! read-only routes. The webview never opens the embedded docs itself; it asks these commands, so
//! the same catalog serves the Help activity and any future client, and the engine token stays in
//! Rust.

use tauri::State;

use codedon_api::{HelpIndexResponse, HelpTopicResponse};

use crate::commands::CommandResult;
use crate::commands::app::AppState;
use crate::error::ShellError;

/// The longest topic id the route accepts (the engine caps it at 64 too).
const MAX_TOPIC_ID_CHARS: usize = 64;

/// `help_index` — the catalog, optionally filtered by the engine's offline query.
#[tauri::command]
pub async fn help_index(
    state: State<'_, AppState>,
    query: Option<String>,
) -> CommandResult<HelpIndexResponse> {
    let client = state.client().await?;
    let mut pairs = Vec::new();
    if let Some(query) = query.filter(|value| !value.trim().is_empty()) {
        pairs.push(("q".to_string(), query));
    }
    client
        .get_json("/v1/help", &pairs)
        .await
        .map_err(ShellError::from)
}

/// `help_topic` — one topic with its Markdown body.
#[tauri::command]
pub async fn help_topic(
    state: State<'_, AppState>,
    id: String,
) -> CommandResult<HelpTopicResponse> {
    let id = id.trim();
    if id.is_empty()
        || id.chars().count() > MAX_TOPIC_ID_CHARS
        || !id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return Err(ShellError::invalid_argument(
            "id",
            "a help topic id is a short lowercase slug (for example `keyboard`)",
        ));
    }
    let client = state.client().await?;
    client
        .get_json(&format!("/v1/help/{id}"), &[])
        .await
        .map_err(ShellError::from)
}
