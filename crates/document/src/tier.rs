//! Large-file tiers: the product decision (architecture §4.1 E4) as constants, not scatter.
//!
//! | tier | condition | behaviour |
//! | --- | --- | --- |
//! | [`Tier::T1`] | `<= 8 MiB` and `<= 400_000` lines | CodeMirror with full language support |
//! | [`Tier::T2`] | `8–64 MiB`, or `> 400_000` lines | CodeMirror degraded: language/fold/heavy decorations off |
//! | [`Tier::T3`] | `> 64 MiB` | read-only streamed viewer (line-aligned windows), never a full read |
//!
//! The numbers are the architecture's, and the *contract* has to carry them: step 5's
//! `FsCaps { write 1 MiB, read 1 MiB / 4 MiB }` would refuse the first byte of a T1 file, which is
//! why step 7's contract revision 4 adds the document routes with these caps (research E61).
//!
//! **No tier truncates on save.** A save above the tier cap is refused *before* the write with
//! `file_tier_exceeded`; there is no path in this crate or the engine that writes a prefix.

use crate::error::DocumentError;

/// T1 (normal) maximum file size: 8 MiB.
pub const T1_MAX_BYTES: u64 = 8 * 1024 * 1024;
/// T1 maximum line count: 400,000.
pub const T1_MAX_LINES: u64 = 400_000;
/// T2 (degraded) maximum file size: 64 MiB.
pub const T2_MAX_BYTES: u64 = 64 * 1024 * 1024;
/// T3 viewer window: 256 KiB, line-aligned.
pub const T3_WINDOW_BYTES: u64 = 256 * 1024;
/// The largest a save may be: the T2 cap (T3 is read-only by definition).
pub const MAX_DOCUMENT_BYTES: u64 = T2_MAX_BYTES;
/// The largest line count the engine will stream as a precise window.
pub const MAX_WINDOW_LINES: u64 = 5_000;
/// The most EOL-map runs a document may carry before the map itself is treated as a degradation
/// (`EolMap` over 1 MiB of runs: a 4-byte `u32` + kind per run).
pub const MAX_EOL_RUNS: usize = 1_048_576;

/// One of the three large-file tiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Tier {
    /// Normal: full editor support.
    T1,
    /// Degraded: the editor is kept but language/fold/heavy extensions are off.
    T2,
    /// Read-only streamed viewer.
    T3,
}

impl Tier {
    /// The wire label (`"t1"`, `"t2"`, `"t3"`).
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::T1 => "t1",
            Self::T2 => "t2",
            Self::T3 => "t3",
        }
    }

    /// Parse a wire label; unknown labels fail closed.
    #[must_use]
    pub const fn parse(label: &str) -> Option<Self> {
        match label.as_bytes() {
            b"t1" => Some(Self::T1),
            b"t2" => Some(Self::T2),
            b"t3" => Some(Self::T3),
            _ => None,
        }
    }

    /// Classify a file from its size and line count.
    ///
    /// `line_count` is a *cheap* estimate for T3 (the engine has not decoded the file): pass the
    /// count of newline bytes in the sniffed prefix scaled, or `0` when unknown — the size alone
    /// decides T3, and the line rule can only *raise* a size-T1 file to T2.
    #[must_use]
    pub const fn classify(size_bytes: u64, line_count: u64) -> Self {
        if size_bytes > T2_MAX_BYTES {
            return Self::T3;
        }
        if size_bytes > T1_MAX_BYTES || line_count > T1_MAX_LINES {
            return Self::T2;
        }
        Self::T1
    }

    /// True for the degraded tier (language support off, note in the status bar).
    #[must_use]
    pub const fn is_degraded(self) -> bool {
        matches!(self, Self::T2)
    }

    /// True when the document is a read-only viewer (no editing, no save).
    #[must_use]
    pub const fn is_read_only(self) -> bool {
        matches!(self, Self::T3)
    }

    /// The largest number of bytes a save in this tier may write.
    #[must_use]
    pub const fn max_write_bytes(self) -> u64 {
        match self {
            Self::T1 => T1_MAX_BYTES,
            // T2 saves are allowed up to the T2 cap; T3 files are read-only, but a document that
            // shrank below the cap can be saved, so the cap is the T2 cap for both.
            Self::T2 | Self::T3 => T2_MAX_BYTES,
        }
    }

    /// The largest number of bytes a full open in this tier may read (T3 streams instead).
    #[must_use]
    pub const fn max_read_bytes(self) -> u64 {
        match self {
            Self::T1 | Self::T2 => T2_MAX_BYTES,
            Self::T3 => T3_WINDOW_BYTES,
        }
    }
}

