//! Scaffold step 4's engine gate: the real `codedond` binary over a real data directory.
//!
//! These tests prove the *wiring*, not the storage crate's internals (those are
//! `crates/storage/tests/`): the database is created after the lock and before `engine.json`, the
//! discovery record carries `schema.db_user_version`, a fatal storage refusal exits 1 with its
//! stable `db_*`/`data_dir_*` code, draft recovery is invoked at startup, and a clean shutdown
//! flushes → checkpoints → writes the marker → removes the record, in that order.

mod support;

use std::time::{Duration, Instant};

use codedon_model::{BufferId, RootRelativePath, WorkspaceId};
use codedon_storage::{Draft, DraftCaps, DraftJournal};
use support::{EngineProcess, TestDataDir, exit_code, run_cli, run_serve_until_exit};

fn new_dir() -> TestDataDir {
    TestDataDir::new()
}

/// A raw SQLite fixture: a database from a fictional newer release. The binary under test must
/// never produce this, so the test builds it directly.
fn write_newer_database(data_dir: &TestDataDir) {
    std::fs::create_dir_all(data_dir.native()).expect("data dir");
    let connection = rusqlite::Connection::open(data_dir.db_path()).expect("fixture database");
    connection
        .pragma_update(None, "user_version", 9_999_i64)
        .expect("make it look newer");
}

fn stop(mut engine: EngineProcess) -> TestDataDir {
    engine.shutdown_if_running();
    let status = engine.wait_for_exit(Duration::from_secs(10));
    assert_eq!(status.code(), Some(0), "the engine must exit 0");
    engine.take_data_dir()
}

#[test]
fn the_engine_creates_and_migrates_the_database_before_publishing_the_record() {
    let engine = EngineProcess::start(new_dir());
    let data_dir = &engine.data_dir;

    // The database exists with the migrated schema, and the record says which version.
    assert!(
        data_dir.db_path().exists(),
        "codedon.db must exist while serving"
    );
    assert_eq!(
        engine.record().schema.db_user_version,
        u32::try_from(codedon_storage::latest_version()).expect("fits u32")
    );
    assert!(
        !data_dir.clean_marker_path().exists(),
        "the marker is removed at startup so a crash is detectable"
    );

    let port = engine.port();
    assert!(support::health_ok(port));

    let data_dir = stop(engine);
    assert!(!data_dir.record_path().exists(), "engine.json is removed");
    assert!(
        data_dir.clean_marker_path().exists(),
        "a clean shutdown writes the marker"
    );

    // The on-disk database is WAL, migrated, and has the initial tables.
    let connection = rusqlite::Connection::open(data_dir.db_path()).expect("open database");
    let journal_mode: String = connection
        .pragma_query_value(None, "journal_mode", |row| row.get(0))
        .expect("journal_mode");
    assert_eq!(journal_mode, "wal");
    let user_version: i64 = connection
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .expect("user_version");
    assert_eq!(user_version, codedon_storage::latest_version());
    let migrations: i64 = connection
        .query_row("SELECT COUNT(*) FROM schema_migrations", [], |row| {
            row.get(0)
        })
        .expect("migration rows");
    assert_eq!(migrations as usize, codedon_storage::MIGRATIONS.len());
    let tables: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
            [],
            |row| row.get(0),
        )
        .expect("tables");
    assert!(
        tables >= 20,
        "the migrated schema has at least 20 tables (15 initial + migration 0002), found {tables}"
    );
}

#[test]
fn a_newer_database_refuses_to_start_with_exit_1_and_the_documented_code() {
    let data_dir = new_dir();
    write_newer_database(&data_dir);
    let output = run_serve_until_exit(&data_dir);
    assert_eq!(
        exit_code(&output),
        1,
        "a newer database is a fatal startup error: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("db_from_newer_version"),
        "the failure must name its stable code: {stderr}"
    );
    assert!(stderr.contains("update codedon"), "{stderr}");
    // Nothing was published: a refused start is not a running engine.
    assert!(!data_dir.record_path().exists());
    assert!(!data_dir.clean_marker_path().exists());
}

#[test]
fn a_corrupt_database_refuses_to_start_with_exit_1() {
    let engine = EngineProcess::start(new_dir());
    let data_dir = stop(engine);

    // Model a crash that left a torn database and no clean marker.
    std::fs::remove_file(data_dir.clean_marker_path()).expect("remove marker");
    std::fs::write(data_dir.db_path(), b"this is not a sqlite database").expect("corrupt");
    let output = run_serve_until_exit(&data_dir);
    assert_eq!(exit_code(&output), 1, "a corrupt database is fatal");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("db_sqlite_failed") || stderr.contains("db_open_failed"),
        "the failure must carry a storage code: {stderr}"
    );
}

