//! The storage error surface: one typed enum, one stable code per failure class.
//!
//! The codes are the contract with `codedond`'s startup diagnostics and `codedond doctor`. They
//! are deliberately a *closed* set of `snake_case` strings (the same style as the wire error
//! vocabulary): an operator or a support bundle can grep for one, and a startup log line can
//! carry the code without exposing a Rust type name.
//!
//! | code | meaning |
//! | --- | --- |
//! | `data_dir_not_local` | the data directory is on a network/UNC volume; WAL is not safe there |
//! | `db_open_failed` | SQLite could not open or create the database |
//! | `db_pragma_failed` | a startup pragma did not take effect (e.g. WAL silently refused) |
//! | `db_corrupt` | `quick_check`/`integrity_check` reported damage |
//! | `db_from_newer_version` | the database was written by a newer build; update codedon |
//! | `db_schema_inconsistent` | `user_version` and `schema_migrations` disagree |
//! | `db_migration_modified` | an already-applied migration file changed since it was applied |
//! | `db_migration_missing` | the database records a migration this build does not contain |
//! | `db_migration_failed` | a pending migration failed and was rolled back |
//! | `db_snapshot_failed` | the pre-migration `VACUUM INTO` snapshot could not be verified |
//! | `storage_busy` | the writer queue is saturated past the Tier-0 deadline |
//! | `storage_degraded` | the writer thread hit an error; new Tier-0 work is refused |
//! | `storage_writer_lost` | the writer thread panicked or its channel closed |
//! | `draft_oversize` | a draft payload exceeds the per-draft cap |
//! | `drafts_full` | the drafts directory exceeds its cap even after pruning |
//! | `draft_invalid` | a draft file is not the CDR2 format this build understands |
//! | `io` | a filesystem operation failed |

use std::io;

/// Every way the storage layer can refuse work.
#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    /// The data directory resolves onto a volume where SQLite's WAL is not safe (a UNC/network
    /// share). The engine refuses to start rather than risk corruption on a sync folder.
    #[error("the data directory {path:?} is not on a local disk: {reason}")]
    DataDirNotLocal {
        /// The resolved data directory.
        path: String,
        /// Why it was classified as non-local.
        reason: String,
    },

    /// A filesystem operation (creating directories, reading a draft, …) failed.
    #[error("cannot {context} {path}: {source}")]
    Io {
        /// What was being attempted.
        context: String,
        /// The path involved.
        path: String,
        /// The OS error.
        source: io::Error,
    },

    /// SQLite could not open or create the database file.
    #[error("cannot open the database {path}: {message}")]
    Open {
        /// The database path.
        path: String,
        /// The SQLite error text.
        message: String,
    },

    /// A pragma did not take effect. The most important one is `journal_mode=WAL`: a silent
    /// fallback to `delete` on a network filesystem is exactly the failure this catches.
    #[error(
        "the database pragma {pragma:?} did not take effect: expected {expected:?}, got {actual:?}"
    )]
    Pragma {
        /// The pragma name.
        pragma: String,
        /// The expected readback.
        expected: String,
        /// What SQLite actually reported.
        actual: String,
    },

    /// Any other SQLite failure during an operation.
    #[error("SQLite error: {message}")]
    Sqlite {
        /// The SQLite error text.
        message: String,
    },

    /// The database was written by a build that knows more migrations than this one.
    #[error(
        "the database is at schema version {db_version} but this build only supports up to \
         {binary_version}; update codedon to open it"
    )]
    FromNewerVersion {
        /// The version found in the database.
        db_version: i64,
        /// The newest migration this binary contains.
        binary_version: i64,
    },

    /// `PRAGMA user_version` and `MAX(schema_migrations.version)` disagree. The runner writes the
    /// two together in one transaction, so this identifies a foreign or hand-edited database.
    #[error(
        "the database schema is inconsistent: PRAGMA user_version is {user_version} but \
         schema_migrations records {max_applied}"
    )]
    SchemaInconsistent {
        /// The `PRAGMA user_version` readback.
        user_version: i64,
        /// The newest recorded migration.
        max_applied: i64,
    },

    /// An applied migration's content changed. Database state and build disagree; refuse to run.
    #[error(
        "migration {version} ({name}) was modified after it was applied: recorded checksum \
         {recorded}, this build's checksum {current}"
    )]
    MigrationModified {
        /// The migration version.
        version: i64,
        /// The migration name.
        name: String,
        /// The checksum recorded in `schema_migrations`.
        recorded: String,
        /// The checksum of the embedded SQL.
        current: String,
    },

    /// The database records a migration version the binary does not contain (a file was removed).
    #[error("the database records migration {version} but this build does not contain it")]
    MigrationMissing {
        /// The missing version.
        version: i64,
    },

    /// A pending migration failed. It was rolled back in full; the engine must refuse to start.
    #[error("migration {version} ({name}) failed and was rolled back: {message}")]
    MigrationFailed {
        /// The migration version.
        version: i64,
        /// The migration name.
        name: String,
        /// The SQLite error text.
        message: String,
    },

    /// The pre-migration snapshot could not be produced or verified. Migrating on top of a bad
    /// backup is refused (research §10.3).
    #[error("the pre-migration snapshot {path} could not be verified: {message}")]
    SnapshotInvalid {
        /// The snapshot path.
        path: String,
        /// Why it was rejected.
        message: String,
    },

    /// SQLite reported structural damage.
    #[error("the database failed an integrity check: {details}")]
    Corrupt {
        /// The SQLite `*_check` detail rows.
        details: String,
    },

    /// The Tier-0 write queue is saturated beyond its deadline.
    #[error("storage is busy: the write-behind queue did not accept work within its deadline")]
    Busy,

    /// A write was submitted through the wrong API: Tier-0 work must be awaited, coalesced work
    /// must be queued. This is a programming error, not an IO failure.
    #[error(
        "the write {kind} was submitted through the wrong API (Tier-0 must be awaited, coalesced must be queued)"
    )]
    WrongTier {
        /// The write kind, for the message.
        kind: &'static str,
    },

    /// The writer thread failed; new Tier-0 work is refused rather than silently lost.
    #[error("storage is degraded: {message}")]
    Degraded {
        /// The first writer error.
        message: String,
    },

    /// The writer thread is gone (a panic or a closed channel).
    #[error("the storage writer thread is not running")]
    WriterLost,

    /// A draft payload is larger than the configured cap. The caller logs `draft_skipped_oversize`
    /// (it must never truncate silently).
    #[error("the draft payload is {bytes} bytes, over the {max} byte cap")]
    DraftOversize {
        /// The payload size.
        bytes: usize,
        /// The cap.
        max: usize,
    },

    /// The drafts directory is over its cap even after pruning the oldest drafts.
    #[error("the drafts directory is over its {max} byte cap even after pruning")]
    DraftsFull {
        /// The cap in bytes.
        max: u64,
    },

    /// A draft file is not a valid CDR2 record this build understands.
    #[error("the draft {path} is not a valid CDR2 draft: {message}")]
    DraftInvalid {
        /// The draft file path.
        path: String,
        /// Why it was rejected.
        message: String,
    },

    /// A model path helper refused a join.
    #[error("cannot build a storage path: {message}")]
    Path {
        /// The path-algebra message.
        message: String,
    },
}

