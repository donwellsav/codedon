//! Durable terminal transport: daemon startup, the raw-Channel byte path and the terminal commands.
//!
//! ## The byte path (step-9 research §6)
//!
//! ```text
//! codedon-terminald stream frame ──► this module's reader thread
//!     ──► decode (5-byte header, typed metadata, no JSON to the webview)
//!     ──► Coalescer (16–64 KiB target, 4 ms quiet flush, bounded drop-with-gap)
//!     ──► Channel<InvokeResponseBody>::send(InvokeResponseBody::Raw(bytes))
//!     ──► JS onmessage(Uint8Array) ──► term.write(bytes)
//! ```
//!
//! **Only the raw Channel path is used for terminal bytes.** `Channel<Vec<u8>>` would go through
//! Tauri's blanket `IpcResponse for T: Serialize` impl and arrive as a JSON number array — one
//! number per byte, parsed on the UI thread — which is why the compile-time type here is
//! [`tauri::ipc::InvokeResponseBody`] and [`RawByteSink::send_raw`] is the only way output leaves.
//!
//! Structured control events (`exit`, `background`, `gap`) travel on a **separate** JSON channel per
//! pane, never interleaved with bytes.
//!
//! ## Lifecycle rules (§7.9, §7.10)
//!
//! - **Attach before spawn**: a daemon that answers `ping` is used; only silence starts a new one.
//! - **Never kill a live daemon**: a daemon from an older staged build is attached to (protocol
//!   minor negotiation makes that safe) and the new binary is staged for new sessions only.
//! - **The token never reaches the webview**: the control client lives here and every command that
//!   needs the token is Rust-side.
//! - Every fallback prints one line; the [`TerminalBackendStatus`] command reports it.

// The step-9 terminal code predates the workspace clippy `-D warnings` gate; the collapsed-if
// lint is style-only here (the nesting is deliberate for the attach/spawn control flow).
#![allow(clippy::collapsible_if)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{Value, json};
use tauri::ipc::{Channel, InvokeResponseBody};
use tracing::{debug, info, warn};

use codedon_model::TermSessionId;
use codedon_terminal::client::{
    AttachResult, ControlClient, CreateRequest, ListFilter, SessionSummary, SnapshotView,
    StreamClient, TranscriptView, restore_seed, should_forward,
};
use codedon_terminal::coalesce::{Coalescer, GapNotice};
use codedon_terminal::frame::StreamFrame;
use codedon_terminal::runtime::{self, ResolvedDaemon, TerminalPaths, spawn_daemon};
use codedon_terminal::{TerminalError, transcript};

/// The shell's terminal client id prefix. The engine uses its own (`engine-terminal-…`) so a UI
/// reconnect taking over a stream never closes the engine's control connection.
const SHELL_CLIENT_PREFIX: &str = "shell";

/// How often the pump thread polls the coalescer's quiet rule when the stream is idle.
const PUMP_TICK: Duration = Duration::from_millis(2);

/// The printed fallback matrix (§7.9). Kept as data so the diagnostics line and its test agree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalBackendStatus {
    /// `daemon` or `in-process` (this scaffold step only reports the daemon; the in-process PTY
    /// fallback is the recorded step-10 gap — see docs/scaffold-step9-evidence.md).
    pub backend: String,
    /// The one-line diagnostic the UI paints and the tests assert.
    pub line: String,
    /// Why the daemon is not in use, when it is not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unavailable_reason: Option<String>,
    /// The daemon executable path in use (never a token).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub executable: Option<String>,
    /// Where the executable came from: `override`, `staged`, `beside-app`, `path`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub executable_source: Option<String>,
    /// The staged build's SHA-256, when it came from the runtime directory.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub build_sha256: Option<String>,
    /// The daemon pid.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    /// The negotiated protocol generation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub protocol_version: Option<u32>,
    /// The negotiated protocol minor.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub protocol_minor: Option<u32>,
    /// The advertised feature vocabulary (closed set).
    pub features: Vec<String>,
}

