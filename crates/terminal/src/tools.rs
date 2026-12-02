//! The four agent terminal verbs — `terminal_list`, `terminal_read`, `terminal_send`,
//! `terminal_wait` — implemented over the daemon with the honesty rules the architecture keeps
//! (§5.5 T3):
//!
//! - `read` returns a **character cursor** and says `truncated` when the window cut output;
//! - `send` returns `input_accepted` (bytes were written to the PTY) and **never** claims a turn
//!   started — an agent TUI decides that, not this layer;
//! - `send` refuses to type into what looks like a permission/confirmation menu
//!   (`agent_prompt_blocked`) so an agent cannot answer a human's prompt by accident;
//! - `wait` reports `satisfied:false` on timeout instead of pretending the condition held.
//!
//! Step 10 wires these functions into the engine's MCP server; step 9 owns and tests the logic and
//! the daemon round trips (`tests/tools.rs` against a real daemon).

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use codedon_model::TermSessionId;

use crate::client::{ControlClient, ListFilter, SessionSummary};
use crate::{Result, TerminalError};

/// Default `wait --for idle` quiet window.
pub const DEFAULT_IDLE_MS: u64 = 500;
/// Default `wait --for` timeout.
pub const DEFAULT_WAIT_TIMEOUT: Duration = Duration::from_secs(30);
/// How often `wait` polls the daemon.
pub const WAIT_POLL_INTERVAL: Duration = Duration::from_millis(100);
/// A last screen line longer than this is not treated as a prompt-shaped line (a wall of text is
/// output, not a prompt).
const MAX_PROMPT_LINE_CHARS: usize = 200;

/// What `wait` is waiting for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitFor {
    /// The session process exited (or disappeared).
    Exit,
    /// Output has been quiet for the idle window. Quiet is **not** ready; the name says what it
    /// measures.
    Idle,
    /// Idle plus a heuristic that the last screen line looks like a prompt or a yes/no question.
    Attention,
}

/// Options for `terminal_read`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadOptions {
    /// Character offset into the produced text (default 0).
    pub offset: usize,
    /// Maximum characters to return (default `usize::MAX`, i.e. everything after the offset).
    pub limit: usize,
    /// Include the scrollback tail above the visible screen (escape-stripped). A repainting program
    /// reads as stacked fragments, which is the documented trade-off.
    pub include_scrollback: bool,
}

impl Default for ReadOptions {
    fn default() -> Self {
        Self {
            offset: 0,
            limit: usize::MAX,
            include_scrollback: false,
        }
    }
}

/// The result of `terminal_read`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadResult {
    /// The requested text window.
    pub text: String,
    /// The offset this window started at.
    pub offset: usize,
    /// The cursor to pass as the next `offset`.
    pub next_offset: usize,
    /// Total characters available.
    pub total_chars: usize,
    /// True when the window did not cover the whole text (offset/limit or the daemon's bound).
    pub truncated: bool,
    /// The output sequence the read observed (for `wait --for idle` bookkeeping).
    pub output_sequence: u64,
}

/// The result of `terminal_send`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendResult {
    /// The bytes reached the PTY write path. This is **not** a claim that a turn started.
    pub input_accepted: bool,
    /// Whether the caller asked for Enter (`\r`) to be appended.
    pub submitted: bool,
    /// Bytes written.
    pub bytes_written: usize,
}

/// The result of `terminal_wait`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WaitResult {
    /// Whether the condition held before the timeout.
    pub satisfied: bool,
    /// What was awaited.
    pub awaiting: String,
    /// The exit code, when the wait was for `exit` and the daemon knew it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    /// Why it was satisfied, in the daemon's/our words (`quiet_500ms`, `exited`, `prompt_shaped`).
    pub reason: String,
    /// Output sequence observed at the end (useful for logs).
    pub output_sequence: u64,
}

/// The screen as the daemon's visible projection describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenView {
    /// The visible rows, trailing blank rows trimmed.
    pub lines: Vec<String>,
    /// The output sequence the screen was captured at.
    pub output_sequence: u64,
    /// Columns the screen was captured at.
    pub cols: u16,
    /// Rows the screen was captured at.
    pub rows: u16,
}

impl ScreenView {
    /// The last non-empty line (the prompt heuristic's input).
    #[must_use]
    pub fn last_non_empty_line(&self) -> Option<&str> {
        self.lines
            .iter()
            .rev()
            .find(|line| !line.trim().is_empty())
            .map(String::as_str)
    }

