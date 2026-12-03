//! Durable terminal transport: daemon startup, the raw-Channel byte path, the in-process PTY
//! fallback and the terminal commands.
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
//! The in-process fallback feeds the **same** pump shape from the vendored PTY session's decoded
//! output; the webview sees one byte contract either way.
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
//! - **In-process fallback for new sessions only**: when no daemon can be resolved (or a daemon dies
//!   before a *new* session is created) the shell opens a real PTY in its own process. Live daemon
//!   sessions and their panes are untouched; the diagnostics line says `in-process` and that the
//!   sessions are not durable. See [`in_process`] for exactly what is and is not claimed.
//! - **The token never reaches the webview**: the control client lives here and every command that
//!   needs the token is Rust-side.

// The step-9 terminal code predates the workspace clippy `-D warnings` gate; the collapsed-if
// lint is style-only here (the nesting is deliberate for the attach/spawn control flow).
#![allow(clippy::collapsible_if)]

mod in_process;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Receiver;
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
use codedon_terminal::layout::Geometry;
use codedon_terminal::runtime::{self, ResolvedDaemon, TerminalPaths, spawn_daemon};
use codedon_terminal::tools::{WaitFor, WaitResult};
use codedon_terminal::{TerminalError, transcript};

use self::in_process::{InProcessEvent, InProcessSession, SESSION_LIMIT};

/// The shell's terminal client id prefix. The engine uses its own (`engine-terminal-…`) so a UI
/// reconnect taking over a stream never closes the engine's control connection.
const SHELL_CLIENT_PREFIX: &str = "shell";

/// How often the pump thread polls the coalescer's quiet rule when the stream is idle.
const PUMP_TICK: Duration = Duration::from_millis(2);

/// The producer label the daemon transcript header carries.
const DAEMON_PRODUCER: &str = "codedon-terminald";
/// The producer label the in-process fallback transcript header carries (never the daemon's name).
const FALLBACK_PRODUCER: &str = "the in-process PTY fallback";

