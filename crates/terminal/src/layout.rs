//! Durable session identity, pane layout and the bounded restore record.
//!
//! The architecture's one identity change (§5.2) is that **durability and presentation are
//! separate**: the daemon session id is [`codedon_model::TermSessionId`] (`term-<ULID>`), minted by
//! the shell and never reused; the pane tree maps a leaf to that id. Losing the tree loses the
//! layout, never the session, and a reattach is a lookup by id rather than the old argv+cwd
//! heuristic.
//!
//! Everything here is pure data + arithmetic: the shell stores it, the engine reads it, and the
//! tests run without a socket.

use serde::{Deserialize, Serialize};

use codedon_model::TermSessionId;

use crate::{Result, TerminalError};

/// The banner a restored tab carries when the daemon (and therefore every process) is gone.
///
/// The daemon is deliberately not a persistence layer (§5.3): restoring after a reboot replays a
/// bounded raw tail above a new shell and says plainly that the processes are not back.
pub const PROCESSES_GONE_BANNER: &str = "processes are gone";

/// Per-tab raw-tail bound for the post-reboot restore (256 KiB).
pub const MAX_TAIL_PER_TAB: usize = 256 * 1024;
/// Total raw-tail bound across every restored tab (1 MiB).
pub const MAX_TAIL_TOTAL: usize = 1024 * 1024;
/// Minimum pane size the split math refuses to go below.
pub const MIN_PANE_COLS: u16 = 20;
/// Minimum pane rows the split math refuses to go below.
pub const MIN_PANE_ROWS: u16 = 3;
/// Split ratios are clamped so neither side becomes unusable.
pub const MIN_SPLIT_RATIO: f32 = 0.1;
/// The other end of the split-ratio clamp.
pub const MAX_SPLIT_RATIO: f32 = 0.9;
/// Daemon protocol bound for a terminal dimension.
pub const MAX_TERMINAL_DIMENSION: u16 = 1000;

/// A validated terminal geometry (`cols × rows`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Geometry {
    /// Columns.
    pub cols: u16,
    /// Rows.
    pub rows: u16,
}

impl Geometry {
    /// Build a geometry, refusing zero and anything above the daemon's 1000×1000 bound.
    pub fn new(cols: u16, rows: u16) -> Result<Self> {
        if cols == 0 || rows == 0 {
            return Err(TerminalError::Invalid(format!(
                "terminal dimensions must be at least 1×1, got {cols}×{rows}"
            )));
        }
        if cols > MAX_TERMINAL_DIMENSION || rows > MAX_TERMINAL_DIMENSION {
            return Err(TerminalError::Invalid(format!(
                "terminal dimensions are capped at {MAX_TERMINAL_DIMENSION}, got {cols}×{rows}"
            )));
        }
        Ok(Self { cols, rows })
    }

    /// The default pane size used when a caller has no layout yet.
    #[must_use]
    pub fn default_pane() -> Self {
        Self { cols: 80, rows: 24 }
    }

    /// Split this geometry along `direction`, giving the first side `ratio` of the space.
    ///
    /// Clamps the ratio to [`MIN_SPLIT_RATIO`]..[`MAX_SPLIT_RATIO`] and each resulting side to the
    /// minimum pane size, so a split can never produce a zero-width or zero-height PTY (the daemon
    /// clamps 1..=1000 as a last resort, but the layout should not rely on that).
    #[must_use]
    pub fn split(&self, direction: SplitDirection, ratio: f32) -> (Self, Self) {
        let ratio = if ratio.is_finite() {
            ratio.clamp(MIN_SPLIT_RATIO, MAX_SPLIT_RATIO)
        } else {
            0.5
        };
        match direction {
            SplitDirection::Horizontal => {
                // Horizontal split = side by side, so the columns divide.
                let first = ((f32::from(self.cols) * ratio).round() as u16)
                    .max(MIN_PANE_COLS)
                    .min(self.cols.saturating_sub(MIN_PANE_COLS).max(1));
                let second = self.cols.saturating_sub(first).max(1);
                (
                    Self {
                        cols: first,
                        rows: self.rows,
                    },
                    Self {
                        cols: second,
                        rows: self.rows,
                    },
                )
            }
            SplitDirection::Vertical => {
                // Vertical split = stacked, so the rows divide.
                let first = ((f32::from(self.rows) * ratio).round() as u16)
                    .max(MIN_PANE_ROWS)
                    .min(self.rows.saturating_sub(MIN_PANE_ROWS).max(1));
                let second = self.rows.saturating_sub(first).max(1);
                (
                    Self {
                        cols: self.cols,
                        rows: first,
                    },
                    Self {
                        cols: self.cols,
                        rows: second,
                    },
                )
            }
        }
    }
}

