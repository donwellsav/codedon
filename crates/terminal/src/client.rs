//! Control and stream clients for the vendored daemon.
//!
//! Two connections per shell `clientId`, exactly as the daemon's own contract describes:
//!
//! - a **control** connection carries NDJSON RPC (`createOrAttach`, `write`, `resize`, `kill`, …);
//! - a **stream** connection (Hello role `stream`, framing `binary-v1`) is push-only and carries
//!   terminal output as binary frames.
//!
//! The engine gets its **own** `clientId` (and its own control connection) for the agent tools, so a
//! UI reconnect taking over its stream never closes the engine's control connection.
//!
//! Everything here is synchronous and caller-driven: the shell owns threads, the engine owns its
//! async task. That keeps this crate runtime-free (the DAG rule) and testable against a real daemon
//! in `tests/`.

use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use zeroize::Zeroizing;

use codedon_model::TermSessionId;
use codedon_terminald::endpoint::{
    DaemonReadHalf, DaemonStream, DaemonWriteHalf, connect_endpoint,
};
use codedon_terminald::framing::{MAX_FRAME_BYTES, read_bounded_line, write_ndjson_line};
use codedon_terminald::protocol::BINARY_STREAM_FRAMING;

use crate::caps::{DaemonCaps, hello_message};
use crate::frame::{StreamFrame, read_stream_frame};
use crate::layout::Geometry;
use crate::runtime::TerminalPaths;
use crate::{Result, TerminalError};

/// A snapshot as the client sees it (the daemon's own type is serialize-only).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotView {
    /// The visible grid as ANSI.
    pub snapshot_ansi: String,
    /// The scrollback above the visible grid as ANSI.
    #[serde(default)]
    pub scrollback_ansi: String,
    /// Mode-setting sequences that must be written **first**.
    pub rehydrate_sequences: String,
    /// Frame/scroll restoration written **last**.
    #[serde(default)]
    pub frame_restore_ansi: Option<String>,
    /// The output watermark: DATA frames at or below it are already in the snapshot.
    #[serde(default)]
    pub output_sequence: Option<u64>,
    /// Columns the snapshot was taken at.
    #[serde(default)]
    pub cols: u16,
    /// Rows the snapshot was taken at.
    #[serde(default)]
    pub rows: u16,
    /// The cwd the daemon observed.
    #[serde(default)]
    pub cwd: Option<String>,
    /// The last title the program set.
    #[serde(default)]
    pub last_title: Option<String>,
}

/// A session row.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSummary {
    /// Durable session id.
    pub session_id: String,
    /// Per-incarnation fence id.
    pub incarnation_id: String,
    /// `running` / `exited`.
    pub state: String,
    /// Shell state word (`ready`).
    pub shell_state: String,
    /// Whether the PTY child is alive.
    pub is_alive: bool,
    /// Child pid, when known.
    #[serde(default)]
    pub pid: Option<u32>,
    /// The daemon-observed cwd.
    #[serde(default)]
    pub cwd: Option<String>,
    /// Columns.
    pub cols: u16,
    /// Rows.
    pub rows: u16,
    /// Creation time, Unix ms.
    #[serde(default)]
    pub created_at: u64,
    /// The spawned command line (transcript header / display).
    #[serde(default)]
    pub command_line: String,
    /// Exit code once exited.
    #[serde(default)]
    pub exit_code: Option<i32>,
    /// Unix ms at exit.
    #[serde(default)]
    pub ended_at_ms: Option<u64>,
    /// The last agent-declared status (`OSC 7501`), if any.
    #[serde(default)]
    pub declared_status: Option<String>,
    /// `declared` or `heuristic`: the daemon never invents a semantic state.
    #[serde(default)]
    pub status_source: String,
    /// Bytes retained for the transcript.
    #[serde(default)]
    pub recording_bytes: usize,
    /// Whether the recorded head was dropped.
    #[serde(default)]
    pub recording_truncated: bool,
    /// The workspace tag (protocol minor ≥ 2).
    #[serde(default)]
    pub workspace: Option<String>,
    /// Foreground process name.
    #[serde(default)]
    pub foreground_process: Option<String>,
}

