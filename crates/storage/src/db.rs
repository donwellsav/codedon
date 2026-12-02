//! The SQLite adapter: every `rusqlite` type in this crate is confined to this module's helpers
//! and the write-behind's batch executor.
//!
//! # The connection contract (research §5, architecture E16)
//!
//! One **writer** connection owns the database for the process lifetime. It is created here with
//! exactly this pragma order (order matters: `busy_timeout` first, so the header rewrite that
//! `journal_mode=WAL` performs waits instead of failing on a transient lock):
//!
//! ```sql
//! PRAGMA busy_timeout       = 5000;
//! PRAGMA journal_mode       = WAL;        -- readback MUST be "wal"
//! PRAGMA synchronous        = NORMAL;     -- raised to FULL for Tier-0 batches, restored after
//! PRAGMA foreign_keys       = ON;         -- per connection; a no-op inside a transaction
//! PRAGMA wal_autocheckpoint = 1000;
//! PRAGMA journal_size_limit = 16777216;
//! PRAGMA temp_store         = MEMORY;
//! PRAGMA cache_size         = -16000;
//! PRAGMA mmap_size          = 0;          -- explicit: no memory-mapped I/O anywhere
//! PRAGMA trusted_schema     = OFF;
//! PRAGMA defensive          = ON;         -- write-only: no readback, its effect is tested
//! PRAGMA fullfsync          = ON;         -- macOS only: F_FULLFSYNC
//! ```
//!
//! `defensive` returns no rows and `PRAGMA writable_schema=ON` was accepted under it in the
//! research probe, so the gate asserts an *observable effect* instead of a value (a write to an
//! FTS5 shadow table must fail). `fullfsync` is a macOS pragma; on Windows setting it is a stored
//! no-op, so it is compiled only on macOS.
//!
//! Readers are `SQLITE_OPEN_READ_ONLY` + `PRAGMA query_only=ON`: the type-level guarantee that a
//! read path cannot write, and a second connection that is safe while the writer holds WAL's
//! single writer slot. Reads from the engine go through [`ReadOnly`] (and, from step 5, a
//! `spawn_blocking` pool behind a semaphore — the pool is deliberately not built here because
//! nothing reads yet).

use std::io;
use std::path::Path;
use std::time::Duration;

use codedon_model::{AbsolutePath, Timestamp, WorkspaceId};
use rusqlite::{Connection, OpenFlags};

use crate::DB_FILE_NAME;
use crate::error::{Result, StorageError};

/// A registered workspace row plus its optional trust decision (the step-5 registry load).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredWorkspace {
    /// The registration id.
    pub id: WorkspaceId,
    /// Display name.
    pub name: String,
    /// Canonical root path.
    pub root: AbsolutePath,
    /// Registration time.
    pub created_at: Timestamp,
    /// Last open time, when it has been opened.
    pub last_opened_at: Option<Timestamp>,
    /// Trust grant time, when the workspace is trusted.
    pub trusted_at: Option<Timestamp>,
    /// The trust note, when one was recorded.
    pub trust_note: Option<String>,
}

/// The raw SQL columns before validation.
struct StoredWorkspaceRaw {
    id: String,
    name: String,
    root_path: String,
    created_at: i64,
    last_opened_at: Option<i64>,
    trusted_at: Option<i64>,
    trust_note: Option<String>,
}

impl StoredWorkspaceRaw {
    fn into_stored(self) -> Result<StoredWorkspace> {
        let malformed = |what: &str, value: &str| StorageError::Sqlite {
            message: format!("a workspaces row has an invalid {what}: {value:?}"),
        };
        let id =
            WorkspaceId::parse(&self.id).map_err(|error| malformed("id", &format!("{error}")))?;
        let root = AbsolutePath::parse(&self.root_path)
            .map_err(|error| malformed("root_path", &error.to_string()))?;
        let timestamp = |millis: i64, column: &str| -> Result<Timestamp> {
            Timestamp::from_unix_millis(millis).map_err(|_| StorageError::Sqlite {
                message: format!("a workspaces row has an out-of-range {column}: {millis}"),
            })
        };
        let created_at = timestamp(self.created_at, "created_at")?;
        let last_opened_at = self
            .last_opened_at
            .map(|millis| timestamp(millis, "last_opened_at"))
            .transpose()?;
        let trusted_at = self
            .trusted_at
            .map(|millis| timestamp(millis, "trusted_at"))
            .transpose()?;
        Ok(StoredWorkspace {
            id,
            name: self.name,
            root,
            created_at,
            last_opened_at,
            trusted_at,
            trust_note: self.trust_note,
        })
    }
}

