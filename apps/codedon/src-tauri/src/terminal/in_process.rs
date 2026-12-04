//! The **in-process PTY fallback**: a real pseudo-terminal owned by the shell process.
//!
//! When no `codedon-terminald` executable can be resolved (or the daemon dies before a new session
//! is created), the shell still has to give the user a real terminal instead of a dead panel. This
//! module is that backend, and it is deliberately *not* a fake daemon:
//!
//! - it spawns the same vendored PTY machinery the daemon uses
//!   ([`codedon_terminald::session::PtySession`] from `vendor/terminald`: `portable-pty` for the
//!   console and `alacritty_terminal` for the authoritative grid), so a program sees a real TTY;
//! - sessions live in **this process** and are gone when the shell exits — the diagnostics line says
//!   so, and a restore record replayed after a restart shows the "processes are gone" path;
//! - the session's output and lifecycle are **journaled** ([`super::fallback_journal`]) to
//!   `<app-data>/terminal/fallback/<session>/`, so after a restart the output is offered back as
//!   **read-only scrollback** with no fake reattach; Reopen starts a fresh session;
//! - attention is a **documented heuristic** ([`super::attention`]), labelled as such everywhere;
//! - nothing here hands a PTY over or claims the daemon's multi-client/durable semantics. A live
//!   **daemon** session is never touched by this module; fallback applies to new sessions only.
//!
//! The byte path is the shell's usual one: a subscriber receives decoded output (the vendored
//! session does the UTF-8 framing exactly as it does for the daemon) and the pane pump coalesces it
//! onto the raw Tauri Channel. Reattach inside the same process seeds the renderer from the vendored
//! emulator's snapshot (rehydrate → grid → frame restore) and filters data at or below its
//! watermark, the same double-print rule the daemon snapshot uses.
//!
//! ## Multiple subscribers
//!
//! The vendored session has exactly one output thread; [`Broadcaster`] fans every event out to every
//! attached subscriber (each pane gets its own `Receiver`), and each event is delivered **once** per
//! subscriber. A subscriber that goes away is pruned on the next event. Closing a fallback session
//! is the manager's decision (explicit kill, or the last pane detaching); this module never closes a
//! session because one subscriber detached.

use std::collections::BTreeMap;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use codedon_model::TermSessionId;
use codedon_terminal::client::{SessionSummary, SnapshotView, TranscriptView};
use codedon_terminal::layout::Geometry;
use codedon_terminal::{Result, TerminalError};
use codedon_terminald::protocol::CreateOrAttachPayload;
use codedon_terminald::session::{PtySession, StreamEvent};

use super::attention::{AttentionFact, AttentionTracker};
use super::fallback_journal::{FallbackJournal, FallbackJournals, JournalStats, LaunchFacts};

/// The diagnostics word the fallback reports (`backend: in-process`).
pub(crate) const BACKEND: &str = "in-process";
/// How many in-process sessions the shell keeps before pruning the oldest exited one.
pub(crate) const SESSION_LIMIT: usize = 32;

/// One event the vendored PTY session emits to every attached pane pump.
#[derive(Debug, Clone)]
pub(crate) enum InProcessEvent {
    /// Decoded terminal output with the session's output sequence (UTF-16 units, like the daemon).
    Data { data: String, seq: u64 },
    /// The child exited with this code.
    Exit { code: i32 },
}

/// Fan-out from the session's single output thread to every attached pane pump.
#[derive(Default)]
struct Broadcaster {
    subscribers: Mutex<Vec<Sender<InProcessEvent>>>,
}

impl Broadcaster {
    fn subscribe(&self) -> Receiver<InProcessEvent> {
        let (sender, receiver) = mpsc::channel();
        let mut subscribers = self
            .subscribers
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        subscribers.push(sender);
        receiver
    }

    fn send(&self, event: InProcessEvent) {
        let mut subscribers = self
            .subscribers
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        subscribers.retain(|subscriber| subscriber.send(event.clone()).is_ok());
    }

    /// How many subscribers currently receive events (the fan-out test).
    #[cfg(test)]
    fn subscriber_count(&self) -> usize {
        self.subscribers
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .len()
    }
}