impl SessionSummary {
    /// Parse the durable id.
    pub fn term_id(&self) -> Result<TermSessionId> {
        TermSessionId::parse(&self.session_id)
            .map_err(|err| TerminalError::Protocol(format!("daemon session id: {err}")))
    }

    /// Whether the session belongs to `workspace` (no tag only matches when `include_untagged`).
    #[must_use]
    pub fn in_workspace(&self, workspace: &str, include_untagged: bool) -> bool {
        match self.workspace.as_deref() {
            Some(tag) => tag == workspace,
            None => include_untagged,
        }
    }
}

/// The daemon's bounded raw transcript.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptView {
    /// Session id.
    pub session_id: String,
    /// Incarnation id.
    pub incarnation_id: String,
    /// cwd at spawn.
    #[serde(default)]
    pub cwd: Option<String>,
    /// Command line.
    #[serde(default)]
    pub command_line: String,
    /// Columns.
    pub cols: u16,
    /// Rows.
    pub rows: u16,
    /// Start time, Unix ms.
    pub started_at_ms: u64,
    /// End time, Unix ms.
    #[serde(default)]
    pub ended_at_ms: Option<u64>,
    /// Exit code.
    #[serde(default)]
    pub exit_code: Option<i32>,
    /// Alive when fetched.
    pub is_alive: bool,
    /// The retained raw output.
    pub data: String,
    /// Bytes retained.
    pub bytes: usize,
    /// Bytes the session ever produced.
    pub total_bytes: u64,
    /// Whether the head of the recording was dropped.
    pub truncated: bool,
    /// Whether the session ever used the alternate screen.
    pub alt_screen_seen: bool,
    /// Whether the alternate screen is active now.
    pub alt_screen_active: bool,
}

/// The `listSessions` filter (workspace-scoped queries are protocol minor ≥ 2).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ListFilter {
    /// Include the daemon's bounded ring of naturally exited sessions.
    pub include_exited: bool,
    /// Only sessions tagged with this `ws-…` workspace.
    pub workspace: Option<String>,
    /// Also include untagged sessions when `workspace` is set (default off, so a migration never
    /// silently hides old sessions).
    pub include_untagged: bool,
}

impl ListFilter {
    /// The unfiltered query.
    #[must_use]
    pub fn all() -> Self {
        Self::default()
    }

    /// The workspace-scoped query the engine uses for its `terminal_*` tools.
    #[must_use]
    pub fn workspace(workspace: impl Into<String>) -> Self {
        Self {
            workspace: Some(workspace.into()),
            ..Self::default()
        }
    }

    fn to_payload(&self) -> Value {
        let mut payload = json!({ "includeExited": self.include_exited });
        if let Some(ref workspace) = self.workspace {
            payload["workspace"] = Value::String(workspace.clone());
            payload["includeUntagged"] = Value::Bool(self.include_untagged);
        }
        payload
    }
}

/// A `createOrAttach` request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateRequest {
    /// The durable session id the caller minted.
    pub session: TermSessionId,
    /// Initial geometry.
    pub geometry: Geometry,
    /// cwd (defaults to the daemon's cwd when `None`).
    pub cwd: Option<String>,
    /// Run this command instead of the shell.
    pub command: Option<String>,
    /// Run this argv **verbatim** (no shell, no splitting) instead of a shell/command. This is the
    /// shape DAP's `runInTerminal` needs; it requires protocol minor 4 (`exec-argv-v1`) and is
    /// mutually exclusive with [`Self::command`] (the daemon refuses the pair).
    pub argv: Option<Vec<String>>,
    /// Extra environment variables.
    pub env: Vec<(String, String)>,
    /// Environment variables to remove from the inherited environment (`None`-valued DAP env).
    pub env_to_delete: Vec<String>,
    /// Workspace tag (requires protocol minor ≥ 2).
    pub workspace: Option<String>,
    /// Refuse to create: only attach to an existing session.
    pub attach_only: bool,
}