/// `PRAGMA busy_timeout`: how long a connection waits for a lock before `SQLITE_BUSY`.
pub const BUSY_TIMEOUT: Duration = Duration::from_millis(5_000);
/// `PRAGMA wal_autocheckpoint`: pages (≈4 MiB at the 4 KiB page size).
pub const WAL_AUTOCHECKPOINT_PAGES: i64 = 1_000;
/// `PRAGMA journal_size_limit`: the WAL file is truncated to this after a checkpoint.
pub const JOURNAL_SIZE_LIMIT: i64 = 16 * 1024 * 1024;
/// `PRAGMA cache_size`, in KiB with the conventional negative sign.
pub const CACHE_SIZE_KIB: i64 = -16_000;

/// The database file path inside a data directory.
pub fn db_path(data_dir: &AbsolutePath) -> Result<AbsolutePath> {
    data_dir
        .join_component(DB_FILE_NAME)
        .map_err(|error| StorageError::Path {
            message: error.to_string(),
        })
}

/// Open the single writer connection with the full pragma set of research §5.1.
///
/// The caller must already have passed [`volume::ensure_local`] and created the data directory.
pub fn open_writer(data_dir: &AbsolutePath) -> Result<Connection> {
    let path = db_path(data_dir)?;
    let display = path.to_string();
    let connection = Connection::open_with_flags(
        &display,
        OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_URI,
    )
    .map_err(|error| StorageError::Open {
        path: display.clone(),
        message: error.to_string(),
    })?;
    apply_writer_pragmas(&connection)?;
    Ok(connection)
}

/// Apply the startup pragma set to an already-open writer connection.
pub fn apply_writer_pragmas(connection: &Connection) -> Result<()> {
    // 1. busy_timeout first: journal_mode=WAL rewrites the header and can hit a lock.
    connection.busy_timeout(BUSY_TIMEOUT).map_err(sqlite)?;
    let timeout: i64 = connection
        .pragma_query_value(None, "busy_timeout", |row| row.get(0))
        .map_err(sqlite)?;
    if timeout != i64::try_from(BUSY_TIMEOUT.as_millis()).unwrap_or(i64::MAX) {
        return Err(StorageError::Pragma {
            pragma: "busy_timeout".to_string(),
            expected: BUSY_TIMEOUT.as_millis().to_string(),
            actual: timeout.to_string(),
        });
    }

    // 2. WAL, and verify it: never assume the open request succeeded.
    let mode: String = connection
        .query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))
        .map_err(sqlite)?;
    if !mode.eq_ignore_ascii_case("wal") {
        return Err(StorageError::Pragma {
            pragma: "journal_mode".to_string(),
            expected: "wal".to_string(),
            actual: mode,
        });
    }

    // 3. The rest, in the documented order.
    connection
        .pragma_update(None, "synchronous", "NORMAL")
        .map_err(sqlite)?;
    connection
        .pragma_update(None, "foreign_keys", "ON")
        .map_err(sqlite)?;
    connection
        .pragma_update(None, "wal_autocheckpoint", WAL_AUTOCHECKPOINT_PAGES)
        .map_err(sqlite)?;
    connection
        .pragma_update(None, "journal_size_limit", JOURNAL_SIZE_LIMIT)
        .map_err(sqlite)?;
    connection
        .pragma_update(None, "temp_store", "MEMORY")
        .map_err(sqlite)?;
    connection
        .pragma_update(None, "cache_size", CACHE_SIZE_KIB)
        .map_err(sqlite)?;
    // Explicit "no mmap": the step-3 E11 decision against memmap2 is also a runtime setting.
    connection
        .pragma_update(None, "mmap_size", 0)
        .map_err(sqlite)?;
    connection
        .pragma_update(None, "trusted_schema", "OFF")
        .map_err(sqlite)?;
    connection
        .pragma_update(None, "defensive", "ON")
        .map_err(sqlite)?;
    #[cfg(target_os = "macos")]
    connection
        .pragma_update(None, "fullfsync", "ON")
        .map_err(sqlite)?;

    // Readbacks for the pragmas whose value is meaningful (see the module docs for `defensive`).
    let readback: String = connection
        .pragma_query_value(None, "journal_mode", |row| row.get(0))
        .map_err(sqlite)?;
    if !readback.eq_ignore_ascii_case("wal") {
        return Err(StorageError::Pragma {
            pragma: "journal_mode".to_string(),
            expected: "wal".to_string(),
            actual: readback,
        });
    }
    let mmap: i64 = connection
        .pragma_query_value(None, "mmap_size", |row| row.get(0))
        .map_err(sqlite)?;
    if mmap != 0 {
        return Err(StorageError::Pragma {
            pragma: "mmap_size".to_string(),
            expected: "0".to_string(),
            actual: mmap.to_string(),
        });
    }
    let foreign_keys: i64 = connection
        .pragma_query_value(None, "foreign_keys", |row| row.get(0))
        .map_err(sqlite)?;
    if foreign_keys != 1 {
        return Err(StorageError::Pragma {
            pragma: "foreign_keys".to_string(),
            expected: "1".to_string(),
            actual: foreign_keys.to_string(),
        });
    }
    Ok(())
}