impl TerminalBackendStatus {
    /// The daemon backend line for a successful attach-or-spawn.
    #[must_use]
    pub fn daemon(resolved: &ResolvedDaemon, caps: &codedon_terminal::caps::DaemonCaps) -> Self {
        let pid = caps
            .daemon_pid
            .map(|pid| pid.to_string())
            .unwrap_or_else(|| "unknown".into());
        Self {
            backend: "daemon".into(),
            line: format!(
                "terminal backend: daemon (codedon-terminald pid {pid}, {}, protocol {}.{})",
                resolved.source.label(),
                caps.protocol_version,
                caps.minor
            ),
            unavailable_reason: None,
            executable: Some(resolved.path.to_string_lossy().into_owned()),
            executable_source: Some(resolved.source.label().into()),
            build_sha256: resolved.sha256.clone(),
            pid: caps.daemon_pid,
            protocol_version: Some(caps.protocol_version),
            protocol_minor: Some(caps.minor),
            features: caps.features.clone(),
        }
    }

    /// The honest fallback line for `reason`. The in-process PTY is the recorded gap: the line says
    /// the app is running without a durable backend rather than pretending a daemon exists.
    #[must_use]
    pub fn unavailable(reason: impl Into<String>) -> Self {
        let reason = reason.into();
        Self {
            backend: "unavailable".into(),
            line: format!("terminal backend: unavailable ({reason})"),
            unavailable_reason: Some(reason),
            executable: None,
            executable_source: None,
            build_sha256: None,
            pid: None,
            protocol_version: None,
            protocol_minor: None,
            features: Vec::new(),
        }
    }
}

/// The only way bytes leave this module: a raw `InvokeResponseBody` on a per-pane Channel.
///
/// The trait exists so the pump is unit-testable without a webview: the test sink counts and
/// concatenates exactly what the real Channel would deliver.
pub trait RawByteSink: Send + 'static {
    /// Deliver one coalesced chunk. Returns `false` when the sink is gone (pane unmounted).
    fn send_raw(&self, bytes: Vec<u8>) -> bool;
}

impl RawByteSink for Channel<InvokeResponseBody> {
    fn send_raw(&self, bytes: Vec<u8>) -> bool {
        self.send(InvokeResponseBody::Raw(bytes)).is_ok()
    }
}

/// A pane attachment held by the shell.
pub struct PaneAttachment {
    /// The session.
    pub session: TermSessionId,
    /// The incarnation fence id from the attach.
    pub incarnation_id: String,
    /// The snapshot watermark: DATA frames at or below it were already seeded.
    pub watermark: Option<u64>,
    /// The workspace tag (if any).
    pub workspace: Option<String>,
    /// The control connection, used by `write`/`resize`/`detach`/`transcript`.
    pub control: Mutex<ControlClient>,
    /// The stream length in daemon frames (diagnostics).
    pub frames: Arc<AtomicU64>,
    /// The number of DATA frames dropped by the watermark rule.
    pub dropped_replayed: Arc<AtomicU64>,
}

/// The shell's terminal manager: the daemon connection plus the attached panes.
pub struct TerminalManager {
    paths: TerminalPaths,
    status: TerminalBackendStatus,
    /// The daemon this manager resolved at startup (kept for the diagnostics line; the status
    /// snapshot text is built once and the field is part of the backend state).
    #[allow(dead_code)]
    resolved: Option<ResolvedDaemon>,
    control: Option<ControlClient>,
    panes: HashMap<String, Arc<PaneAttachment>>,
    next_client: u64,
}

