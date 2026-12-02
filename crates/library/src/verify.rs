//! The explicit verification action: re-hash payload files and licence evidence.
//!
//! This is **not** an open-time check. Measured on the build host: 55.6 s cold for 4,518 files /
//! 76 MB, per-file open dominating. The route runs it off the UI thread, caches the result by
//! `catalog_digest` under `<data-dir>/library/`, and never repairs or rewrites anything.
//!
//! The result is the old `scraplib verify` result typed: files checked, problems (missing/modified/
//! licence-evidence), and an honest duration.

use serde::{Deserialize, Serialize};

/// One verification run's result.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifyReport {
    /// When the run happened (RFC 3339 UTC, milliseconds).
    pub at: String,
    /// True when no problems were found.
    pub ok: bool,
    /// Payload files hashed.
    pub files: u64,
    /// Payload bytes hashed.
    pub bytes: u64,
    /// Entries covered.
    pub entries: usize,
    /// Licence evidence files re-hashed (0 when the pinned source clones are absent).
    pub licence_files: u64,
    /// Payload-relative licence files the records reference (covered by the payload loop).
    pub payload_licence_files: u64,
    /// The catalog digest the run was bound to.
    pub catalog_digest: String,
    /// Problems, in entry order (each names the entry and the path).
    pub problems: Vec<String>,
    /// Measured duration.
    pub duration_ms: u64,
}

impl VerifyReport {
    /// Finish a run: stamp the time, derive `ok`, and attach the duration.
    #[must_use]
    pub fn finish(mut self, at: String, duration_ms: u64) -> Self {
        self.at = at;
        self.duration_ms = duration_ms;
        self.ok = self.problems.is_empty();
        self
    }

    /// The wire summary.
    #[must_use]
    pub fn summary(&self) -> crate::model::VerifySummary {
        crate::model::VerifySummary {
            at: self.at.clone(),
            ok: self.ok,
            files: self.files,
            problems: self.problems.len() as u64,
            licence_files: self.licence_files,
            catalog_digest: self.catalog_digest.clone(),
            duration_ms: self.duration_ms,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::VerifyReport;

    #[test]
    fn ok_is_derived_from_problems_never_declared() {
        let clean = VerifyReport {
            files: 3,
            ..VerifyReport::default()
        }
        .finish("2026-12-02T00:00:00.000Z".to_string(), 5);
        assert!(clean.ok);
        let dirty = VerifyReport {
            files: 3,
            problems: vec!["craft-aaf: hash differs for payload/x".to_string()],
            ..VerifyReport::default()
        }
        .finish("2026-12-02T00:00:00.000Z".to_string(), 5);
        assert!(!dirty.ok);
        assert_eq!(dirty.summary().problems, 1);
    }
}
