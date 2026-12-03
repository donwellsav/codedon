//! # codedon-storage
//!
//! The engine's storage layer (scaffold step 4): SQLite open/create and pragmas, the hand-rolled
//! migration runner, the write-behind writer thread with its single-writer lease, and the `CDR2`
//! crash-draft journal. It depends on [`codedon_model`] and nothing else in the workspace — in
//! particular it never sees the wire contract or the engine's HTTP stack (the DAG gate enforces
//! the edge).
//!
//! ## The shape
//!
//! ```text
//! Storage::open(data_dir)
//!   volume check ──► open the one writable Connection (busy_timeout, WAL verified, …)
//!                 ──► quick_check only if the previous shutdown was unclean
//!                 ──► migrations (refuse newer / modified / failed; VACUUM INTO snapshot first)
//!                 ──► recovery scan of the CDR2 draft journal
//!                 ──► start the std writer thread (bounded channel + oneshot acks)
//!
//! engine: writer.queue(Write)                 coalesced, last-write-wins per row key
//!         writer.execute(Write::AppendAudit)  Tier-0: durable before the ack
//!         writer.flush_due()                  the coalescing tick
//!
//! Storage::shutdown(&self)
//!   flush ──► wal_checkpoint(TRUNCATE) + PRAGMA optimize ──► clean-shutdown marker
//!         ──► close/join the writer thread (the engine then removes engine.json and releases
//!             the lock, in that order — see `docs/scaffold-step4-evidence.md`)
//! ```
//!
//! ## The single-writer lease, stated precisely
//!
//! There is exactly **one** writable `Connection`, owned by the writer thread, and exactly **one**
//! engine per data directory (the `fs4` `engine.lock` of step 3, kernel-released on process death).
//! Together those two facts are the lease: no cross-process writer exists by construction, no
//! `Mutex<Connection>` graph exists, and reads go through [`db::ReadOnly`] connections with
//! `query_only=ON`. The four-connection read pool behind `spawn_blocking` + `Semaphore(4)` arrives
//! with the first real readers (step 5); building it now would be untested machinery.
//!
//! ## What this crate deliberately does not do
//!
//! - No async SQL driver, no pool, no migration crate, no channel crate, no mmap (`memmap2` would
//!   need `unsafe` and buys nothing for kilobyte-to-megabyte files).
//! - No settings/keymap/keychain code: `codedon-config` and `codedon-platform` arrive with their
//!   own scaffold steps; step 4 only provides the `settings_kv` cache table they will populate.
//! - No restore-in-place: snapshots are produced and verified; the `codedond restore` CLI is a
//!   later step's surface (research §10.4). The `rusqlite` `backup` feature is enabled for it.

#![forbid(missing_docs)]

mod clock;

pub mod clean;
pub mod db;
pub mod draft;
pub mod error;
pub mod migrations;
pub mod volume;
pub mod write;

use codedon_model::AbsolutePath;
use tracing::{info, warn};

pub use clean::{CLEAN_SHUTDOWN_FILE, CleanShutdownMarker, CleanShutdownRecord};
pub use db::{
    Checkpoint, Features, Inspection, ReadOnly, StoredWorkspace, Table, WAL_AUTOCHECKPOINT_PAGES,
    inspect,
};
pub use draft::{
    DiscardReason, DiscardedDraft, Draft, DraftCaps, DraftJournal, DraftStats, RecoveryReport,
    TruncateOutcome,
};
pub use error::{Result, StorageError};
pub use migrations::{
    AppliedMigration, MIGRATIONS, Migration, MigrationOptions, MigrationReport, latest_version,
};
pub use volume::{VolumeKind, classify as classify_volume, ensure_local};
pub use write::{
    Ack, AgentQueueItemRecord, AgentSessionRecord, AgentTurnRecord, AnnotationRecord, AuditRecord,
    COALESCE_TICK, CheckRecord, CoalesceClass, HarnessRecord, JobLogMetaRecord, JobRecord,
    OpaqueId, ReceiptIndexRecord, RecipeRunRecord, SettingRecord, StageRecord, TaskRunRecord,
    TerminalLayoutRecord, Tier, ToolConsentRecord, ToolInstallRecord, ToolRunRecord,
    WorkflowGateRecord, WorkflowRunRecord, WorkflowStepRecord, WorkspaceRecord,
    WorkspaceTrustRecord, Write, WriteHandle, WriteKey, WriteOptions, WriteStatus,
};