impl TerminalManager {
    /// Attach to a running daemon or spawn one. Always returns a manager (the daemon may be
    /// unavailable, which the status line explains).
    ///
    /// `staged_binary` is the versioned copy the shell already staged into the mutable runtime
    /// directory (phase B7); it is spawned from there, never from the install directory. When it is
    /// `None` (a development build without a bundled sidecar) the resolver falls back to a build
    /// beside the app or on `PATH`.
    #[must_use]
    pub fn start(
        staged_binary: Option<PathBuf>,
        workspace: Option<String>,
        data_dir: Option<PathBuf>,
    ) -> Self {
        let paths = TerminalPaths::resolve(data_dir.as_deref());
        let beside = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_path_buf));
        let resolved = match staged_binary {
            Some(path) if path.is_file() => Some(ResolvedDaemon {
                sha256: runtime::sha256_file(&path).ok(),
                path,
                source: runtime::DaemonSource::Staged,
            }),
            _ => runtime::resolve_daemon_executable(None, beside.as_deref()),
        };
        let resolved = match resolved {
            Some(resolved) => resolved,
            None => {
                return Self {
                    paths,
                    status: TerminalBackendStatus::unavailable(
                        "no codedon-terminald executable found (nor staged, beside the app, or on PATH)",
                    ),
                    resolved: None,
                    control: None,
                    panes: HashMap::new(),
                    next_client: 1,
                };
            }
        };

        let client_id = format!("{SHELL_CLIENT_PREFIX}-startup");
        match ControlClient::connect(&paths, &client_id) {
            Ok(mut control) => match control.ping() {
                Ok(()) => {
                    let status = TerminalBackendStatus::daemon(&resolved, control.caps());
                    info!(line = %status.line, "terminal.backend");
                    let _ = workspace;
                    Self {
                        paths,
                        status,
                        resolved: Some(resolved),
                        control: Some(control),
                        panes: HashMap::new(),
                        next_client: 1,
                    }
                }
                Err(error) => {
                    // A daemon that answers the socket but not ping is not usable.
                    Self::unavailable(resolved, paths, error.to_string())
                }
            },
            Err(error) => {
                // Attach-before-spawn: only silence starts a daemon.
                if !error.is_daemon_unavailable() {
                    return Self::unavailable(resolved, paths, error.to_string());
                }
                match spawn_daemon(&paths, &resolved.path) {
                    Ok(spawned) => {
                        let deadline = Instant::now() + runtime::SPAWN_READY_TIMEOUT;
                        loop {
                            if let Ok(mut control) = ControlClient::connect(
                                &paths,
                                &format!("{SHELL_CLIENT_PREFIX}-spawn"),
                            ) {
                                if control.ping().is_ok() {
                                    let mut status =
                                        TerminalBackendStatus::daemon(&resolved, control.caps());
                                    status.pid = Some(spawned.pid);
                                    status.line = format!("{} [spawned]", status.line);
                                    info!(line = %status.line, "terminal.backend");
                                    return Self {
                                        paths,
                                        status,
                                        resolved: Some(resolved),
                                        control: Some(control),
                                        panes: HashMap::new(),
                                        next_client: 1,
                                    };
                                }
                            }
                            if Instant::now() >= deadline {
                                return Self::unavailable(
                                    resolved,
                                    paths,
                                    "daemon did not answer ping within 10s".to_string(),
                                );
                            }
                            std::thread::sleep(Duration::from_millis(100));
                        }
                    }
                    Err(error) => {
                        let mut manager = Self::unavailable(resolved, paths, error.to_string());
                        manager.status.line = format!(
                            "terminal backend: unavailable (exited during startup: {error})"
                        );
                        manager
                    }
                }
            }
        }
    }

    fn unavailable(resolved: ResolvedDaemon, paths: TerminalPaths, reason: String) -> Self {
        Self {
            paths,
            status: TerminalBackendStatus::unavailable(reason),
            resolved: Some(resolved),
            control: None,
            panes: HashMap::new(),
            next_client: 1,
        }
    }

    /// The current backend status.
    #[must_use]
    pub fn status(&self) -> &TerminalBackendStatus {
        &self.status
    }

    /// The daemon's data directory (diagnostics; contains the token, never serialize it).
    #[must_use]
    pub fn data_dir(&self) -> &Path {
        &self.paths.data_dir
    }

    /// Ensure there is a control connection, reconnecting once if it was lost.
    fn control(&mut self) -> Result<&mut ControlClient, TerminalError> {
        if self.control.is_none() {
            self.next_client += 1;
            let client_id = format!("{SHELL_CLIENT_PREFIX}-{}", self.next_client);
            let client = ControlClient::connect(&self.paths, &client_id)?;
            self.control = Some(client);
        }
        self.control
            .as_mut()
            .ok_or_else(|| TerminalError::DaemonUnavailable("no terminal daemon connection".into()))
    }

    /// List sessions visible to the shell.
    pub fn list(
        &mut self,
        include_exited: bool,
        workspace: Option<&str>,
    ) -> Result<Vec<SessionSummary>, TerminalError> {
        let control = self.control()?;
        let filter = match workspace {
            Some(workspace) => ListFilter {
                include_exited,
                workspace: Some(workspace.to_string()),
                include_untagged: false,
            },
            None => ListFilter {
                include_exited,
                ..ListFilter::all()
            },
        };
        control.list_sessions(&filter)
    }

    /// Create or attach a session and hold its control connection.
    pub fn create_or_attach(
        &mut self,
        session: TermSessionId,
        geometry: codedon_terminal::layout::Geometry,
        cwd: Option<String>,
        command: Option<String>,
        workspace: Option<String>,
    ) -> Result<(AttachResult, Arc<PaneAttachment>), TerminalError> {
        let client_id = {
            self.next_client += 1;
            format!("{SHELL_CLIENT_PREFIX}-{}", self.next_client)
        };
        let mut control = ControlClient::connect(&self.paths, &client_id)?;
        let mut request = CreateRequest {
            command,
            ..CreateRequest::shell(session.clone(), geometry, cwd)
        };
        if let Some(workspace) = workspace.clone() {
            request = request.with_workspace(workspace)?;
        }
        let attached = control.create_or_attach(&request)?;
        let watermark = attached
            .snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.output_sequence);
        let pane = Arc::new(PaneAttachment {
            session: session.clone(),
            incarnation_id: attached.incarnation_id.clone(),
            watermark,
            workspace,
            control: Mutex::new(control),
            frames: Arc::new(AtomicU64::new(0)),
            dropped_replayed: Arc::new(AtomicU64::new(0)),
        });
        self.panes.insert(session.to_string(), pane.clone());
        Ok((attached, pane))
    }

    /// The pane attachment for a session, if the shell holds one.
    #[must_use]
    pub fn pane(&self, session: &TermSessionId) -> Option<Arc<PaneAttachment>> {
        self.panes.get(session.as_str()).cloned()
    }

    /// Drop the shell's attachment without killing the session (quit / close a pane).
    pub fn detach(&mut self, session: &TermSessionId) -> Result<(), TerminalError> {
        if let Some(pane) = self.panes.remove(session.as_str()) {
            if let Ok(mut control) = pane.control.lock() {
                let _ = control.detach(session);
            }
        }
        Ok(())
    }

    /// Open a stream for a pane and start its pump thread.
    pub fn stream_into(
        &mut self,
        pane: &Arc<PaneAttachment>,
        client_id: &str,
        bytes: impl RawByteSink,
        events: Channel<Value>,
    ) -> Result<(), TerminalError> {
        let mut stream = StreamClient::connect(&self.paths, client_id)?;
        stream.set_session_hint(pane.session.clone());
        let pane = pane.clone();
        let events = events.clone();
        std::thread::Builder::new()
            .name(format!("codedon-term-pump-{}", pane.session))
            .spawn(move || {
                pump_stream(pane, stream, bytes, events);
            })
            .map_err(TerminalError::Io)?;
        Ok(())
    }
}

