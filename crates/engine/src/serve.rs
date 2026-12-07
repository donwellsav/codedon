//! The `codedond serve` lifecycle: volume check → lock → log → storage → token → bind → record →
//! serve → drain → storage shutdown → clean up.
//!
//! # The order is the correctness (research §8.9; scaffold-step-3 hand-off)
//!
//! ```text
//! 1. classify the data directory volume          (a UNC/network path: exit 1, nothing touched)
//! 2. create the data directory
//! 3. take engine.lock                            (another engine: exit 20, nothing else touched)
//! 4. open the log file                           (only the lock owner writes the log)
//! 5. open the database: pragmas, WAL verify, migrations, draft recovery
//!                                                (newer/modified/failed DB: exit 1)
//! 6. generate + write the token (0600)           (a new token every run)
//! 7. bind 127.0.0.1:0                             (ephemeral port)
//! 8. write engine.json atomically                (after bind, before accept; carries
//!                                                 schema.db_user_version)
//! 9. serve, state = ready; a 100 ms tick drains the write-behind coalescing windows
//! 10. shutdown: cancel the root token (SIGINT/SIGTERM/POST /v1/shutdown), stop accepting, wait
//!     for in-flight requests with a 3 s deadline, drain supervised tasks, then
//!     flush → wal_checkpoint(TRUNCATE) + PRAGMA optimize → clean-shutdown marker
//!     → remove engine.json → remove the token → flush the log → release the lock **last**
//! ```
//!
//! Cancelling the root token *before* awaiting the server future is what prevents the classic hang
//! (research §4.4): a long-lived stream ends because it selects on the token, so axum's graceful
//! shutdown only waits for responses that are actually being written. The 3 s deadline is the
//! backstop for a connection that cannot be drained at all; when it fires the engine logs
//! `engine_shutdown_forced` and exits `0` anyway — availability of the next start matters more
//! than a dead client's socket.
//!
//! ## Why the database is opened after the lock and before `engine.json`
//!
//! The lock is the single-writer lease: no other engine (and therefore no other writer) can exist
//! for this data directory, so migrations and the draft recovery scan run with exclusive access.
//! `engine.json` is published only after the database is ready, so a client that reads the record
//! can trust the schema version it carries.

use std::future::IntoFuture;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use codedon_api::EngineState;
use codedon_model::{Timestamp, TimestampError};
use codedon_storage::{COALESCE_TICK, Storage, StorageOptions, ensure_local};
use tokio::net::TcpListener;
use tokio_util::task::TaskTracker;
use tracing::{debug, error, info, warn};

use crate::config::{DRAIN_DEADLINE, ServeConfig};
use crate::data_dir;
use crate::error::{ExitCode, StartupError};
use crate::http::{AppState, build_router};
use crate::lock::{EngineLock, LockError};
use crate::logging;
use crate::record::EngineRecord;
use crate::token::{self, SecretToken};

/// The bind address: loopback IPv4, ephemeral port. Never `localhost` (may resolve to `::1`), never
/// a wildcard (a network listener is out of scope and trips the Windows firewall prompt).
pub const BIND_ADDRESS: &str = "127.0.0.1:0";

