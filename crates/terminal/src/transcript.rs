//! The honest "Save transcript…" document.
//!
//! The daemon keeps a bounded (1 MiB) raw-output recording plus start/end facts; this module turns
//! it into the file the user saves. Two facts are stated in the header rather than hidden (§7.6):
//!
//! - a recording whose head was dropped says how many bytes it ever produced and that the head is
//!   gone;
//! - an **alternate-screen** session's transcript is *raw bytes*, not a faithful frame replay. A
//!   full-screen TUI that painted with cursor positioning will not read back as the screen it drew.
//!
//! Nothing uploads a transcript; the UI's Save action is the only writer.

use crate::client::TranscriptView;

/// File-name prefix the shell uses (`codedon-transcript-<session>-<UTC timestamp>.txt`).
pub const TRANSCRIPT_FILE_PREFIX: &str = "codedon-transcript-";
/// The raw-recording bound the daemon enforces (kept here so the header can name it).
pub const RECORDING_LIMIT_BYTES: usize = 1024 * 1024;

/// The rendered transcript document (header + raw body).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscriptDocument {
    /// The file name to save under (no directory).
    pub file_name: String,
    /// The complete document text.
    pub text: String,
}

/// Format a transcript for saving. `utc_stamp` is supplied by the caller (`2026-12-02T16:05:54Z`) so
/// this function is deterministic and testable without a clock.
#[must_use]
pub fn render_transcript(view: &TranscriptView, utc_stamp: &str) -> TranscriptDocument {
    render_transcript_from(view, utc_stamp, "codedon-terminald")
}

/// Format a transcript whose producer is not the durable daemon (the shell's in-process PTY
/// fallback). The header names the actual producer rather than claiming the daemon captured it.
#[must_use]
pub fn render_transcript_from(
    view: &TranscriptView,
    utc_stamp: &str,
    producer: &str,
) -> TranscriptDocument {
    let file_name = format!(
        "{TRANSCRIPT_FILE_PREFIX}{}-{}.txt",
        sanitise_for_file_name(&view.session_id),
        sanitise_for_file_name(utc_stamp),
    );
    let mut text = String::with_capacity(view.data.len() + 1024);
    text.push_str("# codedon terminal transcript\n");
    text.push_str(&format!(
        "# This file is raw terminal output captured by {producer}. It is not a\n"
    ));
    text.push_str(
        "# re-rendered screen; programs that repaint (alternate screen, TUI apps) will read\n",
    );
    text.push_str("# back as escape sequences rather than as the screen they drew.\n");
    text.push_str(&format!(
        "producer: {producer}\nsession: {}\nincarnation: {}\n",
        view.session_id, view.incarnation_id
    ));
    text.push_str(&format!(
        "command: {}\ncwd: {}\n",
        if view.command_line.is_empty() {
            "(unknown)"
        } else {
            view.command_line.as_str()
        },
        view.cwd.as_deref().unwrap_or("(unknown)")
    ));
    text.push_str(&format!(
        "size: {}x{}\nstarted_at_ms: {}\n",
        view.cols, view.rows, view.started_at_ms
    ));
    match view.ended_at_ms {
        Some(ended) => text.push_str(&format!("ended_at_ms: {ended}\n")),
        None => text.push_str("ended_at_ms: (still running when saved)\n"),
    }
    match view.exit_code {
        Some(code) => text.push_str(&format!("exit_code: {code}\n")),
        None => text.push_str("exit_code: (none)\n"),
    }
    text.push_str(&format!(
        "retained_bytes: {} of {}\n",
        view.bytes, view.total_bytes
    ));
    text.push_str(&format!(
        "truncated: {} ({})\n",
        view.truncated,
        if view.truncated {
            format!(
                "the head was dropped; the recording is bounded at {RECORDING_LIMIT_BYTES} bytes"
            )
        } else {
            "the whole recording is present".to_string()
        }
    ));
    text.push_str(&format!(
        "alt_screen_seen: {}\nalt_screen_active: {}\n",
        view.alt_screen_seen, view.alt_screen_active
    ));
    if view.alt_screen_seen {
        text.push_str(
            "# This session used the alternate screen: the body below is raw bytes, not a faithful\n# frame replay.\n",
        );
    }
    text.push_str("# ---- raw output follows ----\n");
    text.push_str(&view.data);
    TranscriptDocument { file_name, text }
}