impl CreateRequest {
    /// A plain shell in `cwd`.
    #[must_use]
    pub fn shell(session: TermSessionId, geometry: Geometry, cwd: Option<String>) -> Self {
        Self {
            session,
            geometry,
            cwd,
            command: None,
            argv: None,
            env: Vec::new(),
            env_to_delete: Vec::new(),
            workspace: None,
            attach_only: false,
        }
    }

    /// Tag the request with a workspace (validated client-side too, so the error is local).
    pub fn with_workspace(mut self, workspace: impl Into<String>) -> Result<Self> {
        let workspace = workspace.into();
        codedon_terminald::protocol::validate_workspace_tag(&workspace)
            .map_err(TerminalError::Invalid)?;
        self.workspace = Some(workspace);
        Ok(self)
    }
}

/// The result of `createOrAttach`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachResult {
    /// True when this call created the session.
    pub is_new: bool,
    /// The child pid.
    #[serde(default)]
    pub pid: Option<u32>,
    /// The incarnation fence.
    pub incarnation_id: String,
    /// Present on reattach: the snapshot to seed the renderer with.
    #[serde(default)]
    pub snapshot: Option<SnapshotView>,
    /// The workspace tag the daemon recorded.
    #[serde(default)]
    pub workspace: Option<String>,
    /// Whether a history seed was applied.
    #[serde(default)]
    pub history_seeded: bool,
}

/// The result of a fenced `kill`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KillOutcome {
    /// The session was ended.
    Ended,
    /// The session had already exited (the retained record was dropped).
    AlreadyExited,
    /// A fence refused the kill; the reason is the daemon's word (`replaced`, `claimed`, `attached`).
    Refused(String),
}

/// A `takePendingOutput` result.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingOutput {
    /// How much output the checkpoint had recorded.
    pub seq: u64,
    /// True when the bounded checkpoint dropped records.
    pub overflowed: bool,
    /// The records themselves (opaque; the shell only uses `overflowed`/`seq` for diagnostics).
    #[serde(default)]
    pub records: Vec<Value>,
}

/// Seed the renderer from a snapshot in the **fixed order** the reattach contract requires:
/// `rehydrateSequences` (modes), then `snapshotAnsi` (grid), then `frameRestoreAnsi` (frame state).
///
/// Returning one string lets the caller issue a single `term.write` so the parser stays in one pass
/// and no paint happens between the three parts.
#[must_use]
pub fn restore_seed(snapshot: &SnapshotView) -> String {
    let mut seed = String::with_capacity(
        snapshot.rehydrate_sequences.len()
            + snapshot.snapshot_ansi.len()
            + snapshot.frame_restore_ansi.as_deref().map_or(0, str::len),
    );
    seed.push_str(&snapshot.rehydrate_sequences);
    seed.push_str(&snapshot.snapshot_ansi);
    if let Some(frame) = snapshot.frame_restore_ansi.as_deref() {
        seed.push_str(frame);
    }
    seed
}

/// The double-print rule: a DATA frame at or below the snapshot watermark is already in the
/// snapshot and must be dropped. A snapshot without a watermark forwards everything.
#[must_use]
pub fn should_forward(sequence: u64, watermark: Option<u64>) -> bool {
    watermark.is_none_or(|watermark| sequence > watermark)
}

/// Something a client can do over a control connection.
/// How long one control RPC waits for its own id before a typed timeout.
pub const CONTROL_CALL_TIMEOUT: Duration = Duration::from_secs(10);

/// One authenticated NDJSON control connection with a bounded RPC wait.
pub struct ControlClient {
    /// Responses from the dedicated reader thread, keyed by the request id the daemon echoes.
    responses: std::sync::mpsc::Receiver<(Option<String>, Value)>,
    writer: DaemonWriteHalf,
    client_id: String,
    caps: DaemonCaps,
    next_id: u64,
}

impl ControlClient {
    /// Connect as this client id, presenting the token the daemon wrote, and read its Hello.
    pub fn connect(paths: &TerminalPaths, client_id: &str) -> Result<Self> {
        let record = paths.pid_record();
        let endpoint = paths.endpoint_for(record.as_ref());
        let token_path = paths.token_path_for(record.as_ref());
        let token = read_token_at(&token_path)?;
        Self::connect_endpoint(&endpoint, &token, client_id)
    }

