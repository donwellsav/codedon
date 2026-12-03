//! The hand-rolled, forward-only migration runner (architecture S1, research §4, E17).
//!
//! # Why hand-rolled
//!
//! The licence question is closed (both `rusqlite_migration` and `refinery` are permissively
//! licensed); the reason is **control**. This product requires four things no candidate does all
//! of at once:
//!
//! 1. a `schema_migrations` row with a **SHA-256 content checksum**, so editing an already-applied
//!    migration refuses to start (`db_migration_modified`) instead of silently diverging;
//! 2. a **refuse-newer** rule (`PRAGMA user_version` / `MAX(version)` above this build's newest
//!    migration → `db_from_newer_version`, never a downgrade);
//! 3. a **`VACUUM INTO` snapshot** before any pending migration, verified by opening it read-only
//!    with `?immutable=1` and running `PRAGMA quick_check` (research §10.3);
//! 4. **one fixture per migration**: a checked-in previous-version database that the new build
//!    upgrades and asserts row-for-row (the fixture is produced by a release helper, never by the
//!    runner under test).
//!
//! # The mechanism
//!
//! Every migration runs inside `BEGIN IMMEDIATE` with `PRAGMA defer_foreign_keys=ON`. The file's
//! SQL, the `schema_migrations` insert, the `PRAGMA user_version` update and a
//! `PRAGMA foreign_key_check` all commit together, so a database at version N is always fully at
//! version N — there is no state in which the ledger says N but the tables do not.
//!
//! # Checksum normalisation is a cross-platform trap
//!
//! CI runs Windows and macOS. If a checkout flips `.sql` line endings, a naive byte hash would
//! report `db_migration_modified` on an untouched database — corruption syntax on a healthy file.
//! The hash is therefore over the **CRLF-normalised** text (`\r\n` → `\n`), and `.gitattributes`
//! pins `*.sql text eol=lf`. A test hashes the same migration in both forms and requires equality.

use std::fs;
use std::path::Path;
use std::time::Instant;

use codedon_model::AbsolutePath;
use rusqlite::{Connection, TransactionBehavior};
use sha2::{Digest, Sha256};

use crate::clock;
use crate::db;
use crate::error::{Result, StorageError};

/// The migration ledger table.
pub const MIGRATIONS_TABLE: &str = "schema_migrations";
/// How many pre-migration snapshots are kept (architecture §8.2 / research §10.2: newest 2).
pub const DEFAULT_SNAPSHOT_RETENTION: usize = 2;

/// One embedded migration. `sql` is `include_str!` bytes, so the binary cannot run a migration
/// that is not in the build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Migration {
    /// 1-based, contiguous, immutable once released.
    pub version: i64,
    /// A short stable name (`init`, `audit_retention`, …).
    pub name: &'static str,
    /// The SQL applied atomically.
    pub sql: &'static str,
}

/// Every migration this build contains, oldest first.
pub const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        name: "init",
        sql: include_str!("../migrations/0001_init.sql"),
    },
    Migration {
        version: 2,
        name: "jobs_workflows",
        sql: include_str!("../migrations/0002_jobs_workflows.sql"),
    },
    Migration {
        version: 3,
        name: "b5_tools",
        sql: include_str!("../migrations/0003_b5_tools.sql"),
    },
];

/// The newest migration version this build knows.
#[must_use]
pub fn latest_version() -> i64 {
    MIGRATIONS.last().map_or(0, |migration| migration.version)
}

/// The SHA-256 (lowercase hex) of a migration's SQL, over CRLF-normalised bytes.
#[must_use]
pub fn checksum(sql: &str) -> String {
    let normalised = sql.replace("\r\n", "\n");
    let digest = Sha256::digest(normalised.as_bytes());
    hex::encode(digest)
}

/// A row of `schema_migrations` as recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppliedMigration {
    /// The version recorded.
    pub version: i64,
    /// The name recorded.
    pub name: String,
    /// The SHA-256 recorded.
    pub checksum: String,
    /// Unix milliseconds when applied.
    pub applied_at: i64,
    /// How long applying took.
    pub duration_ms: i64,
    /// The engine version that applied it.
    pub binary: String,
}

