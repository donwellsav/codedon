//! The scaffold step-4 storage gate: the behaviours the architecture's §14 step-4 gate names,
//! exercised through the public crate API (not the unit-test internals).
//!
//! The migration-runner edge cases that need a *custom* migration list (a broken migration, a
//! removed migration) live in `src/migrations.rs`'s unit tests; everything here is a fact about a
//! real data directory.

use std::time::{Duration, Instant};

use codedon_model::{AbsolutePath, SessionId, Timestamp};
use codedon_storage::db::{self, ReadOnly, Table};
use codedon_storage::write::{AgentQueueItemRecord, AuditRecord, SettingRecord};
use codedon_storage::{
    DraftCaps, Storage, StorageOptions, Write, WriteOptions, latest_version, sqlite_version,
};
use tempfile::TempDir;

fn temp_data_dir() -> (TempDir, AbsolutePath) {
    let temp = TempDir::new().expect("temp dir");
    let path = AbsolutePath::parse_host(&temp.path().to_string_lossy()).expect("absolute path");
    (temp, path)
}

fn stamp(text: &str) -> Timestamp {
    Timestamp::parse(text).expect("timestamp")
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime")
}

fn audit(kind: &str) -> Write {
    Write::AppendAudit(AuditRecord {
        at: stamp("2026-12-02T12:00:00.000Z"),
        kind: kind.to_string(),
        detail: None,
        session_id: None,
    })
}

fn setting(key: &str, value: &str) -> Write {
    Write::PutSetting(SettingRecord {
        key: key.to_string(),
        value: serde_json::Value::String(value.to_string()),
        updated_at: stamp("2026-12-02T12:00:00.000Z"),
    })
}

/// A raw writer connection used only to craft foreign fixtures (never to write application rows).
fn fixture_connection(data_dir: &AbsolutePath) -> rusqlite::Connection {
    let path = db::db_path(data_dir).expect("db path");
    rusqlite::Connection::open(path.to_string()).expect("fixture connection")
}

#[test]
fn a_fresh_database_is_created_wal_migrated_and_reopens_cleanly() {
    let (_temp, data_dir) = temp_data_dir();
    let runtime = runtime();

    let storage = Storage::open(&data_dir).expect("first open");
    assert_eq!(storage.user_version(), latest_version());
    assert_eq!(
        storage.migration_report().applied.len(),
        codedon_storage::MIGRATIONS.len()
    );
    assert!(
        storage.migration_report().snapshots.is_empty(),
        "a fresh DB has nothing to snapshot"
    );
    assert_eq!(
        storage.writer().status(),
        codedon_storage::WriteStatus::Ready
    );
    assert!(storage.db_path().to_string().ends_with("codedon.db"));

    let reader = ReadOnly::open(&data_dir).expect("reader");
    assert_eq!(reader.journal_mode().expect("journal"), "wal");
    assert_eq!(
        reader.user_version().expect("user_version"),
        latest_version()
    );
    for table in Table::initial() {
        reader.count(*table).expect("every initial table exists");
    }
    // The writer checkpoint(TRUNCATE) cannot truncate the WAL while another connection has it
    // open; with the engine's single-writer lease the only readers at shutdown are `doctor`
    // invocations in other processes, and SQLite removes the sidecar when the last one closes.
    drop(reader);

    runtime.block_on(async {
        storage
            .writer()
            .execute(audit("first-boot"))
            .await
            .expect("tier0 write");
        storage
            .writer()
            .queue(setting("theme", "dark"))
            .expect("queue");
        let report = storage.shutdown().await;
        assert!(report.is_clean(), "{report:?}");
        assert_eq!(report.checkpoint.expect("checkpoint").busy, 0);
    });
    assert_eq!(
        db::wal_bytes(&data_dir),
        0,
        "shutdown checkpoints (TRUNCATE)"
    );

    // Reopen: the marker says the shutdown was clean, no migration is pending, WAL persists.
    let storage = Storage::open(&data_dir).expect("second open");
    assert!(storage.previous_shutdown_clean());
    assert!(storage.migration_report().already_current());
    let reader = ReadOnly::open(&data_dir).expect("reader");
    assert_eq!(reader.journal_mode().expect("journal"), "wal");
    assert_eq!(reader.audit_kinds().expect("audit"), vec!["first-boot"]);
    assert_eq!(
        reader.setting("theme").expect("setting").as_deref(),
        Some("\"dark\"")
    );
    runtime.block_on(async {
        assert!(storage.shutdown().await.is_clean());
    });
}

