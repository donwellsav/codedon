//! App-level commands: identity/diagnostics and the webview-ready handshake.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use tauri::{Manager, State};
use tokio::sync::{Mutex as AsyncMutex, watch};

use crate::commands::CommandResult;
use crate::engine::{EngineClient, EngineToken, SupervisorHandle};
use crate::error::{ShellError, codes};

use super::events::EventHub;

/// Identity and paths the UI shows in the About/diagnostics surfaces.
///
/// Nothing here is a secret: the data directory path is needed to show "where your work lives",
/// and the token file is **not** included (only its directory, which the user already knows).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AppInfo {
    /// The shell's own version.
    pub version: String,
    /// The contract this shell implements.
    pub contract_version: String,
    /// The contract schema revision.
    pub schema_revision: u32,
    /// `windows` or `macos`.
    pub platform: String,
    /// The CPU architecture.
    pub arch: String,
    /// The resolved data directory.
    pub data_dir: String,
    /// The engine discovery-record path.
    pub record_path: String,
    /// The engine binary the supervisor will use (discovered lazily; `null` until first spawn).
    pub engine_binary: Option<String>,
    /// The bundle identifier (used by deep links and the single-instance lock).
    pub identifier: String,
    /// The git commit the shell was built from (`unknown` in a source-less/packaged build).
    pub commit: String,
}

/// The build commit: a runtime override (tests/tools) wins, then the build script's stamp, then
/// the honest `unknown` (a packaged build without git).
#[must_use]
pub fn build_commit(runtime: Option<String>) -> String {
    runtime
        .filter(|value| !value.trim().is_empty() && value != "unknown")
        .or_else(|| option_env!("CODEDON_BUILD_COMMIT").map(str::to_string))
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "unknown".to_string())
}

/// What the webview reports once it has mounted: the launch smoke's proof that a real page rendered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ReadyReport {
    /// True when the React root painted (the bootstrap sets it after `createRoot().render`).
    pub rendered: bool,
    /// The number of `securitypolicyviolation` events observed since boot. The packaged-build CSP
    /// gate is "zero" (research §5.6 / G6-7).
    #[ts(type = "number")]
    pub csp_violations: u64,
    /// Milliseconds from document start to the first paint of the shell.
    #[ts(type = "number")]
    pub render_ms: u64,
    /// The connection state the shell displayed when it became ready (never invented: read from
    /// the supervisor's `engine_status`).
    pub engine_state: String,
    /// The resolved theme (`dark` is the only one in step 6).
    pub theme: String,
    /// The webview viewport at ready time (the window may still be hidden).
    pub viewport_width: u32,
    /// The webview viewport height.
    pub viewport_height: u32,
    /// The user agent the webview reported (WebView2 vs WKWebView parity evidence).
    pub user_agent: String,
}

/// Everything the commands need: the supervisor, the engine client cache, the event hub and the
/// ready handshake.
pub struct AppState {
    supervisor: SupervisorHandle,
    client: AsyncMutex<Option<CachedClient>>,
    events: EventHub,
    app_info: AppInfo,
    ready: watch::Sender<Option<ReadyReport>>,
    ready_rx: watch::Receiver<Option<ReadyReport>>,
    data_dir: PathBuf,
    subscriptions: Arc<AtomicU64>,
}

struct CachedClient {
    port: u16,
    started_at: String,
    client: EngineClient,
}

impl AppState {
    /// Build the state for a started supervisor.
    #[must_use]
    pub fn new(supervisor: SupervisorHandle, engine_binary: Option<PathBuf>) -> Self {
        let data_dir = supervisor.data_dir().to_path_buf();
        let (ready, ready_rx) = watch::channel(None);
        let app_info = AppInfo {
            version: env!("CARGO_PKG_VERSION").to_string(),
            contract_version: codedon_api::CONTRACT_VERSION.to_string(),
            schema_revision: codedon_api::SCHEMA_REVISION,
            platform: std::env::consts::OS.to_string(),
            arch: std::env::consts::ARCH.to_string(),
            data_dir: data_dir.to_string_lossy().to_string(),
            record_path: crate::engine::EngineRecord::path(&data_dir)
                .to_string_lossy()
                .to_string(),
            engine_binary: engine_binary.map(|path| path.to_string_lossy().to_string()),
            identifier: "dev.codedon.desktop".to_string(),
            commit: build_commit(std::env::var("CODEDON_BUILD_COMMIT").ok()),
        };
        Self {
            supervisor,
            client: AsyncMutex::new(None),
            events: EventHub::new(),
            app_info,
            ready,
            ready_rx,
            data_dir,
            subscriptions: Arc::new(AtomicU64::new(1)),
        }
    }

    /// The supervisor handle.
    #[must_use]
    pub fn supervisor(&self) -> &SupervisorHandle {
        &self.supervisor
    }

    /// The event hub (used when the app shuts down).
    #[must_use]
    pub fn events(&self) -> &EventHub {
        &self.events
    }

    /// The data directory.
    #[must_use]
    pub fn data_dir(&self) -> &std::path::Path {
        &self.data_dir
    }

    /// A receiver for the webview-ready report (the launch smoke waits on it).
    #[must_use]
    pub fn ready(&self) -> watch::Receiver<Option<ReadyReport>> {
        self.ready_rx.clone()
    }

    /// The app info.
    #[must_use]
    pub fn app_info(&self) -> &AppInfo {
        &self.app_info
    }

    /// The next subscription id.
    #[must_use]
    pub fn next_subscription_id(&self) -> u64 {
        self.subscriptions.fetch_add(1, Ordering::Relaxed)
    }