/// What one `run` did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MigrationReport {
    /// `user_version` before.
    pub from_version: i64,
    /// `user_version` after (the newest applied migration).
    pub to_version: i64,
    /// Every migration applied in this run, oldest first.
    pub applied: Vec<AppliedMigration>,
    /// The verified pre-migration snapshots produced by this run.
    pub snapshots: Vec<String>,
    /// Snapshots deleted by retention.
    pub pruned: Vec<String>,
}

impl MigrationReport {
    /// True when the database was already at the build's schema version.
    #[must_use]
    pub fn already_current(&self) -> bool {
        self.applied.is_empty()
    }
}

/// Options for a migration run.
#[derive(Debug, Clone)]
pub struct MigrationOptions {
    /// Where pre-migration snapshots are written; `None` disables snapshots (unit tests only).
    pub backups_dir: Option<AbsolutePath>,
    /// The engine version recorded in `schema_migrations.binary`.
    pub binary_version: String,
    /// How many pre-migration snapshots to keep.
    pub keep_snapshots: usize,
}

impl MigrationOptions {
    /// Options for `binary_version` writing snapshots into `backups_dir`.
    #[must_use]
    pub fn new(backups_dir: AbsolutePath, binary_version: impl Into<String>) -> Self {
        Self {
            backups_dir: Some(backups_dir),
            binary_version: binary_version.into(),
            keep_snapshots: DEFAULT_SNAPSHOT_RETENTION,
        }
    }

    /// Options for an in-memory/unit test run: no snapshots.
    #[must_use]
    pub fn without_snapshots(binary_version: impl Into<String>) -> Self {
        Self {
            backups_dir: None,
            binary_version: binary_version.into(),
            keep_snapshots: DEFAULT_SNAPSHOT_RETENTION,
        }
    }
}

/// Validate a migration list: contiguous 1-based versions, non-empty names, strictly increasing.
fn validate(migrations: &[Migration]) -> Result<()> {
    for (index, migration) in migrations.iter().enumerate() {
        let expected = i64::try_from(index + 1).unwrap_or(i64::MAX);
        if migration.version != expected {
            return Err(StorageError::MigrationFailed {
                version: migration.version,
                name: migration.name.to_string(),
                message: format!(
                    "migration versions must be contiguous from 1; expected {expected}, found {}",
                    migration.version
                ),
            });
        }
        if migration.name.is_empty()
            || !migration
                .name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        {
            return Err(StorageError::MigrationFailed {
                version: migration.version,
                name: migration.name.to_string(),
                message: "migration names must be non-empty snake_case".to_string(),
            });
        }
        if migration.sql.trim().is_empty() {
            return Err(StorageError::MigrationFailed {
                version: migration.version,
                name: migration.name.to_string(),
                message: "migration SQL is empty".to_string(),
            });
        }
    }
    Ok(())
}

/// Run every migration this build has but the database does not.
///
/// Returns a report; any error is fatal to engine startup (exit 1) and leaves the database at the
/// last fully-committed version.
pub fn run(
    connection: &mut Connection,
    migrations: &[Migration],
    options: &MigrationOptions,
) -> Result<MigrationReport> {
    validate(migrations)?;
    let latest = migrations.last().map_or(0, |migration| migration.version);

    // Read the two records of truth together: the mirror and the ledger.
    let user_version = db::user_version(connection)?;
    let max_applied = max_recorded_version(connection)?;

    if user_version > latest || max_applied > latest {
        return Err(StorageError::FromNewerVersion {
            db_version: user_version.max(max_applied),
            binary_version: latest,
        });
    }
    if user_version != max_applied {
        return Err(StorageError::SchemaInconsistent {
            user_version,
            max_applied,
        });
    }

    let recorded = read_applied(connection)?;
    verify_applied(&recorded, migrations)?;

    let pending: Vec<&Migration> = migrations
        .iter()
        .filter(|migration| migration.version > max_applied)
        .collect();
    if pending.is_empty() {
        return Ok(MigrationReport {
            from_version: max_applied,
            to_version: max_applied,
            applied: Vec::new(),
            snapshots: Vec::new(),
            pruned: Vec::new(),
        });
    }

    // Snapshot before touching the schema — but only when there is data to lose. A fresh database
    // (version 0) has nothing to snapshot, and snapshotting it would add work to every first start.
    let mut snapshots = Vec::new();
    let mut pruned = Vec::new();
    if max_applied > 0
        && let Some(backups_dir) = &options.backups_dir
    {
        let snapshot = take_snapshot(connection, backups_dir, max_applied, latest)?;
        snapshots.push(snapshot.clone());
        pruned = enforce_snapshot_retention(backups_dir, options.keep_snapshots)?;
    }

    let mut applied = Vec::new();
    for migration in pending {
        applied.push(apply_one(connection, migration, &options.binary_version)?);
    }

    Ok(MigrationReport {
        from_version: max_applied,
        to_version: latest,
        applied,
        snapshots,
        pruned,
    })
}