impl StorageError {
    /// The stable code for this failure (see the module table).
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::DataDirNotLocal { .. } => "data_dir_not_local",
            Self::Io { .. } => "io",
            Self::Open { .. } => "db_open_failed",
            Self::Pragma { .. } => "db_pragma_failed",
            Self::Sqlite { .. } => "db_sqlite_failed",
            Self::FromNewerVersion { .. } => "db_from_newer_version",
            Self::SchemaInconsistent { .. } => "db_schema_inconsistent",
            Self::MigrationModified { .. } => "db_migration_modified",
            Self::MigrationMissing { .. } => "db_migration_missing",
            Self::MigrationFailed { .. } => "db_migration_failed",
            Self::SnapshotInvalid { .. } => "db_snapshot_failed",
            Self::Corrupt { .. } => "db_corrupt",
            Self::Busy => "storage_busy",
            Self::WrongTier { .. } => "storage_wrong_tier",
            Self::Degraded { .. } => "storage_degraded",
            Self::WriterLost => "storage_writer_lost",
            Self::DraftOversize { .. } => "draft_oversize",
            Self::DraftsFull { .. } => "drafts_full",
            Self::DraftInvalid { .. } => "draft_invalid",
            Self::Path { .. } => "storage_path_invalid",
        }
    }
}

impl From<rusqlite::Error> for StorageError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Sqlite {
            message: error.to_string(),
        }
    }
}

/// The storage crate's result alias.
pub type Result<T> = std::result::Result<T, StorageError>;

#[cfg(test)]
mod tests {
    use super::StorageError;

    #[test]
    fn every_failure_class_has_a_stable_snake_case_code() {
        let errors = [
            StorageError::DataDirNotLocal {
                path: "//server/share".to_string(),
                reason: "UNC".to_string(),
            },
            StorageError::Open {
                path: "x.db".to_string(),
                message: "injected".to_string(),
            },
            StorageError::Pragma {
                pragma: "journal_mode".to_string(),
                expected: "wal".to_string(),
                actual: "delete".to_string(),
            },
            StorageError::FromNewerVersion {
                db_version: 9,
                binary_version: 1,
            },
            StorageError::SchemaInconsistent {
                user_version: 1,
                max_applied: 2,
            },
            StorageError::MigrationModified {
                version: 1,
                name: "init".to_string(),
                recorded: "aa".to_string(),
                current: "bb".to_string(),
            },
            StorageError::MigrationMissing { version: 1 },
            StorageError::MigrationFailed {
                version: 2,
                name: "broken".to_string(),
                message: "syntax error".to_string(),
            },
            StorageError::SnapshotInvalid {
                path: "snapshot.db".to_string(),
                message: "quick_check".to_string(),
            },
            StorageError::Corrupt {
                details: "row 1".to_string(),
            },
            StorageError::Busy,
            StorageError::WrongTier { kind: "test" },
            StorageError::Degraded {
                message: "disk full".to_string(),
            },
            StorageError::WriterLost,
            StorageError::DraftOversize { bytes: 10, max: 5 },
            StorageError::DraftsFull { max: 5 },
            StorageError::DraftInvalid {
                path: "draft".to_string(),
                message: "bad magic".to_string(),
            },
            StorageError::Path {
                message: "bad".to_string(),
            },
        ];
        for error in &errors {
            let code = error.code();
            assert!(
                code.chars()
                    .all(|character| character.is_ascii_lowercase() || character == '_'),
                "code {code:?} is not snake_case"
            );
            assert!(!error.to_string().is_empty());
        }
        // Codes are unique per class: a support grep finds exactly one cause.
        let mut codes: Vec<&str> = errors.iter().map(StorageError::code).collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), errors.len());
    }
}