    /// An engine client, reusing the cached one while the discovery record is unchanged.
    ///
    /// A new engine run writes a new record (new port, new token, new `started_at`); comparing those
    /// two fields is enough to know the cache is stale, and it avoids re-reading the token file on
    /// every keystroke-adjacent call.
    pub async fn client(&self) -> CommandResult<EngineClient> {
        self.require_ready()?;
        let record = crate::engine::record::read(&self.data_dir).map_err(ShellError::from)?;
        let mut cached = self.client.lock().await;
        if let Some(cached) = cached.as_ref()
            && cached.port == record.port
            && cached.started_at == record.started_at
        {
            return Ok(cached.client.clone());
        }
        let token = EngineToken::load(&record.token_path()).map_err(ShellError::from)?;
        let client = EngineClient::from_record(&record, token).map_err(ShellError::from)?;
        *cached = Some(CachedClient {
            port: record.port,
            started_at: record.started_at.clone(),
            client: client.clone(),
        });
        Ok(client)
    }

    /// Refuse engine commands until the supervisor reports `ready`, with a typed retryable error.
    fn require_ready(&self) -> CommandResult<()> {
        let status = self.supervisor.status();
        if status.is_ready() {
            return Ok(());
        }
        Err(ShellError::new(
            codes::ENGINE_NOT_READY,
            format!(
                "the engine is {}; engine commands are unavailable until it is ready",
                status.state.as_str()
            ),
        )
        .retryable()
        .with_details(
            serde_json::json!({ "state": status.state.as_str(), "attempt": status.attempt }),
        ))
    }
}

/// `app_info` — identity, versions, resolved paths.
#[tauri::command]
pub async fn app_info(state: State<'_, AppState>) -> CommandResult<AppInfo> {
    Ok(state.app_info().clone())
}

/// `app_ready` — the webview mounted. Shows the window and records the launch-smoke proof.
#[tauri::command]
pub async fn app_ready(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    report: ReadyReport,
) -> CommandResult<()> {
    // The window is created hidden (no white flash, no visible WKWebView first-frame stall —
    // research §3.6 / R6-3). Showing it here is the only place that decides "the UI is real".
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.set_focus();
    }
    let _ = state.ready.send(Some(report));
    Ok(())
}

/// `app_exit` — the user confirmed a guarded quit. Stops the engine cleanly and exits the process.
///
/// The webview calls this only after the close guard has saved or explicitly discarded dirty
/// buffers. Window close is intercepted in the webview (`onCloseRequested`) and can never bypass
/// this path.
#[tauri::command]
pub async fn app_exit(app: tauri::AppHandle, state: State<'_, AppState>) -> CommandResult<()> {
    state.supervisor().shutdown().await;
    app.exit(0);
    Ok(())
}

/// Test-support accessor: a `Mutex`-free view of the event hub for the smoke path.
#[must_use]
pub fn event_hub(state: &AppState) -> &EventHub {
    state.events()
}

/// `dialog_pick_folder` — the native folder chooser (`IFileDialog` / `NSOpenPanel`), Rust side.
///
/// The webview asks for a *capability* ("choose a folder") and receives a path string; it does not
/// hold a dialog handle (research §3.5). The engine re-validates the path when the workspace is
/// created, so this result is never trusted for anything but user intent.
#[tauri::command]
pub async fn dialog_pick_folder(app: tauri::AppHandle) -> CommandResult<Option<String>> {
    use tauri_plugin_dialog::DialogExt;

    let (sender, receiver) = tokio::sync::oneshot::channel();
    app.dialog().file().pick_folder(move |folder| {
        let _ = sender.send(folder);
    });
    let chosen = receiver
        .await
        .map_err(|_| ShellError::internal("the folder dialog ended without a result"))?;
    Ok(chosen
        .and_then(|file_path| file_path.into_path().ok())
        .map(|path| path.to_string_lossy().to_string()))
}

/// The text to place on the clipboard.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ClipboardTextRequest {
    /// The text (the diagnostics dialog's "Copy diagnostics" uses it).
    pub text: String,
}

/// `clipboard_write_text` — write text to the native clipboard from Rust.
#[tauri::command]
pub async fn clipboard_write_text(
    app: tauri::AppHandle,
    request: ClipboardTextRequest,
) -> CommandResult<()> {
    use tauri_plugin_clipboard_manager::ClipboardExt;

    app.clipboard()
        .write_text(request.text)
        .map_err(|error| ShellError::internal(format!("cannot write the clipboard: {error}")))
}

/// A notification to show natively (Windows toast / `UNUserNotificationCenter`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct NotificationRequest {
    /// The title line.
    pub title: String,
    /// The body line.
    pub body: String,
}

/// `notification_show` — show a native notification. Returns `false` when the OS refuses (the UI
/// surfaces "notifications are off" as a *state*, not an error — research §3.5).
#[tauri::command]
pub async fn notification_show(
    app: tauri::AppHandle,
    request: NotificationRequest,
) -> CommandResult<bool> {
    Ok(show_notification(&app, &request))
}

/// The notification show path itself, factored out of the command so the operator notification gate
/// (`tests/notifications.rs`) drives the **same** plugin call with a real `AppHandle`.
///
/// On Windows the plugin (notify-rust / `tauri-winrt-notification`) queues the toast on a background
/// task, so `true` means "the notification platform accepted the request"; it does not prove the OS
/// rendered it. That distinction is recorded in `docs/gaps-terminal-fallback.md` — the operator gate
/// and the real toast photograph remain separate.
pub fn show_notification<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    request: &NotificationRequest,
) -> bool {
    use tauri_plugin_notification::NotificationExt;

    match app
        .notification()
        .builder()
        .title(request.title.clone())
        .body(request.body.clone())
        .show()
    {
        Ok(()) => true,
        Err(error) => {
            tracing::info!(error = %error, "notification.refused");
            false
        }
    }
}