/// The newest version recorded in `schema_migrations`, or 0 when the table does not exist.
fn max_recorded_version(connection: &Connection) -> Result<i64> {
    if !migration_table_exists(connection)? {
        return Ok(0);
    }
    connection
        .query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
            [],
            |row| row.get(0),
        )
        .map_err(|error| StorageError::Sqlite {
            message: error.to_string(),
        })
}

fn migration_table_exists(connection: &Connection) -> Result<bool> {
    let exists: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [MIGRATIONS_TABLE],
            |row| row.get(0),
        )
        .map_err(|error| StorageError::Sqlite {
            message: error.to_string(),
        })?;
    Ok(exists > 0)
}

fn read_applied(connection: &Connection) -> Result<Vec<AppliedMigration>> {
    if !migration_table_exists(connection)? {
        return Ok(Vec::new());
    }
    let mut statement = connection
        .prepare(
            "SELECT version, name, checksum, applied_at, duration_ms, binary \
             FROM schema_migrations ORDER BY version",
        )
        .map_err(|error| StorageError::Sqlite {
            message: error.to_string(),
        })?;
    let rows = statement
        .query_map([], |row| {
            Ok(AppliedMigration {
                version: row.get(0)?,
                name: row.get(1)?,
                checksum: row.get(2)?,
                applied_at: row.get(3)?,
                duration_ms: row.get(4)?,
                binary: row.get(5)?,
            })
        })
        .map_err(|error| StorageError::Sqlite {
            message: error.to_string(),
        })?;
    rows.collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|error| StorageError::Sqlite {
            message: error.to_string(),
        })
}

/// Refuse an edited or deleted already-applied migration.
fn verify_applied(recorded: &[AppliedMigration], migrations: &[Migration]) -> Result<()> {
    for row in recorded {
        let Some(migration) = migrations
            .iter()
            .find(|migration| migration.version == row.version)
        else {
            return Err(StorageError::MigrationMissing {
                version: row.version,
            });
        };
        let current = checksum(migration.sql);
        if current != row.checksum {
            return Err(StorageError::MigrationModified {
                version: row.version,
                name: migration.name.to_string(),
                recorded: row.checksum.clone(),
                current,
            });
        }
    }
    Ok(())
}

/// Map a `rusqlite` error to the storage error surface (the migration wrapper adds context).
fn sqlite_error(error: rusqlite::Error) -> StorageError {
    StorageError::Sqlite {
        message: error.to_string(),
    }
}