/// Run the engine until it shuts down cleanly.
///
/// Returns [`ExitCode::Ok`] after a clean shutdown. A held lock returns
/// [`StartupError::LockHeld`] (exit 20); every other failure is [`ExitCode::Fatal`].
pub async fn run(config: ServeConfig) -> Result<ExitCode, StartupError> {
    // 1. Volume classification is a pure path check, so a network data directory is refused
    //    before anything is created, locked or opened (research §5.3/§8.9).
    ensure_local(&config.data_dir)?;

    // 2. The data directory itself.
    data_dir::ensure(&config.data_dir)?;

    // 3. Single-writer lease: one engine per data directory, kernel-released on death.
    let lock = match EngineLock::acquire(&config.data_dir) {
        Ok(lock) => lock,
        Err(LockError::Held { path }) => {
            let owner_pid = EngineRecord::path(&config.data_dir)
                .ok()
                .and_then(|record_path| EngineRecord::read(&record_path).ok().flatten())
                .map(|record| record.pid);
            // The owner's record is the discovery hint; a missing/unreadable record is fine here.
            warn!(lock = %path, "engine.lock_contention_exit");
            return Err(StartupError::LockHeld { owner_pid });
        }
        Err(error) => return Err(error.into()),
    };

    // 4. Logging: only the lock owner writes the log.
    let log_guard = logging::init(&config.data_dir, config.verbose)?;
    install_panic_hook();
    info!(
        version = crate::engine_version(),
        pid = std::process::id(),
        data_dir = %config.data_dir,
        platform = data_dir::platform_name(),
        arch = data_dir::platform_arch(),
        contract = codedon_api::CONTRACT_VERSION,
        "engine_starting"
    );

    // 5. Storage: open the one writer connection, verify WAL, migrate, scan drafts. Any failure
    //    here is a fatal startup error (exit 1) with a stable `db_*`/`data_dir_*` code.
    let storage = Storage::open_with(
        &config.data_dir,
        &StorageOptions {
            binary_version: crate::engine_version().to_string(),
            ..StorageOptions::default()
        },
    )?;
    if !storage.previous_shutdown_clean() && !storage.recovery().discarded.is_empty() {
        warn!(
            discarded = storage.recovery().discarded.len(),
            "storage.drafts_discarded_on_startup"
        );
    }
    let db_user_version = u32::try_from(storage.user_version()).unwrap_or(u32::MAX);

    // 5b. Core: the workspace registry, fs boundary, watcher and event bus (scaffold step 5).
    //     It starts before the listener binds, and the persisted registrations are loaded into it
    //     from the database the storage writer already opened. Registered workspaces are **not**
    //     auto-opened: the engine must not walk folders the user did not ask for (research §10.7).
    let started_at = now_timestamp()?;
    let core = codedon_core::Core::start(codedon_core::CoreConfig::new(
        config.data_dir.clone(),
        started_at,
    ))
    .map_err(StartupError::Core)?;
    {
        let reader = codedon_storage::db::ReadOnly::open(&config.data_dir)?;
        let rows = reader.workspaces()?;
        let records: Vec<codedon_core::WorkspaceRecord> = rows
            .iter()
            .map(|row| codedon_core::WorkspaceRecord {
                id: row.id.clone(),
                name: row.name.clone(),
                root: row.root.clone(),
                created_at: row.created_at,
                last_opened_at: row.last_opened_at,
            })
            .collect();
        let trusts: Vec<codedon_core::WorkspaceTrustRecord> = rows
            .iter()
            .filter_map(|row| {
                row.trusted_at
                    .map(|trusted_at| codedon_core::WorkspaceTrustRecord {
                        workspace_id: row.id.clone(),
                        trusted_at,
                        note: row.trust_note.clone(),
                    })
            })
            .collect();
        let issues = core.load(records, trusts);
        for issue in &issues {
            warn!(
                security = "registry_issue",
                issue, "core.registry_load_issue"
            );
        }
        info!(
            registered = rows.len(),
            issues = issues.len(),
            "core.registry_loaded"
        );
    }

    // 6. Token: 32 random bytes, a fresh file every run.
    let secret = SecretToken::generate().map_err(StartupError::Token)?;
    let token_path = token::token_path(&config.data_dir)?;
    token::write_token(&token_path, &secret)?;

    // 7. Bind the loopback listener.
    let listener = TcpListener::bind(BIND_ADDRESS)
        .await
        .map_err(|source| StartupError::Bind {
            address: BIND_ADDRESS.to_string(),
            source,
        })?;
    let port = listener
        .local_addr()
        .map_err(|source| StartupError::Io {
            context: "cannot read the bound loopback address".to_string(),
            source,
        })?
        .port();

    // 8. Publish discovery (after bind, before accept) with the schema version the run opened.
    let record = EngineRecord::new(port, &token_path, started_at, db_user_version);
    let record_path = EngineRecord::path(&config.data_dir)?;
    record.write_atomic(&record_path)?;

    let state = Arc::new(AppState::new(
        config.data_dir.clone(),
        port,
        secret,
        started_at,
        Arc::clone(&core),
        Some(storage.writer().clone()),
        config.test_hooks,
    ));

    // Receipt startup reconciliation (phase B2): an open collect left by a crash becomes
    // `interrupted` before any client can list it, so a crash never looks like a clean draft.
    state.receipts.reconcile().await;

    // Phase B3 reconciliation: a persisted `queued|running` job and an active workflow run cannot
    // survive the process, so they become `interrupted` before the listener announces `ready`.
    // The job rows commit Tier-0 through the runner consumer, so a client that connects after the
    // bind can never observe the previous process's `running` row. The same pass reconciles a stage
    // left mid-apply (`apply-journal.json`): every target is verified against its pre/post hash and
    // the transaction is completed forward or restored, before any stage/diff/apply route can see a
    // mixed root (`docs/gaps-apply-recovery.md`).
    state.b3.reconcile().await;
    // Remove crash-left apply temporaries from registered roots. Bounded and pattern-specific.
    if let Ok(workspaces) = state.core.list_workspaces() {
        for workspace in workspaces {
            let root = workspace.root.path().as_str().to_string();
            let removed = tokio::task::spawn_blocking(move || {
                codedon_core::stage::sweep_apply_temps(std::path::Path::new(&root))
            })
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or(0);
            if removed > 0 {
                tracing::warn!(removed, "b3.apply_temp_swept");
            }
        }
    }
    // B3 maintenance before `ready`: bounded retention of settled job rows + their logs, orphan log
    // files, and orphan stage trees/rows. The stage grace is zero because no create can be in
    // flight before the listener serves; the idle sweep below uses the real grace window.
    state.b3.reap(Duration::ZERO).await;

    // Supervised background tasks: the shutdown-signal watcher and the write-behind coalescing
    // tick. The tracker is the drain barrier, and `TaskTracker` (tokio-util's `rt` feature) is the
    // research's open item #1 — discharged by compiling and draining it here.
    let tracker = TaskTracker::new();
    {
        let state = Arc::clone(&state);
        tracker.spawn(async move { watch_shutdown_signals(state).await });
    }
    {
        let state = Arc::clone(&state);
        let writer = storage.writer().clone();
        tracker.spawn(async move { drain_coalesced_writes(state, writer).await });
    }
    {
        let state = Arc::clone(&state);
        tracker.spawn(async move { reap_idle(state).await });
    }

    state.set_engine_state(EngineState::Ready);
    info!(
        port,
        record = %record_path,
        token_path = %token_path,
        database = %storage.db_path(),
        db_user_version,
        sqlite = codedon_storage::sqlite_version(),
        previous_shutdown_clean = storage.previous_shutdown_clean(),
        drafts_recovered = storage.recovery().drafts.len(),
        test_hooks = config.test_hooks,
        "engine_listening"
    );

    let router = build_router(Arc::clone(&state), &config);
    let server = axum::serve(listener, router)
        .with_graceful_shutdown(state.cancel.clone().cancelled_owned());
    // The deadline bounds the **graceful drain**, not the serving lifetime: wrapping the whole
    // server future in a 3 s timeout (the original shape of this code) shut every engine down
    // after three seconds even with no shutdown requested. The server is polled by `select!`
    // while it runs; once the root token is cancelled the graceful phase begins and only that
    // phase is bounded.
    let mut server = std::pin::pin!(server.into_future());
    let ended = tokio::select! {
        result = &mut server => Some(result),
        () = state.cancel.cancelled() => None,
    };
    let forced = match ended {
        Some(Ok(())) | Some(Err(_)) => false,
        None => match tokio::time::timeout(config.shutdown_deadline, &mut server).await {
            Ok(Ok(())) => false,
            Ok(Err(_)) => false,
            Err(_elapsed) => true,
        },
    };

    state.cancel.cancel();
    if forced {
        warn!(
            deadline_ms = config.shutdown_deadline.as_millis(),
            "engine_shutdown_forced"
        );
        state.request_shutdown(crate::http::ShutdownReason::Forced);
    } else {
        info!("engine_shutdown_graceful");
    }

    tracker.close();
    if tokio::time::timeout(DRAIN_DEADLINE, tracker.wait())
        .await
        .is_err()
    {
        warn!("engine_drain_timeout");
    }

    // Phase B3: settle every live job and workflow run before the storage flush, so the durable
    // rows say `cancelled`, never a stale `running` that the next start would have to interrupt.
    state.b3.shutdown().await;
    state.b5.shutdown();

    // Phase B4: end every debug session (adapter tree-killed, terminal sessions the adapter created
    // are left to the terminal UX) before core stops, so no adapter or debuggee outlives the engine.
    state.dap.shutdown().await;

    // Core stops before storage: every SSE stream has already ended (the root token was cancelled
    // before the server future was awaited), and the watcher's threads/debouncer are joined so
    // nothing tries to touch the data directory while the database closes.
    core.shutdown();

    // 10. Storage shutdown: flush → checkpoint(TRUNCATE) + optimize → clean-shutdown marker →
    //     close the writer thread. A failed flush leaves the marker unwritten, so the next start
    //     honestly runs the unclean-shutdown integrity check.
    let storage_report = storage.shutdown().await;
    if !storage_report.is_clean() {
        warn!(
            flushed = storage_report.flushed,
            marker = storage_report.clean_marker_written,
            warnings = ?storage_report.warnings,
            "engine_storage_shutdown_unclean"
        );
    } else {
        debug!("engine_storage_shutdown_clean");
    }
    drop(storage);

    // Clean-up. The record and token disappear before the log says goodbye; the lock is released
    // last (research §4.4 step 6).
    if let Err(record_error) = EngineRecord::remove(&record_path) {
        warn!(error = %record_error, "engine_record_remove_failed");
    }
    if let Err(token_error) = token::remove_token(&token_path) {
        warn!(error = %token_error, "engine_token_remove_failed");
    }
    info!(
        reason = state
            .shutdown_reason()
            .map_or("<unknown>", crate::http::ShutdownReason::as_str),
        uptime_ms = state.uptime_ms(),
        "engine_stopped"
    );

    // Flush logs, then release the lock — in that order and last.
    drop(log_guard);
    drop(lock);
    Ok(ExitCode::Ok)
}