    /// The screen as text (lines joined with `\n`).
    #[must_use]
    pub fn text(&self) -> String {
        self.lines.join("\n")
    }
}

/// Parse the daemon's `{visibleProjection:true}` snapshot payload.
pub fn parse_visible_projection(payload: &Value) -> Result<ScreenView> {
    let lines: Vec<String> = payload["visibleProjection"]["lines"]
        .as_array()
        .ok_or_else(|| TerminalError::Protocol("snapshot has no visibleProjection.lines".into()))?
        .iter()
        .map(|line| line.as_str().unwrap_or_default().to_string())
        .collect();
    let output_sequence = payload["outputSequence"].as_u64().unwrap_or(0);
    let cols = payload["cols"].as_u64().unwrap_or(80) as u16;
    let rows = payload["rows"].as_u64().unwrap_or(24) as u16;
    Ok(ScreenView {
        lines,
        output_sequence,
        cols,
        rows,
    })
}

/// `terminal_list`: sessions visible to this client, optionally scoped to a workspace.
pub fn list(
    client: &mut ControlClient,
    workspace: Option<&str>,
    include_exited: bool,
) -> Result<Vec<SessionSummary>> {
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
    client.list_sessions(&filter)
}

/// `terminal_read`: the rendered screen (default) or a scrollback tail, with a character cursor.
pub fn read(
    client: &mut ControlClient,
    session: &TermSessionId,
    options: &ReadOptions,
) -> Result<ReadResult> {
    let screen_payload = client.get_snapshot(session, true)?;
    let screen = parse_visible_projection(&screen_payload)?;
    let mut text = if options.include_scrollback {
        // The escape-stripped scrollback + screen stream: the same trade-off the reference client
        // documents (a repainting program reads as stacked fragments, not a frame replay).
        let full = client.snapshot(session)?;
        let combined = format!("{}{}", full.scrollback_ansi, full.snapshot_ansi);
        strip_ansi(&combined)
    } else {
        screen.text()
    };
    // Trim trailing blank lines so a mostly-empty screen does not produce a wall of newlines.
    while text.ends_with('\n') {
        text.pop();
    }
    let total_chars = text.chars().count();
    let offset = options.offset.min(total_chars);
    let limit = options.limit.max(1);
    let window: String = text.chars().skip(offset).take(limit).collect();
    let consumed = window.chars().count();
    let next_offset = offset.saturating_add(consumed);
    Ok(ReadResult {
        truncated: next_offset < total_chars,
        text: window,
        offset,
        next_offset,
        total_chars,
        output_sequence: screen.output_sequence,
    })
}

/// `terminal_send`: write text (and optionally Enter) to the PTY.
///
/// `guard_confirmation` refuses when the screen looks like a permission/confirmation menu: the
/// human must answer those, and an agent typing `y` into one is exactly the failure the T3 contract
/// calls out. Pass `false` only from an explicit human action.
pub fn send(
    client: &mut ControlClient,
    session: &TermSessionId,
    text: &str,
    submit: bool,
    guard_confirmation: bool,
) -> Result<SendResult> {
    if guard_confirmation {
        let payload = client.get_snapshot(session, true)?;
        let screen = parse_visible_projection(&payload)?;
        if looks_like_confirmation_menu(&screen) {
            return Err(TerminalError::AgentPromptBlocked);
        }
    }
    let mut payload = text.to_string();
    if submit {
        payload.push('\r');
    }
    client.write(session, &payload)?;
    Ok(SendResult {
        input_accepted: true,
        submitted: submit,
        bytes_written: payload.len(),
    })
}