/// Keep a value safe for a Windows/macOS file name: ASCII alphanumerics, `-`, `_`, `.` and `:`
/// (the `:` in the UTC stamp becomes `-` because Windows forbids it in a name).
#[must_use]
pub fn sanitise_for_file_name(value: &str) -> String {
    value
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.') {
                character
            } else {
                '-'
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view() -> TranscriptView {
        TranscriptView {
            session_id: "term-01ARZ3NDEKTSV4RRFFQ69G5FAV".into(),
            incarnation_id: "inc-1".into(),
            cwd: Some("C:\\work".into()),
            command_line: "pwsh.exe -NoLogo".into(),
            cols: 200,
            rows: 60,
            started_at_ms: 1_700_000_000_000,
            ended_at_ms: Some(1_700_000_001_000),
            exit_code: Some(0),
            is_alive: false,
            data: "hello\r\n$ **\r\n".into(),
            bytes: 16,
            total_bytes: 16,
            truncated: false,
            alt_screen_seen: false,
            alt_screen_active: false,
        }
    }

    #[test]
    fn the_header_names_every_fact_the_contract_promises() {
        let document = render_transcript(&view(), "2026-12-02T16:05:54Z");
        let text = &document.text;
        for expected in [
            "session: term-01ARZ3NDEKTSV4RRFFQ69G5FAV",
            "incarnation: inc-1",
            "command: pwsh.exe -NoLogo",
            "cwd: C:\\work",
            "size: 200x60",
            "started_at_ms: 1700000000000",
            "ended_at_ms: 1700000001000",
            "exit_code: 0",
            "retained_bytes: 16 of 16",
            "truncated: false",
            "alt_screen_seen: false",
        ] {
            assert!(text.contains(expected), "missing {expected:?} in\n{text}");
        }
        assert!(text.contains("# ---- raw output follows ----"));
        assert!(
            text.ends_with("hello\r\n$ **\r\n"),
            "the body is the raw bytes"
        );
        assert_eq!(
            document.file_name,
            "codedon-transcript-term-01ARZ3NDEKTSV4RRFFQ69G5FAV-2026-12-02T16-05-54Z.txt"
        );
    }

    #[test]
    fn a_truncated_recording_says_so_and_names_the_bound() {
        let mut truncated = view();
        truncated.truncated = true;
        truncated.bytes = RECORDING_LIMIT_BYTES;
        truncated.total_bytes = 9_000_000;
        let text = render_transcript(&truncated, "2026-12-02T00:00:00Z").text;
        assert!(text.contains("truncated: true"));
        assert!(text.contains("the head was dropped"));
        assert!(text.contains("bounded at 1048576 bytes"));
        assert!(text.contains("retained_bytes: 1048576 of 9000000"));
    }

    #[test]
    fn an_alt_screen_session_states_the_fidelity_caveat() {
        let mut alt = view();
        alt.alt_screen_seen = true;
        alt.alt_screen_active = true;
        let text = render_transcript(&alt, "2026-12-02T00:00:00Z").text;
        assert!(text.contains("alt_screen_seen: true"));
        assert!(text.contains("raw bytes, not a faithful"));
    }

    #[test]
    fn a_still_running_session_says_it_was_running_when_saved() {
        let mut running = view();
        running.ended_at_ms = None;
        running.exit_code = None;
        running.is_alive = true;
        let text = render_transcript(&running, "2026-12-02T00:00:00Z").text;
        assert!(text.contains("ended_at_ms: (still running when saved)"));
        assert!(text.contains("exit_code: (none)"));
    }

    #[test]
    fn the_header_names_the_actual_producer_of_a_fallback_transcript() {
        let document = render_transcript_from(
            &view(),
            "2026-12-02T00:00:00Z",
            "the in-process PTY fallback",
        );
        assert!(
            document
                .text
                .contains("captured by the in-process PTY fallback"),
            "the fallback transcript must not claim codedon-terminald captured it:\n{}",
            document.text
        );
        assert!(
            document
                .text
                .contains("producer: the in-process PTY fallback")
        );
        assert!(!document.text.contains("captured by codedon-terminald"));
        // The daemon default is unchanged.
        assert!(
            render_transcript(&view(), "2026-12-02T00:00:00Z")
                .text
                .contains("captured by codedon-terminald")
        );
    }

    #[test]
    fn file_names_are_sanitised_for_windows_and_macos() {
        assert_eq!(
            sanitise_for_file_name("2026-12-02T16:05:54Z"),
            "2026-12-02T16-05-54Z"
        );
        assert_eq!(
            sanitise_for_file_name("term-01ARZ3NDEKTSV4RRFFQ69G5FAV"),
            "term-01ARZ3NDEKTSV4RRFFQ69G5FAV"
        );
        assert!(!sanitise_for_file_name("a/b\\c:d*e?f").contains(['/', '\\', ':', '*', '?']));
    }
}
