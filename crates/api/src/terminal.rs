//! Terminal routes (schema revision 7, scaffold step 10's terminal-MCP hand-off).
//!
//! Step 9 gave the shell a direct Tauri IPC path to `codedon-terminald`; an **MCP tool** cannot
//! use that path (the agent is out of process), so the engine needs its own bounded proxy. These
//! are those routes: list sessions, read the rendered screen with a character cursor, send input
//! (with the confirmation-menu guard), wait for exit/idle/attention, and close one session.
//!
//! The honesty rules are the crate's (`codedon_terminal::tools`), not this module's:
//!
//! * `input_accepted` means the bytes reached the PTY write path — it is **never** a claim that a
//!   turn started;
//! * `wait.satisfied:false` with `reason:"timeout"` is a result, not an error;
//! * `read.truncated` says the window cut output, and `next_offset` is the cursor.
//!
//! The engine's route handlers resolve the daemon exactly as the shell does (the same data
//! directory, the same token); there is no second terminal implementation.

use serde::{Deserialize, Serialize};

/// `GET /v1/terminal/sessions` query.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerminalListQuery {
    /// Scope to one workspace tag (the daemon's step-9 filter).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    /// Include sessions whose process already exited (the daemon retains their record).
    #[serde(default)]
    pub include_exited: bool,
}

/// One terminal session row (the daemon's facts, projected).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerminalSessionView {
    /// `term-…`.
    pub session_id: String,
    /// The per-spawn incarnation id (the kill fence).
    pub incarnation_id: String,
    /// The daemon's session state word.
    pub state: String,
    /// The shell-state word the daemon reports.
    pub shell_state: String,
    /// True while the process is alive.
    pub is_alive: bool,
    /// The process id, when the daemon knows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    /// The working directory the session was created with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// Columns.
    pub cols: u16,
    /// Rows.
    pub rows: u16,
    /// Creation time (Unix milliseconds).
    pub created_at_ms: u64,
    /// The command line the session runs.
    pub command_line: String,
    /// The exit code, once known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    /// End time (Unix milliseconds), once known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at_ms: Option<u64>,
    /// The declared status word, when the daemon reports one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declared_status: Option<String>,
    /// Where the status came from (`declared` / `inferred`).
    pub status_source: String,
    /// Recording bytes retained by the daemon.
    pub recording_bytes: u64,
    /// True when the daemon's recording dropped bytes (the transcript is not whole).
    pub recording_truncated: bool,
    /// The workspace tag the session was created with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    /// The foreground process, when the daemon reports it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub foreground_process: Option<String>,
    /// The display label the engine's rename route recorded, when one is set.
    ///
    /// The daemon has no label field: a tab label is a presentation concern. The engine keeps a
    /// bounded, data-directory-scoped label record so an out-of-process agent sees the same names
    /// the shell paints; an empty label is a reset and is omitted here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// True when the engine's focus route last recorded this session as the one a shell should
    /// focus. This is **intent**, not GUI state — the engine cannot move another process's focus.
    #[serde(default)]
    pub focused: bool,
    /// The launcher tag the engine recorded for the session (omitted when it was never created
    /// through the engine, or when it is a plain shell).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<TerminalKind>,
}

/// `GET /v1/terminal/sessions` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerminalListResponse {
    /// The rows, daemon order.
    pub sessions: Vec<TerminalSessionView>,
}

/// `GET /v1/terminal/sessions/{id}/screen` query.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerminalReadQuery {
    /// Character offset into the produced text (default 0).
    #[serde(default)]
    pub offset: u64,
    /// Maximum characters to return; omitted means everything after the offset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u64>,
    /// Include the escape-stripped scrollback tail above the visible screen.
    #[serde(default)]
    pub include_scrollback: bool,
}

/// `GET /v1/terminal/sessions/{id}/screen` response (a character-cursor window).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerminalReadResponse {
    /// The requested text window.
    pub text: String,
    /// The offset this window started at.
    pub offset: u64,
    /// The cursor to pass as the next `offset`.
    pub next_offset: u64,
    /// Total characters available.
    pub total_chars: u64,
    /// True when the window did not cover the whole text.
    pub truncated: bool,
    /// The output sequence the read observed.
    pub output_sequence: u64,
}

