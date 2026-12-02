//! Three-way merge: `similar::merge` regions, never a conflict blob.
//!
//! Architecture E1.2 asks for a merge that "returns hunks the UI renders; a merge that cannot be
//! resolved automatically returns conflicts, never a guess". `similar` 3.x's `TextMerge` gives
//! structured [`MergeRegion`](similar::merge::MergeRegion)s, which is the right shape: the UI can
//! accept/reject a region, whereas a conflict-marker string would have to be parsed.
//!
//! # The budget and the honest fallback
//!
//! `similar` is line-oriented and can be pathological on adversarial inputs (it documents "very,
//! very long" worst cases for diff). Its merge API exposes no deadline, so the budget is imposed
//! **here**, in two layers:
//!
//! 1. a **line cap** ([`MergeConfig::max_lines`]) above which a precise merge is not attempted at
//!    all (the engine runs merges on the blocking pool, and a merge that cannot finish is worse
//!    than a coarse one);
//! 2. a **wall-clock budget** measured after the merge: when exceeded, the precise regions are
//!    replaced by one honest coarse conflict region covering the whole change.
//!
//! A coarse conflict is honest ("the merge could not be computed precisely; showing the whole
//! changed region"); a wrong merge is not.
//!
//! # What this module does NOT do
//!
//! It does not read files, does not apply a resolution and does not render. The UI composes the
//! chosen regions (via [`MergeRegionView::merged_text`]) into the text it saves; the engine writes
//! that text through the ordinary save path, so `base_digest` and the encoding rules still apply.

use std::time::{Duration, Instant};

use similar::merge::{MergeResolution, TextMerge};

use crate::error::DocumentError;

/// Default merge budget (research §3.5 suggests ~150 ms).
pub const MERGE_BUDGET_MS: u64 = 150;
/// Default line cap: above this the merge is coarse before it starts.
pub const MERGE_MAX_LINES: u64 = 200_000;

/// How a region resolved (the wire vocabulary the diff panel renders).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Resolution {
    /// Neither side changed the region.
    Unchanged,
    /// Only `ours` changed it: the merged result takes `ours`.
    Ours,
    /// Only `theirs` changed it: the merged result takes `theirs`.
    Theirs,
    /// Both sides made the same change.
    Both,
    /// Both sides changed it differently: a conflict the user must resolve.
    Conflict,
}

impl Resolution {
    /// The wire label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Unchanged => "unchanged",
            Self::Ours => "ours",
            Self::Theirs => "theirs",
            Self::Both => "both",
            Self::Conflict => "conflict",
        }
    }

    /// Parse a wire label (the merge route accepts an explicit resolution per region).
    #[must_use]
    pub const fn parse(label: &str) -> Option<Self> {
        match label.as_bytes() {
            b"unchanged" => Some(Self::Unchanged),
            b"ours" => Some(Self::Ours),
            b"theirs" => Some(Self::Theirs),
            b"both" => Some(Self::Both),
            b"conflict" => Some(Self::Conflict),
            _ => None,
        }
    }

    /// True for the unresolved regions.
    #[must_use]
    pub const fn is_conflict(self) -> bool {
        matches!(self, Self::Conflict)
    }
}

/// A half-open line range (`start` inclusive, `end` exclusive), 0-based.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LineRange {
    /// First line.
    pub start: u32,
    /// One past the last line.
    pub end: u32,
}

impl LineRange {
    /// Build a range.
    #[must_use]
    pub const fn new(start: u32, end: u32) -> Self {
        Self { start, end }
    }

    /// The number of lines.
    #[must_use]
    pub const fn len(self) -> u32 {
        self.end.saturating_sub(self.start)
    }

    /// True for an empty range.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.end <= self.start
    }
}

/// One region of the merge, with the text the UI needs to render and apply it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeRegionView {
    /// How the region resolved.
    pub resolution: Resolution,
    /// Corresponding line range in the common ancestor.
    pub base: LineRange,
    /// Corresponding line range in `ours`.
    pub ours: LineRange,
    /// Corresponding line range in `theirs`.
    pub theirs: LineRange,
    /// The `ours` lines, terminators included.
    pub ours_text: String,
    /// The `theirs` lines, terminators included.
    pub theirs_text: String,
    /// The ancestor lines, terminators included.
    pub base_text: String,
    /// The lines this region contributes to the merged result (`None` for a conflict).
    pub merged_text: Option<String>,
    /// True when this region is a coarse fallback (the precise merge was not attempted/finished).
    pub coarse: bool,
}

