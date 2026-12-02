//! Diff core types.
//!
//! These are the *shape* of a textual diff, not a diff engine: the engine (and eventually
//! CodeMirror's merge view) produces hunks; this crate only guarantees that the vocabulary is
//! typed and that a hunk is self-consistent enough to render. Hunk numbers are 1-based, as in
//! unified diff.

use serde::{Deserialize, Serialize};

use crate::file::FileDigest;
use crate::path::RootRelativePath;

/// The role of one line inside a hunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffLineKind {
    /// Unchanged context.
    Context,
    /// Present in the new file, absent from the old.
    Added,
    /// Present in the old file, absent from the new.
    Removed,
}

/// One line of a hunk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffLine {
    /// Whether the line is context, added or removed.
    pub kind: DiffLineKind,
    /// The line text, without its terminator.
    pub text: String,
}

impl DiffLine {
    /// A context line.
    #[must_use]
    pub fn context(text: impl Into<String>) -> Self {
        Self {
            kind: DiffLineKind::Context,
            text: text.into(),
        }
    }

    /// An added line.
    #[must_use]
    pub fn added(text: impl Into<String>) -> Self {
        Self {
            kind: DiffLineKind::Added,
            text: text.into(),
        }
    }

    /// A removed line.
    #[must_use]
    pub fn removed(text: impl Into<String>) -> Self {
        Self {
            kind: DiffLineKind::Removed,
            text: text.into(),
        }
    }
}

/// One contiguous change, with the surrounding context, in unified-diff coordinates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hunk {
    /// First line of the hunk in the old file (1-based).
    pub old_start: u32,
    /// Number of lines the hunk covers in the old file.
    pub old_lines: u32,
    /// First line of the hunk in the new file (1-based).
    pub new_start: u32,
    /// Number of lines the hunk covers in the new file.
    pub new_lines: u32,
    /// Optional function/section heading (`@@ … @@ heading`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heading: Option<String>,
    /// The lines of the hunk, in order.
    pub lines: Vec<DiffLine>,
}

impl Hunk {
    /// Build a hunk.
    #[must_use]
    pub fn new(old_start: u32, old_lines: u32, new_start: u32, new_lines: u32) -> Self {
        Self {
            old_start,
            old_lines,
            new_start,
            new_lines,
            heading: None,
            lines: Vec::new(),
        }
    }

    /// Attach a section heading.
    #[must_use]
    pub fn with_heading(mut self, heading: impl Into<String>) -> Self {
        self.heading = Some(heading.into());
        self
    }

    /// Append a line.
    #[must_use]
    pub fn with_line(mut self, line: DiffLine) -> Self {
        self.lines.push(line);
        self
    }

    /// True when the hunk changes nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.lines
            .iter()
            .all(|line| line.kind == DiffLineKind::Context)
    }
}

/// A file-level diff: the two sides plus their hunks.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileDiff {
    /// Path of the old side, when there is one (`None` for a created file).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_path: Option<RootRelativePath>,
    /// Path of the new side, when there is one (`None` for a deleted file).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_path: Option<RootRelativePath>,
    /// Digest of the old side, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_digest: Option<FileDigest>,
    /// Digest of the new side, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_digest: Option<FileDigest>,
    /// The hunks, in file order.
    #[serde(default)]
    pub hunks: Vec<Hunk>,
}

impl FileDiff {
    /// An empty diff.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// True when the diff changes nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.hunks.is_empty() || self.hunks.iter().all(Hunk::is_empty)
    }

    /// Total added and removed line counts across every hunk.
    #[must_use]
    pub fn line_counts(&self) -> (usize, usize) {
        let mut added = 0;
        let mut removed = 0;
        for line in self.hunks.iter().flat_map(|hunk| &hunk.lines) {
            match line.kind {
                DiffLineKind::Added => added += 1,
                DiffLineKind::Removed => removed += 1,
                DiffLineKind::Context => {}
            }
        }
        (added, removed)
    }
}

#[cfg(test)]
mod tests {
    use super::{DiffLine, FileDiff, Hunk};

    #[test]
    fn an_empty_diff_reports_empty() {
        assert!(FileDiff::new().is_empty());
        let mut diff = FileDiff::new();
        diff.hunks
            .push(Hunk::new(1, 1, 1, 1).with_line(DiffLine::context("unchanged")));
        assert!(diff.is_empty());
    }

    #[test]
    fn line_counts_add_and_remove() {
        let mut diff = FileDiff::new();
        diff.hunks.push(
            Hunk::new(1, 3, 1, 4)
                .with_heading("fn main()")
                .with_line(DiffLine::context("fn main() {"))
                .with_line(DiffLine::removed("    old();"))
                .with_line(DiffLine::added("    new();"))
                .with_line(DiffLine::added("    more();")),
        );
        assert!(!diff.is_empty());
        assert_eq!(diff.line_counts(), (2, 1));
    }

    #[test]
    fn serde_round_trip_and_optional_fields() {
        let mut diff = FileDiff::new();
        diff.hunks
            .push(Hunk::new(1, 1, 1, 2).with_line(DiffLine::added("hello")));
        let json = serde_json::to_string(&diff).expect("serialise");
        let parsed: FileDiff = serde_json::from_str(&json).expect("deserialise");
        assert_eq!(parsed, diff);
        assert!(!json.contains("old_path"));
        assert!(!json.contains("heading"));
    }
}