/// `POST /v1/terminal/sessions/{id}/input` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerminalSendRequest {
    /// The text to type.
    pub text: String,
    /// Append Enter (`\r`) after the text (default true).
    #[serde(default = "default_true")]
    pub submit: bool,
    /// Refuse to type into what looks like a permission/confirmation menu (default true; an
    /// explicit human action may pass false).
    #[serde(default = "default_true")]
    pub guard_confirmation: bool,
}

fn default_true() -> bool {
    true
}

/// `POST /v1/terminal/sessions/{id}/input` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerminalSendResponse {
    /// The bytes reached the PTY write path. **Not** a claim that a turn started.
    pub input_accepted: bool,
    /// Whether Enter was appended.
    pub submitted: bool,
    /// Bytes written.
    pub bytes_written: u64,
}

/// What `wait` waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalWaitFor {
    /// The session process exited (or disappeared).
    Exit,
    /// Output has been quiet for the idle window. Quiet is not "ready".
    Idle,
    /// Idle plus a heuristic that the last screen line looks like a prompt.
    Attention,
}

/// `POST /v1/terminal/sessions/{id}/wait` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerminalWaitRequest {
    /// What to wait for.
    pub wait_for: TerminalWaitFor,
    /// The total deadline in milliseconds (default 30 000).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
    /// The quiet window for `idle`/`attention` in milliseconds (default 500).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_ms: Option<u64>,
}

/// `POST /v1/terminal/sessions/{id}/wait` response. A timeout is `satisfied:false`, not an error.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerminalWaitResponse {
    /// Whether the condition held before the deadline.
    pub satisfied: bool,
    /// The condition that was awaited (`exit` / `idle` / `attention`).
    pub awaiting: String,
    /// The exit code, when the wait was for `exit` and the daemon knew it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    /// Why it was satisfied, in the daemon's/our words (`quiet_500ms`, `exited`, `prompt_shaped`,
    /// `timeout`).
    pub reason: String,
    /// The output sequence observed at the end.
    pub output_sequence: u64,
}

/// `DELETE /v1/terminal/sessions/{id}` query.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerminalCloseQuery {
    /// Fence the kill against a reused id (the client's remembered incarnation).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_incarnation_id: Option<String>,
}

/// `DELETE /v1/terminal/sessions/{id}` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerminalCloseResponse {
    /// The session id.
    pub session_id: String,
    /// The daemon's outcome (`ended` / `already_exited`).
    pub outcome: String,
    /// The daemon's refusal reason, when it refused the fenced kill.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused_reason: Option<String>,
}

/// What a created session is for (the launcher's tab tag).
///
/// The daemon has no notion of a "kind": this is the shell's tag, carried on the request so the
/// engine's create/split answer can echo it and an agent-launcher can attribute the session.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalKind {
    /// A plain shell (the default).
    #[default]
    Shell,
    /// A detected coding-agent CLI launched as the session's process.
    Agent,
    /// A TUI app from the launcher catalogue.
    App,
}

impl TerminalKind {
    /// The wire word.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Shell => "shell",
            Self::Agent => "agent",
            Self::App => "app",
        }
    }
}

/// Which side a split pane is placed on. Layout is the shell's concern; the engine records the
/// request so a caller that splits through the proxy and the shell agree on the vocabulary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalSplitDirection {
    /// A new pane to the right (the default).
    Right,
    /// A new pane below.
    Down,
}

impl TerminalSplitDirection {
    /// The wire word.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Right => "right",
            Self::Down => "down",
        }
    }
}