/// The pump loop: decode → watermark filter → coalesce → raw Channel; control events on their own
/// channel. A gap is reported as a control event (`{type:"gap", droppedBytes}`), never silently.
fn pump_stream(
    pane: Arc<PaneAttachment>,
    mut stream: StreamClient,
    sink: impl RawByteSink,
    events: Channel<Value>,
) {
    let mut coalescer = Coalescer::new();
    let mut sink_alive = true;
    loop {
        match stream.next_frame() {
            Ok(Some(StreamFrame::Data(data))) => {
                pane.frames.fetch_add(1, Ordering::Relaxed);
                if !should_forward(data.sequence, pane.watermark) {
                    pane.dropped_replayed.fetch_add(1, Ordering::Relaxed);
                    continue;
                }
                let now = Instant::now();
                if let Some(chunk) = coalescer.push(&data.bytes, now) {
                    if !sink.send_raw(chunk.bytes) {
                        sink_alive = false;
                    }
                }
                if !flush_ready(&mut coalescer, &sink, &events) {
                    sink_alive = false;
                }
            }
            Ok(Some(StreamFrame::Event(event))) => {
                let name = event["event"].as_str().unwrap_or("unknown");
                debug!(event = name, "terminal.stream_event");
                let _ = events.send(event);
            }
            Ok(None) => break,
            Err(error) => {
                warn!(error = %error, session = %pane.session, "terminal.stream_closed");
                let _ = events.send(json!({
                    "type": "streamClosed",
                    "sessionId": pane.session.as_str(),
                    "message": error.to_string(),
                }));
                break;
            }
        }
        if !sink_alive {
            // The pane unmounted: drop this attachment but keep the session alive.
            let _ = events.send(json!({
                "type": "streamClosed",
                "sessionId": pane.session.as_str(),
                "message": "pane unmounted",
            }));
            break;
        }
        std::thread::sleep(PUMP_TICK);
    }
    if let Some(chunk) = coalescer.drain() {
        let _ = sink.send_raw(chunk.bytes);
    }
}