    /// Connect to an explicit endpoint with an explicit token (tests, capture harnesses).
    pub fn connect_endpoint(endpoint: &str, token: &str, client_id: &str) -> Result<Self> {
        let stream = connect_endpoint_str(endpoint)?;
        let (read_half, write_half) = stream
            .into_split()
            .map_err(|err| TerminalError::Protocol(format!("split daemon connection: {err}")))?;
        let mut reader = BufReader::new(read_half);
        let mut writer = write_half;
        let hello = hello_message(client_id, token, "control", None);
        write_ndjson_line(&mut writer, &hello)
            .map_err(|err| TerminalError::DaemonUnavailable(format!("write hello: {err}")))?;
        let reply = read_line_value(&mut reader)?;
        let caps = DaemonCaps::from_hello(&reply)?;
        let (sender, responses) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name(format!("terminal-control-{client_id}"))
            .spawn(move || {
                loop {
                    match read_line_value(&mut reader) {
                        Ok(value) => {
                            let id = value.get("id").and_then(Value::as_str).map(str::to_string);
                            if sender.send((id, value)).is_err() {
                                break;
                            }
                        }
                        Err(_) => break,
                    }
                }
            })
            .map_err(|err| {
                TerminalError::DaemonUnavailable(format!("start control reader: {err}"))
            })?;
        Ok(Self {
            responses,
            writer,
            client_id: client_id.to_string(),
            caps,
            next_id: 0,
        })
    }

    /// The negotiated capabilities.
    #[must_use]
    pub fn caps(&self) -> &DaemonCaps {
        &self.caps
    }

    /// This connection's client id.
    #[must_use]
    pub fn client_id(&self) -> &str {
        &self.client_id
    }

