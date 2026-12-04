//! The in-process fallback's **documented attention heuristic**.
//!
//! The durable daemon derives `attention` from its own prompt/declared-status model. The in-process
//! PTY fallback has no daemon, so it needs a local rule — and the honest way to ship one is to make
//! it an explicitly labelled heuristic, never a claim of certainty:
//!
//! * every fact carries [`HEURISTIC`] (a stable versioned name) and `certainty: "heuristic"`;
//! * the UI paints the status as `needs you · heuristic`, and the inbox says so too;
//! * the rule is bounded: it inspects only the last [`TAIL_CHARS`] characters of decoded output and
//!   only after the output has been quiet for [`QUIET_MS`], so a stream of build output cannot latch
//!   the flag mid-flight;
//! * typing into the session clears the flag (the human acted, so the prompt is no longer waiting)
//!   and a later quiet evaluation with no match clears it again (the program moved on).
//!
//! ## The rule (version [`HEURISTIC`])
//!
//! Evaluated only when the output has been quiet for [`QUIET_MS`]:
//!
//! 1. **OSC notification** — the output contains an OSC 9, OSC 777 or OSC 99 introducer
//!    (`ESC ] 9 ; …`, `ESC ] 777 ; …`, `ESC ] 99 ; …`). These are the terminal-notification
//!    conventions; the reason is `osc-notification`.
//! 2. **BEL** — the output contains a raw `BEL` (`0x07`) that is not terminating an OSC notification
//!    sequence above. Reason `bell`.
//! 3. **Blocked prompt** — the last non-empty line (terminal escape sequences stripped, trimmed,
//!    bounded to [`PATTERN_CHARS`] characters) matches one of the documented prompt shapes below.
//!    Reason `blocked-prompt` (or `question` for the bare trailing-`?` shape).
//! 4. **Non-zero exit** — when the child exits with a code other than `0`, the session gains an
//!    `attention` fact with reason `nonzero-exit` (the tab/exited row itself stays the certain
//!    `exited` status; this fact is what the fallback history reports).
//!
//! Prompt shapes (case-insensitive):
//!
//! * a trailing confirmation token: `(y/n)`, `[y/n]`, `[Y/n]`, `(yes/no)`, `[yes/no]`, `yes/no`;
//! * a trailing `?` on a short line (≤ 200 characters) — the `question` reason;
//! * `press any key`, `press enter to continue`, `press a key`;
//! * a trailing `password:`, `passphrase:`, `passcode:` or `enter password`.
//!
//! Everything outside this list is **not** attention, and nothing here claims the child is
//! *actually* waiting: a `?` can be a question printed while the program is busy. That is why the
//! UI must (and does) label the source `heuristic`.

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// The stable name/version of this heuristic. It is reported with every fact and in diagnostics.
pub(crate) const HEURISTIC: &str = "codedon-fallback-attention/1";
/// How long the output must be quiet before the tail is evaluated.
pub(crate) const QUIET_MS: u64 = 400;
/// The bounded tail of decoded output the heuristic inspects.
pub(crate) const TAIL_CHARS: usize = 4096;
/// The longest matched snippet quoted back in a fact.
pub(crate) const PATTERN_CHARS: usize = 80;
/// The longest last line that may match a prompt/question shape.
const MAX_PROMPT_LINE_CHARS: usize = 200;

/// Why the heuristic raised the flag.
pub(crate) const REASON_OSC: &str = "osc-notification";
/// A raw BEL character in the output.
pub(crate) const REASON_BELL: &str = "bell";
/// The last line looks like a confirmation/secret prompt.
pub(crate) const REASON_BLOCKED_PROMPT: &str = "blocked-prompt";
/// The last line is a short question ending in `?`.
pub(crate) const REASON_QUESTION: &str = "question";
/// The child exited with a non-zero code.
pub(crate) const REASON_NONZERO_EXIT: &str = "nonzero-exit";