fn sqlite(error: rusqlite::Error) -> StorageError {
    StorageError::Sqlite {
        message: error.to_string(),
    }
}

/// A read-only connection. The only way to query the database from the engine side; it cannot
/// write (`query_only=ON`) even before SQLite's own read-only file handling is considered.
#[derive(Debug)]
pub struct ReadOnly {
    connection: Connection,
    path: String,
}

impl ReadOnly {
    /// Open a read-only connection to an existing database.
    ///
    /// A missing database is [`StorageError::Open`] rather than an empty database: read paths must
    /// not create state as a side effect.
    pub fn open(data_dir: &AbsolutePath) -> Result<Self> {
        let path = db_path(data_dir)?;
        let display = path.to_string();
        if !Path::new(&display).exists() {
            return Err(StorageError::Open {
                path: display,
                message: "the database does not exist; the engine creates it on first start"
                    .to_string(),
            });
        }
        let connection = Connection::open_with_flags(
            &display,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
        )
        .map_err(|error| StorageError::Open {
            path: display.clone(),
            message: error.to_string(),
        })?;
        connection.busy_timeout(BUSY_TIMEOUT).map_err(sqlite)?;
        connection
            .pragma_update(None, "query_only", "ON")
            .map_err(sqlite)?;
        Ok(Self {
            connection,
            path: display,
        })
    }

    /// The database path this reader is bound to.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// `PRAGMA user_version`.
    pub fn user_version(&self) -> Result<i64> {
        self.connection
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .map_err(sqlite)
    }

    /// `PRAGMA journal_mode` (should be `wal` for any database this crate has opened).
    pub fn journal_mode(&self) -> Result<String> {
        self.connection
            .pragma_query_value(None, "journal_mode", |row| row.get(0))
            .map_err(sqlite)
    }

    /// `PRAGMA page_count` (number of pages in the database file).
    pub fn page_count(&self) -> Result<i64> {
        self.connection
            .pragma_query_value(None, "page_count", |row| row.get(0))
            .map_err(sqlite)
    }

    /// The number of rows in one of the initial tables.
    pub fn count(&self, table: Table) -> Result<u64> {
        let sql = format!("SELECT COUNT(*) FROM {}", table.as_str());
        let count: i64 = self
            .connection
            .query_row(&sql, [], |row| row.get(0))
            .map_err(sqlite)?;
        Ok(u64::try_from(count).unwrap_or(0))
    }

    /// A `settings_kv` value, if present.
    pub fn setting(&self, key: &str) -> Result<Option<String>> {
        let mut statement = self
            .connection
            .prepare("SELECT value FROM settings_kv WHERE key = ?1")
            .map_err(sqlite)?;
        let mut rows = statement.query([key]).map_err(sqlite)?;
        match rows.next().map_err(sqlite)? {
            Some(row) => Ok(Some(row.get(0).map_err(sqlite)?)),
            None => Ok(None),
        }
    }

    /// The ordered audit-log kinds (used by the write-behind ordering gate).
    pub fn audit_kinds(&self) -> Result<Vec<String>> {
        let mut statement = self
            .connection
            .prepare("SELECT kind FROM audit_log ORDER BY id")
            .map_err(sqlite)?;
        let rows = statement
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(sqlite)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(sqlite)
    }