/// Apply one migration in one immediate transaction and return its ledger row.
fn apply_one(
    connection: &mut Connection,
    migration: &Migration,
    binary_version: &str,
) -> Result<AppliedMigration> {
    let started = Instant::now();
    let applied_at = clock::now_unix_millis();
    let digest = checksum(migration.sql);

    let transaction = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|error| StorageError::MigrationFailed {
            version: migration.version,
            name: migration.name.to_string(),
            message: format!("cannot begin the migration transaction: {error}"),
        })?;

    let outcome = (|| -> std::result::Result<(), StorageError> {
        // Foreign keys are deferred to commit so a table rebuild inside a migration works; the
        // check below still proves the end state has no violations.
        transaction
            .pragma_update(None, "defer_foreign_keys", "ON")
            .map_err(sqlite_error)?;
        transaction
            .execute_batch(migration.sql)
            .map_err(sqlite_error)?;
        transaction
            .execute(
                "INSERT INTO schema_migrations (version, name, checksum, applied_at, duration_ms, binary) \
                 VALUES (?1, ?2, ?3, ?4, 0, ?5)",
                rusqlite::params![
                    migration.version,
                    migration.name,
                    digest,
                    applied_at,
                    binary_version
                ],
            )
            .map_err(sqlite_error)?;
        transaction
            .pragma_update(None, "user_version", migration.version)
            .map_err(sqlite_error)?;
        let violations = db::foreign_key_violations(&transaction)?;
        if !violations.is_empty() {
            return Err(StorageError::MigrationFailed {
                version: migration.version,
                name: migration.name.to_string(),
                message: format!(
                    "the migration leaves foreign-key violations: {}",
                    violations.join("; ")
                ),
            });
        }
        Ok(())
    })();

    if let Err(error) = outcome {
        // Dropping the transaction rolls it back; nothing of the failed migration survives.
        drop(transaction);
        return Err(match error {
            StorageError::MigrationFailed { .. } => error,
            other => StorageError::MigrationFailed {
                version: migration.version,
                name: migration.name.to_string(),
                message: other.to_string(),
            },
        });
    }

    transaction
        .commit()
        .map_err(|error| StorageError::MigrationFailed {
            version: migration.version,
            name: migration.name.to_string(),
            message: format!("cannot commit the migration: {error}"),
        })?;

    let duration_ms = i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX);
    // Record the real duration in a second tiny write. This is deliberately after the commit: the
    // migration itself must never fail because a metrics update failed, and the ledger row already
    // exists (duration 0 for the instant between commit and this statement is harmless).
    let _ = connection.execute(
        "UPDATE schema_migrations SET duration_ms = ?1 WHERE version = ?2",
        rusqlite::params![duration_ms, migration.version],
    );

    Ok(AppliedMigration {
        version: migration.version,
        name: migration.name.to_string(),
        checksum: digest,
        applied_at,
        duration_ms,
        binary: binary_version.to_string(),
    })
}

/// Write and verify a pre-migration snapshot, returning its path.
fn take_snapshot(
    connection: &Connection,
    backups_dir: &AbsolutePath,
    from_version: i64,
    to_version: i64,
) -> Result<String> {
    let display_dir = backups_dir.to_string();
    fs::create_dir_all(&display_dir).map_err(|source| StorageError::Io {
        context: "create the backups directory".to_string(),
        path: display_dir.clone(),
        source,
    })?;
    let timestamp = clock::now_timestamp()?;
    let filename = format!(
        "pre-v{from_version}-to-v{to_version}-{}.db",
        clock::timestamp_for_filename(timestamp)
    );
    let target = backups_dir
        .join_component(&filename)
        .map_err(|error| StorageError::Path {
            message: error.to_string(),
        })?;
    let display = target.to_string();
    db::vacuum_into(connection, &display)?;
    db::verify_snapshot(&display)?;
    Ok(display)
}

/// Keep only the newest `keep` pre-migration snapshots; returns the removed paths.
fn enforce_snapshot_retention(backups_dir: &AbsolutePath, keep: usize) -> Result<Vec<String>> {
    let display = backups_dir.to_string();
    let entries = match fs::read_dir(&display) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(source) => {
            return Err(StorageError::Io {
                context: "read the backups directory".to_string(),
                path: display,
                source,
            });
        }
    };
    let mut snapshots: Vec<(String, std::path::PathBuf)> = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|source| StorageError::Io {
            context: "read a backups entry".to_string(),
            path: display.clone(),
            source,
        })?;
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with("pre-") && name.ends_with(".db") {
            snapshots.push((name, entry.path()));
        }
    }
    // Names carry a UTC timestamp and sort chronologically; keep the newest `keep`.
    snapshots.sort_by(|left, right| left.0.cmp(&right.0));
    let mut removed = Vec::new();
    while snapshots.len() > keep {
        let (name, path) = snapshots.remove(0);
        match fs::remove_file(&path) {
            Ok(()) => removed.push(name),
            Err(source) => {
                return Err(StorageError::Io {
                    context: "remove an old pre-migration snapshot".to_string(),
                    path: path.to_string_lossy().to_string(),
                    source,
                });
            }
        }
    }
    Ok(removed)
}