/// `POST /v1/terminal/sessions` request.
///
/// Everything except the geometry is optional: omitted `argv`/`command` means the platform shell,
/// omitted `cwd` means the daemon's cwd. Supplying a `session_id` is the **reattach** form: if the
/// daemon still holds that session it is attached (and `is_new:false`), otherwise it is created
/// under the same durable id — which is exactly what a persisted shell layout needs after a restart.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerminalCreateRequest {
    /// The remembered durable id to attach to (omitted: mint a fresh `term-<ULID>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// Working directory; must exist (the daemon refuses a missing one).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// Run this argv **verbatim** (no shell, no splitting).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub argv: Option<Vec<String>>,
    /// Run this command line through the platform shell instead of the default shell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// The launcher tag (`shell` default).
    #[serde(default)]
    pub kind: TerminalKind,
    /// A display label for the tab (bounded by the rename rules; omitted means the default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// The workspace tag (`ws-…`); the daemon scopes the session list by it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    /// Attach only: refuse to create a missing session (`404`).
    #[serde(default)]
    pub attach_only: bool,
    /// Initial columns (default 120; the daemon clamps to its own bounds).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cols: Option<u16>,
    /// Initial rows (default 30).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<u16>,
}

/// The engine's answer to create/split: the daemon's identity facts plus the request's tag.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerminalCreatedView {
    /// The durable session id (`term-<ULID>`).
    pub session_id: String,
    /// The per-spawn fence id.
    pub incarnation_id: String,
    /// True when this call created the process; false when it reattached an existing session.
    pub is_new: bool,
    /// The child pid, when the daemon knows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    /// The working directory the daemon reports.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// The workspace tag the daemon recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    /// The launcher tag.
    pub kind: TerminalKind,
    /// The tab label, when the caller set one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// The parent session for a split (omitted for a create).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub split_from: Option<String>,
    /// The requested split direction (omitted for a create).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<TerminalSplitDirection>,
    /// The geometry the request asked for.
    pub cols: u16,
    /// The geometry the request asked for.
    pub rows: u16,
}

/// `POST /v1/terminal/sessions/{id}/split` request.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerminalSplitRequest {
    /// `right` (default) or `down`; layout is applied by the shell, not the engine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<TerminalSplitDirection>,
    /// The new pane's cwd (defaults to the parent's).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// Run this argv verbatim in the new pane.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub argv: Option<Vec<String>>,
    /// Run this command line in the new pane.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// A label for the new pane's tab.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// `POST /v1/terminal/sessions/{id}/rename` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerminalRenameRequest {
    /// The new label; trimmed/whitespace-collapsed, control characters removed, at most 48 chars.
    /// An empty value resets the label to the daemon's `command · folder` default (omitted here).
    pub label: String,
}

/// The answer to rename: the label now in force, or `null` after a reset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerminalRenameResponse {
    /// The session id.
    pub session_id: String,
    /// The stored label, omitted when the label was reset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// The answer to focus.
///
/// The engine owns no GUI: `focus` records the session a shell should focus and answers with the
/// daemon's liveness facts. `applies_to:"shell"` says honestly where the action must happen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerminalFocusResponse {
    /// The session id.
    pub session_id: String,
    /// True when the focus intent was recorded.
    pub focused: bool,
    /// True when the daemon reports the process alive.
    pub live: bool,
    /// The component that must apply the focus (`shell`).
    pub applies_to: String,
}

/// `POST /v1/terminal/sessions/{id}/resize` request.
///
/// Resize is **advisory**: the shell re-measures its real layout on the next frame and may override
/// it. Use it to force a repaint or to verify a size, not to drive layout.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerminalResizeRequest {
    /// Columns (1..=1000; the daemon clamps).
    pub cols: u16,
    /// Rows (1..=1000; the daemon clamps).
    pub rows: u16,
}

/// The answer to resize (the geometry the request asked the daemon to apply).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerminalResizeResponse {
    /// The session id.
    pub session_id: String,
    /// The requested columns.
    pub cols: u16,
    /// The requested rows.
    pub rows: u16,
}

/// `GET /v1/terminal/sessions/{id}/transcript`: the daemon's bounded raw recording and its facts.
///
/// This is the **raw output**, not a re-rendered screen: an alternate-screen program reads back as
/// escape sequences. `truncated` means the recording's head was dropped at the daemon's 1 MiB bound.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerminalTranscriptResponse {
    /// The session id.
    pub session_id: String,
    /// The per-spawn fence id.
    pub incarnation_id: String,
    /// The spawned command line.
    pub command_line: String,
    /// The cwd at spawn, when the daemon knows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// Columns at spawn.
    pub cols: u16,
    /// Rows at spawn.
    pub rows: u16,
    /// Start time (Unix milliseconds).
    pub started_at_ms: u64,
    /// End time (Unix milliseconds), once known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at_ms: Option<u64>,
    /// The exit code, once known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    /// True when the process was alive when the transcript was read.
    pub is_alive: bool,
    /// Bytes retained by the daemon's recording.
    pub retained_bytes: u64,
    /// Bytes the session ever produced (the recording's upper bound).
    pub total_bytes: u64,
    /// True when the head of the recording was dropped.
    pub truncated: bool,
    /// True when the session ever used the alternate screen.
    pub alt_screen_seen: bool,
    /// True when the alternate screen is active now.
    pub alt_screen_active: bool,
    /// The raw recorded output.
    pub text: String,
}