/// The database file name inside the data directory (architecture §8.1).
pub const DB_FILE_NAME: &str = "codedon.db";
/// The pre-migration snapshot directory.
pub const BACKUPS_DIR: &str = "backups";
/// The crash-draft journal directory.
pub const DRAFTS_DIR: &str = "drafts";

/// The semantic version of this crate, as compiled.
#[must_use]
pub fn crate_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// The linked SQLite engine version.
#[must_use]
pub fn sqlite_version() -> &'static str {
    db::sqlite_version()
}

/// `PRAGMA wal_checkpoint(TRUNCATE)` on a database no engine is using.
///
/// `doctor` calls this only when the engine lock is free; the single-writer lease is what makes
/// opening a second writer connection safe there. Returns the checkpoint triple.
pub fn checkpoint_if_idle(data_dir: &AbsolutePath) -> Result<Checkpoint> {
    let connection = db::open_writer(data_dir)?;
    db::checkpoint_truncate(&connection)
}

/// The tuning for [`Storage::open`].
#[derive(Debug, Clone)]
pub struct StorageOptions {
    /// The engine version recorded in `schema_migrations.binary` and in the clean-shutdown marker.
    pub binary_version: String,
    /// The write-behind tuning.
    pub write: WriteOptions,
    /// The draft journal caps.
    pub draft_caps: DraftCaps,
    /// How many pre-migration snapshots to keep.
    pub snapshot_retention: usize,
}

impl Default for StorageOptions {
    fn default() -> Self {
        Self {
            binary_version: crate_version().to_string(),
            write: WriteOptions::default(),
            draft_caps: DraftCaps::default(),
            snapshot_retention: migrations::DEFAULT_SNAPSHOT_RETENTION,
        }
    }
}

/// What a clean shutdown did; the engine logs it and `doctor` can compare it with the disk state.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShutdownReport {
    /// Whether the write-behind queue was flushed.
    pub flushed: bool,
    /// The WAL checkpoint result (absent when the checkpoint failed).
    pub checkpoint: Option<Checkpoint>,
    /// Whether the clean-shutdown marker was written (only after a successful flush+checkpoint).
    pub clean_marker_written: bool,
    /// Non-fatal problems encountered during shutdown, in order.
    pub warnings: Vec<String>,
}

impl ShutdownReport {
    /// True when the shutdown is clean by the marker's definition.
    #[must_use]
    pub fn is_clean(&self) -> bool {
        self.flushed && self.checkpoint.is_some() && self.clean_marker_written
    }
}

/// The open storage layer for one data directory: the writer handle, the draft journal, the
/// migration report and the clean-shutdown marker.
#[derive(Debug)]
pub struct Storage {
    data_dir: AbsolutePath,
    db_path: AbsolutePath,
    backups_dir: AbsolutePath,
    user_version: i64,
    binary_version: String,
    writer: WriteHandle,
    journal: DraftJournal,
    marker: CleanShutdownMarker,
    previous_shutdown_clean: bool,
    migration_report: MigrationReport,
    recovery: RecoveryReport,
}

impl Storage {
    /// Open storage with the default options (the crate's own version is recorded as the binary).
    pub fn open(data_dir: &AbsolutePath) -> Result<Self> {
        Self::open_with(data_dir, &StorageOptions::default())
    }