/// The printed fallback matrix (§7.9). Kept as data so the diagnostics line and its test agree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalBackendStatus {
    /// `daemon`, `in-process` (the real-PTY fallback) or `unavailable`.
    pub backend: String,
    /// The one-line diagnostic the UI paints and the tests assert.
    pub line: String,
    /// Why the daemon is not in use, when a daemon was expected but could not be reached.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unavailable_reason: Option<String>,
    /// Why the fallback was entered (`backend: in-process`), when it was.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fallback_reason: Option<String>,
    /// How many sessions the in-process fallback currently holds (not durable).
    pub in_process_sessions: usize,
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
            fallback_reason: None,
            in_process_sessions: 0,
            executable: Some(resolved.path.to_string_lossy().into_owned()),
            executable_source: Some(resolved.source.label().into()),
            build_sha256: resolved.sha256.clone(),
            pid: caps.daemon_pid,
            protocol_version: Some(caps.protocol_version),
            protocol_minor: Some(caps.minor),
            features: caps.features.clone(),
        }
    }

    /// The honest fallback line for an unavailable daemon: the shell opens a real PTY in its own
    /// process. The wording names the missing durability; it never pretends a daemon exists.
    #[must_use]
    pub fn in_process(reason: impl Into<String>) -> Self {
        let reason = reason.into();
        Self {
            backend: in_process::BACKEND.into(),
            line: format!(
                "terminal backend: in-process fallback ({reason}); a real PTY in the shell process, \
                 but the sessions are not durable and end with the app"
            ),
            unavailable_reason: None,
            fallback_reason: Some(reason),
            in_process_sessions: 0,
            executable: None,
            executable_source: None,
            build_sha256: None,
            pid: None,
            protocol_version: None,
            protocol_minor: None,
            features: Vec::new(),
        }
    }

    /// The honest line for "no terminal backend at all" (kept for callers/tests that need the
    /// pre-fallback shape; the shipped path now uses [`Self::in_process`] instead).
    #[must_use]
    pub fn unavailable(reason: impl Into<String>) -> Self {
        let reason = reason.into();
        Self {
            backend: "unavailable".into(),
            line: format!("terminal backend: unavailable ({reason})"),
            unavailable_reason: Some(reason),
            fallback_reason: None,
            in_process_sessions: 0,
            executable: None,
            executable_source: None,
            build_sha256: None,
            pid: None,
            protocol_version: None,
            protocol_minor: None,
            features: Vec::new(),
        }
    }

    /// Recompute the session-count suffix on the line (the status is a live snapshot, not a guess).
    fn with_session_count(mut self, in_process_sessions: usize) -> Self {
        self.in_process_sessions = in_process_sessions;
        if self.backend == in_process::BACKEND {
            if in_process_sessions > 0 {
                self.line = format!(
                    "{} · {in_process_sessions} in-process session(s)",
                    self.line
                );
            }
        } else if in_process_sessions > 0 {
            self.line = format!(
                "{} · {in_process_sessions} in-process fallback session(s) (not durable)",
                self.line
            );
        }
        self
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

/// How a pane is backed.
enum PaneKind {
    /// The durable daemon's control connection for this attachment.
    Daemon(Mutex<ControlClient>),
    /// The in-process PTY session plus the pane's output subscription (taken by the pump thread).
    InProcess {
        session: Arc<InProcessSession>,
        receiver: Mutex<Option<Receiver<InProcessEvent>>>,
    },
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
    /// The daemon control connection or the in-process session.
    kind: PaneKind,
    /// The stream length in output chunks (diagnostics).
    pub frames: Arc<AtomicU64>,
    /// The number of output chunks dropped by the watermark rule.
    pub dropped_replayed: Arc<AtomicU64>,
}

/// The shell's terminal manager: the daemon connection, the in-process fallback sessions and the
/// attached panes.
pub struct TerminalManager {
    paths: TerminalPaths,
    status: TerminalBackendStatus,
    /// The daemon this manager resolved at startup (kept for the diagnostics line).
    #[allow(dead_code)]
    resolved: Option<ResolvedDaemon>,
    control: Option<ControlClient>,
    panes: HashMap<String, Arc<PaneAttachment>>,
    /// Real PTYs owned by this process (fallback only; never daemon sessions).
    in_process: HashMap<String, Arc<InProcessSession>>,
    next_client: u64,
}

impl TerminalManager {
    /// Attach to a running daemon or spawn one. When no daemon is available the manager starts in
    /// the honest **in-process PTY fallback** state; it never reports a daemon it does not have.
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
        // The workspace tag is part of the shell's boot contract and is carried per session; the
        // manager itself is unscoped (the daemon's list filter is per call).
        let _ = workspace;
        let paths = TerminalPaths::resolve(data_dir.as_deref());
        let resolved = resolve_daemon(staged_binary.as_deref());
        let Some(resolved) = resolved else {
            let reason = "no codedon-terminald executable found (nor staged, beside the app, or on \
                          PATH)";
            let status = TerminalBackendStatus::in_process(reason);
            info!(line = %status.line, "terminal.backend");
            return Self::fallback(paths, None, status);
        };

        let client_id = format!("{SHELL_CLIENT_PREFIX}-startup");
        match ControlClient::connect(&paths, &client_id) {
            Ok(mut control) => match control.ping() {
                Ok(()) => {
                    let status = TerminalBackendStatus::daemon(&resolved, control.caps());
                    info!(line = %status.line, "terminal.backend");
                    Self {
                        paths,
                        status,
                        resolved: Some(resolved),
                        control: Some(control),
                        panes: HashMap::new(),
                        in_process: HashMap::new(),
                        next_client: 1,
                    }
                }
                Err(error) => {
                    // A daemon that answers the socket but not ping is not usable.
                    let status = TerminalBackendStatus::in_process(format!(
                        "a codedon-terminald endpoint exists but did not answer ping: {error}"
                    ));
                    info!(line = %status.line, "terminal.backend");
                    Self::fallback(paths, Some(resolved), status)
                }
            },
            Err(error) => {
                // Attach-before-spawn: only silence starts a daemon.
                if !error.is_daemon_unavailable() {
                    let status = TerminalBackendStatus::in_process(format!(
                        "the codedon-terminald endpoint could not be used: {error}"
                    ));
                    info!(line = %status.line, "terminal.backend");
                    return Self::fallback(paths, Some(resolved), status);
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
                                        in_process: HashMap::new(),
                                        next_client: 1,
                                    };
                                }
                            }
                            if Instant::now() >= deadline {
                                let reason =
                                    "the spawned codedon-terminald did not answer ping within 10s";
                                let status = TerminalBackendStatus::in_process(reason);
                                info!(line = %status.line, "terminal.backend");
                                return Self::fallback(paths, Some(resolved), status);
                            }
                            std::thread::sleep(Duration::from_millis(100));
                        }
                    }
                    Err(error) => {
                        let status = TerminalBackendStatus::in_process(format!(
                            "codedon-terminald exited during startup: {error}"
                        ));
                        info!(line = %status.line, "terminal.backend");
                        Self::fallback(paths, Some(resolved), status)
                    }
                }
            }
        }
    }

    fn fallback(
        paths: TerminalPaths,
        resolved: Option<ResolvedDaemon>,
        status: TerminalBackendStatus,
    ) -> Self {
        Self {
            paths,
            status,
            resolved,
            control: None,
            panes: HashMap::new(),
            in_process: HashMap::new(),
            next_client: 1,
        }
    }

    /// Re-run the bounded attach-or-spawn probe **without dropping live fallback sessions**: if a
    /// daemon starts now, new sessions use it while the in-process panes keep running; if it still
    /// cannot start, the exact new reason replaces the old one.
    fn retry_daemon(&mut self, staged_binary: Option<PathBuf>) {
        let resolved = resolve_daemon(staged_binary.as_deref());
        let Some(resolved) = resolved else {
            self.status = TerminalBackendStatus::in_process(
                "no codedon-terminald executable found (nor staged, beside the app, or on PATH)",
            );
            return;
        };
        let client_id = format!("{SHELL_CLIENT_PREFIX}-retry");
        match ControlClient::connect(&self.paths, &client_id) {
            Ok(mut control) => match control.ping() {
                Ok(()) => {
                    let status = TerminalBackendStatus::daemon(&resolved, control.caps());
                    self.control = Some(control);
                    self.status = status;
                    self.resolved = Some(resolved);
                    info!(line = %self.status.line, "terminal.backend");
                }
                Err(error) => {
                    self.status = TerminalBackendStatus::in_process(format!(
                        "a codedon-terminald endpoint exists but did not answer ping: {error}"
                    ));
                }
            },
            Err(error) => {
                if !error.is_daemon_unavailable() {
                    self.status = TerminalBackendStatus::in_process(format!(
                        "the codedon-terminald endpoint could not be used: {error}"
                    ));
                    return;
                }
                match spawn_daemon(&self.paths, &resolved.path) {
                    Ok(spawned) => {
                        let deadline = Instant::now() + runtime::SPAWN_READY_TIMEOUT;
                        loop {
                            if let Ok(mut control) = ControlClient::connect(
                                &self.paths,
                                &format!("{SHELL_CLIENT_PREFIX}-retry-spawn"),
                            ) {
                                if control.ping().is_ok() {
                                    let mut status =
                                        TerminalBackendStatus::daemon(&resolved, control.caps());
                                    status.pid = Some(spawned.pid);
                                    status.line = format!("{} [spawned]", status.line);
                                    self.control = Some(control);
                                    self.status = status;
                                    self.resolved = Some(resolved);
                                    info!(line = %self.status.line, "terminal.backend");
                                    return;
                                }
                            }
                            if Instant::now() >= deadline {
                                self.status = TerminalBackendStatus::in_process(
                                    "the spawned codedon-terminald did not answer ping within 10s",
                                );
                                return;
                            }
                            std::thread::sleep(Duration::from_millis(100));
                        }
                    }
                    Err(error) => {
                        self.status = TerminalBackendStatus::in_process(format!(
                            "codedon-terminald exited during startup: {error}"
                        ));
                    }
                }
            }
        }
    }

    /// Enter the fallback because a daemon connection that was in use is gone.
    fn fall_back(&mut self, reason: impl Into<String>) {
        self.control = None;
        self.status = TerminalBackendStatus::in_process(reason);
        info!(line = %self.status.line, "terminal.backend");
    }

    /// The current backend status (with the live in-process session count).
    #[must_use]
    pub fn status(&self) -> TerminalBackendStatus {
        self.status
            .clone()
            .with_session_count(self.in_process.len())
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

    /// List sessions visible to the shell: the daemon's rows plus the in-process fallback's own.
    pub fn list(
        &mut self,
        include_exited: bool,
        workspace: Option<&str>,
    ) -> Result<Vec<SessionSummary>, TerminalError> {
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
        let mut rows = Vec::new();
        if self.control.is_some() {
            match self.control() {
                Ok(control) => match control.list_sessions(&filter) {
                    Ok(daemon_rows) => rows = daemon_rows,
                    Err(error) => {
                        if error.is_daemon_unavailable() {
                            self.fall_back(format!(
                                "the daemon connection was lost while listing sessions: {error}"
                            ));
                        } else {
                            return Err(error);
                        }
                    }
                },
                Err(error) => {
                    self.fall_back(format!(
                        "the daemon connection was lost while listing sessions: {error}"
                    ));
                }
            }
        }
        for session in self.in_process.values() {
            let alive = session.is_alive();
            if !include_exited && !alive {
                continue;
            }
            if let Some(workspace) = workspace {
                if session.workspace.as_deref() != Some(workspace) {
                    continue;
                }
            }
            rows.push(session.summary());
        }
        Ok(rows)
    }

    /// Create or attach a session and hold its control connection / fallback session.
    ///
    /// A session the fallback already owns is reattached from the vendored emulator snapshot. New
    /// sessions prefer the daemon; only a daemon that is unavailable at that moment falls back to a
    /// real in-process PTY (live daemon sessions are never migrated or killed).
    #[allow(clippy::too_many_arguments)]
    pub fn create_or_attach(
        &mut self,
        session: TermSessionId,
        geometry: Geometry,
        cwd: Option<String>,
        command: Option<String>,
        argv: Option<Vec<String>>,
        env: Option<HashMap<String, String>>,
        workspace: Option<String>,
    ) -> Result<(AttachResult, Arc<PaneAttachment>), TerminalError> {
        if let Some(existing) = self.in_process.get(session.as_str()).cloned() {
            return self.attach_in_process(existing);
        }
        if self.control.is_none() && self.status.backend == "daemon" {
            // A daemon that was in use when the app booted but whose control connection went away:
            // reconnect before deciding to fall back.
            self.next_client += 1;
            let client_id = format!("{SHELL_CLIENT_PREFIX}-{}", self.next_client);
            match ControlClient::connect(&self.paths, &client_id) {
                Ok(control) => self.control = Some(control),
                Err(error) => self.fall_back(format!(
                    "the daemon connection was lost before the session was created: {error}"
                )),
            }
        }
        if self.control.is_some() {
            match self.daemon_create(
                session.clone(),
                geometry,
                cwd.clone(),
                command.clone(),
                argv.clone(),
                env.clone(),
                workspace.clone(),
            ) {
                Ok(result) => return Ok(result),
                Err(error) if error.is_daemon_unavailable() => {
                    self.fall_back(format!(
                        "the daemon became unavailable before the new session was created: {error}"
                    ));
                }
                Err(error) => return Err(error),
            }
        }
        self.create_in_process(session, geometry, cwd, command, argv, env, workspace)
    }

    /// The daemon create-or-attach path (one control connection per pane).
    #[allow(clippy::too_many_arguments)]
    fn daemon_create(
        &mut self,
        session: TermSessionId,
        geometry: Geometry,
        cwd: Option<String>,
        command: Option<String>,
        argv: Option<Vec<String>>,
        env: Option<HashMap<String, String>>,
        workspace: Option<String>,
    ) -> Result<(AttachResult, Arc<PaneAttachment>), TerminalError> {
        let client_id = {
            self.next_client += 1;
            format!("{SHELL_CLIENT_PREFIX}-{}", self.next_client)
        };
        let mut control = ControlClient::connect(&self.paths, &client_id)?;
        let mut request = CreateRequest {
            command,
            argv,
            env: env.map(|map| map.into_iter().collect()).unwrap_or_default(),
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
            kind: PaneKind::Daemon(Mutex::new(control)),
            frames: Arc::new(AtomicU64::new(0)),
            dropped_replayed: Arc::new(AtomicU64::new(0)),
        });
        self.panes.insert(session.to_string(), pane.clone());
        Ok((attached, pane))
    }

    /// Create a real PTY in this process (the honest fallback; never a fake daemon).
    #[allow(clippy::too_many_arguments)]
    fn create_in_process(
        &mut self,
        session: TermSessionId,
        geometry: Geometry,
        cwd: Option<String>,
        command: Option<String>,
        argv: Option<Vec<String>>,
        env: Option<HashMap<String, String>>,
        workspace: Option<String>,
    ) -> Result<(AttachResult, Arc<PaneAttachment>), TerminalError> {
        self.prune_in_process()?;
        let in_process = InProcessSession::spawn(
            session.clone(),
            geometry,
            cwd,
            command,
            argv,
            env,
            workspace.clone(),
        )?;
        let (attached, pane) = self.attach_in_process(in_process)?;
        let attached = AttachResult {
            is_new: true,
            ..attached
        };
        Ok((attached, pane))
    }

    /// Attach a pane to an existing in-process session (new session, or a reattach inside the same
    /// app run) from the vendored emulator's snapshot.
    fn attach_in_process(
        &mut self,
        session: Arc<InProcessSession>,
    ) -> Result<(AttachResult, Arc<PaneAttachment>), TerminalError> {
        // Subscribe before taking the snapshot: output that arrives after the snapshot is forwarded
        // by the pump (seq > watermark), so nothing between the two is lost.
        let receiver = session.subscribe();
        let snapshot = session.snapshot_view();
        let watermark = snapshot.output_sequence;
        let incarnation_id = session.incarnation_id().to_string();
        let pane = Arc::new(PaneAttachment {
            session: session.session.clone(),
            incarnation_id,
            watermark,
            workspace: session.workspace.clone(),
            kind: PaneKind::InProcess {
                session: session.clone(),
                receiver: Mutex::new(Some(receiver)),
            },
            frames: Arc::new(AtomicU64::new(0)),
            dropped_replayed: Arc::new(AtomicU64::new(0)),
        });
        let incarnation_id = pane.incarnation_id.clone();
        // The session must be findable by the commands that need no pane (list/transcript/wait/kill)
        // and by the oldest-exited prune.
        self.in_process
            .insert(session.session.to_string(), session.clone());
        self.panes.insert(session.session.to_string(), pane.clone());
        Ok((
            AttachResult {
                is_new: false,
                pid: None,
                incarnation_id,
                snapshot: Some(snapshot),
                workspace: session.workspace.clone(),
                history_seeded: false,
            },
            pane,
        ))
    }

    /// Keep the fallback session map bounded: prune the oldest exited session before a new one.
    fn prune_in_process(&mut self) -> Result<(), TerminalError> {
        while self.in_process.len() >= SESSION_LIMIT {
            let oldest = self
                .in_process
                .iter()
                .filter(|(_id, session)| !session.is_alive())
                .min_by_key(|(_id, session)| session.created_at())
                .map(|(id, _session)| id.clone());
            match oldest {
                Some(id) => {
                    self.in_process.remove(&id);
                }
                None => {
                    return Err(TerminalError::Invalid(format!(
                        "the in-process terminal fallback already holds {SESSION_LIMIT} live \
                         sessions; close one before opening another"
                    )));
                }
            }
        }
        Ok(())
    }

    /// The pane attachment for a session, if the shell holds one.
    #[must_use]
    pub fn pane(&self, session: &TermSessionId) -> Option<Arc<PaneAttachment>> {
        self.panes.get(session.as_str()).cloned()
    }

    /// Drop the shell's attachment without killing the session (quit / close a pane).
    pub fn detach(&mut self, session: &TermSessionId) -> Result<(), TerminalError> {
        if let Some(pane) = self.panes.remove(session.as_str()) {
            match &pane.kind {
                PaneKind::Daemon(control) => {
                    if let Ok(mut control) = control.lock() {
                        let _ = control.detach(session);
                    }
                }
                PaneKind::InProcess { .. } => {
                    // The session stays alive in this process; the pane's receiver is dropped and
                    // the broadcaster prunes it on the next chunk.
                }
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
        match &pane.kind {
            PaneKind::Daemon(control) => {
                let mut stream = StreamClient::connect(&self.paths, client_id)?;
                stream.set_session_hint(pane.session.clone());
                let _ = control;
                let pane = pane.clone();
                let events = events.clone();
                std::thread::Builder::new()
                    .name(format!("codedon-term-pump-{}", pane.session))
                    .spawn(move || {
                        pump_stream(pane, stream, bytes, events);
                    })
                    .map_err(TerminalError::Io)?;
            }
            PaneKind::InProcess { session, receiver } => {
                let receiver = receiver
                    .lock()
                    .map_err(|_| {
                        TerminalError::Protocol("in-process pane subscription lock poisoned".into())
                    })?
                    .take()
                    .ok_or_else(|| {
                        TerminalError::Invalid(
                            "this in-process pane is already attached to a stream".into(),
                        )
                    })?;
                let pane = pane.clone();
                let session = session.clone();
                let events = events.clone();
                std::thread::Builder::new()
                    .name(format!("codedon-term-pty-pump-{}", pane.session))
                    .spawn(move || {
                        pump_in_process(pane, session, receiver, bytes, events);
                    })
                    .map_err(TerminalError::Io)?;
            }
        }
        Ok(())
    }

    /// Write input to an attached session (daemon or fallback). Returns the bytes accepted.
    pub fn write_input(
        &mut self,
        session: &TermSessionId,
        data: &str,
    ) -> Result<usize, TerminalError> {
        let pane = self.attached_pane(session)?;
        match &pane.kind {
            PaneKind::Daemon(control) => {
                let mut control = control.lock().map_err(|_| {
                    TerminalError::Protocol("terminal control lock poisoned".into())
                })?;
                control.write(session, data)?;
            }
            PaneKind::InProcess { session: pty, .. } => {
                pty.write(data)?;
            }
        }
        Ok(data.len())
    }

    /// Resize an attached session (the daemon clamps 1..=1000; the fallback clamps the same way).
    pub fn resize_session(
        &mut self,
        session: &TermSessionId,
        geometry: Geometry,
    ) -> Result<(), TerminalError> {
        let pane = self.attached_pane(session)?;
        match &pane.kind {
            PaneKind::Daemon(control) => {
                let mut control = control.lock().map_err(|_| {
                    TerminalError::Protocol("terminal control lock poisoned".into())
                })?;
                control.resize(session, geometry)?;
            }
            PaneKind::InProcess { session: pty, .. } => {
                pty.resize(geometry)?;
            }
        }
        Ok(())
    }

    /// Kill a session (close a tab), fenced with the incarnation id so a reused id is never killed.
    ///
    /// `Ok(None)` means the shell holds no attachment for the id (the caller reports
    /// `unknown_session` rather than guessing).
    pub fn kill(
        &mut self,
        session: &TermSessionId,
        expected_incarnation_id: Option<&str>,
    ) -> Result<Option<String>, TerminalError> {
        let Some(pane) = self.pane(session) else {
            // A detached fallback session is still this process's child: close it honestly rather
            // than leaking it because the pane was unmounted first.
            if let Some(in_process) = self.in_process.get(session.as_str()) {
                if let Some(expected) = expected_incarnation_id {
                    if expected != in_process.incarnation_id() {
                        return Err(TerminalError::Invalid(
                            "terminal kill refused: the session's incarnation changed".into(),
                        ));
                    }
                }
                in_process.kill();
                return Ok(Some("killed".into()));
            }
            return Ok(None);
        };
        let expected = expected_incarnation_id.unwrap_or(pane.incarnation_id.as_str());
        if expected != pane.incarnation_id {
            return Err(TerminalError::Invalid(
                "terminal kill refused: the pane's incarnation changed".into(),
            ));
        }
        match &pane.kind {
            PaneKind::Daemon(control) => {
                let mut control = control.lock().map_err(|_| {
                    TerminalError::Protocol("terminal control lock poisoned".into())
                })?;
                let outcome = control.kill(session, Some(expected))?;
                Ok(Some(format!("{outcome:?}").to_lowercase()))
            }
            PaneKind::InProcess { session: pty, .. } => {
                pty.kill();
                Ok(Some("killed".into()))
            }
        }
    }

    /// Fetch a session's transcript and the producer the header must name.
    pub fn transcript(
        &mut self,
        session: &TermSessionId,
    ) -> Result<(TranscriptView, &'static str), TerminalError> {
        if let Some(in_process) = self.in_process.get(session.as_str()) {
            return Ok((in_process.transcript(), FALLBACK_PRODUCER));
        }
        let pane = self.attached_pane(session)?;
        match &pane.kind {
            PaneKind::Daemon(control) => {
                let mut control = control.lock().map_err(|_| {
                    TerminalError::Protocol("terminal control lock poisoned".into())
                })?;
                Ok((control.transcript(session)?, DAEMON_PRODUCER))
            }
            PaneKind::InProcess { .. } => unreachable!("handled from the fallback map above"),
        }
    }

    /// Wait for one of the four agent-visible conditions (`exit`, `idle`, `attention`).
    ///
    /// The fallback reports `exit` and `idle` from its own PTY session; `attention` needs the
    /// daemon's prompt heuristic and is refused honestly rather than guessed.
    pub fn wait(
        &mut self,
        session: &TermSessionId,
        target: WaitFor,
        timeout: Duration,
        idle_ms: u64,
    ) -> Result<WaitResult, TerminalError> {
        if let Some(in_process) = self.in_process.get(session.as_str()) {
            return Ok(wait_in_process(in_process, target, timeout, idle_ms));
        }
        let pane = self.attached_pane(session)?;
        match &pane.kind {
            PaneKind::Daemon(control) => {
                let mut control = control.lock().map_err(|_| {
                    TerminalError::Protocol("terminal control lock poisoned".into())
                })?;
                codedon_terminal::tools::wait(&mut control, session, target, timeout, idle_ms)
            }
            PaneKind::InProcess { .. } => unreachable!("handled from the fallback map above"),
        }
    }

    fn attached_pane(&self, session: &TermSessionId) -> Result<Arc<PaneAttachment>, TerminalError> {
        self.pane(session)
            .ok_or_else(|| TerminalError::Invalid(format!("no attached pane for {session}")))
    }
}

impl Drop for TerminalManager {
    fn drop(&mut self) {
        // The fallback PTYs are this process's children: an app exit kills them. Daemon sessions are
        // never killed here (the daemon keeps them alive for a reattach).
        for session in self.in_process.values() {
            session.kill();
        }
    }
}

/// Resolve the daemon executable: the staged build when this build carries one, else beside the
/// app, else `PATH`. Never invents a path.
fn resolve_daemon(staged_binary: Option<&Path>) -> Option<ResolvedDaemon> {
    let beside = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf));
    match staged_binary {
        Some(path) if path.is_file() => Some(ResolvedDaemon {
            sha256: runtime::sha256_file(path).ok(),
            path: path.to_path_buf(),
            source: runtime::DaemonSource::Staged,
        }),
        _ => runtime::resolve_daemon_executable(None, beside.as_deref()),
    }
}