/// Which way a split divides the space.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SplitDirection {
    /// Side by side (columns divide).
    Horizontal,
    /// Stacked (rows divide).
    Vertical,
}

/// A node of the pane tree: a live session leaf or a split.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PaneNode {
    /// A pane attached to one durable session.
    Leaf {
        /// The durable terminal session id.
        session: TermSessionId,
        /// The pane's last known geometry.
        geometry: Geometry,
    },
    /// A split with two children.
    Split {
        /// Split direction.
        direction: SplitDirection,
        /// Fraction of the space given to the first child (clamped when split).
        ratio: f32,
        /// Left / top child.
        first: Box<PaneNode>,
        /// Right / bottom child.
        second: Box<PaneNode>,
    },
}

impl PaneNode {
    /// A leaf for a session.
    #[must_use]
    pub fn leaf(session: TermSessionId, geometry: Geometry) -> Self {
        Self::Leaf { session, geometry }
    }

    /// Every session id in this subtree, left to right.
    #[must_use]
    pub fn sessions(&self) -> Vec<TermSessionId> {
        let mut out = Vec::new();
        self.collect_sessions(&mut out);
        out
    }

    fn collect_sessions(&self, out: &mut Vec<TermSessionId>) {
        match self {
            Self::Leaf { session, .. } => out.push(session.clone()),
            Self::Split { first, second, .. } => {
                first.collect_sessions(out);
                second.collect_sessions(out);
            }
        }
    }

    /// Split the leaf holding `session` into `session` and `new_session`.
    ///
    /// Returns `false` when the session is not in this tree (the caller then inserts a tab).
    pub fn split_leaf(
        &mut self,
        session: &TermSessionId,
        direction: SplitDirection,
        ratio: f32,
        new_session: TermSessionId,
    ) -> bool {
        match self {
            Self::Leaf {
                session: leaf,
                geometry,
            } => {
                if leaf != session {
                    return false;
                }
                let (first_geometry, second_geometry) = geometry.split(direction, ratio);
                let left = Self::leaf(session.clone(), first_geometry);
                *self = Self::Split {
                    direction,
                    ratio: ratio.clamp(MIN_SPLIT_RATIO, MAX_SPLIT_RATIO),
                    first: Box::new(left),
                    second: Box::new(Self::leaf(new_session, second_geometry)),
                };
                true
            }
            Self::Split { first, second, .. } => {
                first.split_leaf(session, direction, ratio, new_session.clone())
                    || second.split_leaf(session, direction, ratio, new_session)
            }
        }
    }

    /// Remove the leaf holding `session`. A split with one remaining child is collapsed into that
    /// child. Returns whether the session was found (the caller drops an empty tab).
    pub fn remove_session(&mut self, session: &TermSessionId) -> bool {
        let sessions = self.sessions();
        if !sessions.iter().any(|s| s == session) {
            return false;
        }
        if sessions.len() == 1 {
            // The caller removes the whole tab; the tree stays a leaf.
            return true;
        }
        let rebuilt = self
            .rebuild_without(session)
            .expect("more than one session remains, so the tree cannot become empty");
        *self = rebuilt;
        true
    }