/// `terminal_wait`: poll until the condition holds or `timeout` elapses. A timeout is
/// `satisfied:false`, never an error that could be mistaken for success.
pub fn wait(
    client: &mut ControlClient,
    session: &TermSessionId,
    target: WaitFor,
    timeout: Duration,
    idle_ms: u64,
) -> Result<WaitResult> {
    let started = Instant::now();
    let mut idle_since: Option<(Instant, u64)> = None;
    let mut last_sequence = 0u64;
    loop {
        // Include exited sessions so `wait --for exit` can report the code the daemon retained.
        let sessions = client.list_sessions(&ListFilter {
            include_exited: true,
            ..ListFilter::all()
        })?;
        let row = sessions
            .iter()
            .find(|row| row.session_id == session.as_str());
        match row {
            None => {
                return Ok(WaitResult {
                    satisfied: true,
                    awaiting: "exit".into(),
                    exit_code: None,
                    reason: "session_gone".into(),
                    output_sequence: last_sequence,
                });
            }
            Some(row) if !row.is_alive => {
                return Ok(WaitResult {
                    satisfied: true,
                    awaiting: "exit".into(),
                    exit_code: row.exit_code,
                    reason: "exited".into(),
                    output_sequence: last_sequence,
                });
            }
            Some(_) => {}
        }
        let sequence = client
            .get_snapshot(session, true)
            .map(|payload| payload["outputSequence"].as_u64().unwrap_or(0))
            .unwrap_or(last_sequence);
        last_sequence = sequence;
        if sequence != idle_since.map(|(_, observed)| observed).unwrap_or(u64::MAX) {
            idle_since = Some((Instant::now(), sequence));
        }
        if matches!(target, WaitFor::Idle | WaitFor::Attention)
            && let Some(_quiet) =
                idle_since.filter(|(since, _)| since.elapsed() >= Duration::from_millis(idle_ms))
        {
            if target == WaitFor::Idle {
                return Ok(WaitResult {
                    satisfied: true,
                    awaiting: "idle".into(),
                    exit_code: None,
                    reason: format!("quiet_{idle_ms}ms"),
                    output_sequence: sequence,
                });
            }
            let screen_payload = client.get_snapshot(session, true)?;
            let screen = parse_visible_projection(&screen_payload)?;
            if screen.last_non_empty_line().is_some_and(prompt_like) {
                return Ok(WaitResult {
                    satisfied: true,
                    awaiting: "attention".into(),
                    exit_code: None,
                    reason: "prompt_shaped".into(),
                    output_sequence: sequence,
                });
            }
        }
        if started.elapsed() >= timeout {
            return Ok(WaitResult {
                satisfied: false,
                awaiting: match target {
                    WaitFor::Exit => "exit",
                    WaitFor::Idle => "idle",
                    WaitFor::Attention => "attention",
                }
                .into(),
                exit_code: None,
                reason: "timeout".into(),
                output_sequence: last_sequence,
            });
        }
        std::thread::sleep(WAIT_POLL_INTERVAL);
    }
}