    /// The audit-log kinds in submission order, but as `(id, kind)` pairs.
    pub fn audit_entries(&self) -> Result<Vec<(i64, String)>> {
        let mut statement = self
            .connection
            .prepare("SELECT id, kind FROM audit_log ORDER BY id")
            .map_err(sqlite)?;
        let rows = statement
            .query_map([], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(sqlite)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(sqlite)
    }

    /// The queued agent-queue-item texts, oldest first.
    pub fn queue_texts(&self) -> Result<Vec<String>> {
        let mut statement = self
            .connection
            .prepare("SELECT text FROM agent_queue_items ORDER BY created_at, id")
            .map_err(sqlite)?;
        let rows = statement
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(sqlite)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(sqlite)
    }

    /// Run `PRAGMA quick_check` and return its rows (`"ok"` when healthy).
    pub fn quick_check(&self) -> Result<Vec<String>> {
        quick_check_connection(&self.connection)
    }

    /// Run `PRAGMA integrity_check` and return its rows (`"ok"` when healthy).
    pub fn integrity_check(&self) -> Result<Vec<String>> {
        integrity_check_connection(&self.connection)
    }

    /// Run `PRAGMA foreign_key_check`; an empty result is healthy.
    pub fn foreign_key_violations(&self) -> Result<Vec<String>> {
        foreign_key_check_connection(&self.connection)
    }

    /// Every registered workspace row plus its trust decision, ordered by creation.
    ///
    /// This is the startup load the registry needs (scaffold step 5). It is read-only and returns
    /// storage-local structs: the engine maps them to `codedon-core`'s mirrors so the data layer
    /// and the domain layer do not depend on each other.
    pub fn workspaces(&self) -> Result<Vec<StoredWorkspace>> {
        let mut statement = self
            .connection
            .prepare(
                "SELECT w.id, w.name, w.root_path, w.created_at, w.last_opened_at, \
                        t.trusted_at, t.note \
                 FROM workspaces w LEFT JOIN workspace_trust t ON t.workspace_id = w.id \
                 ORDER BY w.created_at ASC",
            )
            .map_err(sqlite)?;
        let rows = statement
            .query_map([], |row| {
                Ok(StoredWorkspaceRaw {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    root_path: row.get(2)?,
                    created_at: row.get(3)?,
                    last_opened_at: row.get(4)?,
                    trusted_at: row.get(5)?,
                    trust_note: row.get(6)?,
                })
            })
            .map_err(sqlite)?;
        let mut workspaces = Vec::new();
        for row in rows {
            workspaces.push(row.map_err(sqlite)?.into_stored()?);
        }
        Ok(workspaces)
    }
}

fn quick_check_connection(connection: &Connection) -> Result<Vec<String>> {
    let mut statement = connection.prepare("PRAGMA quick_check").map_err(sqlite)?;
    let rows = statement
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(sqlite)?;
    rows.collect::<std::result::Result<Vec<_>, _>>()
        .map_err(sqlite)
}

fn integrity_check_connection(connection: &Connection) -> Result<Vec<String>> {
    let mut statement = connection
        .prepare("PRAGMA integrity_check")
        .map_err(sqlite)?;
    let rows = statement
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(sqlite)?;
    rows.collect::<std::result::Result<Vec<_>, _>>()
        .map_err(sqlite)
}

pub(crate) fn foreign_key_check_connection(connection: &Connection) -> Result<Vec<String>> {
    let mut statement = connection
        .prepare("PRAGMA foreign_key_check")
        .map_err(sqlite)?;
    let rows = statement
        .query_map([], |row| {
            Ok(format!(
                "table {} rowid {} -> {}",
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?
            ))
        })
        .map_err(sqlite)?;
    rows.collect::<std::result::Result<Vec<_>, _>>()
        .map_err(sqlite)
}

/// Check a connection and turn a non-`ok` answer into [`StorageError::Corrupt`].
pub fn ensure_healthy(connection: &Connection) -> Result<()> {
    let rows = quick_check_connection(connection)?;
    if rows.iter().all(|row| row == "ok") {
        Ok(())
    } else {
        Err(StorageError::Corrupt {
            details: rows.join("; "),
        })
    }
}

/// `PRAGMA foreign_key_check` on a writer connection (used by the migration runner).
pub fn foreign_key_violations(connection: &Connection) -> Result<Vec<String>> {
    foreign_key_check_connection(connection)
}

/// `PRAGMA user_version` on a writer connection.
pub fn user_version(connection: &Connection) -> Result<i64> {
    connection
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(sqlite)
}

/// `PRAGMA journal_mode` on a writer connection.
pub fn journal_mode(connection: &Connection) -> Result<String> {
    connection
        .pragma_query_value(None, "journal_mode", |row| row.get(0))
        .map_err(sqlite)
}

/// The result of `PRAGMA wal_checkpoint(TRUNCATE)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Checkpoint {
    /// Non-zero when the checkpoint could not complete because another connection was reading.
    pub busy: i64,
    /// Frames in the WAL before the checkpoint.
    pub log: i64,
    /// Frames checkpointed into the database.
    pub checkpointed: i64,
}

impl Checkpoint {
    /// True when the checkpoint fully drained the WAL.
    #[must_use]
    pub const fn is_complete(self) -> bool {
        self.busy == 0 && self.log == self.checkpointed
    }
}

impl std::fmt::Display for Checkpoint {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "busy={}, log={}, checkpointed={}",
            self.busy, self.log, self.checkpointed
        )
    }
}

/// `PRAGMA wal_checkpoint(TRUNCATE)` on the writer connection.
pub fn checkpoint_truncate(connection: &Connection) -> Result<Checkpoint> {
    connection
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
            Ok(Checkpoint {
                busy: row.get(0)?,
                log: row.get(1)?,
                checkpointed: row.get(2)?,
            })
        })
        .map_err(sqlite)
}

/// `PRAGMA optimize` — cheap planner-statistics maintenance, run at close (research §5.1).
pub fn optimize(connection: &Connection) -> Result<()> {
    connection.execute_batch("PRAGMA optimize").map_err(sqlite)
}

/// The size of the `-wal` sidecar, or 0 when it does not exist.
#[must_use]
pub fn wal_bytes(data_dir: &AbsolutePath) -> u64 {
    let Ok(path) = db_path(data_dir) else {
        return 0;
    };
    let sidecar = format!("{}-wal", path.as_str());
    std::fs::metadata(sidecar).map_or(0, |metadata| metadata.len())
}

