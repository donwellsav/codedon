//! Durable attention commands (schema revision 37): thin proxies to `/v1/attention`.

use tauri::State;

use codedon_api::{AttentionDismissRequest, AttentionDismissResponse, AttentionResponse};

use crate::commands::CommandResult;
use crate::commands::app::AppState;
use crate::error::ShellError;

/// `attention_list` — the engine-owned durable list.
#[tauri::command]
pub async fn attention_list(state: State<'_, AppState>) -> CommandResult<AttentionResponse> {
    let client = state.client().await?;
    client
        .get_json("/v1/attention", &[])
        .await
        .map_err(ShellError::from)
}

/// `attention_dismiss` — persist a job/check dismissal (agent approvals are refused engine-side).
#[tauri::command]
pub async fn attention_dismiss(
    state: State<'_, AppState>,
    id: String,
) -> CommandResult<AttentionDismissResponse> {
    let client = state.client().await?;
    client
        .post_json(
            "/v1/attention/dismiss",
            &AttentionDismissRequest { id: id.clone() },
        )
        .await
        .map_err(ShellError::from)
}
