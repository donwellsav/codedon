//! Crash-reporting commands (phase B7): the doctor/About row and the "reviewed" acknowledgement.
//!
//! Nothing here uploads, opens a network connection, or attaches a dump to a receipt. The crash
//! directory is local state the user owns; the commands expose facts and one local write.

use serde::Serialize;
use tauri::{AppHandle, Manager};

use crate::commands::CommandResult;
use crate::crash::{self, CrashRecordView, CrashState, CrashStatus};
use crate::error::{ShellError, codes};
use crate::paths::AppPaths;

/// `crash_status` — the monitor state and the stored crash records, newest first.
#[tauri::command]
pub fn crash_status(app: AppHandle) -> CommandResult<CrashStatus> {
    let crash_state = app.state::<CrashState>();
    let paths = app.state::<AppPaths>();
    let records = crash::list_records(&paths.crashes);
    let unacknowledged = records
        .iter()
        .any(|record| record.captured_at_ms != 0 && !record.acknowledged);
    Ok(CrashStatus {
        monitor: if crash_state.monitor_running() {
            "running".to_string()
        } else {
            "unavailable".to_string()
        },
        unavailable_reason: crash_state.unavailable_reason(),
        crash_dir: paths.crashes.to_string_lossy().into_owned(),
        records,
        unacknowledged,
    })
}

/// A request to acknowledge one record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CrashAcknowledgeRequest {
    /// The record id (directory name) as `crash_status` reported it.
    pub id: String,
}

/// `crash_acknowledge` — mark a record reviewed (writes a local marker file).
#[tauri::command]
pub fn crash_acknowledge(
    app: AppHandle,
    request: CrashAcknowledgeRequest,
) -> CommandResult<CrashRecordView> {
    let paths = app.state::<AppPaths>();
    crash::acknowledge(&paths, &request.id)
        .map_err(|error| ShellError::new(codes::INVALID_ARGUMENT, error.to_string()))?;
    crash::list_records(&paths.crashes)
        .into_iter()
        .find(|record| record.id == request.id)
        .ok_or_else(|| ShellError::new(codes::INVALID_ARGUMENT, "the crash record disappeared"))
}