/// The size of the database file, or 0 when it does not exist.
#[must_use]
pub fn db_bytes(data_dir: &AbsolutePath) -> u64 {
    let Ok(path) = db_path(data_dir) else {
        return 0;
    };
    std::fs::metadata(path.as_str()).map_or(0, |metadata| metadata.len())
}

/// The `file:…?immutable=1` URI for a snapshot, so verification can never create a `-wal`/`-shm`
/// next to it (research §10.1 measured exactly this).
#[must_use]
pub fn immutable_uri(path: &str) -> String {
    let mut encoded = String::with_capacity(path.len() + 24);
    for character in path.chars() {
        match character {
            '%' => encoded.push_str("%25"),
            '?' => encoded.push_str("%3F"),
            '#' => encoded.push_str("%23"),
            ' ' => encoded.push_str("%20"),
            other => encoded.push(other),
        }
    }
    format!("file:{encoded}?immutable=1")
}

/// `VACUUM INTO` — the snapshot primitive (research §10.1: one statement, sidecar-free output).
///
/// Runs on the caller's (writer) connection, so it is serialised with writes by construction.
pub fn vacuum_into(connection: &Connection, target: &str) -> Result<()> {
    connection
        .execute("VACUUM INTO ?1", [target])
        .map_err(|error| StorageError::SnapshotInvalid {
            path: target.to_string(),
            message: error.to_string(),
        })?;
    Ok(())
}

/// Verify a snapshot: open it read-only with `?immutable=1` and run `PRAGMA quick_check`.
pub fn verify_snapshot(path: &str) -> Result<()> {
    let uri = immutable_uri(path);
    let connection = Connection::open_with_flags(
        uri,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )
    .map_err(|error| StorageError::SnapshotInvalid {
        path: path.to_string(),
        message: format!("cannot open the snapshot read-only: {error}"),
    })?;
    let rows =
        quick_check_connection(&connection).map_err(|error| StorageError::SnapshotInvalid {
            path: path.to_string(),
            message: error.to_string(),
        })?;
    if rows.iter().all(|row| row == "ok") {
        Ok(())
    } else {
        Err(StorageError::SnapshotInvalid {
            path: path.to_string(),
            message: format!("quick_check reported: {}", rows.join("; ")),
        })
    }
}

/// What this binary's SQLite can do. Reported by `codedond doctor` and asserted by the gate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Features {
    /// `sqlite_version()` — the bundled engine the product runs on both platforms.
    pub sqlite_version: String,
    /// `PRAGMA compile_options` contains `ENABLE_FTS5` and a real `fts5` table round-trips.
    pub fts5: bool,
    /// The JSON functions work (`json_extract`, `json_object`). `ENABLE_JSON1` is *not* in the
    /// compile-option list because JSON has been built in since SQLite 3.38; test behaviour.
    pub json: bool,
    /// The intersected compile options that matter for the storage/index steps.
    pub compile_options: Vec<String>,
}

/// Probe the bundled SQLite in an in-memory database.
///
/// Never touches user data; safe to call from `doctor` while the engine is running.
pub fn features() -> Result<Features> {
    let connection = Connection::open_in_memory().map_err(sqlite)?;
    let sqlite_version: String = connection
        .query_row("SELECT sqlite_version()", [], |row| row.get(0))
        .map_err(sqlite)?;
    let mut options: Vec<String> = {
        let mut statement = connection
            .prepare("PRAGMA compile_options")
            .map_err(sqlite)?;
        let rows = statement
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(sqlite)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(sqlite)?
    };
    options.sort_unstable();
    let has_fts5_option = options.iter().any(|option| option == "ENABLE_FTS5");
    let fts5 = connection
        .execute_batch(
            "CREATE VIRTUAL TABLE probe_fts USING fts5(body);\
             INSERT INTO probe_fts(body) VALUES ('hello codedon');",
        )
        .is_ok()
        && connection
            .query_row(
                "SELECT COUNT(*) FROM probe_fts WHERE probe_fts MATCH 'codedon'",
                [],
                |row| row.get::<_, i64>(0),
            )
            .is_ok_and(|count| count == 1);
    let json = connection
        .query_row(
            "SELECT json_extract(json_object('k', json('[1,2,3]')), '$.k[2]')",
            [],
            |row| row.get::<_, i64>(0),
        )
        .is_ok_and(|value| value == 3);
    Ok(Features {
        sqlite_version,
        fts5: has_fts5_option && fts5,
        json,
        compile_options: options,
    })
}

/// True when the database file exists for `data_dir`.
#[must_use]
pub fn database_exists(data_dir: &AbsolutePath) -> bool {
    db_path(data_dir).is_ok_and(|path| Path::new(&path.to_string()).exists())
}

