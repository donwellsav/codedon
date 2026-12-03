//! Engine commands: the supervisor's observable surface.

use tauri::State;

use crate::commands::CommandResult;
use crate::commands::app::AppState;
use crate::engine::{EngineError, EngineStatus};
use crate::error::ShellError;

/// `engine_status` — the connection state machine (`connecting | ready | restarting | failed`),
/// the engine health snapshot and the diagnostics facts.
#[tauri::command]
pub async fn engine_status(state: State<'_, AppState>) -> CommandResult<EngineStatus> {
    Ok(state.supervisor().status())
}

/// `engine_health` — one live `GET /v1/health` probe.
///
/// This is a *fresh* probe, not the supervisor's cached snapshot: the palette's "engine health"
/// action and the diagnostics dialog use it to prove the engine answers right now.
#[tauri::command]
pub async fn engine_health(
    state: State<'_, AppState>,
) -> CommandResult<codedon_api::HealthResponse> {
    let record = crate::engine::record::read(state.data_dir()).map_err(ShellError::from)?;
    let token = crate::engine::EngineToken::load(&record.token_path()).map_err(ShellError::from)?;
    let client =
        crate::engine::EngineClient::from_record(&record, token).map_err(ShellError::from)?;
    client
        .health()
        .await
        .map_err(ShellError::from)
        .and_then(|health| {
            // The shell refuses to drive a different contract major (architecture §2.3).
            if health.contract.version != codedon_api::CONTRACT_VERSION {
                Err(ShellError::from(EngineError::ContractMismatch {
                    engine: health.contract.version.clone(),
                    shell: codedon_api::CONTRACT_VERSION.to_string(),
                }))
            } else {
                Ok(health)
            }
        })
}

/// `engine_restart` — stop the engine and reconnect. Refused while the idle gate is closed.
#[tauri::command]
pub async fn engine_restart(state: State<'_, AppState>) -> CommandResult<EngineStatus> {
    state.supervisor().restart().await
}

/// `engine_info` — one live `GET /v1/engine` probe (schema revision 25).
///
/// The About/doctor surface shows the engine's build facts, data directory, process facts and the
/// limits the engine actually enforces. This is a fresh probe, not a cached snapshot; the engine
/// token stays in Rust like every other command.
#[tauri::command]
pub async fn engine_info(
    state: State<'_, AppState>,
) -> CommandResult<codedon_api::EngineDetailResponse> {
    let record = crate::engine::record::read(state.data_dir()).map_err(ShellError::from)?;
    let token = crate::engine::EngineToken::load(&record.token_path()).map_err(ShellError::from)?;
    let client =
        crate::engine::EngineClient::from_record(&record, token).map_err(ShellError::from)?;
    client
        .get_json::<codedon_api::EngineDetailResponse>("/v1/engine", &[])
        .await
        .map_err(ShellError::from)
}
