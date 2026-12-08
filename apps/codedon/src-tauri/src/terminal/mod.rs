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

mod attention;
mod fallback_journal;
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
use codedon_terminal::control_env::ControlEnv;
use codedon_terminal::frame::StreamFrame;
use codedon_terminal::layout::Geometry;
use codedon_terminal::runtime::{self, ResolvedDaemon, TerminalPaths, spawn_daemon};
use codedon_terminal::tools::{WaitFor, WaitResult};
use codedon_terminal::{TerminalError, transcript};

use self::attention::{HEURISTIC as ATTENTION_HEURISTIC, QUIET_MS};
use self::fallback_journal::{FallbackJournals, JournalRestore, JournalView};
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

/// The honest outcome of promoting one fallback session into the daemon.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FallbackPromotion {
    /// The fallback session that was replaced.
    pub source_session_id: String,
    /// The **new** daemon session (the UI opens a tab for it; the old id is never reused).
    pub session_id: String,
    /// The new session's incarnation id.
    pub incarnation_id: String,
    /// The new session's pid, when the daemon reports one.
    pub pid: Option<u32>,
    /// The workspace tag carried over.
    pub workspace: Option<String>,
    /// The verbatim argv carried over (a fresh argv session, not a reattach).
    pub argv: Option<Vec<String>>,
    /// The platform-shell command carried over, when that was the launch form.
    pub command: Option<String>,
    /// The cwd carried over.
    pub cwd: Option<String>,
    /// The environment carried over.
    pub env: Option<HashMap<String, String>>,
    /// True only after the fallback process was confirmed ended.
    pub fallback_ended: bool,
    /// The one-line honest summary.
    pub line: String,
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
    /// Every pane attached to one session. A fallback session can be subscribed by more than one
    /// pane (fan-out); closing it is the manager's decision, never one subscriber's.
    panes: HashMap<String, Vec<Arc<PaneAttachment>>>,
    /// Real PTYs owned by this process (fallback only; never daemon sessions).
    in_process: HashMap<String, Arc<InProcessSession>>,
    /// The durable journal root for fallback sessions (`<app-data>/terminal/fallback`).
    journals: Arc<FallbackJournals>,
    /// The `codedond` binary that carries the `terminal` command group, when resolvable. Injected as
    /// `CODEDON_TERMINAL_CLI` so an agent inside a session can run the CLI without `PATH`.
    control_cli: Option<PathBuf>,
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
        fallback_root: PathBuf,
        control_cli: Option<PathBuf>,
    ) -> Self {
        // The workspace tag is part of the shell's boot contract and is carried per session; the
        // manager itself is unscoped (the daemon's list filter is per call).
        let _ = workspace;
        let paths = TerminalPaths::resolve(data_dir.as_deref());
        let journals = FallbackJournals::open(
            fallback_root,
            format!("app-{}-{}", std::process::id(), unix_ms()),
        );
        let resolved = resolve_daemon(staged_binary.as_deref());
        let Some(resolved) = resolved else {
            let reason = "no codedon-terminald executable found (nor staged, beside the app, or on \
                          PATH)";
            let status = TerminalBackendStatus::in_process(reason);
            info!(line = %status.line, "terminal.backend");
            return Self::fallback(paths, journals, None, status, control_cli);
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
                        journals,
                        control_cli,
                        next_client: 1,
                    }
                }
                Err(error) => {
                    // A daemon that answers the socket but not ping is not usable.
                    let status = TerminalBackendStatus::in_process(format!(
                        "a codedon-terminald endpoint exists but did not answer ping: {error}"
                    ));
                    info!(line = %status.line, "terminal.backend");
                    Self::fallback(paths, journals, Some(resolved), status, control_cli.clone())
                }
            },
            Err(error) => {
                // Attach-before-spawn: only silence starts a daemon.
                if !error.is_daemon_unavailable() {
                    let status = TerminalBackendStatus::in_process(format!(
                        "the codedon-terminald endpoint could not be used: {error}"
                    ));
                    info!(line = %status.line, "terminal.backend");
                    return Self::fallback(
                        paths,
                        journals,
                        Some(resolved),
                        status,
                        control_cli.clone(),
                    );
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
                                        journals,
                                        control_cli,
                                        next_client: 1,
                                    };
                                }
                            }
                            if Instant::now() >= deadline {
                                let reason =
                                    "the spawned codedon-terminald did not answer ping within 10s";
                                let status = TerminalBackendStatus::in_process(reason);
                                info!(line = %status.line, "terminal.backend");
                                return Self::fallback(
                                    paths,
                                    journals,
                                    Some(resolved),
                                    status,
                                    control_cli.clone(),
                                );
                            }
                            std::thread::sleep(Duration::from_millis(100));
                        }
                    }
                    Err(error) => {
                        let status = TerminalBackendStatus::in_process(format!(
                            "codedon-terminald exited during startup: {error}"
                        ));
                        info!(line = %status.line, "terminal.backend");
                        Self::fallback(paths, journals, Some(resolved), status, control_cli)
                    }
                }
            }
        }
    }

    fn fallback(
        paths: TerminalPaths,
        journals: Arc<FallbackJournals>,
        resolved: Option<ResolvedDaemon>,
        status: TerminalBackendStatus,
        control_cli: Option<PathBuf>,
    ) -> Self {
        Self {
            paths,
            status,
            resolved,
            control: None,
            panes: HashMap::new(),
            in_process: HashMap::new(),
            journals,
            control_cli,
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

    /// Merge the documented `CODEDON_TERMINAL_*` control environment into a session\x27s environment.
    ///
    /// A daemon-backed session gets the session id, the daemon endpoint and its per-start token plus
    /// the optional workspace/CLI path; the in-process fallback gets only the session id and the
    /// optional workspace/CLI path because it has no daemon control channel (`control_env` documents
    /// the contract). The token is never logged anywhere: it only enters the child\x27s environment.
    fn merge_control_env(
        &self,
        session: &TermSessionId,
        cwd: Option<&str>,
        env: Option<HashMap<String, String>>,
        daemon: bool,
    ) -> Option<HashMap<String, String>> {
        let mut merged: std::collections::BTreeMap<String, String> =
            env.unwrap_or_default().into_iter().collect();
        let cli = self
            .control_cli
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned());
        let control = if daemon {
            let record = self.paths.pid_record();
            let endpoint = self.paths.endpoint_for(record.as_ref());
            match self.paths.read_token() {
                Ok(token) => ControlEnv::daemon(
                    session.as_str(),
                    endpoint,
                    token.as_str(),
                    cwd.map(str::to_string),
                    cli,
                ),
                // A token file that vanished between connect and create is an honest degrade: the
                // session still gets the session/workspace variables but no control token.
                Err(_) => ControlEnv::in_process(session.as_str(), cwd.map(str::to_string), cli),
            }
        } else {
            ControlEnv::in_process(session.as_str(), cwd.map(str::to_string), cli)
        };
        control.apply(&mut merged);
        Some(merged.into_iter().collect())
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
        let env = self.merge_control_env(&session, cwd.as_deref(), env, true);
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
        self.panes
            .entry(session.to_string())
            .or_default()
            .push(pane.clone());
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
        let env = self.merge_control_env(&session, cwd.as_deref(), env, false);
        let in_process = InProcessSession::spawn(
            session.clone(),
            geometry,
            cwd,
            command,
            argv,
            env,
            workspace.clone(),
            Some(self.journals.clone()),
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
        self.panes
            .entry(session.session.to_string())
            .or_default()
            .push(pane.clone());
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

    /// The pane attachment for a session, if the shell holds one (the first attached pane; a
    /// fallback session can have more than one subscriber and all of them receive output).
    #[must_use]
    pub fn pane(&self, session: &TermSessionId) -> Option<Arc<PaneAttachment>> {
        self.panes
            .get(session.as_str())
            .and_then(|panes| panes.first())
            .cloned()
    }

    /// Drop one pane attachment without killing the session (pane unmount / close a pane).
    ///
    /// A daemon session is always kept (the daemon owns it). A fallback session is kept while any
    /// subscriber remains, and closed only when the **last** subscriber detaches — so two panes on
    /// one fallback PTY cannot close each other's terminal. Closing writes the `closed` lifecycle
    /// record.
    pub fn detach(&mut self, session: &TermSessionId) -> Result<(), TerminalError> {
        let Some(panes) = self.panes.get_mut(session.as_str()) else {
            return Ok(());
        };
        let Some(pane) = panes.pop() else {
            self.panes.remove(session.as_str());
            return Ok(());
        };
        let remaining = panes.len();
        if remaining == 0 {
            self.panes.remove(session.as_str());
        }
        match &pane.kind {
            PaneKind::Daemon(control) => {
                if let Ok(mut control) = control.lock() {
                    let _ = control.detach(session);
                }
            }
            PaneKind::InProcess { .. } => {
                // The pane's receiver is dropped with the attachment; the broadcaster prunes it on
                // the next chunk. Only the last subscriber closes the session.
                if remaining == 0
                    && let Some(in_process) = self.in_process.get(session.as_str())
                {
                    in_process.mark_final_state("closed");
                    in_process.kill();
                    in_process.finalize_journal("closed");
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
                in_process.mark_final_state("killed");
                in_process.kill();
                in_process.finalize_journal("killed");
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
                // One explicit kill closes the session no matter how many subscribers exist; every
                // pump still receives the real exit event once.
                if let Some(in_process) = self.in_process.get(session.as_str()) {
                    in_process.mark_final_state("killed");
                    in_process.finalize_journal("killed");
                }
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

    /// The fallback session this manager holds for an id (tests and diagnostics).
    #[cfg(test)]
    pub(crate) fn in_process_session(
        &self,
        session: &TermSessionId,
    ) -> Option<Arc<InProcessSession>> {
        self.in_process.get(session.as_str()).cloned()
    }

    /// The in-process fallback state: the live sessions (with the **heuristic-labelled** attention
    /// fact and their journal counters) and the journals left by previous app instances, which are
    /// offered as read-only scrollback. Never a daemon claim.
    #[must_use]
    pub fn fallback_state(&self) -> Value {
        let sessions: Vec<Value> = self
            .in_process
            .values()
            .map(|session| {
                let summary = session.summary();
                let launch = session.launch();
                let stats = session.journal_stats();
                json!({
                    "sessionId": session.session.as_str(),
                    "isAlive": session.is_alive(),
                    "state": summary.state,
                    "pid": summary.pid,
                    "commandLine": summary.command_line,
                    "cwd": launch.cwd,
                    "command": launch.command,
                    "argv": launch.argv,
                    "env": launch.env,
                    "workspace": launch.workspace,
                    "exitCode": summary.exit_code,
                    // Always the documented heuristic, always labelled `certainty: "heuristic"`.
                    "attention": session.attention(),
                    "journalDir": session.journal_dir(),
                    "journalBytes": stats.map(|stats| stats.bytes).unwrap_or(0),
                    "journalTotalBytes": stats.map(|stats| stats.total_bytes).unwrap_or(0),
                    "journalTruncated": stats.map(|stats| stats.truncated).unwrap_or(false),
                })
            })
            .collect();
        let restorable: Vec<JournalView> = self
            .journals
            .list()
            .into_iter()
            .filter(|journal| {
                // A live fallback session is attached, not restored from history.
                !self
                    .in_process
                    .get(&journal.session_id)
                    .is_some_and(|session| session.is_alive())
            })
            .collect();
        let config = self.journals.config();
        json!({
            "instanceId": self.journals.instance_id(),
            "journalRoot": self.journals.root().to_string_lossy(),
            "journalMaxBytes": config.max_bytes,
            "fsyncIntervalMs": config.fsync_interval_ms,
            "journalLimit": config.limit,
            "journalError": self.journals.error(),
            "attentionHeuristic": ATTENTION_HEURISTIC,
            "attentionQuietMs": QUIET_MS,
            "sessions": sessions,
            "restorable": restorable,
        })
    }

    /// Read a fallback session's journal as **read-only scrollback**.
    ///
    /// A live fallback session is refused: its pane is the live terminal, and pretending the journal
    /// is a reattach would be a lie. Everything else (an exited, killed, closed or previous-instance
    /// session) reads back as sanitized text with `processGone: true`.
    pub(crate) fn restore_journal(
        &self,
        session: &TermSessionId,
    ) -> Result<JournalRestore, TerminalError> {
        if self
            .in_process
            .get(session.as_str())
            .is_some_and(|live| live.is_alive())
        {
            return Err(TerminalError::Invalid(
                "terminal_fallback_restore: this fallback session is still live; attach to it \
                 instead of restoring its journal"
                    .into(),
            ));
        }
        self.journals
            .read(session.as_str())
            .map_err(TerminalError::Invalid)
    }

    /// Relaunch a live fallback session as a **new daemon session**, preserving its argv/cwd/env.
    ///
    /// Order is the promise: the daemon session is created (and confirmed) first; only then is the
    /// fallback PTY killed and its journal finalized as `promoted`. If the daemon cannot create the
    /// new session, or the fallback does not end, the error says exactly what happened and the
    /// fallback is left running unless the new session is confirmed.
    pub fn promote(&mut self, session: &TermSessionId) -> Result<FallbackPromotion, TerminalError> {
        let Some(fallback) = self.in_process.get(session.as_str()).cloned() else {
            return Err(TerminalError::Invalid(
                "terminal_fallback_promote: only an in-process fallback session can be relaunched \
                 in the daemon (a daemon session already is one)"
                    .into(),
            ));
        };
        if !fallback.is_alive() {
            return Err(TerminalError::Invalid(
                "terminal_fallback_promote: the fallback session has already exited; Reopen starts \
                 a fresh session from its journal instead"
                    .into(),
            ));
        }
        if self.control.is_none() {
            self.next_client += 1;
            let client_id = format!("{SHELL_CLIENT_PREFIX}-{}", self.next_client);
            match ControlClient::connect(&self.paths, &client_id) {
                Ok(mut control) => match control.ping() {
                    Ok(()) => self.control = Some(control),
                    Err(error) => {
                        return Err(TerminalError::DaemonUnavailable(format!(
                            "terminal_fallback_promote needs a terminal daemon, and the daemon \
                             endpoint did not answer ping: {error}; the fallback session is still \
                             running"
                        )));
                    }
                },
                Err(error) => {
                    return Err(TerminalError::DaemonUnavailable(format!(
                        "terminal_fallback_promote needs a terminal daemon: {error}; the fallback \
                         session is still running"
                    )));
                }
            }
        }
        let launch = fallback.launch().clone();
        let geometry = fallback.geometry();
        let new_session = TermSessionId::mint();
        let (attached, _pane) = self.daemon_create(
            new_session.clone(),
            geometry,
            launch.cwd.clone(),
            launch.command.clone(),
            launch.argv.clone(),
            launch
                .env
                .clone()
                .map(|env| env.into_iter().collect::<HashMap<_, _>>()),
            launch.workspace.clone(),
        )?;
        // The promote command creates the daemon session; the UI opens its pane and attaches. Drop
        // the bookkeeping attachment so the next attach opens the one stream this session needs.
        self.panes.remove(new_session.as_str());
        // The create response is the daemon's confirmation that the session exists; additionally ask
        // the daemon to list it as live before the fallback is killed.
        let confirmed = attached.is_new
            && self.confirm_daemon_session(&new_session).map_err(|error| {
                TerminalError::Protocol(format!(
                    "the daemon created {new_session} but the confirmation failed: {error}; the \
                     fallback session was left running"
                ))
            })?;
        if !confirmed {
            return Err(TerminalError::Protocol(format!(
                "the daemon did not confirm the new session {new_session}; the fallback session was \
                 left running"
            )));
        }
        // The record is prepared **before** the kill so the exit that racing the promote still
        // writes `promoted` with the successor id.
        fallback.prepare_promotion(new_session.as_str());
        fallback.kill();
        let ended = matches!(
            fallback.wait_exit(Duration::from_secs(3)),
            in_process::ExitWait::Exited(_)
        );
        if !ended {
            return Err(TerminalError::Protocol(format!(
                "the daemon session {new_session} was created, but the fallback process did not end \
                 within 3s; both sessions are running — close the fallback tab when it exits"
            )));
        }
        fallback.finalize_journal("promoted");
        let line = format!(
            "relaunched fallback session {} in the daemon as {} (new argv session; cwd/env preserved)",
            fallback.session, new_session
        );
        info!(line = %line, "terminal.fallback.promoted");
        let workspace = launch.workspace.clone();
        Ok(FallbackPromotion {
            source_session_id: fallback.session.as_str().to_string(),
            session_id: new_session.as_str().to_string(),
            incarnation_id: attached.incarnation_id,
            pid: attached.pid,
            workspace,
            argv: launch.argv,
            command: launch.command,
            cwd: launch.cwd,
            env: launch
                .env
                .map(|env| env.into_iter().collect::<HashMap<_, _>>()),
            fallback_ended: true,
            line,
        })
    }

    /// Ask the daemon to list a just-created session as live (a confirmation, not a guess).
    fn confirm_daemon_session(&mut self, session: &TermSessionId) -> Result<bool, TerminalError> {
        let control = self
            .control
            .as_mut()
            .ok_or_else(|| TerminalError::DaemonUnavailable("no terminal daemon".into()))?;
        let rows = control.list_sessions(&ListFilter::all())?;
        Ok(rows
            .iter()
            .any(|row| row.session_id == session.as_str() && row.is_alive))
    }
}

impl Drop for TerminalManager {
    fn drop(&mut self) {
        // The fallback PTYs are this process's children: an app exit kills them. Daemon sessions are
        // never killed here (the daemon keeps them alive for a reattach). The journals are finalized
        // as `app-exit` first, so a clean quit leaves records that say what happened; a crash leaves
        // the last written `running` record, which the next launch reports as "the process is gone".
        for session in self.in_process.values() {
            session.mark_final_state("app-exit");
            session.finalize_journal("app-exit");
            session.kill();
        }
    }
}

fn unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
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

/// The fallback `wait`: `exit`/`idle` from the vendored PTY session, `attention` from the documented
/// heuristic. The heuristic's reason is carried in `reason` with its stable name, so a caller can
/// never mistake it for the daemon's declared-status rule.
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
        WaitFor::Attention => match session.wait_attention(timeout) {
            Some(fact) => WaitResult {
                satisfied: true,
                awaiting: "attention".into(),
                exit_code: None,
                // The heuristic's name travels with its reason, so the caller cannot read this as a
                // declared certainty.
                reason: format!("{ATTENTION_HEURISTIC}:{}", fact.reason),
                output_sequence: 0,
            },
            None => WaitResult {
                satisfied: false,
                awaiting: "attention".into(),
                exit_code: None,
                reason: "timeout".into(),
                output_sequence: 0,
            },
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

/// A cloneable handle to the manager, safe to move into `spawn_blocking`.
#[derive(Clone)]
pub struct TerminalHandle {
    manager: std::sync::Arc<Mutex<Option<TerminalManager>>>,
    ready: std::sync::Arc<(Mutex<bool>, std::sync::Condvar)>,
}

impl TerminalHandle {
    fn wait_ready(&self) {
        let (lock, condition) = &*self.ready;
        let mut ready = lock.lock().unwrap_or_else(|poison| poison.into_inner());
        while !*ready {
            ready = condition
                .wait(ready)
                .unwrap_or_else(|poison| poison.into_inner());
        }
    }

    /// Access the initialized manager. Blocks only until the background start finished.
    pub fn with<T>(&self, f: impl FnOnce(&mut TerminalManager) -> T) -> T {
        self.wait_ready();
        let mut manager = self
            .manager
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        f(manager
            .as_mut()
            .expect("the terminal manager is initialized"))
    }
}

/// The managed Tauri state.
#[derive(Clone)]
pub struct TerminalState {
    handle: TerminalHandle,
    launch: LaunchOptions,
}

/// The inputs the boot probe used, kept so the diagnostics can offer a one-click retry.
#[derive(Clone)]
struct LaunchOptions {
    staged_binary: Option<PathBuf>,
}

impl TerminalState {
    /// Start the manager for this process, synchronously (tests and explicit boot paths).
    ///
    /// `fallback_root` is the durable fallback journal root (`<app-data>/terminal`); journaling is
    /// best-effort and its error is reported by [`TerminalManager::fallback_state`].
    #[must_use]
    pub fn start(
        staged_binary: Option<PathBuf>,
        workspace: Option<String>,
        data_dir: Option<PathBuf>,
        fallback_root: PathBuf,
        control_cli: Option<PathBuf>,
    ) -> Self {
        let manager = TerminalManager::start(
            staged_binary.clone(),
            workspace,
            data_dir,
            fallback_root,
            control_cli,
        );
        Self {
            handle: TerminalHandle {
                manager: std::sync::Arc::new(Mutex::new(Some(manager))),
                ready: std::sync::Arc::new((Mutex::new(true), std::sync::Condvar::new())),
            },
            launch: LaunchOptions { staged_binary },
        }
    }

    /// Start the manager on a background thread so a slow daemon probe never delays app boot.
    #[must_use]
    pub fn start_background(
        staged_binary: Option<PathBuf>,
        workspace: Option<String>,
        data_dir: Option<PathBuf>,
        fallback_root: PathBuf,
        control_cli: Option<PathBuf>,
    ) -> Self {
        let handle = TerminalHandle {
            manager: std::sync::Arc::new(Mutex::new(None)),
            ready: std::sync::Arc::new((Mutex::new(false), std::sync::Condvar::new())),
        };
        let worker = handle.clone();
        let launch = staged_binary.clone();
        std::thread::Builder::new()
            .name("terminal-start".to_string())
            .spawn(move || {
                let manager = TerminalManager::start(
                    staged_binary,
                    workspace,
                    data_dir,
                    fallback_root,
                    control_cli,
                );
                *worker
                    .manager
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner()) = Some(manager);
                let (lock, condition) = &*worker.ready;
                *lock.lock().unwrap_or_else(|poison| poison.into_inner()) = true;
                condition.notify_all();
            })
            .expect("the terminal start thread spawns");
        Self {
            handle,
            launch: LaunchOptions {
                staged_binary: launch,
            },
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
        self.handle.with(|manager| {
            manager.retry_daemon(self.launch.staged_binary.clone());
            manager.status()
        })
    }

    /// A cloneable manager handle for `spawn_blocking` on the command layer.
    #[must_use]
    pub fn handle(&self) -> TerminalHandle {
        self.handle.clone()
    }

    /// Access the manager under its lock.
    pub fn with<T>(&self, f: impl FnOnce(&mut TerminalManager) -> T) -> T {
        self.handle.with(f)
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

    use codedon_terminal::control_env;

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

    /// A raw sink that records every coalesced chunk (the test's stand-in for the Tauri Channel).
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

    fn event_recorder() -> (Arc<Mutex<Vec<Value>>>, Channel<Value>) {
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
        (events, channel)
    }

    fn saw_event(events: &Arc<Mutex<Vec<Value>>>, kind: &str) -> bool {
        events
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .iter()
            .any(|event| event["type"] == kind)
    }

    fn wait_for_event(events: &Arc<Mutex<Vec<Value>>>, kind: &str, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        while !saw_event(events, kind) {
            assert!(
                Instant::now() < deadline,
                "no `{kind}` event within {timeout:?}"
            );
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    fn sink_text(sink: &Arc<Mutex<Vec<u8>>>) -> String {
        String::from_utf8_lossy(
            &sink
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .clone(),
        )
        .into_owned()
    }

    /// A marker command that starts, prints and exits (cross-platform argv).
    fn echo_argv(marker: &str) -> Vec<String> {
        if cfg!(windows) {
            vec![
                std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".into()),
                "/D".into(),
                "/C".into(),
                "echo".into(),
                marker.into(),
            ]
        } else {
            vec!["/bin/sh".into(), "-c".into(), format!("printf '{marker}'")]
        }
    }

    /// A live interactive shell (for input/attention/fan-out tests).
    fn live_shell_argv() -> Vec<String> {
        if cfg!(windows) {
            vec![
                std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".into()),
                "/D".into(),
                "/Q".into(),
            ]
        } else {
            vec!["/bin/sh".into()]
        }
    }

    /// A fallback-only manager with a durable journal root in a temp directory.
    fn fallback_manager(name: &str) -> (tempfile::TempDir, TerminalManager) {
        fallback_manager_with_cli(name, None)
    }

    /// A fallback-only manager whose `codedond` CLI path is known (the control-environment tests).
    fn fallback_manager_with_cli(
        name: &str,
        control_cli: Option<PathBuf>,
    ) -> (tempfile::TempDir, TerminalManager) {
        let dir = tempfile::tempdir().expect("tempdir");
        let paths = TerminalPaths::resolve(Some(&dir.path().join("daemon-data")));
        let journals = FallbackJournals::open(
            dir.path().join("app-data").join("terminal"),
            format!("test-instance-{}", TermSessionId::mint().body()),
        );
        let manager = TerminalManager::fallback(
            paths,
            journals,
            None,
            TerminalBackendStatus::in_process(format!("unit test `{name}`: no daemon")),
            control_cli,
        );
        (dir, manager)
    }

    /// A cross-platform argv that prints the injected control environment without printing any
    /// secret. `%VAR%` on cmd, `$VAR` under sh.
    fn control_env_probe_argv() -> Vec<String> {
        if cfg!(windows) {
            vec![
                std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".into()),
                "/D".into(),
                "/C".into(),
                "echo SESSION=%CODEDON_TERMINAL_SESSION% & echo WORKSPACE=%CODEDON_WORKSPACE% & \
                 echo CLI=%CODEDON_TERMINAL_CLI%"
                    .into(),
            ]
        } else {
            vec![
                "/bin/sh".into(),
                "-c".into(),
                "printf 'SESSION=%s\\nWORKSPACE=%s\\nCLI=%s\\n' \"$CODEDON_TERMINAL_SESSION\" \
                 \"$CODEDON_WORKSPACE\" \"$CODEDON_TERMINAL_CLI\""
                    .into(),
            ]
        }
    }

    /// The in-process fallback is a real PTY: the documented `CODEDON_TERMINAL_SESSION`,
    /// `CODEDON_WORKSPACE` and `CODEDON_TERMINAL_CLI` variables must be visible **inside the child
    /// shell** without any token (the fallback has no daemon control channel, so the environment
    /// says so by omission).
    #[test]
    fn a_real_fallback_shell_sees_the_documented_control_environment_and_no_token() {
        let cli_path = if cfg!(windows) {
            "C:/codedon/codedond.exe"
        } else {
            "/opt/codedon/codedond"
        };
        let (_dir, mut manager) =
            fallback_manager_with_cli("control-env", Some(PathBuf::from(cli_path)));
        let cwd =
            std::env::temp_dir().join(format!("codedon-env-{}", TermSessionId::mint().body()));
        std::fs::create_dir_all(&cwd).expect("cwd");
        let cwd_text = cwd.to_string_lossy().into_owned();
        let session = TermSessionId::mint();
        let (_attached, pane) = manager
            .create_or_attach(
                session.clone(),
                Geometry::new(100, 30).expect("geometry"),
                Some(cwd_text.clone()),
                None,
                Some(control_env_probe_argv()),
                None,
                Some("ws-control-env".to_string()),
            )
            .expect("create fallback session");
        let bytes = Arc::new(Mutex::new(Vec::<u8>::new()));
        let (events, channel) = event_recorder();
        manager
            .stream_into(&pane, "control-env-pane", TestSink(bytes.clone()), channel)
            .expect("stream");
        wait_for_event(&events, "exit", Duration::from_secs(20));
        let output = sink_text(&bytes);
        assert!(
            output.contains(&format!("SESSION={session}")),
            "the child shell must see its own session id: {output:?}"
        );
        assert!(
            output.contains(&format!("WORKSPACE={cwd_text}")),
            "the child shell must see the workspace root: {output:?}"
        );
        assert!(
            output.contains(&format!("CLI={cli_path}")),
            "the child shell must see the CLI path: {output:?}"
        );
        assert!(
            !output.contains(control_env::TOKEN_ENV),
            "the fallback must not pretend a daemon token exists: {output:?}"
        );
        // The diagnostics/status and the list never carry the environment or a token.
        let status = serde_json::to_string(&manager.status()).expect("status json");
        let rows = serde_json::to_string(&manager.list(true, None).expect("list")).expect("rows");
        assert!(!status.contains(control_env::TOKEN_ENV), "{status}");
        assert!(!rows.contains(control_env::TOKEN_ENV), "{rows}");
    }

    /// The daemon path merges the endpoint/token as well. This exercises the merge against a
    /// daemon data directory that names its own endpoint, without spawning a daemon (the real
    /// daemon journey is covered by `crates/terminal/tests/survive.rs` and the engine CLI tests).
    #[test]
    fn the_daemon_control_environment_names_the_endpoint_and_token() {
        let (dir, manager) =
            fallback_manager_with_cli("daemon-env", Some(PathBuf::from("/opt/codedon/codedond")));
        let daemon_dir = dir.path().join("daemon-data");
        std::fs::create_dir_all(&daemon_dir).expect("daemon dir");
        let token = "0f8fad5b-d9cb-469f-a165-70867728950e";
        std::fs::write(daemon_dir.join("terminald.token"), token).expect("token");
        let endpoint = if cfg!(windows) {
            r"\\.\pipe\codedon-shell-env-unit".to_string()
        } else {
            daemon_dir
                .join("terminald.sock")
                .to_string_lossy()
                .into_owned()
        };
        let record = codedon_terminal::protocol::DaemonPidRecord {
            pid: 4242,
            started_at_ms: 0,
            entry_path: None,
            app_version: None,
            launch_nonce: None,
            spawner_exec_path: None,
            endpoint: Some(endpoint.clone()),
            token_path: Some(
                daemon_dir
                    .join("terminald.token")
                    .to_string_lossy()
                    .into_owned(),
            ),
            linux_start_ticks: None,
            boot_id: None,
            cgroup_unit: None,
        };
        std::fs::write(
            daemon_dir.join("terminald.pid.json"),
            serde_json::to_vec(&record).expect("record"),
        )
        .expect("pid record");

        let session = TermSessionId::mint();
        let env = manager
            .merge_control_env(&session, Some("/work/project"), None, true)
            .expect("merged env");
        assert_eq!(env[control_env::SESSION_ENV], session.as_str());
        assert_eq!(env[control_env::SOCKET_ENV], endpoint);
        assert_eq!(env[control_env::TOKEN_ENV], token);
        assert_eq!(env[control_env::WORKSPACE_ENV], "/work/project");
        assert_eq!(env[control_env::CLI_ENV], "/opt/codedon/codedond");

        // The daemon status/list/fallback JSON never carries the environment or the token.
        let status = serde_json::to_string(&manager.status()).expect("status json");
        assert!(!status.contains(token), "{status}");
        assert!(!status.contains(control_env::TOKEN_ENV), "{status}");
    }

    /// The manager-level fallback journey: no daemon → create a real in-process PTY → the pane pump
    /// coalesces its output onto the raw sink and reports the exit on the JSON event channel.
    #[test]
    fn the_manager_streams_an_in_process_pty_to_the_raw_sink_and_reports_exit() {
        let marker = "manager-fallback-marker";
        let (_dir, mut manager) = fallback_manager("stream");
        let session = TermSessionId::mint();
        let geometry = Geometry::new(80, 24).expect("geometry");
        let (attached, pane) = manager
            .create_or_attach(
                session.clone(),
                geometry,
                None,
                None,
                Some(echo_argv(marker)),
                None,
                None,
            )
            .expect("create in-process session");
        assert!(attached.is_new);
        assert_eq!(manager.status().backend, "in-process");
        assert_eq!(manager.status().in_process_sessions, 1);

        let bytes = Arc::new(Mutex::new(Vec::<u8>::new()));
        let (events, channel) = event_recorder();
        manager
            .stream_into(&pane, "test-pane", TestSink(bytes.clone()), channel)
            .expect("stream the fallback pane");

        wait_for_event(&events, "exit", Duration::from_secs(20));
        let output = sink_text(&bytes);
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

    /// The durable-journal journey: a fallback session writes its transcript + lifecycle record; a
    /// **new manager** (the app restarted) offers it as read-only scrollback with the launch facts,
    /// and opening the same id again is a fresh process, never a fake reattach.
    #[test]
    fn a_fallback_journal_survives_a_restart_and_restores_read_only() {
        let marker = "journal-survives-restart";
        let dir = tempfile::tempdir().expect("tempdir");
        let daemon_data = dir.path().join("daemon-data");
        let fallback_root = dir.path().join("app-data").join("terminal");
        let cwd = dir.path().join("work");
        std::fs::create_dir_all(&cwd).expect("cwd");
        let cwd_text = cwd.to_string_lossy().into_owned();

        let session = TermSessionId::mint();
        let geometry = Geometry::new(90, 30).expect("geometry");
        let first_incarnation;
        {
            let journals =
                FallbackJournals::open(fallback_root.clone(), "instance-one".to_string());
            let mut manager = TerminalManager::fallback(
                TerminalPaths::resolve(Some(&daemon_data)),
                journals,
                None,
                TerminalBackendStatus::in_process("unit test: no daemon"),
                None,
            );
            let (_attached, pane) = manager
                .create_or_attach(
                    session.clone(),
                    geometry,
                    Some(cwd_text.clone()),
                    None,
                    Some(echo_argv(marker)),
                    None,
                    Some("ws-journal".to_string()),
                )
                .expect("create");
            let bytes = Arc::new(Mutex::new(Vec::<u8>::new()));
            let (events, channel) = event_recorder();
            manager
                .stream_into(&pane, "restart-pane", TestSink(bytes.clone()), channel)
                .expect("stream");
            wait_for_event(&events, "exit", Duration::from_secs(20));
            // The journal's final record is written by the PTY sink before the pane pump forwards the
            // exit, so wait for its stats rather than racing the snapshot/sink order.
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                let state = manager.fallback_state();
                let bytes = state["sessions"]
                    .as_array()
                    .and_then(|rows| rows.first())
                    .and_then(|row| row["journalBytes"].as_u64())
                    .unwrap_or(0);
                if bytes > 0 {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "the journal never recorded output: {state}"
                );
                std::thread::sleep(Duration::from_millis(25));
            }
            first_incarnation = manager
                .in_process_session(&session)
                .expect("session")
                .incarnation_id()
                .to_string();
            let state = manager.fallback_state();
            let rows = state["sessions"].as_array().expect("sessions");
            assert_eq!(rows.len(), 1, "{state}");
            assert!(!rows[0]["isAlive"].as_bool().unwrap_or(true));
            assert!(rows[0]["journalBytes"].as_u64().unwrap_or(0) > 0, "{state}");
        }

        // The app restarts: a new manager, a new journal instance id, the same directory.
        let journals = FallbackJournals::open(fallback_root, "instance-two".to_string());
        let mut restarted = TerminalManager::fallback(
            TerminalPaths::resolve(Some(&daemon_data)),
            journals,
            None,
            TerminalBackendStatus::in_process("unit test: restarted app"),
            None,
        );
        let state = restarted.fallback_state();
        let restorable = state["restorable"].as_array().expect("restorable");
        assert_eq!(restorable.len(), 1, "{state}");
        let row = &restorable[0];
        assert_eq!(row["sessionId"], session.as_str());
        assert_eq!(row["processGone"], true);
        assert_eq!(row["readOnly"], true);
        assert_eq!(row["state"], "exited");
        assert_eq!(row["cwd"], cwd_text);
        assert_eq!(row["workspace"], "ws-journal");
        let restore = restarted
            .restore_journal(&session)
            .expect("read-only restore");
        assert!(restore.text.contains(marker), "{:?}", restore.text);
        assert!(
            restore
                .note
                .contains("process that wrote this journal is gone"),
            "{}",
            restore.note
        );
        assert!(restore.journal.process_gone);
        assert!(restore.journal.read_only);

        // Reopen = a fresh process with the same argv/cwd/env (no fake reattach): the UI mints a
        // **new** session id from the journal's launch facts. The old journal stays read-only.
        let reopened_id = TermSessionId::mint();
        let journal_argv = restore.journal.argv.clone().expect("journaled argv");
        let journal_cwd = restore.journal.cwd.clone();
        let (reopened, _pane) = restarted
            .create_or_attach(
                reopened_id.clone(),
                geometry,
                journal_cwd,
                None,
                Some(journal_argv),
                None,
                Some("ws-journal".to_string()),
            )
            .expect("reopen");
        assert!(reopened.is_new, "Reopen is a fresh session, not a reattach");
        assert_ne!(
            reopened.incarnation_id, first_incarnation,
            "a fresh PTY must have a new incarnation"
        );
        assert!(
            restarted
                .in_process_session(&reopened_id)
                .expect("session")
                .is_alive(),
            "the reopened session is live"
        );
        // The old journal is still read-only history, and a live session is never read as one.
        assert!(restarted.restore_journal(&session).is_ok());
        assert!(restarted.restore_journal(&reopened_id).is_err());
    }

    /// The documented attention heuristic: a quiet confirmation prompt marks the live session
    /// `attention`, labelled `heuristic` (never a certainty), and `terminal_wait attention` reports
    /// the heuristic's name in its reason.
    #[test]
    fn the_heuristic_attention_marks_a_live_fallback_session_and_wait_reports_its_name() {
        let (_dir, mut manager) = fallback_manager("attention");
        let session = TermSessionId::mint();
        manager
            .create_or_attach(
                session.clone(),
                Geometry::new(80, 24).expect("geometry"),
                None,
                None,
                Some(live_shell_argv()),
                None,
                None,
            )
            .expect("create live shell");
        let prompt = if cfg!(windows) {
            "set /p CODEDON_ANS=Continue? [y/N] \r\n"
        } else {
            "printf 'Continue? [y/N] '; read CODEDON_ANS\n"
        };
        manager
            .write_input(&session, prompt)
            .expect("write a confirmation prompt");
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut attention = None;
        while Instant::now() < deadline {
            let state = manager.fallback_state();
            attention = state["sessions"]
                .as_array()
                .and_then(|rows| rows.first())
                .and_then(|row| row.get("attention"))
                .filter(|value| !value.is_null())
                .cloned();
            if attention.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let attention = attention.expect("the quiet prompt raised the heuristic");
        assert_eq!(attention["certainty"], "heuristic");
        assert_eq!(attention["reason"], "blocked-prompt");
        assert_eq!(
            attention["heuristic"],
            self::attention::HEURISTIC,
            "the fact names the heuristic version"
        );
        // The same heuristic is what `terminal_wait attention` reports, with its name in the reason.
        let waited = manager
            .wait(
                &session,
                WaitFor::Attention,
                Duration::from_secs(5),
                codedon_terminal::tools::DEFAULT_IDLE_MS,
            )
            .expect("wait");
        assert!(waited.satisfied, "{waited:?}");
        assert!(
            waited.reason.starts_with(self::attention::HEURISTIC),
            "the wait reason must name the heuristic: {waited:?}"
        );
        // Typing clears the heuristic flag (a human acted).
        manager.write_input(&session, "n\r\n").expect("answer");
        let cleared = manager
            .in_process_session(&session)
            .expect("session")
            .attention();
        assert!(cleared.is_none(), "input must clear the flag: {cleared:?}");
        manager.kill(&session, None).expect("kill");
    }

    /// Promote without a daemon is an honest failure: the error names the missing daemon and the
    /// fallback session keeps running (nothing is killed on a failed relaunch).
    #[test]
    fn promoting_a_fallback_session_without_a_daemon_fails_honestly_and_keeps_it_running() {
        let (_dir, mut manager) = fallback_manager("promote-failure");
        let session = TermSessionId::mint();
        manager
            .create_or_attach(
                session.clone(),
                Geometry::new(80, 24).expect("geometry"),
                None,
                None,
                Some(live_shell_argv()),
                None,
                None,
            )
            .expect("create live shell");
        let error = manager
            .promote(&session)
            .expect_err("no daemon can accept the relaunch");
        assert!(
            error.is_daemon_unavailable(),
            "the failure must name the missing daemon: {error:?}"
        );
        assert!(error.to_string().contains("still running"), "{error}");
        assert!(
            manager
                .in_process_session(&session)
                .expect("session")
                .is_alive(),
            "a failed promote must not kill the fallback"
        );
        // The journal was not finalized as promoted: the session is still running.
        assert_eq!(manager.status().backend, "in-process");
        manager.kill(&session, None).expect("kill");
    }

    /// Multi-client safety: two panes on one fallback session both receive every chunk once; one
    /// detaching keeps the other alive; the **last** detach closes the session and writes the
    /// `closed` record. A single explicit kill closes it regardless of subscriber count.
    #[test]
    fn two_panes_fan_out_and_only_the_last_detach_closes_the_fallback_session() {
        let (_dir, mut manager) = fallback_manager("fanout");
        // The marker is printed only by the shell's expansion (the typed command line contains the
        // variable name, not the value), so a duplicate chunk is distinguishable from the echo of the
        // typed command.
        let marker = "fanout-output-marker";
        let session = TermSessionId::mint();
        let geometry = Geometry::new(80, 24).expect("geometry");
        let mut env = HashMap::new();
        env.insert("CODEDON_FANOUT".to_string(), marker.to_string());
        let (_first_attached, first_pane) = manager
            .create_or_attach(
                session.clone(),
                geometry,
                None,
                None,
                Some(live_shell_argv()),
                Some(env),
                None,
            )
            .expect("first subscribe");
        // A second subscriber (another client) attaches to the same fallback session.
        let (second_attached, second_pane) = manager
            .create_or_attach(session.clone(), geometry, None, None, None, None, None)
            .expect("second subscribe");
        assert!(
            !second_attached.is_new,
            "the second client joins the same session"
        );
        assert!(second_attached.snapshot.is_some());

        let first_bytes = Arc::new(Mutex::new(Vec::<u8>::new()));
        let second_bytes = Arc::new(Mutex::new(Vec::<u8>::new()));
        let (first_events, first_channel) = event_recorder();
        let (second_events, second_channel) = event_recorder();
        manager
            .stream_into(
                &first_pane,
                "pane-a",
                TestSink(first_bytes.clone()),
                first_channel,
            )
            .expect("stream pane a");
        manager
            .stream_into(
                &second_pane,
                "pane-b",
                TestSink(second_bytes.clone()),
                second_channel,
            )
            .expect("stream pane b");
        let command = if cfg!(windows) {
            "echo %CODEDON_FANOUT%\r\n"
        } else {
            "echo \"$CODEDON_FANOUT\"\n"
        };
        manager
            .write_input(&session, command)
            .expect("write to the shared PTY");
        let deadline = Instant::now() + Duration::from_secs(20);
        while (!sink_text(&first_bytes).contains(marker)
            || !sink_text(&second_bytes).contains(marker))
            && Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(50));
        }
        for (name, sink) in [("pane a", &first_bytes), ("pane b", &second_bytes)] {
            let text = sink_text(sink);
            assert_eq!(
                text.matches(marker).count(),
                1,
                "{name} must receive the chunk exactly once (no double output): {text:?}"
            );
        }
        // Detaching the first subscriber keeps the session alive for the second one.
        manager.detach(&session).expect("detach first");
        assert!(
            manager
                .in_process_session(&session)
                .expect("session")
                .is_alive(),
            "one subscriber detaching must not close a session another still holds"
        );
        // The last subscriber detaching closes the session and its journal.
        manager.detach(&session).expect("detach last");
        let closed = manager
            .in_process_session(&session)
            .expect("session")
            .wait_exit(Duration::from_secs(10));
        assert!(matches!(closed, in_process::ExitWait::Exited(_)));
        let record = manager
            .restore_journal(&session)
            .expect("the closed session's journal reads back");
        assert_eq!(record.journal.state, "closed", "{record:?}");
        // Every subscriber receives the real exit once when the session is closed.
        wait_for_event(&first_events, "exit", Duration::from_secs(10));
        wait_for_event(&second_events, "exit", Duration::from_secs(10));
    }

    /// Locate the vendored daemon binary for the opt-in real-daemon Promote test: the explicit
    /// override, else the vendored crate's debug build. `None` skips the test honestly (its output
    /// says so; nothing is claimed that did not run).
    fn real_daemon_binary() -> Option<PathBuf> {
        if let Some(path) = std::env::var_os("CODEDON_TERMINALD_BIN")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            && path.is_file()
        {
            return Some(path);
        }
        let name = if cfg!(windows) {
            "codedon-terminald.exe"
        } else {
            "codedon-terminald"
        };
        let candidate = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../vendor/terminald/target/debug")
            .join(name);
        candidate.is_file().then_some(candidate)
    }

    /// Kill a daemon this test spawned (it is a real process; the test must not leak it).
    fn kill_test_daemon(paths: &TerminalPaths) {
        let Some(record) = paths.pid_record() else {
            return;
        };
        #[cfg(windows)]
        {
            let _ = std::process::Command::new("taskkill")
                .args(["/PID", &record.pid.to_string(), "/F"])
                .output();
        }
        #[cfg(not(windows))]
        {
            let _ = std::process::Command::new("kill")
                .args(["-TERM", &record.pid.to_string()])
                .output();
        }
    }

    /// The opt-in **real-daemon** Promote journey: a live fallback session is relaunched as a new
    /// daemon session (same argv/cwd/env), the fallback is confirmed ended, and its journal says
    /// `promoted` with the successor id. Skipped (and says so) when no daemon binary is around.
    #[test]
    fn promoting_a_fallback_session_into_a_real_daemon_creates_a_new_session_and_ends_the_fallback()
    {
        let Some(daemon) = real_daemon_binary() else {
            eprintln!(
                "skipped: no codedon-terminald binary (set CODEDON_TERMINALD_BIN or build \
                 vendor/terminald) — the real-daemon Promote success path is not claimed"
            );
            return;
        };
        let dir = tempfile::tempdir().expect("tempdir");
        let daemon_data = dir.path().join("daemon-data");
        let paths = TerminalPaths::resolve(Some(&daemon_data));
        let journals = FallbackJournals::open(
            dir.path().join("app-data").join("terminal"),
            "instance-promote".to_string(),
        );
        let mut manager = TerminalManager::fallback(
            paths.clone(),
            journals,
            None,
            TerminalBackendStatus::in_process("unit test: daemon starts later"),
            None,
        );
        let session = TermSessionId::mint();
        let cwd = dir.path().join("work");
        std::fs::create_dir_all(&cwd).expect("cwd");
        let cwd_text = cwd.to_string_lossy().into_owned();
        let mut env = HashMap::new();
        env.insert("CODEDON_PROMOTE".to_string(), "kept".to_string());
        let (_attached, pane) = manager
            .create_or_attach(
                session.clone(),
                Geometry::new(80, 24).expect("geometry"),
                Some(cwd_text.clone()),
                None,
                Some(live_shell_argv()),
                Some(env),
                None,
            )
            .expect("fallback session");
        let bytes = Arc::new(Mutex::new(Vec::<u8>::new()));
        let (_events, channel) = event_recorder();
        manager
            .stream_into(&pane, "promote-pane", TestSink(bytes), channel)
            .expect("stream");
        manager
            .write_input(&session, "echo promote-ready\r\n")
            .expect("write");

        // The daemon appears: the retried attach-or-spawn probe succeeds.
        manager.retry_daemon(Some(daemon.clone()));
        assert_eq!(
            manager.status().backend,
            "daemon",
            "the real daemon must be reachable for this test: {}",
            manager.status().line
        );

        let promotion = manager
            .promote(&session)
            .expect("the real daemon accepts the relaunch");
        assert!(promotion.fallback_ended, "{promotion:?}");
        assert_eq!(promotion.cwd.as_deref(), Some(cwd_text.as_str()));
        assert_eq!(
            promotion
                .env
                .as_ref()
                .and_then(|env| env.get("CODEDON_PROMOTE")),
            Some(&"kept".to_string())
        );
        assert_eq!(
            promotion.argv.as_deref(),
            Some(live_shell_argv().as_slice())
        );
        assert!(
            manager
                .in_process_session(&session)
                .expect("session")
                .wait_exit(Duration::from_secs(5))
                == in_process::ExitWait::Exited(None)
                || !manager
                    .in_process_session(&session)
                    .expect("session")
                    .is_alive()
        );
        let record = manager
            .restore_journal(&session)
            .expect("the promoted journal reads back");
        assert_eq!(record.journal.state, "promoted");
        assert_eq!(
            record.journal.successor_session_id.as_deref(),
            Some(promotion.session_id.as_str())
        );

        // Clean up: kill the new daemon session and the daemon this test started.
        if let Ok(session_id) = TermSessionId::parse(&promotion.session_id)
            && let Ok(mut control) = ControlClient::connect(&paths, "promote-cleanup")
        {
            let _ = control.kill(&session_id, None);
        }
        kill_test_daemon(&paths);
    }

    #[test]
    fn an_unusable_journal_root_is_reported_and_never_breaks_the_terminal() {
        let dir = tempfile::tempdir().expect("tempdir");
        // A file where the journal directory must be: creation fails, best-effort journaling says so.
        let blocked = dir.path().join("terminal");
        std::fs::write(&blocked, b"not a directory").expect("blocked root");
        let journals = FallbackJournals::open(blocked, "instance-blocked".to_string());
        let mut manager = TerminalManager::fallback(
            TerminalPaths::resolve(Some(&dir.path().join("daemon-data"))),
            journals,
            None,
            TerminalBackendStatus::in_process("unit test: blocked journal root"),
            None,
        );
        let session = TermSessionId::mint();
        manager
            .create_or_attach(
                session.clone(),
                Geometry::new(80, 24).expect("geometry"),
                None,
                None,
                Some(echo_argv("journal-error-marker")),
                None,
                None,
            )
            .expect("the terminal still works without a journal");
        let state = manager.fallback_state();
        assert!(
            state["journalError"]
                .as_str()
                .is_some_and(|error| !error.is_empty()),
            "the journal failure is reported: {state}"
        );
        let rows = state["sessions"].as_array().expect("sessions");
        assert_eq!(rows.len(), 1);
        assert!(rows[0]["journalDir"].is_null());
        manager.kill(&session, None).expect("kill");
    }
}