#[cfg(windows)]
#[test]
fn a_network_data_directory_refuses_to_start_with_exit_1() {
    // A UNC path is a network share by definition; the volume check runs before anything is
    // created, so this never touches the (unreachable) share.
    let output = support::run_serve_with_raw_data_dir(r"\\server\share\codedon-step4-refused");
    assert_eq!(
        exit_code(&output),
        1,
        "a UNC data directory is a fatal startup error: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("data_dir_not_local"), "{stderr}");
    assert!(stderr.contains("local disk"), "{stderr}");
}

#[test]
fn a_crash_draft_is_recovered_by_the_real_engine_start() {
    let data_dir = new_dir();
    // A draft from "the previous run" (the process was killed, so no clean marker exists). The
    // engine must run the recovery scan at startup and log what it found.
    let journal = DraftJournal::new(&data_dir.path, DraftCaps::default()).expect("journal");
    let draft = Draft::new_unsaved(
        WorkspaceId::mint(),
        BufferId::mint(),
        RootRelativePath::parse("src/main.rs").expect("relative path"),
        "typed text that was never saved",
    )
    .expect("draft");
    journal.write(&draft).expect("write draft");

    let engine = EngineProcess::start(data_dir);
    // The engine logs the recovery event (buffer id only — never the text; privacy rule §7.4).
    let log = engine.data_dir.log_text();
    assert!(
        log.contains("storage.drafts_recovered"),
        "the engine must run the draft recovery scan at startup: {log}"
    );
    assert!(
        !log.contains("typed text that was never saved"),
        "draft text must never reach the log"
    );
    stop(engine);
}

#[test]
fn the_clean_shutdown_marker_drives_the_next_start() {
    let engine = EngineProcess::start(new_dir());
    let data_dir = stop(engine);
    assert!(data_dir.clean_marker_path().exists());

    // The next start sees the marker, removes it for its own lifetime, and logs a clean previous
    // shutdown; the marker reappears only on its own clean shutdown.
    let engine = EngineProcess::start(data_dir);
    assert!(!engine.data_dir.clean_marker_path().exists());
    let log = engine.data_dir.log_text();
    assert!(
        log.contains("\"previous_shutdown_clean\":true"),
        "the second start must observe the clean marker: {log}"
    );
    let data_dir = stop(engine);
    assert!(data_dir.clean_marker_path().exists());
}

#[test]
fn doctor_reports_the_storage_checks_while_running_and_stopped() {
    let engine = EngineProcess::start(new_dir());

    let output = run_cli(&["doctor"], &engine.data_dir);
    assert_eq!(
        exit_code(&output),
        0,
        "doctor while running: {}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    for expected in [
        "sqlite",
        "database",
        "db_integrity",
        "db_journal",
        "backups",
        "drafts",
        "clean_shutdown",
    ] {
        assert!(
            stdout.contains(expected),
            "doctor output is missing {expected:?}: {stdout}"
        );
    }
    assert!(
        stdout.contains("schema v"),
        "the schema version is reported: {stdout}"
    );
    assert!(stdout.contains("SQLite 3.54.1"), "{stdout}");

    let data_dir = stop(engine);
    let output = run_cli(&["doctor"], &data_dir);
    assert_eq!(
        exit_code(&output),
        0,
        "doctor after a clean stop: {}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("clean-shutdown marker present"), "{stdout}");
    assert!(stdout.contains("checkpoint(TRUNCATE)"), "{stdout}");
    assert!(stdout.contains("PRAGMA quick_check: ok"), "{stdout}");
}

#[test]
fn storage_shutdown_runs_after_the_http_drain_and_before_the_record_is_removed() {
    let engine = EngineProcess::start(new_dir());
    let data_dir = &engine.data_dir;
    let output = run_cli(&["stop"], data_dir);
    assert_eq!(
        exit_code(&output),
        0,
        "stop: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let data_dir = stop(engine);

    // The stop path logged the ordered shutdown: graceful drain, then storage flush/checkpoint,
    // then `engine_stopped`; the record is gone after the run.
    let log = data_dir.log_text();
    let drain = log.find("engine_shutdown_graceful");
    let closed = log.find("storage.closed");
    let stopped = log.find("engine_stopped");
    assert!(drain.is_some(), "no graceful-drain line: {log}");
    assert!(closed.is_some(), "no storage-close line: {log}");
    assert!(stopped.is_some(), "no engine-stopped line: {log}");
    assert!(
        drain < closed && closed < stopped,
        "shutdown order was wrong: drain={drain:?} closed={closed:?} stopped={stopped:?}"
    );
    assert!(!data_dir.record_path().exists());
    // A clean shutdown checkpointed the WAL: the sidecar is absent or empty.
    let wal_path = format!("{}-wal", data_dir.db_path().display());
    let wal_bytes = std::fs::metadata(&wal_path).map_or(0, |metadata| metadata.len());
    assert_eq!(
        wal_bytes, 0,
        "the WAL must be truncated by the clean shutdown"
    );

    // The reopen path is exercised too: a second boot of the same directory is clean and quick.
    let started = Instant::now();
    let engine = EngineProcess::start(data_dir);
    assert!(started.elapsed() < Duration::from_secs(15));
    assert!(support::health_ok(engine.port()));
    let log = engine.data_dir.log_text();
    assert!(
        log.contains("\"previous_shutdown_clean\":true"),
        "the reopen must be clean: {log}"
    );
    stop(engine);
}