/// One attention fact. `certainty` is always `"heuristic"`: this is a guess from bounded output, not
/// a declared status. The serialized shape is what the shell commands return and the UI paints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AttentionFact {
    /// The heuristic's stable name/version ([`HEURISTIC`]).
    pub heuristic: String,
    /// Always `"heuristic"` — never `"declared"` and never a certainty claim.
    pub certainty: String,
    /// One of the `REASON_*` words.
    pub reason: String,
    /// The bounded matched snippet or shape (never the whole output).
    pub pattern: String,
    /// Unix milliseconds when the fact was recorded.
    pub at_ms: u64,
}

impl AttentionFact {
    fn new(reason: &str, pattern: impl Into<String>, at_ms: u64) -> Self {
        Self {
            heuristic: HEURISTIC.to_string(),
            certainty: "heuristic".to_string(),
            reason: reason.to_string(),
            pattern: pattern.into(),
            at_ms,
        }
    }
}

/// A detection before it is timestamped.
struct Detection {
    reason: &'static str,
    pattern: String,
}

/// The bounded per-session attention tracker: the decoded output tail plus the current fact.
#[derive(Default)]
pub(crate) struct AttentionTracker {
    tail: String,
    last_output: Option<Instant>,
    fact: Option<AttentionFact>,
}

impl AttentionTracker {
    /// Record decoded output. Keeps only the bounded tail.
    pub(crate) fn observe(&mut self, data: &str, now: Instant) {
        if data.is_empty() {
            return;
        }
        self.last_output = Some(now);
        self.tail.push_str(data);
        Self::trim_tail(&mut self.tail);
    }

    /// The user typed into the session: the prompt is no longer waiting on a human.
    pub(crate) fn clear_for_input(&mut self) {
        self.fact = None;
    }

    /// The child exited: a non-zero code raises the documented `nonzero-exit` fact.
    pub(crate) fn note_exit(&mut self, code: i32, at_ms: u64) {
        if code != 0 {
            self.fact = Some(AttentionFact::new(
                REASON_NONZERO_EXIT,
                format!("exit {code}"),
                at_ms,
            ));
        } else {
            self.fact = None;
        }
        // No further output is expected: a later evaluation must not clear the exit fact.
        self.last_output = None;
    }

    /// The current fact, if any (no evaluation).
    pub(crate) fn fact(&self) -> Option<AttentionFact> {
        self.fact.clone()
    }

    /// Evaluate the tail once the output has been quiet for [`QUIET_MS`].
    ///
    /// Returns the current fact. The quiet gate is what keeps a busy stream from latching a flag:
    /// exactly one evaluation happens after each quiet window, and a quiet window whose tail does
    /// not match clears the previous flag (the program moved on).
    pub(crate) fn evaluate(&mut self, now: Instant, now_ms: u64) -> Option<AttentionFact> {
        let Some(last_output) = self.last_output else {
            return self.fact();
        };
        if now.duration_since(last_output) < Duration::from_millis(QUIET_MS) {
            return self.fact();
        }
        self.last_output = None;
        self.fact = detect(&self.tail)
            .map(|detection| AttentionFact::new(detection.reason, detection.pattern, now_ms));
        self.fact()
    }

    /// Keep the tail bounded on a character boundary.
    fn trim_tail(tail: &mut String) {
        if tail.len() <= TAIL_CHARS {
            return;
        }
        let mut cut = tail.len() - TAIL_CHARS;
        while cut < tail.len() && !tail.is_char_boundary(cut) {
            cut += 1;
        }
        tail.drain(..cut);
    }
}