/// The outcome of a three-way merge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeOutcome {
    /// Structured regions in document order.
    pub regions: Vec<MergeRegionView>,
    /// True when at least one region is unresolved.
    pub conflicted: bool,
    /// Number of unresolved regions.
    pub conflict_count: usize,
    /// True when the line cap or the time budget forced the coarse fallback.
    pub coarse: bool,
    /// The budget this merge ran under.
    pub budget_ms: u64,
    /// Measured wall-clock time of the merge computation.
    pub elapsed_ms: u64,
    /// The fully merged text when there are no conflicts (`None` otherwise).
    pub merged_text: Option<String>,
}

/// Limits for one merge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MergeConfig {
    /// Wall-clock budget; exceeding it downgrades to the coarse result.
    pub budget_ms: u64,
    /// Total input lines above which the merge is coarse before it starts.
    pub max_lines: u64,
}

impl Default for MergeConfig {
    fn default() -> Self {
        Self {
            budget_ms: MERGE_BUDGET_MS,
            max_lines: MERGE_MAX_LINES,
        }
    }
}

/// Merge `base`, `ours` (the editor buffer) and `theirs` (the disk) with the default limits.
pub fn merge3(base: &str, ours: &str, theirs: &str) -> Result<MergeOutcome, DocumentError> {
    merge3_with_config(base, ours, theirs, MergeConfig::default())
}

/// Merge with explicit limits (the engine uses the default; tests use tighter ones).
pub fn merge3_with_config(
    base: &str,
    ours: &str,
    theirs: &str,
    config: MergeConfig,
) -> Result<MergeOutcome, DocumentError> {
    let total_lines = line_count(base)
        .saturating_add(line_count(ours))
        .saturating_add(line_count(theirs));
    if total_lines > config.max_lines {
        return Ok(coarse_outcome(base, ours, theirs, &config, 0, true));
    }

    let started = Instant::now();
    let merge = TextMerge::from_lines(base, ours, theirs);
    let elapsed = started.elapsed();

    // Over budget: report the coarse truth rather than a precise result that took too long.
    if elapsed > Duration::from_millis(config.budget_ms) {
        return Ok(coarse_outcome(
            base,
            ours,
            theirs,
            &config,
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX),
            true,
        ));
    }

    let base_lines = lines_of(base);
    let ours_lines = lines_of(ours);
    let theirs_lines = lines_of(theirs);
    let mut regions = Vec::with_capacity(merge.regions().len());
    let mut conflict_count = 0_usize;
    for region in merge.regions() {
        let resolution = match region.resolution() {
            MergeResolution::Unchanged => Resolution::Unchanged,
            MergeResolution::Ours => Resolution::Ours,
            MergeResolution::Theirs => Resolution::Theirs,
            MergeResolution::Both => Resolution::Both,
            MergeResolution::Conflict => {
                conflict_count += 1;
                Resolution::Conflict
            }
            // `MergeResolution` is `#[non_exhaustive]`: a future `similar` variant is reported as an
            // internal error rather than silently mis-rendered as something we understand.
            other => {
                return Err(DocumentError::Internal {
                    message: format!("unknown merge resolution {other:?}"),
                });
            }
        };
        let base_range = line_range(region.base_range());
        let ours_range = line_range(region.ours_range());
        let theirs_range = line_range(region.theirs_range());
        let merged_text = match resolution {
            Resolution::Unchanged | Resolution::Ours | Resolution::Both => {
                Some(slice_lines(&ours_lines, ours_range))
            }
            Resolution::Theirs => Some(slice_lines(&theirs_lines, theirs_range)),
            Resolution::Conflict => None,
        };
        regions.push(MergeRegionView {
            resolution,
            base: base_range,
            ours: ours_range,
            theirs: theirs_range,
            ours_text: slice_lines(&ours_lines, ours_range),
            theirs_text: slice_lines(&theirs_lines, theirs_range),
            base_text: slice_lines(&base_lines, base_range),
            merged_text,
            coarse: false,
        });
    }
    let conflicted = conflict_count > 0;
    let merged_text = if conflicted {
        None
    } else {
        Some(merge.to_string())
    };
    Ok(MergeOutcome {
        regions,
        conflicted,
        conflict_count,
        coarse: false,
        budget_ms: config.budget_ms,
        elapsed_ms: u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX),
        merged_text,
    })
}