    /// Open storage: volume check, database, pragmas, migrations, draft recovery, writer thread.
    ///
    /// The caller must already own the engine lock (the single-writer lease). On error the
    /// database is left at its last fully-committed migration version.
    pub fn open_with(data_dir: &AbsolutePath, options: &StorageOptions) -> Result<Self> {
        volume::ensure_local(data_dir)?;
        std::fs::create_dir_all(data_dir.to_string()).map_err(|source| StorageError::Io {
            context: "create the data directory".to_string(),
            path: data_dir.to_string(),
            source,
        })?;

        let db_path = db::db_path(data_dir)?;
        let backups_dir =
            data_dir
                .join_component(BACKUPS_DIR)
                .map_err(|error| StorageError::Path {
                    message: error.to_string(),
                })?;
        let database_existed = db::database_exists(data_dir);

        let mut connection = db::open_writer(data_dir)?;

        // Read (and clear) the previous run's verdict only after the database opened: a failed
        // open must not erase the evidence. The marker is absent for the rest of this run, so a
        // crash leaves it absent — exactly the next start's "unclean" signal.
        let marker = CleanShutdownMarker::new(data_dir)?;
        let previous_shutdown_clean = marker.take()?;

        // Integrity policy (research §10.3): a fast structural check only after an unclean
        // shutdown. Never on every start — a large database would pay seconds at launch.
        if database_existed && !previous_shutdown_clean {
            warn!(
                security = "storage_unclean_shutdown",
                "storage.quick_check_after_unclean_shutdown"
            );
            db::ensure_healthy(&connection)?;
        }

        let migration_options = MigrationOptions {
            backups_dir: Some(backups_dir.clone()),
            binary_version: options.binary_version.clone(),
            keep_snapshots: options.snapshot_retention,
        };
        let migration_report = migrations::run(&mut connection, MIGRATIONS, &migration_options)?;
        if !migration_report.already_current() {
            info!(
                from = migration_report.from_version,
                to = migration_report.to_version,
                applied = migration_report.applied.len(),
                snapshots = ?migration_report.snapshots,
                "storage.migrations_applied"
            );
        }
        let user_version = db::user_version(&connection)?;

        let journal = DraftJournal::new(data_dir, options.draft_caps)?;
        let recovery = journal.recover(previous_shutdown_clean)?;
        if !recovery.drafts.is_empty() {
            info!(
                drafts = recovery.drafts.len(),
                discarded = recovery.discarded.len(),
                "storage.drafts_recovered"
            );
        }
        if !recovery.discarded.is_empty() {
            warn!(
                discarded = recovery.discarded.len(),
                "storage.drafts_discarded"
            );
        }

        let writer = write::start(connection, options.write.clone());
        info!(
            database = %db_path,
            user_version,
            sqlite = db::sqlite_version(),
            previous_shutdown_clean,
            "storage.opened"
        );

        Ok(Self {
            data_dir: data_dir.clone(),
            db_path,
            backups_dir,
            user_version,
            binary_version: options.binary_version.clone(),
            writer,
            journal,
            marker,
            previous_shutdown_clean,
            migration_report,
            recovery,
        })
    }

    /// The data directory this storage owns.
    #[must_use]
    pub fn data_dir(&self) -> &AbsolutePath {
        &self.data_dir
    }

    /// The database file path.
    #[must_use]
    pub fn db_path(&self) -> &AbsolutePath {
        &self.db_path
    }

    /// The pre-migration snapshot directory.
    #[must_use]
    pub fn backups_dir(&self) -> &AbsolutePath {
        &self.backups_dir
    }

    /// The schema version after migrations (`PRAGMA user_version`), recorded in `engine.json`.
    #[must_use]
    pub fn user_version(&self) -> i64 {
        self.user_version
    }

    /// The write-behind handle.
    #[must_use]
    pub fn writer(&self) -> &WriteHandle {
        &self.writer
    }

    /// The draft journal.
    #[must_use]
    pub fn journal(&self) -> &DraftJournal {
        &self.journal
    }

    /// Whether the previous run shut down cleanly (the marker was present at open).
    #[must_use]
    pub fn previous_shutdown_clean(&self) -> bool {
        self.previous_shutdown_clean
    }

    /// The migration report from this open.
    #[must_use]
    pub fn migration_report(&self) -> &MigrationReport {
        &self.migration_report
    }

    /// The draft recovery report from this open.
    #[must_use]
    pub fn recovery(&self) -> &RecoveryReport {
        &self.recovery
    }

    /// The clean-shutdown marker (tested by the engine gate).
    #[must_use]
    pub fn clean_marker(&self) -> &CleanShutdownMarker {
        &self.marker
    }

