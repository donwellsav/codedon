//! The launch smoke: proves a real window, a real webview and a real engine, then exits.
//!
//! The step-6 gate says the app must launch on both OSes and show its connection state (G6-1). A
//! headless assertion is only honest if it observes the *real* app, so this mode:
//!
//! 1. starts the supervisor (spawning the real `codedond` if none is running),
//! 2. waits for the supervisor to report `ready` **and** for the webview to report `app_ready`
//!    (the React root painted, with the CSP-violation counter),
//! 3. writes a JSON report (path from `--smoke-report`, also printed to stdout as `SMOKE {...}`),
//! 4. stops the engine and exits 0 (or 3 on failure).
//!
//! It is not a test stub: it is the same `main` path the user runs, with a bounded lifetime.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Manager};
use tokio::sync::watch;

use crate::commands::app::{AppState, ReadyReport};
use crate::engine::{ConnectionState, EngineHealthSnapshot, EngineStatus};

/// Smoke-mode options parsed from the command line.
#[derive(Debug, Clone, Default)]
pub struct SmokeOptions {
    /// Where to write the JSON report.
    pub report_path: Option<PathBuf>,
    /// How long to wait for the engine and the webview before failing.
    pub timeout: Duration,
}

impl SmokeOptions {
    /// The default timeout: a cold engine start plus a cold webview on a loaded CI machine.
    #[must_use]
    pub fn with_default_timeout(report_path: Option<PathBuf>) -> Self {
        Self {
            report_path,
            timeout: Duration::from_secs(60),
        }
    }
}

/// The evidence the smoke writes. Serialized to disk so a CI job can assert on it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SmokeReport {
    /// True when every check passed.
    pub ok: bool,
    /// The engine state at the moment of the check.
    pub engine_state: String,
    /// The supervisor's health snapshot.
    pub health: Option<EngineHealthSnapshot>,
    /// The webview's ready report (paint, CSP violations, viewport, user agent).
    pub webview: Option<ReadyReport>,
    /// The data directory used.
    pub data_dir: String,
    /// The shell version.
    pub shell_version: String,
    /// The contract version.
    pub contract_version: String,
    /// Milliseconds from process start to the report.
    pub elapsed_ms: u64,
    /// Why the smoke failed, when it did.
    pub failure: Option<String>,
}

/// Spawn the smoke task. It exits the process when it is done.
pub fn spawn(
    app: AppHandle,
    mut status: watch::Receiver<EngineStatus>,
    mut ready: watch::Receiver<Option<ReadyReport>>,
    options: SmokeOptions,
    started: Instant,
) {
    tauri::async_runtime::spawn(async move {
        let deadline = tokio::time::Instant::now() + options.timeout;
        let (last_status, ready_report, ok) = loop {
            let current_status = status.borrow().clone();
            let current_ready = ready.borrow().clone();
            if current_status.state == ConnectionState::Ready && current_ready.is_some() {
                break (current_status, current_ready, true);
            }
            if current_status.state == ConnectionState::Failed
                || tokio::time::Instant::now() >= deadline
            {
                break (current_status, current_ready, false);
            }
            tokio::select! {
                result = status.changed() => {
                    if result.is_err() {
                        break (current_status, current_ready, false);
                    }
                }
                result = ready.changed() => {
                    if result.is_err() {
                        break (current_status, current_ready, false);
                    }
                }
                () = tokio::time::sleep(Duration::from_millis(100)) => {}
            }
        };

        let failure = if ok {
            None
        } else {
            Some(match last_status.state {
                ConnectionState::Failed => last_status
                    .last_error
                    .as_ref()
                    .map(|error| format!("{}: {}", error.code, error.message))
                    .unwrap_or_else(|| "the supervisor gave up".to_string()),
                state => format!(
                    "timed out in state `{}` after {} ms",
                    state.as_str(),
                    options.timeout.as_millis()
                ),
            })
        };

        let state = app.state::<AppState>();
        let report = SmokeReport {
            ok,
            engine_state: last_status.state.as_str().to_string(),
            health: last_status.health.clone(),
            webview: ready_report,
            data_dir: state.data_dir().to_string_lossy().to_string(),
            shell_version: env!("CARGO_PKG_VERSION").to_string(),
            contract_version: codedon_api::CONTRACT_VERSION.to_string(),
            elapsed_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            failure,
        };

        let json = serde_json::to_string_pretty(&report).unwrap_or_else(|_| "{}".to_string());
        println!("SMOKE {json}");
        if let Some(path) = &options.report_path {
            if let Some(parent) = path.parent()
                && let Err(error) = std::fs::create_dir_all(parent)
            {
                eprintln!("codedon: cannot create {}: {error}", parent.display());
            }
            if let Err(error) = std::fs::write(path, format!("{json}\n")) {
                eprintln!("codedon: cannot write {}: {error}", path.display());
            }
        }

        // Stop the engine this run owns before exiting (the supervisor knows whether it spawned it).
        state.supervisor().shutdown().await;
        state.events().cancel_all();
        app.exit(if report.ok { 0 } else { 3 });
    });
}