    /// One JSON RPC round trip. The daemon answers `ok:false` as a value; this maps it to a typed
    /// `Remote` error, so callers never string-match a success path.
    pub fn call(&mut self, req_type: &str, payload: Value) -> Result<Value> {
        self.next_id += 1;
        let id = format!("c{}", self.next_id);
        let envelope = json!({ "id": id, "type": req_type, "payload": payload });
        write_ndjson_line(&mut self.writer, &envelope).map_err(|err| {
            TerminalError::Io(std::io::Error::new(
                err.kind(),
                format!("write {req_type}: {err}"),
            ))
        })?;
        let deadline = Instant::now() + CONTROL_CALL_TIMEOUT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let (reply_id, reply) =
                self.responses
                    .recv_timeout(left)
                    .map_err(|error| match error {
                        std::sync::mpsc::RecvTimeoutError::Timeout => {
                            TerminalError::Timeout(format!(
                                "no answer to {req_type} within {} s",
                                CONTROL_CALL_TIMEOUT.as_secs()
                            ))
                        }
                        std::sync::mpsc::RecvTimeoutError::Disconnected => {
                            TerminalError::DaemonUnavailable(
                                "the daemon closed the control connection".into(),
                            )
                        }
                    })?;
            if reply_id.as_deref() != Some(id.as_str()) {
                // The daemon may interleave other lines (e.g. responses to fire-and-forget
                // requests); a client waits for its own id, exactly like the vendored CLI.
                continue;
            }
            if reply["ok"] != Value::Bool(true) {
                let message = reply["error"]
                    .as_str()
                    .unwrap_or("unknown error")
                    .to_string();
                return Err(TerminalError::Remote(message));
            }
            return Ok(reply["payload"].clone());
        }
    }

    /// Health probe.
    pub fn ping(&mut self) -> Result<()> {
        let reply = self.call("ping", json!({}))?;
        if reply["pong"] == Value::Bool(true) {
            Ok(())
        } else {
            Err(TerminalError::Protocol(
                "daemon ping did not answer pong".into(),
            ))
        }
    }

    /// List sessions under a filter.
    pub fn list_sessions(&mut self, filter: &ListFilter) -> Result<Vec<SessionSummary>> {
        if filter.workspace.is_some() {
            self.caps.require("workspace-tag")?;
        }
        let payload = self.call("listSessions", filter.to_payload())?;
        serde_json::from_value(payload["sessions"].clone())
            .map_err(|err| TerminalError::Protocol(format!("invalid listSessions payload: {err}")))
    }

    /// Create or attach a session.
    pub fn create_or_attach(&mut self, request: &CreateRequest) -> Result<AttachResult> {
        if request.workspace.is_some() {
            self.caps.require("workspace-tag")?;
        }
        let mut payload = json!({
            "sessionId": request.session.as_str(),
            "cols": request.geometry.cols,
            "rows": request.geometry.rows,
        });
        if let Some(ref cwd) = request.cwd {
            payload["cwd"] = Value::String(cwd.clone());
        }
        if let Some(ref command) = request.command {
            payload["command"] = Value::String(command.clone());
        }
        if let Some(ref argv) = request.argv {
            self.caps.require("exec-argv-v1")?;
            payload["argv"] = Value::Array(argv.iter().cloned().map(Value::String).collect());
        }
        if !request.env.is_empty() {
            let mut env = serde_json::Map::new();
            for (key, value) in &request.env {
                env.insert(key.clone(), Value::String(value.clone()));
            }
            payload["env"] = Value::Object(env);
        }
        if !request.env_to_delete.is_empty() {
            payload["envToDelete"] = Value::Array(
                request
                    .env_to_delete
                    .iter()
                    .cloned()
                    .map(Value::String)
                    .collect(),
            );
        }
        if let Some(ref workspace) = request.workspace {
            payload["workspace"] = Value::String(workspace.clone());
        }
        if request.attach_only {
            payload["attachOnly"] = Value::Bool(true);
        }
        let reply = self.call("createOrAttach", payload)?;
        serde_json::from_value(reply).map_err(|err| {
            TerminalError::Protocol(format!("invalid createOrAttach payload: {err}"))
        })
    }

    /// Fire-and-forget input (the daemon answers nothing; typing never waits for an echo).
    pub fn write(&mut self, session: &TermSessionId, data: &str) -> Result<()> {
        self.next_id += 1;
        let id = format!("notify_{}", self.next_id);
        let envelope = json!({
            "id": id,
            "type": "write",
            "payload": { "sessionId": session.as_str(), "data": data }
        });
        write_ndjson_line(&mut self.writer, &envelope)
            .map_err(|err| TerminalError::Protocol(format!("write input: {err}")))
    }

    /// Resize a session; the daemon clamps 1..=1000.
    pub fn resize(&mut self, session: &TermSessionId, geometry: Geometry) -> Result<()> {
        let mut payload = json!({
            "sessionId": session.as_str(),
            "cols": geometry.cols,
            "rows": geometry.rows,
        });
        if session.as_str().is_empty() {
            payload["sessionId"] = Value::Null;
        }
        self.call("resize", payload).map(|_| ())
    }

    /// Detach from a session without killing it (drop a pane, quit the app).
    pub fn detach(&mut self, session: &TermSessionId) -> Result<()> {
        self.call("detach", json!({ "sessionId": session.as_str() }))
            .map(|_| ())
    }

    /// Kill a session, optionally fenced with `expected_incarnation_id` so a reused id is never
    /// killed by mistake.
    pub fn kill(
        &mut self,
        session: &TermSessionId,
        expected_incarnation_id: Option<&str>,
    ) -> Result<KillOutcome> {
        let mut payload = json!({ "sessionId": session.as_str() });
        if let Some(expected) = expected_incarnation_id {
            payload["expectedIncarnationId"] = Value::String(expected.to_string());
        }
        let reply = self.call("kill", payload)?;
        if let Some(outcome) = reply["outcome"].as_str() {
            return Ok(match outcome {
                "ended" => KillOutcome::Ended,
                "already_exited" => KillOutcome::AlreadyExited,
                "refused" => KillOutcome::Refused(
                    reply["reason"]
                        .as_str()
                        .unwrap_or("unspecified")
                        .to_string(),
                ),
                other => {
                    return Err(TerminalError::Protocol(format!(
                        "unknown kill outcome `{other}`"
                    )));
                }
            });
        }
        Ok(KillOutcome::Ended)
    }

    /// Fetch a snapshot (full or the rendered visible projection).
    ///
    /// The daemon wraps the snapshot in `{snapshot: …}`; a `null` there means the session is gone,
    /// which this maps to [`TerminalError::SessionNotFound`] rather than an empty snapshot.
    pub fn get_snapshot(
        &mut self,
        session: &TermSessionId,
        visible_projection: bool,
    ) -> Result<Value> {
        let reply = self.call(
            "getSnapshot",
            json!({ "sessionId": session.as_str(), "visibleProjection": visible_projection }),
        )?;
        let snapshot = reply.get("snapshot").cloned().unwrap_or(reply);
        if snapshot.is_null() {
            return Err(TerminalError::SessionNotFound(session.to_string()));
        }
        Ok(snapshot)
    }

    /// Fetch the full snapshot as the typed view.
    pub fn snapshot(&mut self, session: &TermSessionId) -> Result<SnapshotView> {
        let payload = self.get_snapshot(session, false)?;
        serde_json::from_value(payload)
            .map_err(|err| TerminalError::Protocol(format!("invalid snapshot payload: {err}")))
    }

    /// Drain the pending-output checkpoint.
    pub fn take_pending_output(&mut self, session: &TermSessionId) -> Result<PendingOutput> {
        let payload = self.call(
            "takePendingOutput",
            json!({ "sessionId": session.as_str(), "includeSnapshot": false }),
        )?;
        serde_json::from_value(payload)
            .map_err(|err| TerminalError::Protocol(format!("invalid pending output: {err}")))
    }

    /// Fetch a session's transcript.
    pub fn transcript(&mut self, session: &TermSessionId) -> Result<TranscriptView> {
        let payload = self.call("getTranscript", json!({ "sessionId": session.as_str() }))?;
        serde_json::from_value(payload)
            .map_err(|err| TerminalError::Protocol(format!("invalid transcript payload: {err}")))
    }

    /// Ask the daemon to retire once no session is live (never forcibly).
    pub fn shutdown_if_idle(&mut self) -> Result<bool> {
        let reply = self.call("shutdownIfIdle", json!({}))?;
        Ok(reply["retiring"]
            .as_bool()
            .or_else(|| reply["ok"].as_bool())
            .unwrap_or(false))
    }
}