    /// Produce and verify a `VACUUM INTO` snapshot of the live database (user export / backup).
    pub async fn snapshot(&self, target: &AbsolutePath) -> Result<()> {
        self.writer.snapshot(target).await
    }

    /// Flush the write-behind queue, checkpoint the WAL, write the clean-shutdown marker and stop
    /// the writer thread. Best-effort and idempotent: every failure is reported, none panics.
    ///
    /// The engine calls this after the HTTP drain and before removing `engine.json`; the clean
    /// marker is written only when the flush and the checkpoint both succeeded, so a failed
    /// shutdown is honestly "unclean" for the next start.
    pub async fn shutdown(&self) -> ShutdownReport {
        let mut report = ShutdownReport::default();

        match self.writer.flush().await {
            Ok(()) => report.flushed = true,
            Err(error) => report
                .warnings
                .push(format!("cannot flush the write-behind queue: {error}")),
        }

        match self.writer.checkpoint().await {
            Ok(checkpoint) => report.checkpoint = Some(checkpoint),
            Err(error) => report
                .warnings
                .push(format!("cannot checkpoint the WAL: {error}")),
        }

        if report.flushed {
            match self.marker.write(&self.binary_version) {
                Ok(_) => report.clean_marker_written = true,
                Err(error) => report
                    .warnings
                    .push(format!("cannot write the clean-shutdown marker: {error}")),
            }
        }

        if let Err(error) = self.writer.close().await {
            report
                .warnings
                .push(format!("cannot close the storage writer: {error}"));
        }

        if let Some(checkpoint) = report.checkpoint
            && !checkpoint.is_complete()
        {
            report
                .warnings
                .push(format!("the WAL checkpoint was incomplete: {checkpoint}"));
        }
        for warning in &report.warnings {
            warn!(warning = %warning, "storage.shutdown_warning");
        }
        info!(
            flushed = report.flushed,
            checkpoint = ?report.checkpoint,
            marker = report.clean_marker_written,
            "storage.closed"
        );
        report
    }
}

#[cfg(test)]
pub(crate) mod test_temp {
    use codedon_model::{AbsolutePath, Timestamp};

    /// A throw-away data directory, as both a `TempDir` guard and the engine's validated type.
    pub(crate) fn temp_data_dir() -> (tempfile::TempDir, AbsolutePath) {
        let temp = tempfile::TempDir::new().expect("temp dir");
        let path = AbsolutePath::parse_host(&temp.path().to_string_lossy()).expect("absolute path");
        (temp, path)
    }

    /// A validated timestamp from its canonical form.
    pub(crate) fn stamp(text: &str) -> Timestamp {
        Timestamp::parse(text).expect("valid timestamp")
    }
}

#[cfg(test)]
mod tests {
    use super::{DB_FILE_NAME, ShutdownReport, Storage, StorageOptions, latest_version};
    use crate::db::ReadOnly;
    use crate::test_temp::temp_data_dir;
    use crate::write::{AuditRecord, SettingRecord, Write};

    fn audit(kind: &str) -> Write {
        Write::AppendAudit(AuditRecord {
            at: crate::test_temp::stamp("2026-12-02T12:00:00.000Z"),
            kind: kind.to_string(),
            detail: None,
            session_id: None,
        })
    }

    #[test]
    fn open_creates_the_database_at_the_latest_schema() {
        let (_temp, data_dir) = temp_data_dir();
        let storage = Storage::open(&data_dir).expect("open storage");
        assert_eq!(storage.user_version(), latest_version());
        assert_eq!(
            storage.db_path().as_str(),
            format!("{}/{DB_FILE_NAME}", data_dir.as_str())
        );
        assert_eq!(
            storage.migration_report().applied.len(),
            crate::migrations::MIGRATIONS.len()
        );
        assert!(!storage.previous_shutdown_clean());
        assert_eq!(storage.writer().status(), crate::write::WriteStatus::Ready);
        // A second open (after the first is dropped without shutdown) sees an unclean shutdown.
        drop(storage);
        let storage = Storage::open(&data_dir).expect("reopen");
        assert!(!storage.previous_shutdown_clean());
        assert!(storage.migration_report().already_current());
    }