/// The outcome of waiting for a fallback child to exit. `Exited(None)` means the child is gone but
/// its exit status was not observed yet (e.g. a killed process) — that is still a satisfied wait,
/// just with no code to report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExitWait {
    /// The child exited; the exit code when the session observed it.
    Exited(Option<i32>),
    /// The timeout elapsed while the child was still alive.
    TimedOut,
}

/// Everything needed to relaunch this session as a fresh one (same argv/cwd/env), journaled so it
/// survives a restart and used verbatim by the Promote/Relaunch path.
#[derive(Debug, Clone, Default)]
pub(crate) struct LaunchSpec {
    /// The launch cwd.
    pub(crate) cwd: Option<String>,
    /// The platform-shell `command`, when the session was launched that way.
    pub(crate) command: Option<String>,
    /// The verbatim argv, when the session was launched that way.
    pub(crate) argv: Option<Vec<String>>,
    /// The extra environment the session was launched with.
    pub(crate) env: Option<BTreeMap<String, String>>,
    /// The workspace tag.
    pub(crate) workspace: Option<String>,
}

/// One in-process PTY session: the vendored session plus the shell's fan-out, journal and workspace
/// tag.
pub(crate) struct InProcessSession {
    /// The caller-minted durable id (used for the pane identity while the process lives).
    pub(crate) session: TermSessionId,
    /// The workspace tag the session was created for (opaque scope label, like the daemon's).
    pub(crate) workspace: Option<String>,
    /// The vendored PTY/emulator session.
    inner: Arc<PtySession>,
    /// Fan-out to attached pane pumps.
    broadcaster: Arc<Broadcaster>,
    /// The durable journal (absent only when the journal root could not be used).
    journal: Option<Arc<FallbackJournal>>,
    /// The documented attention heuristic's state.
    attention: Arc<Mutex<AttentionTracker>>,
    /// The launch facts (Reopen / Relaunch preserve them).
    launch: LaunchSpec,
}