    /// Rebuild this subtree without `session`, collapsing single-child splits.
    fn rebuild_without(&self, session: &TermSessionId) -> Option<Self> {
        match self {
            Self::Leaf {
                session: leaf,
                geometry,
            } => {
                if leaf == session {
                    None
                } else {
                    Some(Self::Leaf {
                        session: leaf.clone(),
                        geometry: *geometry,
                    })
                }
            }
            Self::Split {
                direction,
                ratio,
                first,
                second,
            } => {
                let left = first.rebuild_without(session);
                let right = second.rebuild_without(session);
                match (left, right) {
                    (Some(left), Some(right)) => Some(Self::Split {
                        direction: *direction,
                        ratio: *ratio,
                        first: Box::new(left),
                        second: Box::new(right),
                    }),
                    (Some(only), None) | (None, Some(only)) => Some(only),
                    (None, None) => None,
                }
            }
        }
    }
}
/// One tab's pane tree.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaneTree {
    /// Stable tab id (presentation only; the sessions are the durable part).
    pub tab_id: String,
    /// The root node.
    pub root: PaneNode,
}

impl PaneTree {
    /// A single-pane tab.
    #[must_use]
    pub fn single(tab_id: impl Into<String>, session: TermSessionId, geometry: Geometry) -> Self {
        Self {
            tab_id: tab_id.into(),
            root: PaneNode::leaf(session, geometry),
        }
    }

    /// Every session in the tab.
    #[must_use]
    pub fn sessions(&self) -> Vec<TermSessionId> {
        self.root.sessions()
    }
}

/// The persisted facts about one session, for display and for a post-daemon relaunch suggestion.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreRecord {
    /// Durable session id.
    pub session: TermSessionId,
    /// The argv the session was spawned with (display and relaunch suggestion only).
    pub argv: Vec<String>,
    /// The cwd the session was spawned in.
    pub cwd: String,
    /// The last title the session set (sanitized for display before it is painted).
    pub title: String,
    /// Last known geometry.
    pub geometry: Geometry,
    /// A bounded raw tail of the output (never a re-rendered screen).
    pub tail: String,
    /// Whether the program ever used the alternate screen (the transcript/restore caveat).
    pub alt_screen_seen: bool,
    /// The viewport offset the user was reading at.
    pub viewport_offset: usize,
    /// The read cursor the agent tools had reached.
    pub read_cursor: usize,
    /// Whether the session had already exited when the record was written.
    pub ended: bool,
    /// The exit code, when it exited.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
}

impl RestoreRecord {
    /// Bound this record's tail to [`MAX_TAIL_PER_TAB`] bytes, keeping the most recent bytes and
    /// only splitting on a UTF-8 character boundary (the tail is displayed as text).
    pub fn bound_tail(&mut self) {
        if self.tail.len() <= MAX_TAIL_PER_TAB {
            return;
        }
        let mut cut = self.tail.len() - MAX_TAIL_PER_TAB;
        while cut < self.tail.len() && !self.tail.is_char_boundary(cut) {
            cut += 1;
        }
        self.tail.replace_range(..cut, "");
    }

    /// The line a restored tab shows when the daemon (and therefore the process) is gone.
    #[must_use]
    pub fn gone_banner(&self) -> String {
        if self.alt_screen_seen {
            format!(
                "{PROCESSES_GONE_BANNER} — the saved output is raw bytes from an alt-screen program, not a screen replay"
            )
        } else {
            PROCESSES_GONE_BANNER.to_string()
        }
    }
}

/// Every tab's restore record, bounded in total as well as per tab.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreSet {
    /// The records, in tab order.
    pub tabs: Vec<RestoreRecord>,
}

