//! Line terminators: the per-line [`Eol`] kind and the RLE [`EolMap`] that makes mixed-EOL files
//! round-trip byte-identically.
//!
//! # Why a run map and not a facet
//!
//! CodeMirror's `lineSeparator` facet holds **one** string. A file that mixes `\n` and `\r\n` lines
//! cannot be expressed by it: setting `"\r\n"` rewrites every LF line on save, leaving the default
//! joins everything with `"\n"`. Both change bytes the user did not edit (research E57).
//!
//! So the file's terminators live here, as runs:
//!
//! ```text
//! EolMap = [(412, CrLf), (1, Lf), (300, Lf)]   // a 713-line file that is mostly CRLF
//! ```
//!
//! One entry per *change of terminator*, not per line, so the common file costs one entry. The
//! final line is not in the map unless the file ends with a terminator (it is implicit, which is
//! what keeps "no trailing newline" exact).
//!
//! # The normalized text
//!
//! [`EolMap::scan`] converts a decoded document into the **normalized** form this crate stores —
//! every terminator replaced by a single `'\n'` — because that form's UTF-16 length is exactly the
//! CodeMirror document length (a CM6 line break counts as one unit even for CRLF). The map is the
//! authority on the original bytes and [`EolMap::apply`] puts them back.

use crate::error::DocumentError;

/// One line terminator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Eol {
    /// `\n` (LF).
    Lf,
    /// `\r\n` (CRLF).
    CrLf,
    /// `\r` (CR, classic Mac).
    Cr,
}

impl Eol {
    /// The canonical wire/label form: `"lf"`, `"crlf"`, `"cr"`.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Lf => "lf",
            Self::CrLf => "crlf",
            Self::Cr => "cr",
        }
    }

    /// Parse a canonical label.
    #[must_use]
    pub const fn parse(label: &str) -> Option<Self> {
        match label.as_bytes() {
            b"lf" => Some(Self::Lf),
            b"crlf" => Some(Self::CrLf),
            b"cr" => Some(Self::Cr),
            _ => None,
        }
    }

    /// The terminator's bytes.
    #[must_use]
    pub const fn as_bytes(self) -> &'static [u8] {
        match self {
            Self::Lf => b"\n",
            Self::CrLf => b"\r\n",
            Self::Cr => b"\r",
        }
    }

    /// The terminator as a string (always one CM6 line break).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Lf => "\n",
            Self::CrLf => "\r\n",
            Self::Cr => "\r",
        }
    }
}

/// What a document's line endings look like as a whole (`DocumentMeta.eol`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EolKind {
    /// Every terminator is LF.
    Lf,
    /// Every terminator is CRLF.
    CrLf,
    /// Every terminator is CR.
    Cr,
    /// More than one kind appears; the [`EolMap`] is the authority.
    Mixed,
}

impl EolKind {
    /// The wire label: `"lf"`, `"crlf"`, `"cr"`, `"mixed"`.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Lf => "lf",
            Self::CrLf => "crlf",
            Self::Cr => "cr",
            Self::Mixed => "mixed",
        }
    }

    /// Parse a wire label. Unknown kinds are `None` (the closed vocabulary rule).
    #[must_use]
    pub const fn parse(label: &str) -> Option<Self> {
        match label.as_bytes() {
            b"lf" => Some(Self::Lf),
            b"crlf" => Some(Self::CrLf),
            b"cr" => Some(Self::Cr),
            b"mixed" => Some(Self::Mixed),
            _ => None,
        }
    }
}

/// The RLE map of a document's line terminators.
///
/// Construct with [`EolMap::scan`] (which also normalizes the text) or [`EolMap::from_runs`];
/// serialize the original terminators back with [`EolMap::apply`]. The type is deliberately not
/// `Default`: an empty map and a one-line file are different facts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EolMap {
    /// `(run_len, eol)` pairs, coalesced: no zero runs and no two adjacent runs with the same kind.
    runs: Vec<(u32, Eol)>,
}