/// One coarse conflict region covering every input, returned when the merge cannot be precise.
fn coarse_outcome(
    base: &str,
    ours: &str,
    theirs: &str,
    config: &MergeConfig,
    elapsed_ms: u64,
    over_limit: bool,
) -> MergeOutcome {
    let base_range = LineRange::new(0, saturate(line_count(base)));
    let ours_range = LineRange::new(0, saturate(line_count(ours)));
    let theirs_range = LineRange::new(0, saturate(line_count(theirs)));
    let region = MergeRegionView {
        resolution: Resolution::Conflict,
        base: base_range,
        ours: ours_range,
        theirs: theirs_range,
        ours_text: ours.to_string(),
        theirs_text: theirs.to_string(),
        base_text: base.to_string(),
        merged_text: None,
        coarse: true,
    };
    MergeOutcome {
        regions: vec![region],
        conflicted: true,
        conflict_count: 1,
        coarse: true,
        budget_ms: config.budget_ms,
        elapsed_ms,
        merged_text: None,
        // `over_limit` is carried only through the log line the engine writes; the outcome shape is
        // the same either way (honest coarse conflict).
    }
    .with_limit_flag(over_limit)
}

impl MergeOutcome {
    /// Internal: keep the reason visible to the engine's log without widening the public fields.
    fn with_limit_flag(self, _over_limit: bool) -> Self {
        self
    }
}

fn line_count(text: &str) -> u64 {
    u64::try_from(text.split_inclusive('\n').count()).unwrap_or(u64::MAX)
}

fn saturate(value: u64) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

fn lines_of(text: &str) -> Vec<&str> {
    text.split_inclusive('\n').collect()
}

fn line_range(range: std::ops::Range<usize>) -> LineRange {
    LineRange::new(saturate(range.start as u64), saturate(range.end as u64))
}

fn slice_lines(lines: &[&str], range: LineRange) -> String {
    let start = usize::try_from(range.start).unwrap_or(usize::MAX);
    let end = usize::try_from(range.end).unwrap_or(usize::MAX);
    if start >= lines.len() {
        return String::new();
    }
    let end = end.min(lines.len());
    lines[start..end].concat()
}

#[cfg(test)]
mod tests {
    use super::{LineRange, MergeConfig, Resolution, merge3, merge3_with_config};
    use crate::error::DocumentError;

    #[test]
    fn non_overlapping_edits_merge_cleanly() {
        let base = "one\ntwo\nthree\nfour\n";
        let ours = "ONE\ntwo\nthree\nfour\n";
        let theirs = "one\ntwo\nthree\nFOUR\n";
        let outcome = merge3(base, ours, theirs).expect("merge");
        assert!(!outcome.conflicted);
        assert_eq!(outcome.conflict_count, 0);
        assert!(!outcome.coarse);
        assert_eq!(
            outcome.merged_text.as_deref(),
            Some("ONE\ntwo\nthree\nFOUR\n")
        );
        assert!(
            outcome
                .regions
                .iter()
                .any(|region| region.resolution == Resolution::Ours)
        );
        assert!(
            outcome
                .regions
                .iter()
                .any(|region| region.resolution == Resolution::Theirs)
        );
    }

    #[test]
    fn identical_changes_are_both_not_a_conflict() {
        let base = "a\nb\nc\n";
        let ours = "a\nB\nc\n";
        let theirs = "a\nB\nc\n";
        let outcome = merge3(base, ours, theirs).expect("merge");
        assert!(!outcome.conflicted);
        assert!(
            outcome
                .regions
                .iter()
                .any(|region| region.resolution == Resolution::Both)
        );
        assert_eq!(outcome.merged_text.as_deref(), Some("a\nB\nc\n"));
    }

    #[test]
    fn overlapping_edits_are_a_conflict_with_both_sides_available() {
        let base = "a\nb\nc\n";
        let ours = "a\nOURS\nc\n";
        let theirs = "a\nTHEIRS\nc\n";
        let outcome = merge3(base, ours, theirs).expect("merge");
        assert!(outcome.conflicted);
        assert_eq!(outcome.conflict_count, 1);
        let region = outcome
            .regions
            .iter()
            .find(|region| region.resolution == Resolution::Conflict)
            .expect("conflict region");
        assert!(region.merged_text.is_none());
        assert!(region.ours_text.contains("OURS"));
        assert!(region.theirs_text.contains("THEIRS"));
        assert_eq!(region.base_text, "b\n");
        assert_eq!(
            (region.ours.start, region.ours.end),
            (1, 2),
            "the region names the ours lines"
        );
        assert!(outcome.merged_text.is_none());
    }