impl RestoreSet {
    /// An empty set.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Add or replace a tab's record, bounding it and enforcing the total budget by dropping the
    /// oldest tab's tail first (never the whole record — a tab with no tail still restores its
    /// identity and relaunch facts).
    pub fn upsert(&mut self, mut record: RestoreRecord) {
        record.bound_tail();
        if let Some(existing) = self
            .tabs
            .iter_mut()
            .find(|tab| tab.session == record.session)
        {
            *existing = record;
        } else {
            self.tabs.push(record);
        }
        self.enforce_total_budget();
    }

    /// Total bytes of tails in the set.
    #[must_use]
    pub fn total_tail_bytes(&self) -> usize {
        self.tabs.iter().map(|tab| tab.tail.len()).sum()
    }

    /// Apply the total budget: while over [`MAX_TAIL_TOTAL`], halve the oldest tab's tail. The
    /// record stays (identity and relaunch facts are more valuable than bytes).
    fn enforce_total_budget(&mut self) {
        let mut guard = 0;
        while self.total_tail_bytes() > MAX_TAIL_TOTAL && guard < 4096 {
            guard += 1;
            for tab in self.tabs.iter_mut() {
                if tab.tail.is_empty() {
                    continue;
                }
                let keep = tab.tail.len() / 2;
                let mut cut = tab.tail.len() - keep;
                while cut < tab.tail.len() && !tab.tail.is_char_boundary(cut) {
                    cut += 1;
                }
                tab.tail.replace_range(..cut, "");
            }
            if self.tabs.iter().all(|tab| tab.tail.is_empty()) {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(seed: u64) -> TermSessionId {
        TermSessionId::from_parts(seed, [seed as u8; 10])
    }

    #[test]
    fn geometry_refuses_zero_and_oversized_dimensions() {
        assert!(Geometry::new(80, 24).is_ok());
        assert!(Geometry::new(0, 24).is_err());
        assert!(Geometry::new(80, 0).is_err());
        assert!(Geometry::new(1001, 24).is_err());
        assert!(Geometry::new(1000, 1000).is_ok());
    }

    #[test]
    fn splitting_clamps_the_ratio_and_never_produces_a_zero_pane() {
        let geometry = Geometry::new(200, 60).expect("geometry");
        for ratio in [-1.0, 0.0, 0.05, 0.5, 0.95, 1.0, 2.0, f32::NAN] {
            let (first, second) = geometry.split(SplitDirection::Horizontal, ratio);
            assert!(first.cols >= MIN_PANE_COLS || geometry.cols < MIN_PANE_COLS * 2);
            assert!(second.cols >= 1);
            assert_eq!(
                u32::from(first.cols) + u32::from(second.cols),
                u32::from(geometry.cols)
            );
            assert_eq!(first.rows, geometry.rows);
            assert_eq!(second.rows, geometry.rows);
        }
        for ratio in [-1.0, 0.0, 0.5, 1.0, f32::NAN] {
            let (first, second) = geometry.split(SplitDirection::Vertical, ratio);
            assert!(first.rows >= 1 && second.rows >= 1);
            assert_eq!(
                u32::from(first.rows) + u32::from(second.rows),
                u32::from(geometry.rows)
            );
        }
    }

    #[test]
    fn a_leaf_can_be_split_and_removed_and_the_tree_collapses() {
        let a = id(1);
        let b = id(2);
        let mut tree = PaneTree::single("tab-1", a.clone(), Geometry::default_pane());
        assert_eq!(tree.sessions(), vec![a.clone()]);
        assert!(
            tree.root
                .split_leaf(&a, SplitDirection::Horizontal, 0.5, b.clone())
        );
        assert_eq!(tree.sessions(), vec![a.clone(), b.clone()]);
        assert!(
            !tree
                .root
                .split_leaf(&id(9), SplitDirection::Vertical, 0.5, id(10))
        );
        assert!(tree.root.remove_session(&b));
        // The split collapsed back to the remaining leaf.
        assert_eq!(tree.sessions(), vec![a.clone()]);
        assert!(matches!(tree.root, PaneNode::Leaf { .. }));
        assert!(!tree.root.remove_session(&b));
    }

    #[test]
    fn removing_the_first_child_keeps_the_second() {
        let a = id(3);
        let b = id(4);
        let mut root = PaneNode::Split {
            direction: SplitDirection::Vertical,
            ratio: 0.5,
            first: Box::new(PaneNode::leaf(a.clone(), Geometry::new(80, 12).expect("g"))),
            second: Box::new(PaneNode::leaf(b.clone(), Geometry::new(80, 12).expect("g"))),
        };
        assert!(root.remove_session(&a));
        assert_eq!(root.sessions(), vec![b]);
    }

    #[test]
    fn restore_records_bound_per_tab_and_in_total() {
        let mut set = RestoreSet::new();
        let mut record = RestoreRecord {
            session: id(1),
            argv: vec!["bash".into()],
            cwd: "/tmp".into(),
            title: "shell".into(),
            geometry: Geometry::default_pane(),
            tail: "x".repeat(MAX_TAIL_PER_TAB + 1000),
            alt_screen_seen: false,
            viewport_offset: 0,
            read_cursor: 0,
            ended: false,
            exit_code: None,
        };
        record.bound_tail();
        assert_eq!(record.tail.len(), MAX_TAIL_PER_TAB);
        set.upsert(record);
        assert!(set.total_tail_bytes() <= MAX_TAIL_PER_TAB);

        // Six tabs of 256 KiB would be 1.5 MiB; the total budget is 1 MiB.
        for index in 2..7 {
            set.upsert(RestoreRecord {
                session: id(index),
                argv: vec!["bash".into()],
                cwd: "/tmp".into(),
                title: "shell".into(),
                geometry: Geometry::default_pane(),
                tail: "y".repeat(MAX_TAIL_PER_TAB),
                alt_screen_seen: false,
                viewport_offset: 0,
                read_cursor: 0,
                ended: false,
                exit_code: None,
            });
        }
        assert!(
            set.total_tail_bytes() <= MAX_TAIL_TOTAL,
            "total tail {} exceeds the 1 MiB budget",
            set.total_tail_bytes()
        );
        assert_eq!(set.tabs.len(), 6, "records themselves are never dropped");
    }

    #[test]
    fn a_tail_cut_never_splits_a_utf8_character() {
        let mut record = RestoreRecord {
            session: id(1),
            argv: vec![],
            cwd: "/tmp".into(),
            title: String::new(),
            geometry: Geometry::default_pane(),
            // Every char is 3 bytes, so a naive byte cut would split a character.
            tail: "漢".repeat(MAX_TAIL_PER_TAB),
            alt_screen_seen: false,
            viewport_offset: 0,
            read_cursor: 0,
            ended: false,
            exit_code: None,
        };
        record.bound_tail();
        assert!(record.tail.len() <= MAX_TAIL_PER_TAB);
        assert!(record.tail.is_char_boundary(0));
        assert!(std::str::from_utf8(record.tail.as_bytes()).is_ok());
    }

    #[test]
    fn alt_screen_restore_says_raw_bytes() {
        let record = RestoreRecord {
            session: id(1),
            argv: vec![],
            cwd: "/tmp".into(),
            title: String::new(),
            geometry: Geometry::default_pane(),
            tail: String::new(),
            alt_screen_seen: true,
            viewport_offset: 0,
            read_cursor: 0,
            ended: true,
            exit_code: Some(0),
        };
        let banner = record.gone_banner();
        assert!(banner.starts_with(PROCESSES_GONE_BANNER));
        assert!(banner.contains("raw bytes"));
    }

    #[test]
    fn the_pane_tree_round_trips_through_serde() {
        let tree = PaneTree::single("tab-7", id(7), Geometry::default_pane());
        let json = serde_json::to_string(&tree).expect("serialise");
        let parsed: PaneTree = serde_json::from_str(&json).expect("deserialise");
        assert_eq!(parsed, tree);
        assert!(json.contains("term-"));
    }
}