/// Flush any quiet-rule chunk and report an overflow gap. Returns `false` when the sink is gone.
fn flush_ready(
    coalescer: &mut Coalescer,
    sink: &impl RawByteSink,
    events: &Channel<Value>,
) -> bool {
    while let Some(chunk) = coalescer.poll_quiet(Instant::now()) {
        if !sink.send_raw(chunk.bytes) {
            return false;
        }
    }
    if let Some(gap) = coalescer.enforce_bound(0) {
        emit_gap(events, gap);
    }
    true
}

fn emit_gap(events: &Channel<Value>, gap: GapNotice) {
    let _ = events.send(json!({
        "type": "gap",
        "droppedBytes": gap.dropped_bytes,
        "acceptedBytes": gap.accepted_bytes,
    }));
}
/// Bridge a session transcript into the saveable document.
pub fn transcript_document(view: &TranscriptView) -> (String, String) {
    // UTC stamp without a chrono dependency: seconds since the epoch formatted by hand is not worth
    // it here — the UI supplies the timestamp it shows; the header carries the daemon's ms facts.
    let stamp = format!("{}", view.started_at_ms);
    let document = transcript::render_transcript(view, &stamp);
    (document.file_name, document.text)
}

/// Re-export for the command layer's snapshot seeding.
#[must_use]
pub fn seed(snapshot: &SnapshotView) -> String {
    restore_seed(snapshot)
}

/// The error envelope for the terminal commands: the shell's [`crate::error::ShellError`] plus the
/// typed protocol-minor case so the UI can offer "update the terminal host".
#[must_use]
pub fn terminal_error(error: &TerminalError) -> crate::error::ShellError {
    use crate::error::{ShellError, codes};
    if error.is_unsupported_in_minor() {
        return ShellError::new(codes::INVALID_ARGUMENT, error.to_string());
    }
    if error.is_daemon_unavailable() {
        return ShellError::new(
            crate::terminal::codes::TERMINAL_BACKEND_UNAVAILABLE,
            error.to_string(),
        );
    }
    match error {
        TerminalError::SessionNotFound(_) => ShellError::new(
            crate::terminal::codes::TERMINAL_SESSION_UNKNOWN,
            error.to_string(),
        ),
        TerminalError::AgentPromptBlocked => ShellError::new(
            crate::terminal::codes::TERMINAL_AGENT_PROMPT_BLOCKED,
            error.to_string(),
        ),
        TerminalError::Invalid(_) => ShellError::new(codes::INVALID_ARGUMENT, error.to_string()),
        _ => ShellError::new(codes::INTERNAL, error.to_string()),
    }
}

