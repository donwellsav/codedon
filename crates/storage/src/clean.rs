//! The clean-shutdown marker: the one byte of state that tells the next start whether the
//! previous exit was clean.
//!
//! # Semantics (research §7.4, §10.3)
//!
//! - The engine **removes** the marker when it opens the database for a run, so a crash (kill,
//!   power cut, `TerminateProcess`) leaves it absent.
//! - A clean shutdown writes it back **after** flushing the write-behind queue and checkpointing
//!   the WAL, and before releasing the engine lock.
//! - On startup, "was the marker present?" decides two things: whether a crash-draft recovery scan
//!   may prompt (drafts are *not* offered after a clean shutdown) and whether `PRAGMA quick_check`
//!   runs before serving (only after an unclean shutdown — never on every launch, §10.3).
//!
//! The file is tiny, but it is still written atomically (temp → `fsync` → rename via
//! `atomic-write-file`) so a crash during shutdown cannot leave a torn marker that later reads as
//! "clean". Its content is informational only (`{"clean":true,"at":…,"version":…}`); presence is
//! the protocol.

use std::io::Write;

use codedon_model::{AbsolutePath, Timestamp};
use serde::{Deserialize, Serialize};

use crate::clock;
use crate::error::{Result, StorageError};

/// The marker's file name inside a data directory.
pub const CLEAN_SHUTDOWN_FILE: &str = "clean-shutdown";

/// The informational marker content. Unknown fields are tolerated on read (forward compatibility
/// for a future field); a malformed marker is treated as absent (an unclean shutdown is the safe
/// default).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CleanShutdownRecord {
    /// Always true (presence is the protocol; the field documents the file).
    pub clean: bool,
    /// When the clean shutdown completed.
    pub at: Timestamp,
    /// The engine version that shut down cleanly.
    pub version: String,
}

/// The marker for one data directory.
#[derive(Debug, Clone)]
pub struct CleanShutdownMarker {
    path: AbsolutePath,
}

impl CleanShutdownMarker {
    /// The marker path for `data_dir`.
    pub fn new(data_dir: &AbsolutePath) -> Result<Self> {
        let path = data_dir
            .join_component(CLEAN_SHUTDOWN_FILE)
            .map_err(|error| StorageError::Path {
                message: error.to_string(),
            })?;
        Ok(Self { path })
    }

    /// The marker file path.
    #[must_use]
    pub fn path(&self) -> &AbsolutePath {
        &self.path
    }

    /// Whether the marker currently exists.
    #[must_use]
    pub fn exists(&self) -> bool {
        std::path::Path::new(&self.path.to_string()).exists()
    }

    /// Read the marker without removing it. `None` when absent or malformed (treat a malformed
    /// marker as an unclean shutdown — the safe direction).
    #[must_use]
    pub fn read(&self) -> Option<CleanShutdownRecord> {
        let text = std::fs::read_to_string(self.path.to_string()).ok()?;
        serde_json::from_str(&text).ok()
    }

    /// Take the marker: return whether it was present and remove it.
    ///
    /// Called by the engine after the database is open (so a failed open does not erase the
    /// evidence that the previous run was clean).
    pub fn take(&self) -> Result<bool> {
        let present = self.exists();
        if present {
            crate::db::remove_file(&self.path.to_string())?;
        }
        Ok(present)
    }

    /// Write the marker atomically (temp → `fsync` → rename).
    pub fn write(&self, engine_version: &str) -> Result<CleanShutdownRecord> {
        let record = CleanShutdownRecord {
            clean: true,
            at: clock::now_timestamp()?,
            version: engine_version.to_string(),
        };
        let bytes = serde_json::to_vec(&record).map_err(|error| StorageError::Io {
            context: "serialise the clean-shutdown marker for".to_string(),
            path: self.path.to_string(),
            source: std::io::Error::other(error.to_string()),
        })?;
        let display = self.path.to_string();
        let mut file = atomic_write_file::OpenOptions::new()
            .open(&display)
            .map_err(|source| StorageError::Io {
                context: "open the clean-shutdown marker".to_string(),
                path: display.clone(),
                source,
            })?;
        file.write_all(&bytes).map_err(|source| StorageError::Io {
            context: "write the clean-shutdown marker".to_string(),
            path: display.clone(),
            source,
        })?;
        file.commit().map_err(|source| StorageError::Io {
            context: "commit the clean-shutdown marker".to_string(),
            path: display,
            source,
        })?;
        Ok(record)
    }
}

#[cfg(test)]
mod tests {
    use super::CleanShutdownMarker;
    use crate::test_temp::{stamp, temp_data_dir};

    #[test]
    fn a_missing_marker_means_unclean() {
        let (_temp, data_dir) = temp_data_dir();
        let marker = CleanShutdownMarker::new(&data_dir).expect("marker");
        assert!(!marker.exists());
        assert!(!marker.take().expect("take"));
        assert_eq!(marker.read(), None);
    }

    #[test]
    fn write_take_read_round_trip() {
        let (_temp, data_dir) = temp_data_dir();
        let marker = CleanShutdownMarker::new(&data_dir).expect("marker");
        let record = marker.write("0.1.0").expect("write");
        assert!(record.clean);
        assert!(record.at > stamp("2020-01-01T00:00:00.000Z"));
        assert!(marker.exists());
        assert_eq!(marker.read().expect("read").version, "0.1.0");
        assert!(marker.take().expect("take"));
        assert!(!marker.exists());
        assert!(!marker.take().expect("take twice"));
    }

    #[test]
    fn a_malformed_marker_reads_as_absent_and_take_still_removes_it() {
        let (_temp, data_dir) = temp_data_dir();
        let marker = CleanShutdownMarker::new(&data_dir).expect("marker");
        marker.write("0.1.0").expect("write");
        std::fs::write(marker.path().to_string(), b"{not json").expect("corrupt");
        assert_eq!(marker.read(), None);
        assert!(marker.take().expect("take"));
        assert!(!marker.exists());
    }
}