/// An on-disk reading taken by `codedond doctor` or by the startup log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inspection {
    /// The database path.
    pub path: String,
    /// `PRAGMA user_version` (the migration runner keeps it equal to the last applied migration).
    pub user_version: i64,
    /// `PRAGMA journal_mode` (must be `wal`).
    pub journal_mode: String,
    /// The database file size in bytes.
    pub bytes: u64,
    /// The `-wal` sidecar size in bytes (0 after a clean shutdown; SQLite removes it when the
    /// last connection closes).
    pub wal_bytes: u64,
    /// The SQLite engine version compiled into this binary.
    pub sqlite_version: String,
    /// The applied migrations, newest last.
    pub migrations: Vec<crate::migrations::AppliedMigration>,
}

/// Read the database facts without opening a writer connection.
///
/// Returns `Ok(None)` when no database exists yet (a fresh install) — that is a normal state, not
/// a failure. A database whose `schema_migrations` table is missing is reported with an empty
/// migration list (a foreign or pre-migration file); the caller decides what that means.
pub fn inspect(data_dir: &AbsolutePath) -> Result<Option<Inspection>> {
    if !database_exists(data_dir) {
        return Ok(None);
    }
    let reader = ReadOnly::open(data_dir)?;
    let path = db_path(data_dir)?.to_string();
    let user_version = reader.user_version()?;
    let journal_mode = reader.journal_mode()?;
    let migrations = read_migration_rows(&reader).unwrap_or_default();
    Ok(Some(Inspection {
        path,
        user_version,
        journal_mode,
        bytes: db_bytes(data_dir),
        wal_bytes: wal_bytes(data_dir),
        sqlite_version: sqlite_version().to_string(),
        migrations,
    }))
}

fn read_migration_rows(reader: &ReadOnly) -> Result<Vec<crate::migrations::AppliedMigration>> {
    let mut statement = reader
        .connection
        .prepare(
            "SELECT version, name, checksum, applied_at, duration_ms, binary \
             FROM schema_migrations ORDER BY version",
        )
        .map_err(sqlite)?;
    let rows = statement
        .query_map([], |row| {
            Ok(crate::migrations::AppliedMigration {
                version: row.get(0)?,
                name: row.get(1)?,
                checksum: row.get(2)?,
                applied_at: row.get(3)?,
                duration_ms: row.get(4)?,
                binary: row.get(5)?,
            })
        })
        .map_err(sqlite)?;
    rows.collect::<std::result::Result<Vec<_>, _>>()
        .map_err(sqlite)
}

/// The linked SQLite version (`3.54.1` for the pinned build).
#[must_use]
pub fn sqlite_version() -> &'static str {
    rusqlite::version()
}

/// Write a file's bytes and make them durable (used by the clean-shutdown marker and fixtures).
pub fn write_durable(path: &str, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(path)
        .map_err(|source| StorageError::Io {
            context: "create".to_string(),
            path: path.to_string(),
            source,
        })?;
    file.write_all(bytes).map_err(|source| StorageError::Io {
        context: "write".to_string(),
        path: path.to_string(),
        source,
    })?;
    file.sync_all().map_err(|source| StorageError::Io {
        context: "fsync".to_string(),
        path: path.to_string(),
        source,
    })?;
    Ok(())
}

/// Remove a file, treating "already gone" as success.
pub fn remove_file(path: &str) -> Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(StorageError::Io {
            context: "remove".to_string(),
            path: path.to_string(),
            source,
        }),
    }
}

/// The tables of the initial schema (architecture §8.2). The enum is also the coalescing key's
/// table half and what `doctor`/the gate count rows in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Table {
    /// Registered workspaces.
    Workspaces,
    /// Per-workspace trust decisions.
    WorkspaceTrust,
    /// Recently opened files.
    RecentFiles,
    /// Settings cache (the JSONC files remain the truth).
    SettingsKv,
    /// Durable jobs.
    Jobs,
    /// Job log file metadata.
    JobLogsMeta,
    /// Agent session index.
    AgentSessions,
    /// Agent turn index.
    AgentTurns,
    /// The agent prompt queue/outbox.
    AgentQueueItems,
    /// Workspace annotations.
    Annotations,
    /// Verification receipt index.
    ReceiptsIndex,
    /// Saved terminal layouts.
    TerminalLayouts,
    /// Detected agent harnesses.
    HarnessRegistry,
    /// Append-only audit log.
    AuditLog,
    /// Check-run records (phase B3).
    Checks,
    /// Workflow run index (phase B3).
    WorkflowRuns,
    /// Workflow step rows (phase B3).
    WorkflowRunSteps,
    /// Workflow gate rows (phase B3).
    WorkflowGates,
    /// Staged-workspace index (phase B3; `stage.json` is truth).
    SandboxStages,
    /// The migration ledger.
    SchemaMigrations,
}

