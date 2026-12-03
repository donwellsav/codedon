//! Debug-adapter install commands (`docs/gaps-adapter-install.md`).
//!
//! Four extra shell-local commands, not engine proxies: the shell owns the download (the engine has
//! no HTTP client), the digest pin and the atomic install, so the status/install/remove/job surface
//! lives here. The webview never sees a URL it can fetch itself, a temporary path, or the artifact
//! bytes — only pinned facts and a job log.
//!
//! Every command takes `DapInstallState` and nothing else except its typed request; the list/install/
//! remove calls run their filesystem/Python probes on a blocking thread (`spawn_blocking`) so a slow
//! PATH or disk never blocks the async runtime that serves the engine client.

use tauri::{AppHandle, Manager, State};

use crate::commands::CommandResult;
use crate::dap_adapters::{
    DapAdapterInstallRequest, DapAdapterListView, DapAdapterRemoveRequest,
    DapAdapterRemoveResponse, DapInstallJobView, DapInstallState,
};
use crate::error::{ShellError, codes};

/// `dap_adapter_list` — the committed manifest's rows with the install state.
#[tauri::command]
pub async fn dap_adapter_list(
    state: State<'_, DapInstallState>,
) -> CommandResult<DapAdapterListView> {
    let state = state.inner().clone();
    tokio::task::spawn_blocking(move || state.list())
        .await
        .map_err(|error| {
            ShellError::new(codes::INTERNAL, format!("adapter status failed: {error}"))
        })
}

/// `dap_adapter_install` — validated, consented, then a durable job.
///
/// The command itself never downloads: it checks the consent flag, the row's eligibility and the
/// concurrent-install guard, records a `queued` job and returns it. The installer task updates the
/// job (and emits `dap:adapter-install`) while `dap_adapter_job` polls it.
#[tauri::command]
pub async fn dap_adapter_install(
    app: AppHandle,
    request: DapAdapterInstallRequest,
) -> CommandResult<DapInstallJobView> {
    if !request.consent {
        return Err(ShellError::new(
            "dap_adapter_consent_required",
            "installing a debug adapter downloads and extracts a vendor artifact: re-send the install \
             with `consent: true` after showing its URL, size, SHA-256 and licence",
        ));
    }
    let state = app.state::<DapInstallState>().inner().clone();
    let handle = app.clone();
    let adapter = request.adapter.clone();
    tokio::task::spawn_blocking(move || state.start_install(&adapter, &handle))
        .await
        .map_err(|error| {
            ShellError::new(codes::INTERNAL, format!("adapter install failed: {error}"))
        })?
}

/// `dap_adapter_job` — one install job's current state (the progress/log poll).
#[tauri::command]
pub async fn dap_adapter_job(
    state: State<'_, DapInstallState>,
    id: String,
) -> CommandResult<DapInstallJobView> {
    let state = state.inner().clone();
    tokio::task::spawn_blocking(move || state.job(&id))
        .await
        .map_err(|error| {
            ShellError::new(codes::INTERNAL, format!("adapter job read failed: {error}"))
        })?
}

/// `dap_adapter_cancel` — cancel a job that has not started installing (a running atomic install is
/// a typed refusal, not a fake cancel).
#[tauri::command]
pub async fn dap_adapter_cancel(
    state: State<'_, DapInstallState>,
    id: String,
) -> CommandResult<DapInstallJobView> {
    let state = state.inner().clone();
    tokio::task::spawn_blocking(move || state.cancel(&id))
        .await
        .map_err(|error| {
            ShellError::new(codes::INTERNAL, format!("adapter cancel failed: {error}"))
        })?
}

/// `dap_adapter_remove` — delete every installed version of one adapter.
#[tauri::command]
pub async fn dap_adapter_remove(
    state: State<'_, DapInstallState>,
    request: DapAdapterRemoveRequest,
) -> CommandResult<DapAdapterRemoveResponse> {
    let state = state.inner().clone();
    let adapter = request.adapter.clone();
    tokio::task::spawn_blocking(move || state.remove(&adapter))
        .await
        .map_err(|error| {
            ShellError::new(codes::INTERNAL, format!("adapter remove failed: {error}"))
        })?
}