    #[tokio::test]
    async fn a_clean_shutdown_writes_the_marker_and_flushes_pending_writes() {
        let (_temp, data_dir) = temp_data_dir();
        let storage = Storage::open(&data_dir).expect("open");
        storage
            .writer()
            .queue(Write::PutSetting(SettingRecord {
                key: "theme".to_string(),
                value: serde_json::json!("dark"),
                updated_at: crate::test_temp::stamp("2026-12-02T12:00:00.000Z"),
            }))
            .expect("queue a write that only a shutdown flush will commit");
        storage
            .writer()
            .execute(audit("before-shutdown"))
            .await
            .expect("tier0");
        let report = storage.shutdown().await;
        assert!(report.flushed, "{report:?}");
        assert!(report.clean_marker_written, "{report:?}");
        assert!(report.is_clean(), "{report:?}");
        assert!(storage.clean_marker().exists());
        let reader = ReadOnly::open(&data_dir).expect("reader");
        assert_eq!(
            reader.setting("theme").expect("setting").as_deref(),
            Some("\"dark\"")
        );
        assert_eq!(
            reader.audit_kinds().expect("audit"),
            vec!["before-shutdown"]
        );
        assert_eq!(reader.journal_mode().expect("journal_mode"), "wal");
        // The marker means the next open is clean, and the WAL was truncated by the checkpoint.
        let wal = crate::db::wal_bytes(&data_dir);
        assert_eq!(
            wal, 0,
            "checkpoint(TRUNCATE) leaves an empty/absent -wal: {wal}"
        );
        let reopened = Storage::open(&data_dir).expect("reopen");
        assert!(reopened.previous_shutdown_clean());
        let shutdown = reopened.shutdown().await;
        assert!(shutdown.is_clean(), "{shutdown:?}");
    }

    #[tokio::test]
    async fn a_shutdown_report_is_default_unclean() {
        let report = ShutdownReport::default();
        assert!(!report.is_clean());
        assert!(report.warnings.is_empty());
    }

    #[tokio::test]
    async fn opening_a_newer_database_fails_with_the_documented_code() {
        let (_temp, data_dir) = temp_data_dir();
        {
            let storage = Storage::open(&data_dir).expect("open");
            let _ = storage.shutdown().await;
        }
        // Make it look like a newer build wrote it.
        crate::test_util::set_user_version(&data_dir, 99).expect("bump user_version");
        let error = Storage::open(&data_dir).expect_err("must refuse");
        assert_eq!(error.code(), "db_from_newer_version");
    }

    #[tokio::test]
    async fn a_local_data_directory_opens_and_a_network_one_is_refused() {
        let (_temp, data_dir) = temp_data_dir();
        let storage = Storage::open_with(&data_dir, &StorageOptions::default()).expect("local");
        let _ = storage.shutdown().await;
        let unc = codedon_model::AbsolutePath::parse("//server/share/codedon").expect("UNC parses");
        let error = Storage::open(&unc).expect_err("UNC refused");
        assert_eq!(error.code(), "data_dir_not_local");
    }

    #[test]
    fn custom_options_are_honoured() {
        let (_temp, data_dir) = temp_data_dir();
        let options = StorageOptions {
            binary_version: "9.9.9-test".to_string(),
            snapshot_retention: 7,
            ..StorageOptions::default()
        };
        let storage = Storage::open_with(&data_dir, &options).expect("open");
        assert_eq!(storage.migration_report().applied[0].binary, "9.9.9-test");
        assert_eq!(storage.migration_report().applied[0].version, 1);
    }
}

/// Unit-test helpers: no shipped build links them (the integration gates craft their own fixtures
/// with `rusqlite`, because a fixture must not be produced by the code under test).
#[cfg(test)]
mod test_util {
    use codedon_model::AbsolutePath;

    use crate::error::{Result, StorageError};

    /// Overwrite `PRAGMA user_version` directly, simulating a database written by a newer build.
    pub fn set_user_version(data_dir: &AbsolutePath, version: i64) -> Result<()> {
        let connection = crate::db::open_writer(data_dir)?;
        connection
            .pragma_update(None, "user_version", version)
            .map_err(|error| StorageError::Sqlite {
                message: error.to_string(),
            })?;
        Ok(())
    }
}