impl EolMap {
    /// Scan a decoded document, returning the normalized text (every terminator → `'\n'`) and the
    /// run map of the original terminators.
    ///
    /// This is the only constructor that reads a decoded string: it is O(n), allocates the
    /// normalized text once, and never grows the run list on a single-terminator file.
    #[must_use]
    pub fn scan(decoded: &str) -> (String, Self) {
        let bytes = decoded.as_bytes();
        let mut text = String::with_capacity(decoded.len());
        let mut runs: Vec<(u32, Eol)> = Vec::new();
        let mut start = 0_usize;
        let mut index = 0_usize;
        while index < bytes.len() {
            match bytes[index] {
                b'\n' => {
                    text.push_str(&decoded[start..index]);
                    text.push('\n');
                    push_run(&mut runs, Eol::Lf);
                    index += 1;
                    start = index;
                }
                b'\r' => {
                    text.push_str(&decoded[start..index]);
                    text.push('\n');
                    if bytes.get(index + 1) == Some(&b'\n') {
                        push_run(&mut runs, Eol::CrLf);
                        index += 2;
                    } else {
                        push_run(&mut runs, Eol::Cr);
                        index += 1;
                    }
                    start = index;
                }
                _ => index += 1,
            }
        }
        text.push_str(&decoded[start..]);
        (text, Self { runs })
    }

    /// Build a map from explicit runs (coalescing zero runs and equal neighbours).
    #[must_use]
    pub fn from_runs(runs: impl IntoIterator<Item = (u32, Eol)>) -> Self {
        let mut coalesced: Vec<(u32, Eol)> = Vec::new();
        for (len, eol) in runs {
            if len == 0 {
                continue;
            }
            match coalesced.last_mut() {
                Some((length, last)) if *last == eol => *length = length.saturating_add(len),
                _ => coalesced.push((len, eol)),
            }
        }
        Self { runs: coalesced }
    }

    /// The runs, in document order.
    #[must_use]
    pub fn runs(&self) -> &[(u32, Eol)] {
        &self.runs
    }

    /// Number of terminator *runs* (the on-wire cost of the map).
    #[must_use]
    pub fn run_count(&self) -> usize {
        self.runs.len()
    }

    /// Number of line terminators described by the map.
    #[must_use]
    pub fn terminator_count(&self) -> u64 {
        self.runs.iter().map(|(length, _)| u64::from(*length)).sum()
    }

    /// The document-wide [`EolKind`].
    #[must_use]
    pub fn kind(&self) -> EolKind {
        let mut kinds = self.runs.iter().map(|(_, eol)| *eol);
        let Some(first) = kinds.next() else {
            // No terminators: a one-line file. Report LF (the editor's default and the byte-identical
            // save, because applying an empty map to a terminator-free text is empty).
            return EolKind::Lf;
        };
        if kinds.all(|eol| eol == first) {
            match first {
                Eol::Lf => EolKind::Lf,
                Eol::CrLf => EolKind::CrLf,
                Eol::Cr => EolKind::Cr,
            }
        } else {
            EolKind::Mixed
        }
    }

    /// The terminator kind used by most lines (ties go to the earlier run), or `None` for a file
    /// with no terminators.
    ///
    /// The UI configures `EditorState.lineSeparator` from this so `<Enter>` inserts the terminator
    /// the file already uses; the map — not the facet — is the authority on save, and a unit test
    /// asserts the two agree for every fixture.
    #[must_use]
    pub fn dominant(&self) -> Option<Eol> {
        let mut best: Option<(u32, Eol)> = None;
        for (length, eol) in &self.runs {
            if best.is_none_or(|(best_len, _)| *length > best_len) {
                best = Some((*length, *eol));
            }
        }
        best.map(|(_, eol)| eol)
    }