fn read_line_value(reader: &mut BufReader<DaemonReadHalf>) -> Result<Value> {
    let mut buffer = Vec::new();
    let line = read_bounded_line(reader, &mut buffer, MAX_FRAME_BYTES)
        .map_err(|err| TerminalError::Protocol(format!("read from daemon: {err}")))?;
    let line = line.ok_or_else(|| {
        TerminalError::DaemonUnavailable("the daemon closed the control connection".into())
    })?;
    serde_json::from_str(line.trim())
        .map_err(|err| TerminalError::Protocol(format!("invalid daemon JSON: {err}")))
}

/// A push-only stream connection. `next_frame` blocks on the socket; the shell runs it on its own
/// reader thread and the engine does not open one at all.
pub struct StreamClient {
    reader: BufReader<DaemonReadHalf>,
    session_hint: Option<TermSessionId>,
}

impl StreamClient {
    /// Connect a stream for the same `clientId` as an authenticated control connection.
    pub fn connect(paths: &TerminalPaths, client_id: &str) -> Result<Self> {
        let record = paths.pid_record();
        let endpoint = paths.endpoint_for(record.as_ref());
        let token_path = paths.token_path_for(record.as_ref());
        let token = read_token_at(&token_path)?;
        Self::connect_endpoint(&endpoint, &token, client_id)
    }