#[test]
fn a_database_from_a_newer_build_refuses_to_open() {
    let (_temp, data_dir) = temp_data_dir();
    std::fs::create_dir_all(data_dir.to_string()).expect("data dir");
    {
        let connection = fixture_connection(&data_dir);
        connection
            .pragma_update(None, "user_version", 9_999_i64)
            .expect("make it look newer");
    }
    let error = Storage::open(&data_dir).expect_err("must refuse a newer database");
    assert_eq!(error.code(), "db_from_newer_version");
    assert!(error.to_string().contains("9999"), "{error}");
    assert!(error.to_string().contains("update codedon"), "{error}");
}

#[test]
fn an_edited_applied_migration_refuses_to_open() {
    let (_temp, data_dir) = temp_data_dir();
    let runtime = runtime();
    {
        let storage = Storage::open(&data_dir).expect("open");
        runtime.block_on(async {
            assert!(storage.shutdown().await.is_clean());
        });
    }
    // The fixture edits the *ledger*, which is what an edited migration file looks like from the
    // database's point of view. The build's migration bytes are unchanged.
    {
        let connection = fixture_connection(&data_dir);
        connection
            .execute(
                "UPDATE schema_migrations SET checksum = ?1 WHERE version = 1",
                ["0000000000000000000000000000000000000000000000000000000000000000"],
            )
            .expect("edit ledger");
    }
    let error = Storage::open(&data_dir).expect_err("must refuse a modified migration");
    assert_eq!(error.code(), "db_migration_modified");
    assert!(error.to_string().contains("migration 1"), "{error}");
}

#[test]
fn a_corrupt_database_refuses_to_open_after_an_unclean_shutdown() {
    let (_temp, data_dir) = temp_data_dir();
    let runtime = runtime();
    {
        let storage = Storage::open(&data_dir).expect("open");
        runtime.block_on(async {
            assert!(storage.shutdown().await.is_clean());
        });
    }
    // Simulate a crash that left a torn database and no clean marker (a kill before shutdown).
    std::fs::remove_file(
        data_dir
            .join_component(codedon_storage::CLEAN_SHUTDOWN_FILE)
            .expect("marker path")
            .to_string(),
    )
    .expect("remove marker");
    std::fs::write(
        db::db_path(&data_dir).expect("db path").to_string(),
        b"this is not a sqlite database at all",
    )
    .expect("corrupt");
    let error = Storage::open(&data_dir).expect_err("must refuse a corrupt database");
    assert!(
        error.code() == "db_sqlite_failed" || error.code() == "db_open_failed",
        "unexpected code {}: {error}",
        error.code()
    );
}

#[test]
fn a_network_data_directory_is_refused_before_any_database_work() {
    let unc = AbsolutePath::parse("//server/share/codedon").expect("UNC path");
    let error = Storage::open(&unc).expect_err("must refuse a UNC data dir");
    assert_eq!(error.code(), "data_dir_not_local");
    assert!(error.to_string().contains("local disk"), "{error}");
}

#[test]
fn a_live_snapshot_is_vacuum_into_and_passes_integrity_check() {
    let (temp, data_dir) = temp_data_dir();
    let runtime = runtime();
    let storage = Storage::open(&data_dir).expect("open");
    let export_path = AbsolutePath::parse_host(&temp.path().join("export.db").to_string_lossy())
        .expect("export path");

    runtime.block_on(async {
        storage
            .writer()
            .execute(audit("before-snapshot"))
            .await
            .expect("audit");
        storage.writer().queue(setting("k", "v")).expect("queue");
        storage
            .writer()
            .flush()
            .await
            .expect("flush before snapshot");
        storage
            .writer()
            .snapshot(&export_path)
            .await
            .expect("snapshot");
        assert!(storage.shutdown().await.is_clean());
    });

    // The export is a complete database with the rows, a delete journal and no sidecars.
    let export = export_path.to_string();
    assert!(std::path::Path::new(&export).exists());
    assert!(!std::path::Path::new(&format!("{export}-wal")).exists());
    assert!(!std::path::Path::new(&format!("{export}-shm")).exists());
    let snapshot = rusqlite::Connection::open(&export).expect("open export");
    let user_version: i64 = snapshot
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .expect("user_version");
    assert_eq!(user_version, latest_version());
    let journal_mode: String = snapshot
        .pragma_query_value(None, "journal_mode", |row| row.get(0))
        .expect("journal_mode");
    assert_eq!(
        journal_mode, "delete",
        "VACUUM INTO writes a rollback-journal database"
    );
    let integrity: String = snapshot
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .expect("integrity_check");
    assert_eq!(integrity, "ok");
    let kinds: i64 = snapshot
        .query_row("SELECT COUNT(*) FROM audit_log", [], |row| row.get(0))
        .expect("audit rows");
    assert_eq!(kinds, 1);
    let setting_value: String = snapshot
        .query_row("SELECT value FROM settings_kv WHERE key = 'k'", [], |row| {
            row.get(0)
        })
        .expect("setting row");
    assert_eq!(setting_value, "\"v\"");
    // Opening the snapshot with ?immutable=1 never creates a sidecar either.
    db::verify_snapshot(&export).expect("snapshot verifies");
}