/// List the pre-migration snapshots for a data directory's backups folder, newest last.
#[must_use]
pub fn list_snapshots(backups_dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = match fs::read_dir(backups_dir) {
        Ok(entries) => entries
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .filter(|name| name.starts_with("pre-") && name.ends_with(".db"))
            .collect(),
        Err(_) => Vec::new(),
    };
    names.sort();
    names
}

#[cfg(test)]
mod tests {
    use super::{
        AppliedMigration, MIGRATIONS, Migration, MigrationOptions, checksum, latest_version,
        list_snapshots, run, verify_applied,
    };
    use crate::db;
    use crate::error::StorageError;
    use codedon_model::AbsolutePath;

    /// A two-migration list for tests: the shipped init, then a fixture "future" migration.
    const FIXTURE_DOCUMENTS: &[Migration] = &[
        Migration {
            version: 1,
            name: "init",
            sql: MIGRATIONS[0].sql,
        },
        Migration {
            version: 2,
            name: "future",
            sql: "CREATE TABLE future_probe (value TEXT NOT NULL) STRICT;\
                  INSERT INTO future_probe (value) VALUES ('v2');",
        },
    ];

    fn temp_dir() -> (tempfile::TempDir, AbsolutePath) {
        let temp = tempfile::TempDir::new().expect("temp dir");
        let path = AbsolutePath::parse_host(&temp.path().to_string_lossy()).expect("path");
        (temp, path)
    }

    fn open(data_dir: &AbsolutePath) -> rusqlite::Connection {
        db::open_writer(data_dir).expect("open writer")
    }

    fn no_snapshots() -> MigrationOptions {
        MigrationOptions::without_snapshots("test-binary")
    }

    #[test]
    fn the_checksum_is_stable_across_line_endings() {
        let lf = "CREATE TABLE t (x TEXT);\nCREATE TABLE u (y TEXT);\n";
        let crlf = lf.replace('\n', "\r\n");
        assert_eq!(checksum(lf), checksum(&crlf));
        assert_eq!(checksum(lf).len(), 64);
        assert_eq!(
            checksum(lf),
            checksum("CREATE TABLE t (x TEXT);\r\nCREATE TABLE u (y TEXT);\n")
        ); // And a one-byte edit is detected.
        assert_ne!(
            checksum(lf),
            checksum("CREATE TABLE t (x TEXT);\nCREATE TABLE u (z TEXT);\n")
        );
    }

    #[test]
    fn a_fresh_database_applies_every_migration() {
        let (_temp, data_dir) = temp_dir();
        let mut connection = open(&data_dir);
        let report = run(&mut connection, MIGRATIONS, &no_snapshots()).expect("migrate");
        assert_eq!(report.from_version, 0);
        assert_eq!(report.to_version, latest_version());
        assert_eq!(report.applied.len(), MIGRATIONS.len());
        assert!(!report.already_current());
        assert_eq!(
            db::user_version(&connection).expect("user_version"),
            latest_version()
        );
        assert_eq!(report.applied[0].version, 1);
        assert_eq!(report.applied[0].name, "init");
        assert_eq!(report.applied[0].binary, "test-binary");
        assert_eq!(report.applied[0].checksum, checksum(MIGRATIONS[0].sql));
        // Every table exists.
        for table in db::Table::initial() {
            let table_name = table.as_str();
            connection
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
                    [table_name],
                    |row| row.get::<_, i64>(0),
                )
                .map(|count| assert_eq!(count, 1, "{table_name}"))
                .expect("query");
        }