/// Why a document was classified below T1 (or into the read-only viewer).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DegradeReason {
    /// The file is above the T1 byte cap.
    LargeBytes,
    /// The file has more than the T1 line cap.
    ManyLines,
    /// The EOL map itself is too large to hold (a pathologically alternating file).
    VaryingEol,
    /// The file is above the T2 cap: read-only viewer.
    ReadOnlyViewer,
}

impl DegradeReason {
    /// The wire label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::LargeBytes => "large_bytes",
            Self::ManyLines => "many_lines",
            Self::VaryingEol => "varying_eol",
            Self::ReadOnlyViewer => "read_only_viewer",
        }
    }
}

/// Check the size cap that every write path must honour *before* touching the disk.
pub fn ensure_save_size(size_bytes: u64, tier: Tier) -> Result<(), DocumentError> {
    let limit = tier.max_write_bytes();
    if size_bytes > limit {
        return Err(DocumentError::TierExceeded {
            size: size_bytes,
            limit,
        });
    }
    Ok(())
}

/// Check the absolute write cap (`MAX_DOCUMENT_BYTES`): no save path may ever exceed it, and an
/// over-cap save is refused **before** a temp file is created — never truncated to fit.
///
/// This is the G7-17 guard. It is deliberately separate from [`ensure_save_size`]: a T1 document may
/// legitimately grow past the T1 threshold while the user types (the engine re-classifies it on
/// save); what may never happen is writing beyond the document tier's hard cap.
pub fn ensure_writable_size(size_bytes: u64) -> Result<(), DocumentError> {
    if size_bytes > MAX_DOCUMENT_BYTES {
        return Err(DocumentError::TierExceeded {
            size: size_bytes,
            limit: MAX_DOCUMENT_BYTES,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        DegradeReason, MAX_DOCUMENT_BYTES, T1_MAX_BYTES, T1_MAX_LINES, T2_MAX_BYTES,
        T3_WINDOW_BYTES, Tier, ensure_save_size,
    };
    use crate::error::DocumentError;

    #[test]
    fn tier_boundaries_are_exact() {
        assert_eq!(Tier::classify(0, 0), Tier::T1);
        assert_eq!(Tier::classify(T1_MAX_BYTES, T1_MAX_LINES), Tier::T1);
        assert_eq!(Tier::classify(T1_MAX_BYTES + 1, 1), Tier::T2);
        assert_eq!(Tier::classify(1, T1_MAX_LINES + 1), Tier::T2);
        assert_eq!(Tier::classify(T2_MAX_BYTES, 2), Tier::T2);
        assert_eq!(Tier::classify(T2_MAX_BYTES + 1, 2), Tier::T3);
        assert_eq!(MAX_DOCUMENT_BYTES, T2_MAX_BYTES);
        assert_eq!(T3_WINDOW_BYTES, 256 * 1024);
        assert!(Tier::T2.is_degraded());
        assert!(Tier::T3.is_read_only());
        assert!(!Tier::T1.is_degraded());
    }

    #[test]
    fn save_size_is_refused_before_the_write() {
        assert!(ensure_save_size(T1_MAX_BYTES, Tier::T1).is_ok());
        let error = ensure_save_size(T1_MAX_BYTES + 1, Tier::T1).expect_err("over cap");
        assert!(matches!(error, DocumentError::TierExceeded { .. }));
        assert!(ensure_save_size(T2_MAX_BYTES, Tier::T2).is_ok());
        // T3 documents that shrank can be saved up to the T2 cap; they are never truncated.
        assert!(ensure_save_size(T2_MAX_BYTES, Tier::T3).is_ok());
        assert!(ensure_save_size(T2_MAX_BYTES + 1, Tier::T3).is_err());
    }

    #[test]
    fn labels_round_trip_and_fail_closed() {
        for tier in [Tier::T1, Tier::T2, Tier::T3] {
            assert_eq!(Tier::parse(tier.label()), Some(tier));
        }
        assert_eq!(Tier::parse("t4"), None);
        for reason in [
            DegradeReason::LargeBytes,
            DegradeReason::ManyLines,
            DegradeReason::VaryingEol,
            DegradeReason::ReadOnlyViewer,
        ] {
            assert!(!reason.label().is_empty());
        }
    }
}