/// The pure detection rule (see the module docs for the documented list).
fn detect(tail: &str) -> Option<Detection> {
    if tail.is_empty() {
        return None;
    }
    if let Some(pattern) = osc_introducer(tail) {
        return Some(Detection {
            reason: REASON_OSC,
            pattern,
        });
    }
    // A prompt/question shape is more specific than a bare BEL (a terminal bell often accompanies a
    // prompt), so the shape is checked first; a BEL alone is still attention below.
    let last_line = last_line(tail);
    let stripped = codedon_terminal::tools::strip_ansi(&last_line);
    let trimmed = stripped.trim();
    if !trimmed.is_empty() && trimmed.chars().count() <= MAX_PROMPT_LINE_CHARS {
        let lower = trimmed.to_lowercase();
        let snippet = bounded_snippet(trimmed);
        if confirmation_token(&lower) {
            return Some(Detection {
                reason: REASON_BLOCKED_PROMPT,
                pattern: snippet,
            });
        }
        if lower.contains("press any key")
            || lower.contains("press a key")
            || lower.contains("press enter to continue")
        {
            return Some(Detection {
                reason: REASON_BLOCKED_PROMPT,
                pattern: snippet,
            });
        }
        if lower.ends_with("password:")
            || lower.ends_with("passphrase:")
            || lower.ends_with("passcode:")
            || lower.contains("enter password")
        {
            return Some(Detection {
                reason: REASON_BLOCKED_PROMPT,
                pattern: snippet,
            });
        }
        if trimmed.ends_with('?') {
            return Some(Detection {
                reason: REASON_QUESTION,
                pattern: snippet,
            });
        }
    }
    if tail.contains('\x07') {
        // One BEL can terminate an OSC; the OSC branch above already handled those. A remaining BEL
        // is the terminal bell convention.
        return Some(Detection {
            reason: REASON_BELL,
            pattern: "BEL".to_string(),
        });
    }
    None
}

/// A documented OSC notification introducer in the bounded tail.
fn osc_introducer(tail: &str) -> Option<String> {
    for introducer in ["\x1b]9;", "\x1b]777;", "\x1b]99;"] {
        if let Some(index) = tail.rfind(introducer) {
            let rest = &tail[index..];
            let body: String = rest.chars().take(PATTERN_CHARS).collect();
            return Some(body.replace('\x1b', "ESC"));
        }
    }
    None
}

/// The trailing confirmation token rule.
fn confirmation_token(lower: &str) -> bool {
    const TOKENS: [&str; 8] = [
        "(y/n)", "[y/n]", "[y/n", "[y/n)", "(yes/no)", "[yes/no]", "[yes/no", "yes/no",
    ];
    TOKENS.iter().any(|token| lower.ends_with(token))
}

/// The last non-empty line of the bounded tail.
fn last_line(tail: &str) -> String {
    let mut end = tail.len();
    // Skip the line terminators themselves, then take back to the previous one.
    let bytes = tail.as_bytes();
    while end > 0 && (bytes[end - 1] == b'\n' || bytes[end - 1] == b'\r') {
        end -= 1;
    }
    let mut start = end;
    while start > 0 && bytes[start - 1] != b'\n' && bytes[start - 1] != b'\r' {
        start -= 1;
    }
    while start < end && !tail.is_char_boundary(start) {
        start += 1;
    }
    tail[start..end].to_string()
}