/// Terminal-specific error codes (added to the shell's closed set).
pub mod codes {
    /// No durable terminal daemon is available.
    pub const TERMINAL_BACKEND_UNAVAILABLE: &str = "terminal_backend_unavailable";
    /// The session id is not known to this daemon.
    pub const TERMINAL_SESSION_UNKNOWN: &str = "terminal_session_unknown";
    /// The agent tool refused to type into a permission/confirmation menu.
    pub const TERMINAL_AGENT_PROMPT_BLOCKED: &str = "agent_prompt_blocked";
}

/// The managed Tauri state.
pub struct TerminalState {
    manager: Mutex<TerminalManager>,
    launch: LaunchOptions,
}

/// The inputs the boot probe used, kept so the diagnostics can offer a one-click retry.
struct LaunchOptions {
    staged_binary: Option<PathBuf>,
    workspace: Option<String>,
    data_dir: Option<PathBuf>,
}

impl TerminalState {
    /// Start the manager for this process.
    #[must_use]
    pub fn start(
        staged_binary: Option<PathBuf>,
        workspace: Option<String>,
        data_dir: Option<PathBuf>,
    ) -> Self {
        Self {
            manager: Mutex::new(TerminalManager::start(
                staged_binary.clone(),
                workspace.clone(),
                data_dir.clone(),
            )),
            launch: LaunchOptions {
                staged_binary,
                workspace,
                data_dir,
            },
        }
    }

    /// Retry the attach-or-spawn probe (the diagnostics' one-click **Start terminal daemon**).
    ///
    /// This never fakes a backend: it runs the same resolver and bounded spawn the boot path runs
    /// (staged binary, beside the app, then `PATH`), replaces the current manager, and returns the
    /// new honest status. If the daemon still cannot start, the exact reason is what the caller sees.
    pub fn restart(&self) -> TerminalBackendStatus {
        let (staged_binary, workspace, data_dir) = (
            self.launch.staged_binary.clone(),
            self.launch.workspace.clone(),
            self.launch.data_dir.clone(),
        );
        let mut manager = self
            .manager
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        *manager = TerminalManager::start(staged_binary, workspace, data_dir);
        manager.status().clone()
    }

    /// Access the manager under its lock.
    pub fn with<T>(&self, f: impl FnOnce(&mut TerminalManager) -> T) -> T {
        let mut manager = self
            .manager
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        f(&mut manager)
    }

    /// The backend status.
    #[must_use]
    pub fn status(&self) -> TerminalBackendStatus {
        self.with(|manager| manager.status().clone())
    }
}

/// Resolve the bundled sidecar path for staging, if this build carries one.
///
/// Tauri's `externalBin` convention names the source `binaries/codedon-terminald-<triple>[.exe]`; the
/// bundled app places it next to the main executable without the triple suffix. Both layouts are
/// checked (development builds run from `target/debug`, packaged builds from the bundle root).
#[must_use]
pub fn bundled_sidecar_candidates() -> Vec<PathBuf> {
    let triple = std::env::var("TARGET").unwrap_or_default();
    let suffix = if cfg!(windows) { ".exe" } else { "" };
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join(format!("binaries/codedon-terminald{triple}{suffix}")));
            candidates.push(dir.join(format!("codedon-terminald{suffix}")));
            if !triple.is_empty() {
                candidates.push(dir.join(format!("codedon-terminald-{triple}{suffix}")));
            }
            candidates.push(
                dir.join("binaries")
                    .join(format!("codedon-terminald{suffix}")),
            );
        }
    }
    candidates
}