/// Drain the write-behind coalescing windows on a fixed tick.
///
/// The *windows* (state 250 ms, documents 500 ms) are the storage crate's policy; this task only
/// calls `flush_due` at the tick granularity. A flush error is logged and the tick continues: the
/// writer marks storage degraded and `/v1/health` (from step 5) will surface it.
async fn drain_coalesced_writes(state: Arc<AppState>, writer: codedon_storage::WriteHandle) {
    let mut ticker = tokio::time::interval(COALESCE_TICK);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            () = state.cancel.cancelled() => break,
            _ = ticker.tick() => {
                match writer.flush_due().await {
                    Ok(0) => {}
                    Ok(rows) => debug!(rows, "storage.coalesced_flush"),
                    Err(error) => warn!(
                        code = error.code(),
                        error = %error,
                        "storage.coalesced_flush_failed"
                    ),
                }
            }
        }
    }
}

/// How often the idle retention/reaping sweep runs.
pub const REAP_INTERVAL: Duration = Duration::from_secs(10 * 60);

/// The idle retention/reaping tick (bounded work per tick; the startup pass already ran).
///
/// The stage grace window is the real one here: a stage create can be running concurrently with
/// this sweep, and its directory must never be mistaken for an orphan.
async fn reap_idle(state: Arc<AppState>) {
    let mut ticker =
        tokio::time::interval_at(tokio::time::Instant::now() + REAP_INTERVAL, REAP_INTERVAL);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            () = state.cancel.cancelled() => break,
            _ = ticker.tick() => {
                state.b3.reap(codedon_core::stage::STAGE_REAP_GRACE).await;
            }
        }
    }
}