    /// The canonical ASCII wire/header form: `"412:crlf,1:lf"` (empty for a terminator-free file).
    #[must_use]
    pub fn encode_wire(&self) -> String {
        let mut out = String::new();
        for (index, (length, eol)) in self.runs.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            out.push_str(&length.to_string());
            out.push(':');
            out.push_str(eol.label());
        }
        out
    }

    /// Parse the canonical wire form. A malformed map fails closed.
    pub fn parse_wire(value: &str) -> Result<Self, DocumentError> {
        let mut runs: Vec<(u32, Eol)> = Vec::new();
        if value.is_empty() {
            return Ok(Self { runs });
        }
        for part in value.split(',') {
            let Some((length, label)) = part.split_once(':') else {
                return Err(DocumentError::InvalidEolMap {
                    value: value.to_string(),
                    reason: "expected `<run_len>:<eol>`",
                });
            };
            let length: u32 = length.parse().map_err(|_| DocumentError::InvalidEolMap {
                value: value.to_string(),
                reason: "the run length is not a u32",
            })?;
            if length == 0 {
                return Err(DocumentError::InvalidEolMap {
                    value: value.to_string(),
                    reason: "a run length of zero is not allowed",
                });
            }
            let Some(eol) = Eol::parse(label) else {
                return Err(DocumentError::InvalidEolMap {
                    value: value.to_string(),
                    reason: "unknown EOL kind",
                });
            };
            if let Some((_, previous)) = runs.last()
                && *previous == eol
            {
                return Err(DocumentError::InvalidEolMap {
                    value: value.to_string(),
                    reason: "adjacent runs must be coalesced",
                });
            }
            runs.push((length, eol));
        }
        Ok(Self { runs })
    }

    /// Re-emit the original terminators into the normalized text.
    ///
    /// Fails with [`DocumentError::EolMismatch`] when the map does not describe this text (which is
    /// the guard that makes "byte-identical save" a checked property rather than a hope).
    pub fn apply(&self, normalized: &str) -> Result<String, DocumentError> {
        let found = normalized.bytes().filter(|byte| *byte == b'\n').count() as u64;
        let expected = self.terminator_count();
        if found != expected {
            return Err(DocumentError::EolMismatch { expected, found });
        }
        if expected == 0 {
            return Ok(normalized.to_string());
        }
        let mut out =
            String::with_capacity(normalized.len() + usize::try_from(expected).unwrap_or(0));
        let mut run_index = 0_usize;
        let mut run_remaining = self.runs.first().map_or(0, |(length, _)| *length);
        let mut line_start = 0_usize;
        for (index, byte) in normalized.bytes().enumerate() {
            if byte != b'\n' {
                continue;
            }
            out.push_str(&normalized[line_start..index]);
            // The invariant above guarantees a run is available here.
            let (_, eol) = self.runs[run_index];
            out.push_str(eol.as_str());
            run_remaining -= 1;
            if run_remaining == 0 {
                run_index += 1;
                run_remaining = self.runs.get(run_index).map_or(0, |(length, _)| *length);
            }
            line_start = index + 1;
        }
        out.push_str(&normalized[line_start..]);
        Ok(out)
    }

    /// Adapt the map to a text after an edit.
    ///
    /// The map describes the file as it was opened; the editor's text has a different number of
    /// terminators once lines are added or removed. This preserves the original terminators for the
    /// unchanged prefix and appends the **dominant** terminator for new lines (removals truncate the
    /// map from the end). It is deterministic and keeps an unedited save byte-identical; a mixed-EOL
    /// file keeps its mix for the lines that existed when it was opened.
    pub fn adapt(&self, normalized: &str) -> Result<Self, DocumentError> {
        let found = normalized.bytes().filter(|byte| *byte == b'\n').count() as u64;
        let current = self.terminator_count();
        if found == current {
            return Ok(self.clone());
        }
        if found < current {
            let mut remaining = found;
            let mut runs: Vec<(u32, Eol)> = Vec::new();
            for (length, eol) in &self.runs {
                let keep = remaining.min(u64::from(*length));
                if keep > 0 {
                    runs.push((u32::try_from(keep).unwrap_or(u32::MAX), *eol));
                    remaining -= keep;
                }
                if remaining == 0 {
                    break;
                }
            }
            return Ok(Self { runs });
        }
        let filler = self.dominant().unwrap_or(Eol::Lf);
        let mut runs = self.runs.clone();
        let extra = u32::try_from(found - current).unwrap_or(u32::MAX);
        match runs.last_mut() {
            Some((length, eol)) if *eol == filler => *length = length.saturating_add(extra),
            _ => runs.push((extra, filler)),
        }
        Ok(Self { runs })
    }

    /// The number of logical lines this map implies for a text with `terminators` of them.
    #[must_use]
    pub fn line_count(terminators: u64) -> u64 {
        terminators.saturating_add(1)
    }
}

/// Append one terminator of `eol` to the run list, coalescing with the previous run.
fn push_run(runs: &mut Vec<(u32, Eol)>, eol: Eol) {
    if let Some((length, last)) = runs.last_mut()
        && *last == eol
    {
        *length = length.saturating_add(1);
        return;
    }
    runs.push((1, eol));
}

#[cfg(test)]
mod tests {
    use super::{Eol, EolKind, EolMap};
    use crate::error::DocumentError;

    #[test]
    fn pure_lf_is_one_run() {
        let (text, map) = EolMap::scan("a\nb\nc\n");
        assert_eq!(text, "a\nb\nc\n");
        assert_eq!(map.runs(), &[(3, Eol::Lf)]);
        assert_eq!(map.kind(), EolKind::Lf);
        assert_eq!(map.dominant(), Some(Eol::Lf));
        assert_eq!(map.apply(&text).expect("apply"), "a\nb\nc\n");
    }