/// A bounded, control-character-free snippet for the fact.
fn bounded_snippet(line: &str) -> String {
    line.chars()
        .filter(|character| !character.is_control())
        .take(PATTERN_CHARS)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tracker() -> AttentionTracker {
        AttentionTracker::default()
    }

    /// `now` advanced past the quiet window.
    fn quiet(now: Instant) -> (Instant, u64) {
        (
            now + Duration::from_millis(QUIET_MS + 50),
            1_700_000_000_000,
        )
    }

    #[test]
    fn a_confirmation_prompt_raises_a_labelled_blocked_prompt_after_quiet() {
        let start = Instant::now();
        let mut attention = tracker();
        attention.observe("Overwrite existing file? [y/N] ", start);
        // Not quiet yet: the heuristic must not guess mid-stream.
        assert!(attention.evaluate(start, 1).is_none());
        let (at, at_ms) = quiet(start);
        let fact = attention
            .evaluate(at, at_ms)
            .expect("a quiet confirmation prompt is attention");
        assert_eq!(fact.reason, REASON_BLOCKED_PROMPT);
        assert_eq!(fact.certainty, "heuristic");
        assert_eq!(fact.heuristic, HEURISTIC);
        assert_eq!(fact.at_ms, at_ms);
        assert!(fact.pattern.contains("[y/N]"), "{fact:?}");
    }

    #[test]
    fn an_osc_notification_and_a_bell_are_both_detected_and_reported_as_heuristic() {
        let start = Instant::now();
        let mut osc = tracker();
        osc.observe("\x1b]9;build finished\x07", start);
        let (at, _) = quiet(start);
        let fact = osc.evaluate(at, 7).expect("OSC 9 is attention");
        assert_eq!(fact.reason, REASON_OSC);
        assert_eq!(fact.certainty, "heuristic");

        let mut bell = tracker();
        bell.observe("ding\x07", start);
        let (at, _) = quiet(start);
        let fact = bell.evaluate(at, 8).expect("a BEL is attention");
        assert_eq!(fact.reason, REASON_BELL);
    }

    #[test]
    fn a_short_question_is_attention_but_a_long_line_ending_in_a_question_mark_is_not() {
        let start = Instant::now();
        let mut short = tracker();
        short.observe("Proceed with the deploy? ", start);
        let (at, _) = quiet(start);
        assert_eq!(
            short.evaluate(at, 9).map(|fact| fact.reason),
            Some(REASON_QUESTION.to_string())
        );

        let mut long = tracker();
        long.observe(
            &format!("{}? ", "x".repeat(MAX_PROMPT_LINE_CHARS + 10)),
            start,
        );
        let (at, _) = quiet(start);
        assert!(
            long.evaluate(at, 10).is_none(),
            "a long line is not a prompt shape"
        );
    }

    #[test]
    fn typing_clears_the_flag_and_a_quiet_non_matching_tail_clears_it_again() {
        let start = Instant::now();
        let mut attention = tracker();
        attention.observe("Continue? [y/N] ", start);
        let (at, _) = quiet(start);
        assert!(attention.evaluate(at, 11).is_some());
        attention.clear_for_input();
        assert!(attention.fact().is_none());

        // The program prints something else and goes quiet: no match, no flag.
        let later = Instant::now();
        attention.observe("building crate 3 of 8\n", later);
        let (at, _) = quiet(later);
        assert!(attention.evaluate(at, 12).is_none());
    }

    #[test]
    fn a_streaming_prompt_does_not_latch_before_quiet_and_busy_output_never_evaluates() {
        let start = Instant::now();
        let mut attention = tracker();
        attention.observe("Continue? [y/N] ", start);
        // Busy output keeps arriving: no quiet window elapses, so no evaluation happens.
        attention.observe("done\n", start + Duration::from_millis(100));
        let (at, _) = quiet(start + Duration::from_millis(100));
        assert!(
            attention.evaluate(at, 13).is_none(),
            "the last line is `done`, not a prompt"
        );
    }

    #[test]
    fn a_nonzero_exit_raises_the_documented_exit_fact_and_zero_does_not() {
        let mut failed = tracker();
        failed.note_exit(3, 14);
        let fact = failed.fact().expect("non-zero exit is attention");
        assert_eq!(fact.reason, REASON_NONZERO_EXIT);
        assert_eq!(fact.certainty, "heuristic");
        // A later evaluation must not clear the exit fact (no output follows an exit).
        assert!(failed.evaluate(Instant::now(), 15).is_some());

        let mut clean = tracker();
        clean.note_exit(0, 16);
        assert!(clean.fact().is_none(), "a successful exit needs no human");
    }

    #[test]
    fn the_tail_is_bounded_on_a_character_boundary() {
        let mut tail = "é".repeat(TAIL_CHARS);
        tail.push_str("Continue? [y/N] ");
        AttentionTracker::trim_tail(&mut tail);
        assert!(tail.len() <= TAIL_CHARS + 4, "tail length {}", tail.len());
        assert!(tail.is_char_boundary(0));
        assert!(tail.contains("[y/N]"));
    }

    #[test]
    fn ansi_sequences_are_stripped_before_a_prompt_shape_is_matched() {
        let start = Instant::now();
        let mut attention = tracker();
        attention.observe("\x1b[1mContinue? [y/N]\x1b[0m ", start);
        let (at, _) = quiet(start);
        let fact = attention.evaluate(at, 17).expect("prompt shape");
        assert_eq!(fact.reason, REASON_BLOCKED_PROMPT);
        assert!(!fact.pattern.contains('\x1b'));
    }
}