#[cfg(test)]
mod tests {
    use super::{
        TerminalCreateRequest, TerminalKind, TerminalReadQuery, TerminalSendRequest,
        TerminalSplitDirection, TerminalSplitRequest, TerminalWaitFor, TerminalWaitRequest,
    };

    #[test]
    fn the_send_request_defaults_to_guarded_and_submitted() {
        let request: TerminalSendRequest = serde_json::from_str(r#"{"text":"ls"}"#).expect("parse");
        assert!(request.submit);
        assert!(
            request.guard_confirmation,
            "an unguarded send must be explicit"
        );
    }

    #[test]
    fn the_read_query_defaults_to_the_whole_screen() {
        let query: TerminalReadQuery = serde_json::from_str("{}").expect("parse");
        assert_eq!(query.offset, 0);
        assert_eq!(query.limit, None);
        assert!(!query.include_scrollback);
    }

    #[test]
    fn the_wait_vocabulary_is_the_wire_strings() {
        for (value, expected) in [
            (TerminalWaitFor::Exit, "\"exit\""),
            (TerminalWaitFor::Idle, "\"idle\""),
            (TerminalWaitFor::Attention, "\"attention\""),
        ] {
            assert_eq!(serde_json::to_string(&value).expect("json"), expected);
        }
        let request: TerminalWaitRequest =
            serde_json::from_str(r#"{"wait_for":"idle"}"#).expect("parse");
        assert_eq!(request.timeout_ms, None);
        assert_eq!(request.idle_ms, None);
    }

    #[test]
    fn a_create_request_defaults_to_a_shell_and_omits_every_optional_field() {
        let request: TerminalCreateRequest = serde_json::from_str("{}").expect("parse");
        assert_eq!(request.kind, TerminalKind::Shell);
        assert_eq!(request.session_id, None);
        assert!(request.argv.is_none());
        assert!(request.command.is_none());
        assert!(!request.attach_only);
        assert_eq!(
            serde_json::to_string(&request).expect("json"),
            r#"{"kind":"shell","attach_only":false}"#
        );
    }

    #[test]
    fn the_launcher_and_split_vocabulary_is_the_wire_strings() {
        for (kind, expected) in [
            (TerminalKind::Shell, "\"shell\""),
            (TerminalKind::Agent, "\"agent\""),
            (TerminalKind::App, "\"app\""),
        ] {
            assert_eq!(serde_json::to_string(&kind).expect("json"), expected);
            assert_eq!(
                serde_json::to_string(&kind)
                    .expect("json")
                    .trim_matches('"'),
                kind.as_str()
            );
        }
        for (direction, expected) in [
            (TerminalSplitDirection::Right, "\"right\""),
            (TerminalSplitDirection::Down, "\"down\""),
        ] {
            assert_eq!(serde_json::to_string(&direction).expect("json"), expected);
            assert_eq!(
                serde_json::to_string(&direction)
                    .expect("json")
                    .trim_matches('"'),
                direction.as_str()
            );
        }
        let split: TerminalSplitRequest = serde_json::from_str("{}").expect("parse");
        assert_eq!(split.direction, None);
        assert!(split.argv.is_none());
    }

    #[test]
    fn a_create_request_refuses_unknown_fields() {
        let error =
            serde_json::from_str::<TerminalCreateRequest>(r#"{"sesion_id":"term-x"}"#).unwrap_err();
        assert!(
            error.to_string().contains("unknown field"),
            "unknown fields must fail closed: {error}"
        );
    }
}