    /// Explicit-endpoint form.
    pub fn connect_endpoint(endpoint: &str, token: &str, client_id: &str) -> Result<Self> {
        let stream = connect_endpoint_str(endpoint)?;
        let (read_half, mut write_half) = stream
            .into_split()
            .map_err(|err| TerminalError::Protocol(format!("split stream connection: {err}")))?;
        let hello = hello_message(client_id, token, "stream", Some(BINARY_STREAM_FRAMING));
        write_ndjson_line(&mut write_half, &hello).map_err(|err| {
            TerminalError::DaemonUnavailable(format!("write stream hello: {err}"))
        })?;
        let mut reader = BufReader::new(read_half);
        let mut buffer = Vec::new();
        let line = read_bounded_line(&mut reader, &mut buffer, MAX_FRAME_BYTES)
            .map_err(|err| TerminalError::DaemonUnavailable(format!("read stream hello: {err}")))?
            .ok_or_else(|| {
                TerminalError::DaemonUnavailable("daemon closed the stream connection".into())
            })?;
        let reply: Value = serde_json::from_str(line.trim())
            .map_err(|err| TerminalError::Protocol(format!("invalid stream hello: {err}")))?;
        if reply["ok"] != Value::Bool(true) {
            return Err(TerminalError::DaemonUnavailable(
                reply["error"]
                    .as_str()
                    .unwrap_or("daemon refused the stream hello")
                    .to_string(),
            ));
        }
        if reply["streamFraming"].as_str() != Some(BINARY_STREAM_FRAMING) {
            return Err(TerminalError::Protocol(
                "daemon did not confirm binary-v1 stream framing".into(),
            ));
        }
        // The write half is only needed for the Hello; dropping it leaves the stream push-only.
        drop(write_half);
        Ok(Self {
            reader,
            session_hint: None,
        })
    }

    /// The session this stream is expected to carry (a hint for the shell's diagnostics only).
    pub fn set_session_hint(&mut self, session: TermSessionId) {
        self.session_hint = Some(session);
    }

    /// The hint set by [`StreamClient::set_session_hint`].
    #[must_use]
    pub fn session_hint(&self) -> Option<&TermSessionId> {
        self.session_hint.as_ref()
    }

    /// Block for the next frame. `None` means the daemon closed the stream cleanly.
    pub fn next_frame(&mut self) -> Result<Option<StreamFrame>> {
        read_stream_frame(&mut self.reader)
    }
}

/// A probe result for "attach before spawn": whether a daemon answers, and its identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DaemonPresence {
    /// The negotiated capabilities of the daemon that answered.
    pub caps: DaemonCaps,
    /// The client id used for the probe (the daemon records it as a control client until it closes).
    pub client_id: String,
}

/// Try to reach the daemon at `paths` and ping it. `None` means "nothing answered" — the caller may
/// spawn. This is the **attach-before-spawn** order: only a daemon that does not answer is spawned.
pub fn probe_daemon(paths: &TerminalPaths, client_id: &str) -> Option<DaemonPresence> {
    let mut client = ControlClient::connect(paths, client_id).ok()?;
    client.ping().ok()?;
    Some(DaemonPresence {
        caps: client.caps().clone(),
        client_id: client.client_id().to_string(),
    })
}

/// The endpoint string may be a Unix socket path or a Windows named pipe; `connect_endpoint` accepts
/// both, so this is the one place the platform difference is hidden.
fn connect_endpoint_str(endpoint: &str) -> Result<DaemonStream> {
    connect_endpoint(endpoint).map_err(|err| {
        TerminalError::DaemonUnavailable(format!("no daemon listening at {endpoint}: {err}"))
    })
}

fn read_token_at(path: &Path) -> Result<Zeroizing<String>> {
    let raw = std::fs::read_to_string(path).map_err(|err| {
        TerminalError::DaemonUnavailable(format!("no daemon token at {}: {err}", path.display()))
    })?;
    let token = raw.trim().to_string();
    if token.is_empty() {
        return Err(TerminalError::DaemonUnavailable(format!(
            "empty daemon token at {}",
            path.display()
        )));
    }
    Ok(Zeroizing::new(token))
}