    #[test]
    fn pure_crlf_is_preserved_byte_for_byte() {
        let original = "a\r\nb\r\nc\r\n";
        let (text, map) = EolMap::scan(original);
        assert_eq!(text, "a\nb\nc\n", "CM6 sees one unit per break");
        assert_eq!(map.kind(), EolKind::CrLf);
        assert_eq!(map.apply(&text).expect("apply"), original);
    }

    #[test]
    fn mixed_endings_are_a_run_map_not_a_normalisation() {
        let original = "a\r\nb\nc\nd\r\n";
        let (text, map) = EolMap::scan(original);
        assert_eq!(text, "a\nb\nc\nd\n");
        assert_eq!(map.runs(), &[(1, Eol::CrLf), (2, Eol::Lf), (1, Eol::CrLf)]);
        assert_eq!(map.kind(), EolKind::Mixed);
        assert_eq!(map.dominant(), Some(Eol::Lf));
        assert_eq!(map.apply(&text).expect("apply"), original);
    }

    #[test]
    fn cr_only_and_no_trailing_newline_round_trip() {
        let original = "a\rb\rc";
        let (text, map) = EolMap::scan(original);
        assert_eq!(text, "a\nb\nc");
        assert_eq!(map.runs(), &[(2, Eol::Cr)]);
        assert_eq!(map.apply(&text).expect("apply"), original);

        let (text, map) = EolMap::scan("one line only");
        assert_eq!(text, "one line only");
        assert_eq!(map.runs(), &[]);
        assert_eq!(map.kind(), EolKind::Lf);
        assert_eq!(map.dominant(), None);
        assert_eq!(map.apply(&text).expect("apply"), "one line only");
    }

    #[test]
    fn empty_file_is_one_empty_line() {
        let (text, map) = EolMap::scan("");
        assert_eq!(text, "");
        assert_eq!(map.terminator_count(), 0);
        assert_eq!(map.apply(&text).expect("apply"), "");
    }

    #[test]
    fn wire_form_round_trips() {
        let (_, map) = EolMap::scan("a\r\nb\nc\nc\nc\r\n");
        let wire = map.encode_wire();
        assert_eq!(wire, "1:crlf,3:lf,1:crlf");
        assert_eq!(EolMap::parse_wire(&wire).expect("parse"), map);
        assert!(EolMap::parse_wire("").expect("empty").runs().is_empty());
        for bad in ["x:lf", "0:lf", "1:unix", "1:lf,2:lf", "1", ","] {
            assert!(EolMap::parse_wire(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_map_that_does_not_describe_the_text_is_refused() {
        let (text, map) = EolMap::scan("a\r\nb\r\n");
        let error = map.apply("a\nb\nc\n").expect_err("mismatch");
        assert!(matches!(error, DocumentError::EolMismatch { .. }));
        assert_eq!(map.apply(&text).expect("apply"), "a\r\nb\r\n");
    }

    #[test]
    fn adapt_extends_with_the_dominant_terminator_and_truncates_from_the_end() {
        let (_, map) = EolMap::scan("a\r\nb\r\nc\r\n");
        // Two new lines typed in the editor: they get CRLF (the dominant terminator).
        let adapted = map.adapt("a\nb\nc\nd\ne\n").expect("adapt");
        assert_eq!(adapted.runs(), &[(5, Eol::CrLf)]);
        assert_eq!(
            adapted.apply("a\nb\nc\nd\ne\n").expect("apply"),
            "a\r\nb\r\nc\r\nd\r\ne\r\n"
        );
        // Deleting the last two lines truncates the map.
        let truncated = map.adapt("a\nb\n").expect("adapt");
        assert_eq!(truncated.runs(), &[(2, Eol::CrLf)]);
        // An unchanged text returns the map unchanged.
        assert_eq!(map.adapt("a\nb\nc\n").expect("adapt"), map);
        // A mixed map keeps its prefix and extends with the dominant kind.
        let (_, mixed) = EolMap::scan("a\r\nb\nc\n");
        let adapted = mixed.adapt("a\nb\nc\nd\n").expect("adapt");
        assert_eq!(adapted.runs(), &[(1, Eol::CrLf), (3, Eol::Lf)]);
    }

    #[test]
    fn from_runs_coalesces_and_ignores_zero_runs() {
        let map = EolMap::from_runs([(1, Eol::Lf), (0, Eol::CrLf), (2, Eol::Lf), (3, Eol::Cr)]);
        assert_eq!(map.runs(), &[(3, Eol::Lf), (3, Eol::Cr)]);
        assert_eq!(map.terminator_count(), 6);
    }
}