/// Wait for `Ctrl-C` / `SIGTERM` / another shutdown cause, then request shutdown.
async fn watch_shutdown_signals(state: Arc<AppState>) {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};

        let mut terminate = match signal(SignalKind::terminate()) {
            Ok(stream) => stream,
            Err(signal_error) => {
                warn!(error = %signal_error, "engine_signal_register_failed");
                return;
            }
        };
        tokio::select! {
            result = tokio::signal::ctrl_c() => {
                match result {
                    Ok(()) => {
                        info!(signal = "sigint", "engine_shutdown_signal");
                        state.request_shutdown(crate::http::ShutdownReason::CtrlC);
                    }
                    Err(signal_error) => warn!(error = %signal_error, "engine_signal_failed"),
                }
            }
            _ = terminate.recv() => {
                info!(signal = "sigterm", "engine_shutdown_signal");
                state.request_shutdown(crate::http::ShutdownReason::Terminate);
            }
            // Another cause (POST /v1/shutdown) already asked; this task must end so the drain
            // barrier does not wait for a signal that will never arrive.
            () = state.cancel.cancelled() => {}
        }
    }
    #[cfg(not(unix))]
    {
        tokio::select! {
            result = tokio::signal::ctrl_c() => {
                match result {
                    Ok(()) => {
                        info!(signal = "ctrl_c", "engine_shutdown_signal");
                        state.request_shutdown(crate::http::ShutdownReason::CtrlC);
                    }
                    Err(signal_error) => warn!(error = %signal_error, "engine_signal_failed"),
                }
            }
            () = state.cancel.cancelled() => {}
        }
    }
}

/// The current instant as a wire timestamp (millisecond precision, UTC).
fn now_timestamp() -> Result<Timestamp, StartupError> {
    let elapsed =
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| StartupError::Clock {
                source: TimestampError::OutOfRange,
            })?;
    let millis = i64::try_from(elapsed.as_millis()).map_err(|_| StartupError::Clock {
        source: TimestampError::OutOfRange,
    })?;
    Timestamp::from_unix_millis(millis).map_err(|source| StartupError::Clock { source })
}

/// Log every panic with a backtrace, then let the default hook print it.
///
/// A panicking *handler* is caught by `CatchPanicLayer` into a 500 envelope; this hook is for panics
/// anywhere else (a background task, the storage writer thread) where the log is the only record.
fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic_info| {
        let backtrace = std::backtrace::Backtrace::force_capture();
        error!(
            panic = %panic_info,
            backtrace = %backtrace,
            "engine.panicked"
        );
        previous(panic_info);
    }));
}

#[cfg(test)]
mod tests {
    use super::now_timestamp;

    #[test]
    fn the_clock_is_representable() {
        let timestamp = now_timestamp().expect("clock");
        // Sanity: after 2020 and before 2100, in Unix milliseconds.
        assert!(timestamp.as_unix_millis() > 1_577_836_800_000);
        assert!(timestamp.as_unix_millis() < 4_102_444_800_000);
    }
}
