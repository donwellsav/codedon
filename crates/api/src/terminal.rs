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

#[cfg(test)]
mod tests {
    use super::{TerminalReadQuery, TerminalSendRequest, TerminalWaitFor, TerminalWaitRequest};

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
}