impl Table {
    /// The SQL table name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Workspaces => "workspaces",
            Self::WorkspaceTrust => "workspace_trust",
            Self::RecentFiles => "recent_files",
            Self::SettingsKv => "settings_kv",
            Self::Jobs => "jobs",
            Self::JobLogsMeta => "job_logs_meta",
            Self::AgentSessions => "agent_sessions",
            Self::AgentTurns => "agent_turns",
            Self::AgentQueueItems => "agent_queue_items",
            Self::Annotations => "annotations",
            Self::ReceiptsIndex => "receipts_index",
            Self::TerminalLayouts => "terminal_layouts",
            Self::HarnessRegistry => "harness_registry",
            Self::AuditLog => "audit_log",
            Self::Checks => "checks",
            Self::WorkflowRuns => "workflow_runs",
            Self::WorkflowRunSteps => "workflow_run_steps",
            Self::WorkflowGates => "workflow_gates",
            Self::SandboxStages => "sandbox_stages",
            Self::SchemaMigrations => "schema_migrations",
        }
    }

    /// Every table the initial migration creates (for the fresh-DB gate).
    #[must_use]
    pub const fn initial() -> &'static [Self] {
        &[
            Self::Workspaces,
            Self::WorkspaceTrust,
            Self::RecentFiles,
            Self::SettingsKv,
            Self::Jobs,
            Self::JobLogsMeta,
            Self::AgentSessions,
            Self::AgentTurns,
            Self::AgentQueueItems,
            Self::Annotations,
            Self::ReceiptsIndex,
            Self::TerminalLayouts,
            Self::HarnessRegistry,
            Self::AuditLog,
            Self::Checks,
            Self::WorkflowRuns,
            Self::WorkflowRunSteps,
            Self::WorkflowGates,
            Self::SandboxStages,
            Self::SchemaMigrations,
        ]
    }
}