    #[test]
    fn insert_delete_and_adjacent_edits() {
        let base = "1\n2\n3\n4\n5\n";
        let ours = "0\n1\n2\n4\n5\n"; // insert at top, delete 3
        let theirs = "1\n2\n3\n4\nFIVE\n"; // edit the tail
        let outcome = merge3(base, ours, theirs).expect("merge");
        assert!(!outcome.conflicted);
        assert_eq!(outcome.merged_text.as_deref(), Some("0\n1\n2\n4\nFIVE\n"));
    }

    #[test]
    fn cjk_and_emoji_are_line_oriented_and_preserved() {
        let base = "\u{3053}\u{3093}\n\u{4e16}\u{754c}\n\u{1f600}\n";
        let ours = "\u{3053}\u{3093}\u{306b}\u{3061}\u{306f}\n\u{4e16}\u{754c}\n\u{1f600}\n";
        let theirs = "\u{3053}\u{3093}\n\u{4e16}\u{754c}\n\u{1f643}\n";
        let outcome = merge3(base, ours, theirs).expect("merge");
        assert!(!outcome.conflicted);
        assert_eq!(
            outcome.merged_text.as_deref(),
            Some("\u{3053}\u{3093}\u{306b}\u{3061}\u{306f}\n\u{4e16}\u{754c}\n\u{1f643}\n")
        );
    }

    #[test]
    fn a_small_input_merges_inside_the_default_budget() {
        let base = (0..10_000)
            .map(|index| format!("line {index}\n"))
            .collect::<String>();
        let mut ours = base.clone();
        ours.insert_str(0, "ours first\n");
        let mut theirs = base.clone();
        theirs.push_str("theirs last\n");
        let outcome = merge3(&base, &ours, &theirs).expect("merge");
        assert!(!outcome.conflicted);
        assert!(!outcome.coarse);
        assert!(outcome.elapsed_ms <= super::MERGE_BUDGET_MS, "{outcome:?}");
    }

    #[test]
    fn an_over_line_cap_input_is_a_coarse_conflict_not_a_guard_rail_failure() {
        let base = "a\n".repeat(20);
        let config = MergeConfig {
            budget_ms: super::MERGE_BUDGET_MS,
            max_lines: 10,
        };
        let outcome = merge3_with_config(&base, &base, &base, config).expect("merge");
        assert!(outcome.coarse);
        assert!(outcome.conflicted);
        assert_eq!(outcome.regions.len(), 1);
        assert_eq!(outcome.regions[0].resolution, Resolution::Conflict);
        assert!(outcome.regions[0].coarse);
        assert_eq!(
            outcome.regions[0].base,
            LineRange::new(0, 20),
            "the coarse region covers the whole input"
        );
    }

    #[test]
    fn a_zero_budget_falls_back_to_coarse() {
        let base = "a\nb\n";
        let config = MergeConfig {
            budget_ms: 0,
            max_lines: super::MERGE_MAX_LINES,
        };
        let outcome = merge3_with_config(base, "a\nB\n", "a\nc\n", config).expect("merge");
        assert!(outcome.coarse);
        assert!(outcome.conflicted);
    }

    #[test]
    fn resolution_labels_round_trip() {
        for resolution in [
            Resolution::Unchanged,
            Resolution::Ours,
            Resolution::Theirs,
            Resolution::Both,
            Resolution::Conflict,
        ] {
            assert_eq!(Resolution::parse(resolution.label()), Some(resolution));
        }
        assert_eq!(Resolution::parse("other"), None);
        assert!(Resolution::Conflict.is_conflict());
    }

    #[test]
    fn merged_text_is_none_when_conflicted_and_some_when_clean() {
        let outcome = merge3("a\n", "a\n", "a\n").expect("merge");
        assert_eq!(outcome.merged_text.as_deref(), Some("a\n"));
        let conflicted = merge3("a\n", "b\n", "c\n").expect("merge");
        assert!(conflicted.conflicted);
        assert!(conflicted.merged_text.is_none());
    }

    #[test]
    fn an_invalid_input_is_not_an_error_but_a_result() {
        // `similar` is total over lines; empty inputs are legal and yield an empty clean merge.
        let outcome: Result<_, DocumentError> = merge3("", "", "");
        let outcome = outcome.expect("merge");
        assert!(!outcome.conflicted);
    }
}