/// The daemon pump loop: decode → watermark filter → coalesce → raw Channel; control events on
/// their own channel. A gap is reported as a control event (`{type:"gap", droppedBytes}`), never
/// silently.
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

/// The fallback pump loop: the vendored PTY session's decoded output → the same watermark rule,
/// coalescer and raw Channel as the daemon path; `exit` arrives as control JSON.
fn pump_in_process(
    pane: Arc<PaneAttachment>,
    session: Arc<InProcessSession>,
    receiver: Receiver<InProcessEvent>,
    sink: impl RawByteSink,
    events: Channel<Value>,
) {
    let mut coalescer = Coalescer::new();
    // An already-exited session (a reattach after the child finished) reports its real exit code
    // once; the snapshot seeded the renderer above the data watermark.
    if !session.is_alive() {
        let code = session.transcript().exit_code.unwrap_or(0);
        let _ = events.send(json!({ "type": "exit", "sessionId": pane.session.as_str(), "payload": { "code": code } }));
        if let Some(chunk) = coalescer.drain() {
            let _ = sink.send_raw(chunk.bytes);
        }
        return;
    }
    loop {
        match receiver.recv_timeout(PUMP_TICK) {
            Ok(InProcessEvent::Data { data, seq }) => {
                pane.frames.fetch_add(1, Ordering::Relaxed);
                if !should_forward(seq, pane.watermark) {
                    pane.dropped_replayed.fetch_add(1, Ordering::Relaxed);
                    continue;
                }
                let now = Instant::now();
                if let Some(chunk) = coalescer.push(data.as_bytes(), now) {
                    if !sink.send_raw(chunk.bytes) {
                        let _ = events.send(json!({
                            "type": "streamClosed",
                            "sessionId": pane.session.as_str(),
                            "message": "pane unmounted",
                        }));
                        break;
                    }
                }
                if let Some(gap) = coalescer.enforce_bound(0) {
                    emit_gap(&events, gap);
                }
            }
            Ok(InProcessEvent::Exit { code }) => {
                if let Some(chunk) = coalescer.drain() {
                    let _ = sink.send_raw(chunk.bytes);
                }
                let _ = events.send(json!({
                    "type": "exit",
                    "sessionId": pane.session.as_str(),
                    "payload": { "code": code },
                }));
                break;
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if let Some(chunk) = coalescer.poll_quiet(Instant::now()) {
                    if !sink.send_raw(chunk.bytes) {
                        break;
                    }
                }
                if let Some(gap) = coalescer.enforce_bound(0) {
                    emit_gap(&events, gap);
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                if let Some(chunk) = coalescer.drain() {
                    let _ = sink.send_raw(chunk.bytes);
                }
                let _ = events.send(json!({
                    "type": "streamClosed",
                    "sessionId": pane.session.as_str(),
                    "message": "the in-process PTY session ended",
                }));
                break;
            }
        }
    }
}

fn wait_in_process(
    session: &InProcessSession,
    target: WaitFor,
    timeout: Duration,
    idle_ms: u64,
) -> WaitResult {
    match target {
        WaitFor::Exit => {
            if !session.is_alive() {
                return WaitResult {
                    satisfied: true,
                    awaiting: "exit".into(),
                    exit_code: session.transcript().exit_code,
                    reason: "exited".into(),
                    output_sequence: 0,
                };
            }
            match session.wait_exit(timeout) {
                in_process::ExitWait::Exited(code) => WaitResult {
                    satisfied: true,
                    awaiting: "exit".into(),
                    exit_code: code,
                    reason: "exited".into(),
                    output_sequence: 0,
                },
                in_process::ExitWait::TimedOut => WaitResult {
                    satisfied: false,
                    awaiting: "exit".into(),
                    exit_code: None,
                    reason: "timeout".into(),
                    output_sequence: 0,
                },
            }
        }
        WaitFor::Idle => match session.wait_idle(timeout, idle_ms) {
            Some((sequence, window)) => WaitResult {
                satisfied: true,
                awaiting: "idle".into(),
                exit_code: None,
                reason: format!("quiet_{window}ms"),
                output_sequence: sequence,
            },
            None => WaitResult {
                satisfied: false,
                awaiting: "idle".into(),
                exit_code: None,
                reason: "timeout".into(),
                output_sequence: 0,
            },
        },
        WaitFor::Attention => WaitResult {
            satisfied: false,
            awaiting: "attention".into(),
            exit_code: None,
            reason: "in_process_fallback_has_no_prompt_heuristic".into(),
            output_sequence: 0,
        },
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

/// Bridge a session transcript into the saveable document, naming the producer honestly (a daemon
/// transcript is not an in-process fallback transcript).
pub fn transcript_document(view: &TranscriptView, producer: &str) -> (String, String) {
    // UTC stamp without a chrono dependency: seconds since the epoch formatted by hand is not worth
    // it here — the UI supplies the timestamp it shows; the header carries the daemon's ms facts.
    let stamp = format!("{}", view.started_at_ms);
    let document = transcript::render_transcript_from(view, &stamp, producer);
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
            launch: LaunchOptions { staged_binary },
        }
    }

    /// Retry the daemon attach-or-spawn probe (the diagnostics' one-click **Start terminal
    /// daemon**).
    ///
    /// This never fakes a backend and never drops a live in-process fallback session: it runs the
    /// same resolver and bounded spawn the boot path runs (staged binary, beside the app, then
    /// `PATH`), keeps the fallback PTYs running, and returns the new honest status. If the daemon
    /// still cannot start, the exact reason is what the caller sees.
    pub fn restart(&self) -> TerminalBackendStatus {
        let mut manager = self
            .manager
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        manager.retry_daemon(self.launch.staged_binary.clone());
        manager.status()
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
        self.with(|manager| manager.status())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_unavailable_status_keeps_its_pre_fallback_shape() {
        let status = TerminalBackendStatus::unavailable("no daemon");
        assert_eq!(status.backend, "unavailable");
        assert_eq!(status.line, "terminal backend: unavailable (no daemon)");
        assert_eq!(status.unavailable_reason.as_deref(), Some("no daemon"));
        assert_eq!(status.in_process_sessions, 0);
    }

    #[test]
    fn the_in_process_status_names_the_fallback_and_its_missing_durability() {
        let status = TerminalBackendStatus::in_process("no codedon-terminald executable found");
        assert_eq!(status.backend, "in-process");
        assert!(
            status
                .line
                .starts_with("terminal backend: in-process fallback (")
        );
        assert!(
            status
                .line
                .contains("no codedon-terminald executable found")
        );
        assert!(status.line.contains("not durable"));
        assert_eq!(
            status.fallback_reason.as_deref(),
            Some("no codedon-terminald executable found")
        );
        assert!(status.unavailable_reason.is_none());
        assert!(status.features.is_empty());
    }

    #[test]
    fn the_daemon_status_line_gains_the_live_fallback_session_count() {
        let mut status = TerminalBackendStatus {
            backend: "daemon".into(),
            line: "terminal backend: daemon (codedon-terminald pid 7, path, protocol 67.4)".into(),
            unavailable_reason: None,
            fallback_reason: None,
            in_process_sessions: 0,
            executable: None,
            executable_source: None,
            build_sha256: None,
            pid: Some(7),
            protocol_version: Some(67),
            protocol_minor: Some(4),
            features: vec!["exec-argv-v1".into()],
        };
        assert!(
            !status
                .clone()
                .with_session_count(0)
                .line
                .contains("in-process")
        );
        status = status.with_session_count(2);
        assert_eq!(status.in_process_sessions, 2);
        assert!(
            status
                .line
                .contains("2 in-process fallback session(s) (not durable)"),
            "the daemon line must disclose the mixed fallback: {}",
            status.line
        );
    }

    #[test]
    fn the_fallback_line_reports_its_live_session_count() {
        let status = TerminalBackendStatus::in_process("daemon gone").with_session_count(1);
        assert!(status.line.contains("1 in-process session(s)"));
        assert!(status.line.contains("not durable"));
    }

    #[test]
    fn the_transcript_producer_is_named_and_never_the_daemon() {
        let view = TranscriptView {
            session_id: "term-01ARZ3NDEKTSV4RRFFQ69G5FAV".into(),
            incarnation_id: "inc-1".into(),
            cwd: None,
            command_line: "pwsh".into(),
            cols: 80,
            rows: 24,
            started_at_ms: 1_700_000_000_000,
            ended_at_ms: None,
            exit_code: None,
            is_alive: true,
            data: "hi".into(),
            bytes: 2,
            total_bytes: 2,
            truncated: false,
            alt_screen_seen: false,
            alt_screen_active: false,
        };
        let (_name, text) = transcript_document(&view, FALLBACK_PRODUCER);
        assert!(text.contains("producer: the in-process PTY fallback"));
        assert!(!text.contains("captured by codedon-terminald"));
    }

    /// The manager-level fallback journey: no daemon → create a real in-process PTY → the pane pump
    /// coalesces its output onto the raw sink and reports the exit on the JSON event channel.
    #[test]
    fn the_manager_streams_an_in_process_pty_to_the_raw_sink_and_reports_exit() {
        struct TestSink(Arc<Mutex<Vec<u8>>>);
        impl RawByteSink for TestSink {
            fn send_raw(&self, bytes: Vec<u8>) -> bool {
                self.0
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .extend_from_slice(&bytes);
                true
            }
        }

        let marker = "manager-fallback-marker";
        let argv = if cfg!(windows) {
            vec![
                std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".into()),
                "/D".into(),
                "/C".into(),
                "echo".into(),
                marker.into(),
            ]
        } else {
            vec!["/bin/sh".into(), "-c".into(), format!("printf '{marker}'")]
        };
        let data_dir = std::env::temp_dir().join(format!(
            "codedon-fallback-manager-{}",
            TermSessionId::mint().body()
        ));
        let paths = TerminalPaths::resolve(Some(&data_dir));
        let mut manager = TerminalManager::fallback(
            paths,
            None,
            TerminalBackendStatus::in_process("unit test: no daemon"),
        );
        let session = TermSessionId::mint();
        let geometry = Geometry::new(80, 24).expect("geometry");
        let (attached, pane) = manager
            .create_or_attach(
                session.clone(),
                geometry,
                None,
                None,
                Some(argv),
                None,
                None,
            )
            .expect("create in-process session");
        assert!(attached.is_new);
        assert_eq!(manager.status().backend, "in-process");
        assert_eq!(manager.status().in_process_sessions, 1);

        let bytes = Arc::new(Mutex::new(Vec::<u8>::new()));
        let events = Arc::new(Mutex::new(Vec::<Value>::new()));
        let events_for_channel = events.clone();
        let channel = Channel::new(move |body| {
            if let InvokeResponseBody::Json(text) = body {
                if let Ok(value) = serde_json::from_str::<Value>(&text) {
                    events_for_channel
                        .lock()
                        .unwrap_or_else(|poison| poison.into_inner())
                        .push(value);
                }
            }
            Ok(())
        });
        manager
            .stream_into(&pane, "test-pane", TestSink(bytes.clone()), channel)
            .expect("stream the fallback pane");

        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let saw_exit = events
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .iter()
                .any(|event| event["type"] == "exit");
            if saw_exit {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "the fallback pump never reported the child's exit"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        let output = String::from_utf8_lossy(
            &bytes
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .clone(),
        )
        .into_owned();
        assert!(
            output.contains(marker),
            "the fallback pump must deliver the PTY output on the raw sink: {output:?}"
        );
        let rows = manager.list(true, None).expect("list");
        assert!(
            rows.iter()
                .any(|row| row.session_id == session.as_str() && !row.is_alive),
            "the fallback session is listed as exited, not hidden: {rows:?}"
        );
    }
}