/// The prompt-shaped heuristic: a line that ends in a shell prompt symbol, a yes/no question or a
/// "press any key" instruction. It is a heuristic and is labelled as one by the caller.
#[must_use]
pub fn prompt_like(line: &str) -> bool {
    let trimmed = line.trim_end();
    if trimmed.is_empty() || trimmed.chars().count() > MAX_PROMPT_LINE_CHARS {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("[y/n]")
        || lower.contains("(y/n)")
        || lower.contains("yes/no")
        || lower.contains("press any key")
        || lower.contains("select an option")
        || lower.contains("do you want")
    {
        return true;
    }
    matches!(
        trimmed.chars().last(),
        Some('>' | '$' | '#' | '%' | ':' | '?' | ')' | ']' | '❯' | '›')
    )
}

/// The permission/confirmation-menu heuristic `send` refuses under. Deliberately narrower than
/// [`prompt_like`]: a shell prompt is fine to type into; a menu that asks to allow/approve/confirm a
/// tool action is not.
#[must_use]
pub fn looks_like_confirmation_menu(screen: &ScreenView) -> bool {
    let line = match screen.last_non_empty_line() {
        Some(line) => line.trim(),
        None => return false,
    };
    let lower = line.to_ascii_lowercase();
    let asks = lower.contains("[y/n]")
        || lower.contains("(y/n)")
        || lower.contains("yes/no")
        || lower.contains("allow")
        || lower.contains("approve")
        || lower.contains("permission")
        || lower.contains("confirm")
        || lower.contains("deny");
    if !asks {
        return false;
    }
    // "Do you want to allow this?" / "Allow once / Allow always / Deny" and similar.
    asks
}

/// Strip ANSI escape sequences from a stream, keeping printable text and normalising `\r\n` to `\n`
/// and lone `\r` to nothing (the same rule the reference CLI documents).
#[must_use]
pub fn strip_ansi(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(character) = chars.next() {
        match character {
            '\x1b' => match chars.peek() {
                Some('[') => {
                    // CSI: consume until a final byte in @A-Z[\]^_`a-z{|}~.
                    chars.next();
                    for next in chars.by_ref() {
                        if ('@'..='~').contains(&next) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    // OSC: consume until BEL or ST (ESC \).
                    chars.next();
                    while let Some(next) = chars.next() {
                        if next == '\x07' {
                            break;
                        }
                        if next == '\x1b' {
                            // Consume the `\` of ST if present.
                            chars.next();
                            break;
                        }
                    }
                }
                Some(_) | None => {
                    chars.next();
                }
            },
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    // Keep the `\n`; the `\r` is dropped on the next iteration.
                }
            }
            other => out.push(other),
        }
    }
    out.replace('\r', "")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_visible_projection_parses_into_a_screen() {
        let payload = json!({
            "cols": 80,
            "rows": 4,
            "outputSequence": 12,
            "visibleProjection": { "lines": ["$ ls", "a.txt", "", ""] }
        });
        let screen = parse_visible_projection(&payload).expect("screen");
        assert_eq!(screen.output_sequence, 12);
        assert_eq!(screen.last_non_empty_line(), Some("a.txt"));
        assert_eq!(screen.text(), "$ ls\na.txt\n\n");
        assert!(parse_visible_projection(&json!({})).is_err());
    }

    #[test]
    fn prompt_shaped_lines_are_recognised_and_walls_of_text_are_not() {
        for line in [
            "$ ",
            "user@host ~ %",
            "Do you want to continue? (y/n)",
            "Press any key to continue . . .",
            "Select an option:",
            "❯ ",
        ] {
            assert!(prompt_like(line), "{line:?} should be prompt-shaped");
        }
        assert!(!prompt_like(""));
        assert!(!prompt_like(&"x".repeat(MAX_PROMPT_LINE_CHARS + 1)));
        assert!(!prompt_like("compiling codedon v0.1.0"));
    }

    #[test]
    fn a_permission_menu_is_refused_but_a_shell_prompt_is_not() {
        let menu = ScreenView {
            lines: vec![
                "Claude wants to run: rm -rf build".into(),
                "Do you want to allow this? (y/n)".into(),
            ],
            output_sequence: 1,
            cols: 80,
            rows: 4,
        };
        assert!(looks_like_confirmation_menu(&menu));
        let shell = ScreenView {
            lines: vec!["$ ".into()],
            output_sequence: 1,
            cols: 80,
            rows: 4,
        };
        assert!(!looks_like_confirmation_menu(&shell));
        let approve = ScreenView {
            lines: vec!["Allow once".into(), "Allow always".into(), "Deny".into()],
            output_sequence: 1,
            cols: 80,
            rows: 4,
        };
        assert!(looks_like_confirmation_menu(&approve));
    }

    #[test]
    fn reading_windows_by_character_offsets_round_trips_multibyte_text() {
        // The window math is pure: exercise it through the same helpers `read` uses.
        let text = "ab漢cd";
        let total = text.chars().count();
        let window: String = text.chars().skip(2).take(2).collect();
        assert_eq!(window, "漢c");
        assert_eq!(2 + window.chars().count(), 4);
        assert_eq!(total, 5);
    }

    #[test]
    fn strip_ansi_removes_csi_and_osc_and_normalises_line_endings() {
        let raw = "\x1b[32mgreen\x1b[0m\r\nplain\rmore\x1b]0;title\x07done";
        assert_eq!(strip_ansi(raw), "green\nplainmoredone");
        assert_eq!(strip_ansi("\x1b[1;1Hhi\x1b[2J"), "hi");
        assert_eq!(strip_ansi("no escapes"), "no escapes");
        // Multibyte text survives.
        assert_eq!(strip_ansi("\x1b[31m漢字\x1b[0m"), "漢字");
    }

    #[test]
    fn a_wait_timeout_is_satisfied_false_not_an_error() {
        // The result shape is what the tool contract exposes; a timeout must be inspectable.
        let timeout = WaitResult {
            satisfied: false,
            awaiting: "idle".into(),
            exit_code: None,
            reason: "timeout".into(),
            output_sequence: 7,
        };
        let json = serde_json::to_value(&timeout).expect("serialise");
        assert_eq!(json["satisfied"], false);
        assert_eq!(json["reason"], "timeout");
        assert!(json.get("exitCode").is_none(), "an absent code is omitted");
        assert!(crate::layout::PROCESSES_GONE_BANNER.contains("processes"));
    }
}