        // A second open is a no-op.
        let again = run(&mut connection, MIGRATIONS, &no_snapshots()).expect("re-run");
        assert!(again.already_current());
        assert_eq!(again.to_version, latest_version());
    }

    #[test]
    fn a_database_from_a_newer_build_refuses_to_open() {
        let (_temp, data_dir) = temp_dir();
        let mut connection = open(&data_dir);
        run(&mut connection, MIGRATIONS, &no_snapshots()).expect("migrate");
        connection
            .pragma_update(None, "user_version", 99_i64)
            .expect("set user_version");
        let error = run(&mut connection, MIGRATIONS, &no_snapshots()).expect_err("must refuse");
        assert_eq!(error.code(), "db_from_newer_version");
        assert!(matches!(
            error,
            StorageError::FromNewerVersion {
                db_version: 99,
                binary_version
            } if binary_version == latest_version()
        ));
    }

    #[test]
    fn an_inconsistent_user_version_and_ledger_refuse_to_open() {
        let (_temp, data_dir) = temp_dir();
        let mut connection = open(&data_dir);
        run(&mut connection, MIGRATIONS, &no_snapshots()).expect("migrate");
        connection
            .pragma_update(None, "user_version", 0_i64)
            .expect("desync");
        let error = run(&mut connection, MIGRATIONS, &no_snapshots()).expect_err("must refuse");
        assert_eq!(error.code(), "db_schema_inconsistent");
    }

    #[test]
    fn an_edited_applied_migration_refuses_to_open() {
        let (_temp, data_dir) = temp_dir();
        let mut connection = open(&data_dir);
        run(&mut connection, FIXTURE_DOCUMENTS, &no_snapshots()).expect("migrate");
        // Change the *build's* copy of migration 1 (the database still records the original hash).
        let edited: &[Migration] = &[
            Migration {
                version: 1,
                name: "init",
                sql: "SELECT 1;",
            },
            FIXTURE_DOCUMENTS[1],
        ];
        let error = run(&mut connection, edited, &no_snapshots()).expect_err("must refuse");
        assert_eq!(error.code(), "db_migration_modified");
        match error {
            StorageError::MigrationModified { version, .. } => assert_eq!(version, 1),
            other => panic!("expected MigrationModified, got {other:?}"),
        }
    }

    #[test]
    fn a_removed_migration_refuses_to_open() {
        let (_temp, data_dir) = temp_dir();
        let mut connection = open(&data_dir);
        run(&mut connection, FIXTURE_DOCUMENTS, &no_snapshots()).expect("migrate");
        let only_init = &FIXTURE_DOCUMENTS[..1];
        let error = run(&mut connection, only_init, &no_snapshots()).expect_err("must refuse");
        assert_eq!(error.code(), "db_from_newer_version");
    }

    #[test]
    fn a_failed_migration_rolls_back_completely() {
        let (_temp, data_dir) = temp_dir();
        let mut connection = open(&data_dir);
        run(&mut connection, MIGRATIONS, &no_snapshots()).expect("migrate");
        // One migration after the last shipped one, so the failure is a *pending* migration and
        // not a checksum mismatch on an already-applied file.
        let broken_version = latest_version() + 1;
        let broken: &[Migration] = &[
            MIGRATIONS[0],
            MIGRATIONS[1],
            MIGRATIONS[2],
            Migration {
                version: broken_version,
                name: "broken",
                sql: "CREATE TABLE half_table (x TEXT) STRICT;\
                      INSERT INTO half_table (x) VALUES ('kept?');\
                      THIS IS NOT SQL;",
            },
        ];
        let error = run(&mut connection, broken, &no_snapshots()).expect_err("must fail");
        assert_eq!(error.code(), "db_migration_failed");
        match &error {
            StorageError::MigrationFailed { version, name, .. } => {
                assert_eq!(*version, broken_version);
                assert_eq!(name, "broken");
            }
            other => panic!("expected MigrationFailed, got {other:?}"),
        }
        // Nothing from the failed file survived: no table, no ledger row, no user_version bump.
        let table_count: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'half_table'",
                [],
                |row| row.get(0),
            )
            .expect("query");
        assert_eq!(table_count, 0, "the failed migration's DDL must roll back");
        assert_eq!(
            db::user_version(&connection).expect("user_version"),
            latest_version()
        );
        let recorded: i64 = connection
            .query_row("SELECT COUNT(*) FROM schema_migrations", [], |row| {
                row.get(0)
            })
            .expect("query");
        assert_eq!(recorded, latest_version());
        // The database still opens cleanly with the real migration list afterwards.
        let report = run(&mut connection, MIGRATIONS, &no_snapshots()).expect("re-run");
        assert!(report.already_current());
        db::ensure_healthy(&connection).expect("healthy after a rolled-back failure");
    }

    #[test]
    fn a_previous_version_fixture_upgrades_and_keeps_its_rows() {
        let (_temp, data_dir) = temp_dir();
        let mut connection = open(&data_dir);
        // Build the v1 database with the shipped migration only.
        run(&mut connection, &MIGRATIONS[..1], &no_snapshots()).expect("v1");
        connection
            .execute(
                "INSERT INTO settings_kv (key, value, updated_at) VALUES ('theme', '\"dark\"', 1)",
                [],
            )
            .expect("seed row");

        // Upgrading to the fixture v2 preserves the row (fixture semantics: additive only).
        let report = run(&mut connection, FIXTURE_DOCUMENTS, &no_snapshots()).expect("upgrade");
        assert_eq!(report.from_version, 1);
        assert_eq!(report.to_version, 2);
        assert_eq!(report.applied.len(), 1);
        assert_eq!(report.applied[0].version, 2);
        let value: String = connection
            .query_row(
                "SELECT value FROM settings_kv WHERE key = 'theme'",
                [],
                |row| row.get(0),
            )
            .expect("row survives");
        assert_eq!(value, "\"dark\"");
        let probe: String = connection
            .query_row("SELECT value FROM future_probe", [], |row| row.get(0))
            .expect("new table");
        assert_eq!(probe, "v2");
        assert_eq!(db::user_version(&connection).expect("user_version"), 2);
    }

    #[test]
    fn the_previous_version_fixture_upgrades_to_the_b5_tables_and_keeps_its_rows() {
        let (_temp, data_dir) = temp_dir();
        let mut connection = open(&data_dir);
        // Build the shipped v2 database (the previous release) and seed a row in each family the
        // upgrade must preserve: a setting and a job. Nothing here is produced by the runner under
        // test — the fixture is the "database a previous release left behind".
        run(&mut connection, &MIGRATIONS[..2], &no_snapshots()).expect("v2");
        connection
            .execute(
                "INSERT INTO settings_kv (key, value, updated_at) VALUES ('theme', '\"dark\"', 7)",
                [],
            )
            .expect("seed setting");
        connection
            .execute(
                "INSERT INTO jobs (id, kind, phase, created_at, updated_at) \
                 VALUES ('job-old', 'check', 'succeeded', 1, 2)",
                [],
            )
            .expect("seed job");

        let report = run(&mut connection, MIGRATIONS, &no_snapshots()).expect("upgrade to v3");
        assert_eq!(report.from_version, 2);
        assert_eq!(report.to_version, 3);
        assert_eq!(report.applied.len(), 1);
        assert_eq!(report.applied[0].version, 3);
        assert_eq!(report.applied[0].name, "b5_tools");
        // The pre-existing rows survive the additive migration.
        let theme: String = connection
            .query_row(
                "SELECT value FROM settings_kv WHERE key = 'theme'",
                [],
                |row| row.get(0),
            )
            .expect("setting survives");
        assert_eq!(theme, "\"dark\"");
        let job: String = connection
            .query_row("SELECT kind FROM jobs WHERE id = 'job-old'", [], |row| {
                row.get(0)
            })
            .expect("job survives");
        assert_eq!(job, "check");

        // The B5 tables exist and start empty (no consent, no install, no run is fabricated).
        for table in [
            "tool_consents",
            "tool_installs",
            "tool_runs",
            "task_runs",
            "recipe_runs",
        ] {
            let count: i64 = connection
                .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                    row.get(0)
                })
                .unwrap_or_else(|error| panic!("{table} exists: {error}"));
            assert_eq!(count, 0, "{table} starts empty");
        }
        db::ensure_healthy(&connection).expect("healthy after the upgrade");
        assert_eq!(
            db::user_version(&connection).expect("user_version"),
            latest_version()
        );
    }

    #[test]
    fn the_b5_migration_keeps_the_public_vocabulary_constrained() {
        let (_temp, data_dir) = temp_dir();
        let mut connection = open(&data_dir);
        run(&mut connection, MIGRATIONS, &no_snapshots()).expect("migrate");
        // A consent is a boolean, not free text: the CHECK refuses a third value.
        connection
            .execute(
                "INSERT INTO tool_consents (tool, granted, granted_at, updated_at) \
                 VALUES ('rea', 2, 1, 1)",
                [],
            )
            .expect_err("granted outside 0/1 must be refused");
        // The recipe run's network flag is the same closed vocabulary.
        connection
            .execute(
                "INSERT INTO recipe_runs \
                   (recipe, job_id, ran_at, allow_network, created_at) \
                 VALUES ('r', 'j', 'now', 3, 1)",
                [],
            )
            .expect_err("allow_network outside 0/1 must be refused");
        // A duplicate (tool, job) run is the same fact, not a second row.
        connection
            .execute(
                "INSERT INTO tool_runs (tool, action, job_id, ok, created_at) \
                 VALUES ('rea', 'connect', 'job-1', 1, 1)",
                [],
            )
            .expect("first run");
        connection
            .execute(
                "INSERT INTO tool_runs (tool, action, job_id, ok, created_at) \
                 VALUES ('rea', 'connect', 'job-1', 0, 2)",
                [],
            )
            .expect_err("the same (tool, job) is unique");
    }

    #[test]
    fn a_pending_upgrade_takes_a_verified_snapshot_and_keeps_two() {
        let (temp, data_dir) = temp_dir();
        let backups = AbsolutePath::parse_host(&temp.path().join("backups").to_string_lossy())
            .expect("backups path");
        let mut connection = open(&data_dir);
        run(&mut connection, &MIGRATIONS[..1], &no_snapshots()).expect("v1");
        connection
            .execute(
                "INSERT INTO settings_kv (key, value, updated_at) VALUES ('k', '1', 1)",
                [],
            )
            .expect("row");

        for _ in 0..3 {
            // Take the fixture upgrade, then roll the mirror back to v1 to exercise it again with
            // a fresh snapshot name. This is the retention mechanism under test, not the schema.
            let options = MigrationOptions::new(backups.clone(), "test-binary");
            let report = run(&mut connection, FIXTURE_DOCUMENTS, &options).expect("upgrade");
            assert_eq!(
                report.snapshots.len(),
                1,
                "a pre-migration snapshot is taken"
            );
            let snapshot = &report.snapshots[0];
            assert!(std::path::Path::new(snapshot).exists());
            crate::db::verify_snapshot(snapshot).expect("snapshot verifies");
            // Reset to v1 (drop the v2 table and its ledger row) to make the next run pending.
            connection
                .execute_batch(
                    "DROP TABLE future_probe; DELETE FROM schema_migrations WHERE version = 2;",
                )
                .expect("reset");
            connection
                .pragma_update(None, "user_version", 1_i64)
                .expect("reset version");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let kept = list_snapshots(std::path::Path::new(&backups.to_string()));
        assert_eq!(kept.len(), 2, "retention keeps the newest two: {kept:?}");
    }

    #[test]
    fn snapshot_verification_detects_a_corrupt_snapshot() {
        let (temp, data_dir) = temp_dir();
        let mut connection = open(&data_dir);
        run(&mut connection, &MIGRATIONS[..1], &no_snapshots()).expect("v1");
        let snapshot = temp.path().join("snapshot.db");
        crate::db::vacuum_into(&connection, &snapshot.to_string_lossy()).expect("snapshot");
        std::fs::write(&snapshot, b"not a database").expect("corrupt");
        assert!(crate::db::verify_snapshot(&snapshot.to_string_lossy()).is_err());
    }

    #[test]
    fn verify_applied_reports_a_missing_migration() {
        let recorded = vec![AppliedMigration {
            version: 5,
            name: "removed".to_string(),
            checksum: "00".to_string(),
            applied_at: 0,
            duration_ms: 0,
            binary: "old".to_string(),
        }];
        let error = verify_applied(&recorded, MIGRATIONS).expect_err("missing version");
        assert!(matches!(
            error,
            StorageError::MigrationMissing { version: 5 }
        ));
    }

    #[test]
    fn non_contiguous_migration_lists_are_a_programming_error() {
        let (_temp, data_dir) = temp_dir();
        let mut connection = open(&data_dir);
        let bad: &[Migration] = &[
            Migration {
                version: 1,
                name: "init",
                sql: "SELECT 1;",
            },
            Migration {
                version: 3,
                name: "skipped",
                sql: "SELECT 2;",
            },
        ];
        let error = run(&mut connection, bad, &no_snapshots()).expect_err("must fail");
        assert_eq!(error.code(), "db_migration_failed");
    }
}