/// Validate a `BufferId`-shaped file stem. Used by the draft journal to reject a path component
/// that cannot be a stable id (and, because ids are hex, cannot escape the drafts directory).
pub fn is_safe_id_component(component: &str) -> bool {
    !component.is_empty()
        && component.len() <= 64
        && component
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

#[cfg(test)]
mod tests {
    use super::{
        ReadOnly, Table, checkpoint_truncate, features, immutable_uri, open_writer, sqlite_version,
        vacuum_into, verify_snapshot,
    };
    use codedon_model::AbsolutePath;

    fn temp_dir() -> (tempfile::TempDir, AbsolutePath) {
        let temp = tempfile::TempDir::new().expect("temp dir");
        let path = AbsolutePath::parse_host(&temp.path().to_string_lossy()).expect("path");
        (temp, path)
    }

    #[test]
    fn the_writer_pragmas_are_the_researched_set() {
        let (_temp, data_dir) = temp_dir();
        let connection = open_writer(&data_dir).expect("open");
        let scalar = |pragma: &str| -> String {
            connection
                .pragma_query_value(None, pragma, |row| row.get::<_, rusqlite::types::Value>(0))
                .map(|value| format!("{value:?}"))
                .expect("pragma")
        };
        assert_eq!(scalar("journal_mode"), "Text(\"wal\")");
        assert_eq!(scalar("synchronous"), "Integer(1)");
        assert_eq!(scalar("foreign_keys"), "Integer(1)");
        assert_eq!(scalar("busy_timeout"), "Integer(5000)");
        assert_eq!(scalar("wal_autocheckpoint"), "Integer(1000)");
        assert_eq!(scalar("journal_size_limit"), "Integer(16777216)");
        assert_eq!(scalar("temp_store"), "Integer(2)");
        assert_eq!(scalar("cache_size"), "Integer(-16000)");
        assert_eq!(scalar("mmap_size"), "Integer(0)");
        assert_eq!(scalar("trusted_schema"), "Integer(0)");
        assert_eq!(scalar("journal_mode"), "Text(\"wal\")");
    }

    #[test]
    fn the_bundled_sqlite_is_current_and_has_fts5_and_json() {
        let features = features().expect("features");
        assert_eq!(
            features.sqlite_version, "3.54.1",
            "the pinned libsqlite3-sys must bundle SQLite 3.54.1 (research §3.2)"
        );
        assert_eq!(sqlite_version(), features.sqlite_version);
        assert!(features.fts5, "ENABLE_FTS5 and a real fts5 query must work");
        assert!(
            features.json,
            "the JSON functions must work (ENABLE_JSON1 is a no-op)"
        );
        // The research's finding, asserted: JSON works although the option is not reported.
        assert!(
            !features
                .compile_options
                .iter()
                .any(|option| option == "ENABLE_JSON1"),
            "ENABLE_JSON1 is a no-op since SQLite 3.38; do not assert it"
        );
    }

    #[test]
    fn vacuum_into_produces_an_immutable_verifiable_snapshot() {
        let (temp, data_dir) = temp_dir();
        let connection = open_writer(&data_dir).expect("open");
        connection
            .execute_batch("CREATE TABLE probe (value TEXT); INSERT INTO probe VALUES ('x');")
            .expect("ddl");
        let snapshot_path = temp.path().join("snapshot.db");
        let snapshot = snapshot_path.to_string_lossy().to_string();
        vacuum_into(&connection, &snapshot).expect("vacuum into");
        assert!(snapshot_path.exists());
        verify_snapshot(&snapshot).expect("snapshot verifies");
        // The snapshot is sidecar-free and `?immutable=1` opening never creates one.
        assert!(!temp.path().join("snapshot.db-wal").exists());
        assert!(!temp.path().join("snapshot.db-shm").exists());
        assert!(immutable_uri("C:/x y/a.db").contains("%20"));
    }

    #[test]
    fn checkpoint_truncate_drains_the_wal() {
        let (_temp, data_dir) = temp_dir();
        let connection = open_writer(&data_dir).expect("open");
        connection
            .execute_batch(
                "CREATE TABLE probe (value INTEGER);\
                 INSERT INTO probe VALUES (1);\
                 INSERT INTO probe VALUES (2);",
            )
            .expect("ddl");
        let checkpoint = checkpoint_truncate(&connection).expect("checkpoint");
        assert_eq!(checkpoint.busy, 0);
        assert!(checkpoint.is_complete(), "{checkpoint}");
    }

    #[test]
    fn the_table_names_are_the_architecture_schema() {
        assert_eq!(Table::initial().len(), 20);
        for table in Table::initial() {
            assert!(table.as_str().contains('_') || !table.as_str().is_empty());
            assert!(super::is_safe_id_component(table.as_str()));
        }
        assert_eq!(Table::Workspaces.as_str(), "workspaces");
        assert_eq!(Table::AuditLog.as_str(), "audit_log");
    }

    #[test]
    fn compile_options_include_fts5_and_the_flags_the_index_step_relies_on() {
        let features = features().expect("features");
        for expected in [
            "ENABLE_FTS5",
            "ENABLE_RTREE",
            "ENABLE_STAT4",
            "DEFAULT_FOREIGN_KEYS",
        ] {
            assert!(
                features
                    .compile_options
                    .iter()
                    .any(|option| option == expected),
                "the bundled SQLite must compile {expected} in: {:?}",
                features.compile_options
            );
        }
    }

    #[test]
    fn a_reader_connection_cannot_write() {
        let (_temp, data_dir) = temp_dir();
        let writer = open_writer(&data_dir).expect("writer");
        writer
            .execute_batch("CREATE TABLE probe (value TEXT); INSERT INTO probe VALUES ('x');")
            .expect("ddl");
        let reader = ReadOnly::open(&data_dir).expect("reader");
        let count: i64 = reader
            .connection
            .query_row("SELECT COUNT(*) FROM probe", [], |row| row.get(0))
            .expect("count");
        assert_eq!(count, 1);
        let error = reader
            .connection
            .execute_batch("INSERT INTO probe VALUES ('y')")
            .expect_err("a read-only connection must not write");
        let message = error.to_string().to_lowercase();
        assert!(
            message.contains("readonly") || message.contains("read-only"),
            "unexpected error: {message}"
        );
        // `query_only` is set as the belt over the read-only open.
        let query_only: i64 = reader
            .connection
            .pragma_query_value(None, "query_only", |row| row.get(0))
            .expect("query_only");
        assert_eq!(query_only, 1);
    }

    #[test]
    fn defensive_mode_blocks_shadow_table_writes() {
        // `PRAGMA defensive=ON` has no readback (research §5.3), so the gate asserts an observable
        // effect: a write to an FTS5 shadow table must be refused.
        let (_temp, data_dir) = temp_dir();
        let connection = open_writer(&data_dir).expect("open");
        connection
            .execute_batch(
                "CREATE VIRTUAL TABLE search USING fts5(body);\
                 INSERT INTO search(body) VALUES ('hello');",
            )
            .expect("fts5");
        let attempt = connection.execute_batch("INSERT INTO search_data VALUES (99, 99, X'00');");
        assert!(
            attempt.is_err(),
            "defensive mode must refuse a direct write to an FTS5 shadow table; if it does not, \
             record that defensive is not load-bearing rather than claiming it (research §5.3)"
        );
    }

    #[test]
    fn fullfsync_is_enabled_only_on_macos() {
        let (_temp, data_dir) = temp_dir();
        let connection = open_writer(&data_dir).expect("open");
        #[cfg(target_os = "macos")]
        {
            let fullfsync: i64 = connection
                .pragma_query_value(None, "fullfsync", |row| row.get(0))
                .expect("fullfsync");
            assert_eq!(fullfsync, 1, "macOS must use F_FULLFSYNC (research E16)");
        }
        #[cfg(not(target_os = "macos"))]
        {
            // The pragma exists on other platforms but is not set by this build; setting it on
            // Windows is a stored no-op, so it is deliberately compiled out.
            let _ = &connection;
        }
    }
}