/// The path of the pid record for diagnostics (never a secret).
#[must_use]
pub fn pid_record_path(paths: &TerminalPaths) -> PathBuf {
    paths.pid_path.clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot() -> SnapshotView {
        SnapshotView {
            snapshot_ansi: "GRID".into(),
            scrollback_ansi: "SCROLL".into(),
            rehydrate_sequences: "MODES".into(),
            frame_restore_ansi: Some("FRAME".into()),
            output_sequence: Some(946),
            cols: 80,
            rows: 24,
            cwd: Some("/tmp".into()),
            last_title: None,
        }
    }

    #[test]
    fn the_restore_seed_order_is_modes_then_grid_then_frame() {
        let seed = restore_seed(&snapshot());
        assert_eq!(seed, "MODESGRIDFRAME");
        assert!(seed.find("MODES").unwrap() < seed.find("GRID").unwrap());
        assert!(seed.find("GRID").unwrap() < seed.find("FRAME").unwrap());
        let mut without_frame = snapshot();
        without_frame.frame_restore_ansi = None;
        assert_eq!(restore_seed(&without_frame), "MODESGRID");
    }

    #[test]
    fn data_frames_at_or_below_the_snapshot_watermark_are_dropped() {
        assert!(
            !should_forward(946, Some(946)),
            "the snapshot's own last seq"
        );
        assert!(!should_forward(900, Some(946)));
        assert!(should_forward(947, Some(946)));
        assert!(
            should_forward(1, None),
            "no snapshot means forward everything"
        );
    }

    #[test]
    fn the_list_filter_encodes_the_workspace_semantics() {
        let all = ListFilter::all().to_payload();
        assert_eq!(all["includeExited"], false);
        assert!(
            all.get("workspace").is_none(),
            "an unfiltered query carries no tag"
        );
        let scoped = ListFilter {
            include_exited: true,
            workspace: Some("ws-alpha".into()),
            include_untagged: true,
        };
        let payload = scoped.to_payload();
        assert_eq!(payload["workspace"], "ws-alpha");
        assert_eq!(payload["includeUntagged"], true);
        assert_eq!(payload["includeExited"], true);
    }

    #[test]
    fn a_create_request_validates_the_workspace_locally() {
        let session = TermSessionId::mint();
        let request = CreateRequest::shell(session, Geometry::default_pane(), None);
        assert!(request.workspace.is_none());
        let tagged = request
            .clone()
            .with_workspace("ws-alpha")
            .expect("valid tag");
        assert_eq!(tagged.workspace.as_deref(), Some("ws-alpha"));
        assert!(request.with_workspace("not-a-tag").is_err());
    }

    #[test]
    fn session_summaries_apply_the_workspace_visibility_rule() {
        let summary = SessionSummary {
            session_id: TermSessionId::mint().into_string(),
            incarnation_id: "inc".into(),
            state: "running".into(),
            shell_state: "ready".into(),
            is_alive: true,
            pid: Some(1),
            cwd: None,
            cols: 80,
            rows: 24,
            created_at: 0,
            command_line: String::new(),
            exit_code: None,
            ended_at_ms: None,
            declared_status: None,
            status_source: "heuristic".into(),
            recording_bytes: 0,
            recording_truncated: false,
            workspace: Some("ws-alpha".into()),
            foreground_process: None,
        };
        assert!(summary.in_workspace("ws-alpha", false));
        assert!(!summary.in_workspace("ws-beta", false));
        let untagged = SessionSummary {
            workspace: None,
            ..summary.clone()
        };
        assert!(!untagged.in_workspace("ws-alpha", false));
        assert!(untagged.in_workspace("ws-alpha", true));
    }

    #[test]
    fn a_malformed_session_id_in_a_summary_is_a_protocol_error() {
        let summary = SessionSummary {
            session_id: "sess-not-a-term-id".into(),
            incarnation_id: "inc".into(),
            state: "running".into(),
            shell_state: "ready".into(),
            is_alive: true,
            pid: None,
            cwd: None,
            cols: 80,
            rows: 24,
            created_at: 0,
            command_line: String::new(),
            exit_code: None,
            ended_at_ms: None,
            declared_status: None,
            status_source: "heuristic".into(),
            recording_bytes: 0,
            recording_truncated: false,
            workspace: None,
            foreground_process: None,
        };
        assert!(summary.term_id().is_err());
    }
}
