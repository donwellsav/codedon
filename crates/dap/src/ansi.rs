//! The defensive ANSI stripper (no new dependency).
//!
//! The client advertises `supportsANSIStyling: false` because the webview console is plain text, and
//! adapters sometimes ignore the capability anyway (lldb-dap and debugpy both colour output by
//! default). Rust's standard library has no escape-sequence scanner, and the research record forbids
//! a new crate for ~60 lines, so this module is a small state machine:
//!
//! - CSI: `ESC [ … final-byte` (SGR colours, cursor movement, erase) — removed;
//! - OSC: `ESC ] … BEL` or `ESC ] … ESC \` (hyperlinks, window titles) — removed;
//! - two-byte escapes (`ESC c`, `ESC 7`, …) — removed;
//! - C0 control characters other than `\n`, `\r`, `\t` are dropped (they would corrupt the log view);
//! - an unterminated sequence at the end of a chunk is dropped (a split escape is never rendered as
//!   literal junk; the next chunk starts clean, which is the safe choice for a log pane).
//!
//! The tests cover the shapes the fake adapter sends (SGR, truecolour, OSC 8, split chunks) and the
//! invariant that ordinary text — including non-ASCII — passes through unchanged.

/// Remove ANSI escape sequences and C0 control characters from `input`.
#[must_use]
pub fn strip_ansi(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut index = 0usize;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == 0x1b {
            index += 1;
            if index >= bytes.len() {
                break;
            }
            match bytes[index] {
                b'[' => {
                    index += 1;
                    // CSI: parameters 0x30..=0x3F, intermediates 0x20..=0x2F, final 0x40..=0x7E.
                    while index < bytes.len() && !(0x40..=0x7e).contains(&bytes[index]) {
                        index += 1;
                    }
                    if index < bytes.len() {
                        index += 1;
                    }
                }
                b']' => {
                    index += 1;
                    // OSC: terminated by BEL or ST (ESC \).
                    while index < bytes.len() {
                        if bytes[index] == 0x07 {
                            index += 1;
                            break;
                        }
                        if bytes[index] == 0x1b && bytes.get(index + 1) == Some(&b'\\') {
                            index += 2;
                            break;
                        }
                        index += 1;
                    }
                }
                _ => {
                    index += 1;
                }
            }
            continue;
        }
        if byte < 0x20 && !matches!(byte, b'\n' | b'\r' | b'\t') {
            index += 1;
            continue;
        }
        // Copy one UTF-8 scalar through unchanged.
        let width = match byte {
            0x00..=0x7f => 1,
            0xc0..=0xdf => 2,
            0xe0..=0xef => 3,
            _ => 4,
        };
        let end = (index + width).min(bytes.len());
        out.push_str(&input[index..end]);
        index = end;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::strip_ansi;

    #[test]
    fn sgr_and_truecolour_sequences_are_removed() {
        assert_eq!(strip_ansi("\x1b[31mred\x1b[0m plain"), "red plain");
        assert_eq!(
            strip_ansi("\x1b[38;2;255;0;0mtruecolour\x1b[39m"),
            "truecolour"
        );
        assert_eq!(
            strip_ansi("\x1b[1;4;32mbold underline\x1b[0m"),
            "bold underline"
        );
    }

    #[test]
    fn osc_hyperlinks_and_titles_are_removed_in_both_terminations() {
        assert_eq!(
            strip_ansi("\x1b]8;;https://example.test\x1b\\link\x1b]8;;\x1b\\"),
            "link"
        );
        assert_eq!(strip_ansi("before\x1b]0;title\x07after"), "beforeafter");
    }

    #[test]
    fn ordinary_text_and_multibyte_characters_pass_through() {
        let text = "héllo 中文 🐳\nsecond\ttab\r\n";
        assert_eq!(strip_ansi(text), text);
    }

    #[test]
    fn an_unterminated_sequence_at_the_end_of_a_chunk_is_dropped() {
        assert_eq!(strip_ansi("text\x1b[31"), "text");
        assert_eq!(strip_ansi("text\x1b"), "text");
        assert_eq!(strip_ansi("text\x1b]8;;http"), "text");
    }

    #[test]
    fn c0_controls_are_dropped_but_newlines_survive() {
        assert_eq!(strip_ansi("a\x00b\x07c\n"), "abc\n");
    }
}