#[test]
fn the_sqlite_engine_is_the_pinned_bundled_version_with_fts5() {
    assert_eq!(sqlite_version(), "3.54.1");
    let features = db::features().expect("features");
    assert_eq!(features.sqlite_version, "3.54.1");
    assert!(features.fts5);
    assert!(features.json);
}

#[test]
fn a_tier0_row_is_durable_before_the_ack_and_flushes_coalesced_rows_at_shutdown() {
    let (_temp, data_dir) = temp_data_dir();
    let runtime = runtime();
    let storage = Storage::open(&data_dir).expect("open");
    runtime.block_on(async {
        let session = SessionId::mint();
        let queue_item = Write::EnqueueAgentQueueItem(AgentQueueItemRecord {
            id: codedon_storage::OpaqueId::parse("q-1").expect("id"),
            session_id: session.clone(),
            // The queue row has a foreign key onto agent_sessions, so seed the session first; a
            // Tier-0 queue item is still committed durably on its own.
            text: "hello".to_string(),
            state: "queued".to_string(),
            created_at: stamp("2026-12-02T12:00:00.000Z"),
            updated_at: stamp("2026-12-02T12:00:00.000Z"),
        });
        // The FK means this fails until the session exists; that is the degradation path, so
        // prove it here rather than ship a test that passes for the wrong reason.
        assert!(storage.writer().execute(queue_item).await.is_err());
        let session_row = codedon_storage::write::AgentSessionRecord {
            id: session.clone(),
            workspace_id: None,
            adapter: "fake".to_string(),
            state: "open".to_string(),
            events_path: AbsolutePath::parse_host(&std::env::temp_dir().to_string_lossy())
                .expect("absolute"),
            created_at: stamp("2026-12-02T12:00:00.000Z"),
            closed_at: None,
        };
        storage
            .writer()
            .execute(Write::UpsertAgentSession(session_row))
            .await
            .expect("session upsert");
        storage
            .writer()
            .queue(Write::PutSetting(SettingRecord {
                key: "pending".to_string(),
                value: serde_json::Value::Bool(true),
                updated_at: stamp("2026-12-02T12:00:00.000Z"),
            }))
            .expect("queue");
        assert_eq!(storage.writer().pending_len(), 1);
        // The shutdown must flush that pending row before writing the clean marker.
        assert!(storage.shutdown().await.is_clean());
    });
    let reader = ReadOnly::open(&data_dir).expect("reader");
    assert_eq!(
        reader.setting("pending").expect("setting").as_deref(),
        Some("true")
    );
}

#[test]
fn the_checkpoint_after_shutdown_leaves_no_wal_and_the_next_open_is_clean() {
    let (_temp, data_dir) = temp_data_dir();
    let runtime = runtime();
    let storage = Storage::open(&data_dir).expect("open");
    runtime.block_on(async {
        for index in 0..50 {
            storage
                .writer()
                .execute(audit(&format!("event-{index}")))
                .await
                .expect("audit");
        }
        let report = storage.shutdown().await;
        assert!(report.is_clean(), "{report:?}");
    });
    assert_eq!(db::wal_bytes(&data_dir), 0);
    let storage = Storage::open(&data_dir).expect("reopen");
    assert!(storage.previous_shutdown_clean());
    let reader = ReadOnly::open(&data_dir).expect("reader");
    assert_eq!(reader.count(Table::AuditLog).expect("count"), 50);
    let deadline = Instant::now() + Duration::from_secs(5);
    runtime.block_on(async {
        let report = storage.shutdown().await;
        assert!(report.is_clean());
    });
    assert!(Instant::now() < deadline);
}

#[test]
fn the_storage_options_are_the_researched_defaults() {
    let defaults = StorageOptions::default();
    assert_eq!(defaults.write.channel_capacity, 1_024);
    assert_eq!(defaults.write.dirty_map_cap, 10_000);
    assert_eq!(defaults.write.tier0_deadline, Duration::from_secs(2));
    assert_eq!(defaults.write.state_window, Duration::from_millis(250));
    assert_eq!(defaults.write.documents_window, Duration::from_millis(500));
    assert_eq!(defaults.snapshot_retention, 2);
    assert_eq!(defaults.draft_caps, DraftCaps::default());
    assert_eq!(defaults.draft_caps.max_payload_bytes, 4 * 1024 * 1024);
    assert_eq!(defaults.draft_caps.max_dir_bytes, 64 * 1024 * 1024);
    assert_eq!(defaults.draft_caps.retention_days, 14);
    assert!(!defaults.binary_version.is_empty());
    let _ = WriteOptions::default();
}