impl InProcessSession {
    /// Spawn a real PTY in this process.
    ///
    /// `argv` is exec'd verbatim (no shell, no splitting) and takes precedence; otherwise
    /// `command` is run through the platform shell exactly as the daemon's shell/command form does.
    /// The two forms are mutually exclusive, as on the daemon's `createOrAttach`.
    ///
    /// `journals` is the fallback journal root; when it is `None` (or a journal cannot be opened)
    /// the terminal still works and the diagnostics say journaling is unavailable.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn spawn(
        session: TermSessionId,
        geometry: Geometry,
        cwd: Option<String>,
        command: Option<String>,
        argv: Option<Vec<String>>,
        env: Option<std::collections::HashMap<String, String>>,
        workspace: Option<String>,
        journals: Option<Arc<FallbackJournals>>,
    ) -> Result<Arc<Self>> {
        if command.is_some() && argv.is_some() {
            return Err(TerminalError::Invalid(
                "terminal_attach: `command` and `argv` are mutually exclusive; send one form"
                    .into(),
            ));
        }
        if let Some(ref argv) = argv {
            if argv.is_empty() {
                return Err(TerminalError::Invalid(
                    "terminal_attach: `argv` must not be empty".into(),
                ));
            }
            if argv[0].is_empty() {
                return Err(TerminalError::Invalid(
                    "terminal_attach: `argv[0]` must not be empty".into(),
                ));
            }
        }
        let env: Option<BTreeMap<String, String>> =
            env.map(|map| map.into_iter().collect::<BTreeMap<_, _>>());
        let launch = LaunchSpec {
            cwd: cwd.clone(),
            command: command.clone(),
            argv: argv.clone(),
            env: env.clone(),
            workspace: workspace.clone(),
        };
        let mut request = json!({
            "sessionId": session.as_str(),
            "cols": geometry.cols,
            "rows": geometry.rows,
        });
        if let Some(ref cwd) = cwd {
            request["cwd"] = Value::String(cwd.clone());
        }
        if let Some(ref command) = command {
            request["command"] = Value::String(command.clone());
        }
        if let Some(ref argv) = argv {
            request["argv"] = Value::Array(argv.iter().cloned().map(Value::String).collect());
        }
        if let Some(ref env) = env {
            if !env.is_empty() {
                let object = env
                    .iter()
                    .map(|(key, value)| (key.clone(), Value::String(value.clone())))
                    .collect::<serde_json::Map<_, _>>();
                request["env"] = Value::Object(object);
            }
        }
        if let Some(ref workspace) = workspace {
            request["workspace"] = Value::String(workspace.clone());
        }
        let payload: CreateOrAttachPayload = serde_json::from_value(request)
            .map_err(|error| TerminalError::Invalid(format!("in-process PTY request: {error}")))?;

        // The journal exists before the PTY so no early output is lost; the vendored session's
        // incarnation id/pid are filled in right after a successful spawn.
        let journal = journals.as_deref().and_then(|journals| {
            journals.create(&LaunchFacts {
                session_id: session.as_str().to_string(),
                incarnation_id: "pending".to_string(),
                pid: None,
                cwd: cwd.clone(),
                command_line: initial_command_line(command.as_deref(), argv.as_deref()),
                argv: argv.clone(),
                command: command.clone(),
                env: env.clone(),
                workspace: workspace.clone(),
                cols: geometry.cols,
                rows: geometry.rows,
                started_at_ms: unix_ms(),
            })
        });

        let attention = Arc::new(Mutex::new(AttentionTracker::default()));
        let broadcaster = Arc::new(Broadcaster::default());
        let sink_broadcaster = broadcaster.clone();
        let sink_attention = attention.clone();
        let sink_journal = journal.clone();
        let sink: codedon_terminald::session::StreamSink = Arc::new(move |event| match event {
            StreamEvent::Data { data, seq, .. } => {
                if let Ok(mut tracker) = sink_attention.lock() {
                    tracker.observe(&data, Instant::now());
                }
                if let Some(journal) = &sink_journal {
                    journal.append(data.as_bytes());
                }
                sink_broadcaster.send(InProcessEvent::Data { data, seq });
            }
            StreamEvent::Exit { code, .. } => {
                let fact = sink_attention
                    .lock()
                    .map(|mut tracker| {
                        tracker.note_exit(code, unix_ms());
                        tracker.fact()
                    })
                    .unwrap_or(None);
                if let Some(journal) = &sink_journal {
                    match &fact {
                        Some(fact) => journal.set_attention(fact),
                        // A clean exit clears an earlier (now stale) heuristic flag.
                        None => journal.clear_attention(),
                    }
                    journal.note_exit(code);
                }
                sink_broadcaster.send(InProcessEvent::Exit { code });
            }
            _ => {}
        });
        let inner =
            PtySession::spawn(&payload, None, sink, Arc::new(|_, _| {})).map_err(|error| {
                if let Some(journal) = &journal {
                    journal.set_final_state("failed");
                    journal.finalize("failed", None, None);
                }
                TerminalError::Protocol(format!("in-process PTY fallback could not start: {error}"))
            })?;
        if let Some(journal) = &journal {
            journal.set_running(&inner.incarnation_id, inner.pid, &inner.command_line);
        }
        Ok(Arc::new(Self {
            session,
            workspace,
            inner,
            broadcaster,
            journal,
            attention,
            launch,
        }))
    }

    /// The vendored session's incarnation fence id (the daemon's incarnation analog).
    pub(crate) fn incarnation_id(&self) -> &str {
        &self.inner.incarnation_id
    }

    /// Subscribe a pane pump to output. Called before the snapshot is taken so no chunk between the
    /// snapshot and the subscription is lost (the pump filters at the watermark).
    pub(crate) fn subscribe(&self) -> Receiver<InProcessEvent> {
        self.broadcaster.subscribe()
    }

    /// How many subscribers this session currently fans out to (diagnostics and the fan-out test).
    #[cfg(test)]
    pub(crate) fn subscriber_count(&self) -> usize {
        self.broadcaster.subscriber_count()
    }

    /// Write input bytes to the PTY. Typing clears a heuristic attention flag (a human acted).
    pub(crate) fn write(&self, data: &str) -> Result<()> {
        if let Ok(mut tracker) = self.attention.lock() {
            tracker.clear_for_input();
        }
        if let Some(journal) = &self.journal {
            // The record is rewritten only when a fact was actually stored, so typing is not a
            // journal-write loop.
            journal.clear_attention();
        }
        self.inner
            .write_raw(data.as_bytes())
            .map_err(|error| TerminalError::Protocol(format!("in-process PTY write: {error}")))
    }

    /// Resize the real PTY (and the vendored emulator's grid).
    pub(crate) fn resize(&self, geometry: Geometry) -> Result<()> {
        self.inner
            .resize(geometry.cols, geometry.rows)
            .map_err(|error| TerminalError::Protocol(format!("in-process PTY resize: {error}")))
    }

    /// Terminate the child process and its process group (close a tab).
    pub(crate) fn kill(&self) {
        self.inner.kill();
    }

    /// Whether the child is still running.
    pub(crate) fn is_alive(&self) -> bool {
        self.inner.is_alive()
    }

    /// The vendored session's authoritative snapshot. Reattach uses it as the renderer seed.
    pub(crate) fn snapshot_view(&self) -> SnapshotView {
        let snapshot = self.inner.get_snapshot(None);
        SnapshotView {
            snapshot_ansi: snapshot.snapshot_ansi,
            scrollback_ansi: snapshot.scrollback_ansi,
            rehydrate_sequences: snapshot.rehydrate_sequences,
            frame_restore_ansi: snapshot.frame_restore_ansi,
            output_sequence: snapshot.output_sequence,
            cols: snapshot.cols,
            rows: snapshot.rows,
            cwd: snapshot.cwd,
            last_title: snapshot.last_title,
        }
    }

    /// The one-line diagnostics/status facts for this session.
    pub(crate) fn summary(&self) -> SessionSummary {
        let (cols, rows) = self.inner.size();
        let alive = self.is_alive();
        let transcript = self.inner.get_transcript();
        SessionSummary {
            session_id: self.session.as_str().to_string(),
            incarnation_id: self.inner.incarnation_id.clone(),
            state: if alive {
                "running".into()
            } else {
                "exited".into()
            },
            shell_state: "ready".into(),
            is_alive: alive,
            pid: self.inner.pid,
            cwd: self.inner.cwd(),
            cols,
            rows,
            created_at: self.inner.created_at,
            command_line: self.inner.command_line.clone(),
            exit_code: transcript.exit_code,
            ended_at_ms: transcript.ended_at_ms,
            declared_status: self
                .inner
                .declared_status()
                .map(|status| status.key().to_string()),
            status_source: if self.inner.declared_status().is_some() {
                "declared".into()
            } else {
                "heuristic".into()
            },
            recording_bytes: transcript.bytes,
            recording_truncated: transcript.truncated,
            workspace: self.workspace.clone(),
            foreground_process: self.inner.foreground_process_name(),
        }
    }

    /// The bounded raw recording, as the shell's transcript view shape.
    pub(crate) fn transcript(&self) -> TranscriptView {
        let transcript = self.inner.get_transcript();
        TranscriptView {
            session_id: transcript.session_id,
            incarnation_id: transcript.incarnation_id,
            cwd: transcript.cwd,
            command_line: transcript.command_line,
            cols: transcript.cols,
            rows: transcript.rows,
            started_at_ms: transcript.started_at_ms,
            ended_at_ms: transcript.ended_at_ms,
            exit_code: transcript.exit_code,
            is_alive: transcript.is_alive,
            data: transcript.data,
            bytes: transcript.bytes,
            total_bytes: transcript.total_bytes,
            truncated: transcript.truncated,
            alt_screen_seen: transcript.alt_screen_seen,
            alt_screen_active: transcript.alt_screen_active,
        }
    }

    /// The current output sequence (`terminal_wait --for idle` uses it).
    fn output_sequence(&self) -> u64 {
        self.inner.get_visible_projection_snapshot().output_sequence
    }

    /// The documented heuristic's current attention fact, if any.
    ///
    /// Evaluation happens here (not on the output thread) and is quiet-gated inside the tracker: a
    /// busy stream cannot latch a status word. The fact is labelled `certainty: "heuristic"`; it is
    /// never a declared status. A change is also written to the journal so a restart's history can
    /// report it.
    pub(crate) fn attention(&self) -> Option<AttentionFact> {
        let fact = self
            .attention
            .lock()
            .map(|mut tracker| tracker.evaluate(Instant::now(), unix_ms()))
            .unwrap_or(None);
        if let (Some(journal), Some(fact)) = (&self.journal, &fact) {
            journal.set_attention(fact);
        }
        fact
    }

    /// The launch facts (Reopen/Relaunch preserve them verbatim).
    pub(crate) fn launch(&self) -> &LaunchSpec {
        &self.launch
    }

    /// The geometry the session is currently at (a relaunch keeps the same size).
    pub(crate) fn geometry(&self) -> Geometry {
        let (cols, rows) = self.inner.size();
        Geometry::new(cols, rows)
            .unwrap_or_else(|_| Geometry::new(80, 24).expect("default geometry"))
    }

    /// The journal directory, when journaling is active.
    pub(crate) fn journal_dir(&self) -> Option<String> {
        self.journal
            .as_ref()
            .map(|journal| journal.dir().to_string_lossy().into_owned())
    }

    /// The journal counters, when journaling is active.
    pub(crate) fn journal_stats(&self) -> Option<JournalStats> {
        self.journal.as_ref().map(|journal| journal.stats())
    }

    /// Mark the state a later finalize must report (`closed`, `killed`, `promoted`, `app-exit`).
    pub(crate) fn mark_final_state(&self, state: &str) {
        if let Some(journal) = &self.journal {
            journal.set_final_state(state);
        }
    }

    /// Finalize the journal with the recorded override (idempotent; used by the close/kill/promote
    /// and app-exit paths so a record is never left `running` when the session is over).
    pub(crate) fn finalize_journal(&self, state: &str) {
        if let Some(journal) = &self.journal {
            journal.finalize_with_override(state);
        }
    }

    /// Prepare the journal for a promotion: the record will say `promoted` and name the daemon session
    /// that replaced this fallback PTY (recorded before the kill so a racing exit still writes it).
    pub(crate) fn prepare_promotion(&self, successor_session_id: &str) {
        if let Some(journal) = &self.journal {
            journal.set_final_state("promoted");
            journal.set_successor(successor_session_id);
        }
    }

    /// Wait until the child exits or the timeout elapses.
    pub(crate) fn wait_exit(&self, timeout: Duration) -> ExitWait {
        let deadline = Instant::now() + timeout;
        loop {
            if !self.is_alive() {
                return ExitWait::Exited(self.inner.get_transcript().exit_code);
            }
            if Instant::now() >= deadline {
                return ExitWait::TimedOut;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// Wait until output has been quiet for `idle_ms`, or the timeout elapses. Returns the sequence
    /// observed and the quiet window, or `None` on timeout.
    pub(crate) fn wait_idle(&self, timeout: Duration, idle_ms: u64) -> Option<(u64, u64)> {
        let deadline = Instant::now() + timeout;
        let mut last_sequence = self.output_sequence();
        let mut quiet_since = Instant::now();
        loop {
            std::thread::sleep(Duration::from_millis(50));
            let sequence = self.output_sequence();
            if sequence != last_sequence {
                last_sequence = sequence;
                quiet_since = Instant::now();
            } else if quiet_since.elapsed() >= Duration::from_millis(idle_ms) {
                return Some((sequence, idle_ms));
            }
            if Instant::now() >= deadline {
                return None;
            }
        }
    }

    /// Wait until the documented heuristic raises attention, the child exits, or the timeout
    /// elapses. The returned fact is the heuristic's, labelled as such; `None` is a timeout/clean
    /// exit, never a certainty claim.
    pub(crate) fn wait_attention(&self, timeout: Duration) -> Option<AttentionFact> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(fact) = self.attention() {
                return Some(fact);
            }
            if !self.is_alive() {
                return self.attention();
            }
            if Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// When the session was created (Unix ms), for the oldest-exited prune.
    pub(crate) fn created_at(&self) -> u64 {
        self.inner.created_at
    }
}

/// The command line a journal starts with (before the vendored session reports its own).
fn initial_command_line(command: Option<&str>, argv: Option<&[String]>) -> String {
    if let Some(argv) = argv {
        return argv.join(" ");
    }
    command.unwrap_or("the platform shell").to_string()
}

fn unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use codedon_terminal::layout::Geometry;
    use std::time::Duration;

    fn session_id() -> TermSessionId {
        TermSessionId::mint()
    }

    fn geometry() -> Geometry {
        Geometry::new(80, 24).expect("geometry")
    }

    /// The cross-platform argv for "run this program and exit". `argv[0]` is always verbatim.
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

    fn collect_until_exit(
        session: &Arc<InProcessSession>,
        receiver: &Receiver<InProcessEvent>,
        timeout: Duration,
    ) -> (String, Option<i32>) {
        let deadline = Instant::now() + timeout;
        let mut output = String::new();
        let mut exit = None;
        while exit.is_none() && Instant::now() < deadline {
            match receiver.recv_timeout(Duration::from_millis(100)) {
                Ok(InProcessEvent::Data { data, .. }) => output.push_str(&data),
                Ok(InProcessEvent::Exit { code }) => exit = Some(code),
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if !session.is_alive() {
                        // The exit event may be racing the timeout; fall back to the session facts.
                        exit = Some(session.inner.get_transcript().exit_code.unwrap_or(0));
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        (output, exit)
    }

    fn spawn_with_journal(
        argv: Vec<String>,
        journals: Option<Arc<FallbackJournals>>,
    ) -> (Arc<InProcessSession>, Receiver<InProcessEvent>) {
        let session = InProcessSession::spawn(
            session_id(),
            geometry(),
            None,
            None,
            Some(argv),
            None,
            None,
            journals,
        )
        .expect("spawn in-process pty");
        let receiver = session.subscribe();
        (session, receiver)
    }

    fn journal_root(name: &str) -> (tempfile::TempDir, Arc<FallbackJournals>) {
        let dir = tempfile::tempdir().expect("tempdir");
        let journals = FallbackJournals::open(
            dir.path().join(name),
            format!("test-instance-{}", session_id().body()),
        );
        (dir, journals)
    }

    #[test]
    fn an_argv_is_exec_d_verbatim_and_its_output_reaches_a_subscriber() {
        let (session, receiver) = spawn_with_journal(echo_argv("codedon-pty-fallback"), None);
        let (output, exit) = collect_until_exit(&session, &receiver, Duration::from_secs(20));
        assert!(
            output.contains("codedon-pty-fallback"),
            "output must carry the verbatim argv's marker: {output:?}"
        );
        assert_eq!(exit, Some(0), "a successful command exits 0");
    }

    #[test]
    fn input_reaches_the_pty_and_resize_changes_the_geometry() {
        if cfg!(windows) {
            // An interactive cmd is the Windows shell the daemon would run; it reads the typed line
            // through the ConPTY and echoes the command's output back.
            let session = InProcessSession::spawn(
                session_id(),
                geometry(),
                None,
                None,
                Some(vec![
                    std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".into()),
                    "/D".into(),
                    "/Q".into(),
                ]),
                None,
                None,
                None,
            )
            .expect("spawn interactive cmd");
            let receiver = session.subscribe();
            session
                .write("echo CODEDON_INPUT\r\n")
                .expect("write input");
            let deadline = Instant::now() + Duration::from_secs(20);
            let mut output = String::new();
            while Instant::now() < deadline {
                match receiver.recv_timeout(Duration::from_millis(100)) {
                    Ok(InProcessEvent::Data { data, .. }) => {
                        output.push_str(&data);
                        if output.contains("CODEDON_INPUT") {
                            break;
                        }
                    }
                    Ok(InProcessEvent::Exit { .. }) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                        break;
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                }
            }
            assert!(
                output.contains("CODEDON_INPUT"),
                "typed input must reach the PTY: {output:?}"
            );
            let resized = Geometry::new(100, 40).expect("geometry");
            session.resize(resized).expect("resize");
            assert_eq!(session.inner.size(), (100, 40), "the PTY/emulator resized");
            session.kill();
            assert!(matches!(
                session.wait_exit(Duration::from_secs(10)),
                ExitWait::Exited(_)
            ));
        } else {
            let session = InProcessSession::spawn(
                session_id(),
                geometry(),
                None,
                None,
                Some(vec!["/bin/sh".into()]),
                None,
                None,
                None,
            )
            .expect("spawn interactive sh");
            let receiver = session.subscribe();
            session.write("echo CODEDON_INPUT\n").expect("write input");
            let deadline = Instant::now() + Duration::from_secs(20);
            let mut output = String::new();
            while Instant::now() < deadline {
                match receiver.recv_timeout(Duration::from_millis(100)) {
                    Ok(InProcessEvent::Data { data, .. }) => {
                        output.push_str(&data);
                        if output.contains("CODEDON_INPUT") {
                            break;
                        }
                    }
                    Ok(InProcessEvent::Exit { .. }) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                        break;
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                }
            }
            assert!(
                output.contains("CODEDON_INPUT"),
                "typed input must reach the PTY: {output:?}"
            );
            let resized = Geometry::new(100, 40).expect("geometry");
            session.resize(resized).expect("resize");
            assert_eq!(session.inner.size(), (100, 40), "the PTY/emulator resized");
            session.kill();
            assert!(matches!(
                session.wait_exit(Duration::from_secs(10)),
                ExitWait::Exited(_)
            ));
        }
    }

    #[test]
    fn cwd_and_env_are_preserved_into_the_child() {
        let unique = format!("fallback-cwd-{}", session_id().body());
        let cwd = std::env::temp_dir().join(&unique);
        std::fs::create_dir_all(&cwd).expect("temp cwd");
        let mut env = std::collections::HashMap::new();
        env.insert("CODEDON_FALLBACK_ENV".to_string(), "env-marker".to_string());
        let argv = if cfg!(windows) {
            vec![
                std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".into()),
                "/D".into(),
                "/C".into(),
                "cd & echo %CODEDON_FALLBACK_ENV%".into(),
            ]
        } else {
            vec![
                "/bin/sh".into(),
                "-c".into(),
                "pwd; printf \"$CODEDON_FALLBACK_ENV\"".into(),
            ]
        };
        let session = InProcessSession::spawn(
            session_id(),
            geometry(),
            Some(cwd.to_string_lossy().into_owned()),
            None,
            Some(argv),
            Some(env),
            None,
            None,
        )
        .expect("spawn");
        let receiver = session.subscribe();
        let (output, exit) = collect_until_exit(&session, &receiver, Duration::from_secs(20));
        assert_eq!(exit, Some(0));
        assert!(
            output.contains("env-marker"),
            "the env map must reach the child: {output:?}"
        );
        assert!(
            output
                .to_ascii_lowercase()
                .contains(&unique.to_ascii_lowercase()),
            "the cwd must be the requested one: {output:?}"
        );
        let _ = std::fs::remove_dir_all(&cwd);
    }

    #[test]
    fn exit_status_and_transcript_are_reported() {
        let argv = if cfg!(windows) {
            vec![
                std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".into()),
                "/D".into(),
                "/C".into(),
                "exit".into(),
                "7".into(),
            ]
        } else {
            vec!["/bin/sh".into(), "-c".into(), "exit 7".into()]
        };
        let session = InProcessSession::spawn(
            session_id(),
            geometry(),
            None,
            None,
            Some(argv),
            None,
            None,
            None,
        )
        .expect("spawn");
        let receiver = session.subscribe();
        let (_output, exit) = collect_until_exit(&session, &receiver, Duration::from_secs(20));
        assert_eq!(exit, Some(7), "the child's real exit code is reported");
        let transcript = session.transcript();
        assert_eq!(transcript.exit_code, Some(7));
        assert_eq!(transcript.session_id, session.session.as_str());
        assert!(!transcript.is_alive);
        assert!(
            transcript.command_line.contains("exit"),
            "the transcript names the argv: {}",
            transcript.command_line
        );
    }

    #[test]
    fn kill_ends_a_live_session_and_a_snapshot_seeds_a_reattach() {
        let argv = echo_argv("snapshot-marker");
        let (session, receiver) = spawn_with_journal(argv, None);
        let _ = collect_until_exit(&session, &receiver, Duration::from_secs(20));
        let snapshot = session.snapshot_view();
        assert!(
            snapshot.snapshot_ansi.contains("snapshot-marker"),
            "the vendored emulator grid keeps the output: {:?}",
            snapshot.snapshot_ansi
        );
        assert!(snapshot.output_sequence.unwrap_or(0) > 0);

        let live = InProcessSession::spawn(
            session_id(),
            geometry(),
            None,
            None,
            Some(if cfg!(windows) {
                vec![
                    std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".into()),
                    "/D".into(),
                    "/Q".into(),
                ]
            } else {
                vec!["/bin/sh".into()]
            }),
            None,
            None,
            None,
        )
        .expect("spawn live");
        assert!(live.is_alive());
        live.kill();
        assert!(matches!(
            live.wait_exit(Duration::from_secs(10)),
            ExitWait::Exited(_)
        ));
        assert!(!live.is_alive());
    }

    #[test]
    fn multiple_subscribers_each_receive_each_event_exactly_once() {
        let (session, first) = spawn_with_journal(echo_argv("fanout-marker"), None);
        let second = session.subscribe();
        let third = session.subscribe();
        assert_eq!(session.subscriber_count(), 3);
        let mut outputs = vec![String::new(); 3];
        let mut exits = [None::<i32>; 3];
        let receivers = [first, second, third];
        let deadline = Instant::now() + Duration::from_secs(20);
        while exits.iter().any(Option::is_none) && Instant::now() < deadline {
            for (index, receiver) in receivers.iter().enumerate() {
                match receiver.recv_timeout(Duration::from_millis(20)) {
                    Ok(InProcessEvent::Data { data, .. }) => outputs[index].push_str(&data),
                    Ok(InProcessEvent::Exit { code }) => exits[index] = Some(code),
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
        }
        for (index, output) in outputs.iter().enumerate() {
            assert_eq!(
                output.matches("fanout-marker").count(),
                1,
                "subscriber {index} must receive the chunk once (no double output): {output:?}"
            );
            assert_eq!(
                exits[index],
                Some(0),
                "subscriber {index} must see the exit"
            );
        }
    }

    #[test]
    fn the_journal_records_the_session_and_its_exit() {
        let (_dir, journals) = journal_root("journal-session");
        let session = InProcessSession::spawn(
            session_id(),
            geometry(),
            Some("C:/work/proj".to_string()),
            None,
            Some(echo_argv("journaled-marker")),
            None,
            Some("ws-1".to_string()),
            Some(journals.clone()),
        )
        .expect("spawn");
        let receiver = session.subscribe();
        let _ = collect_until_exit(&session, &receiver, Duration::from_secs(20));
        let dir = session.journal_dir().expect("journal directory");
        // The exit event is delivered before the collector's fallback branch can observe the dead
        // child, so wait for the journal's final record rather than racing it.
        let record_path = std::path::Path::new(&dir).join("record.json");
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut record = String::new();
        while Instant::now() < deadline {
            record = std::fs::read_to_string(&record_path).unwrap_or_default();
            if record.contains("\"state\": \"exited\"") {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(record.contains("\"state\": \"exited\""), "{record}");
        assert!(record.contains("C:/work/proj"), "{record}");
        assert!(record.contains("ws-1"), "{record}");
        let data = std::fs::read_to_string(std::path::Path::new(&dir).join("journal.log"))
            .expect("journal bytes");
        assert!(data.contains("journaled-marker"), "{data:?}");
        let stats = session.journal_stats().expect("journal stats");
        assert!(!stats.truncated);
        assert!(stats.bytes > 0);
    }

    #[test]
    fn the_heuristic_attention_flag_is_labelled_and_cleared_by_input() {
        let argv = if cfg!(windows) {
            vec![
                std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".into()),
                "/D".into(),
                "/Q".into(),
            ]
        } else {
            vec!["/bin/sh".into()]
        };
        let session = InProcessSession::spawn(
            session_id(),
            geometry(),
            None,
            None,
            Some(argv),
            None,
            None,
            None,
        )
        .expect("spawn interactive");
        let receiver = session.subscribe();
        // Drive a real blocking prompt through the shell (the echo test would be followed by a shell
        // prompt and would not be the last line), then type into it.
        let _ = receiver;
        if cfg!(windows) {
            session
                .write("set /p CODEDON_ANS=Continue? [y/N] \r\n")
                .expect("write prompt");
        } else {
            session
                .write("printf 'Continue? [y/N] '; read CODEDON_ANS\n")
                .expect("write prompt");
        }
        let fact = session
            .wait_attention(Duration::from_secs(10))
            .expect("the quiet prompt raises the heuristic");
        assert_eq!(fact.certainty, "heuristic");
        assert_eq!(fact.heuristic, super::super::attention::HEURISTIC);
        assert_eq!(fact.reason, "blocked-prompt", "{fact:?}");
        // Typing clears the flag: the human acted.
        session.write("n\r\n").expect("answer");
        let cleared = session.attention();
        assert!(cleared.is_none(), "input must clear the flag: {cleared:?}");
        session.kill();
    }
}
