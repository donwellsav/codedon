//! The `codedond serve` lifecycle: lock → log → token → bind → record → serve → drain → clean up.
//!
//! # The order is the correctness
//!
//! ```text
//! 1. create the data directory
//! 2. take engine.lock                       (another engine: exit 20, nothing else touched)
//! 3. open the log file                      (only the lock owner writes the log)
//! 4. generate + write the token (0600)      (a new token every run)
//! 5. bind 127.0.0.1:0                        (ephemeral port)
//! 6. write engine.json atomically           (after bind, before accept)
//! 7. serve, state = ready
//! 8. shutdown: cancel the root token (SIGINT/SIGTERM/POST /v1/shutdown), stop accepting,
//!    wait for in-flight requests with a 3 s deadline, then abort what is left
//! 9. remove engine.json and the token file, flush the log, release the lock **last**
//! ```
//!
//! Cancelling the root token *before* awaiting the server future is what prevents the classic hang
//! (research §4.4): a long-lived stream ends because it selects on the token, so axum's graceful
//! shutdown only waits for responses that are actually being written. The 3 s deadline is the
//! backstop for a connection that cannot be drained at all (a half-open socket with no request);
//! when it fires the engine logs `engine_shutdown_forced` and exits `0` anyway — availability of the
//! next start matters more than a dead client's socket.
//!
//! Step 3 has no SSE and no database, so "announce" and "flush SQLite" from the research sequence
//! are not needed yet; the shape (cancel → drain with deadline → remove record → release lock last)
//! is what steps 4 and 5 extend.

use std::future::IntoFuture;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use codedon_api::EngineState;
use codedon_model::{Timestamp, TimestampError};
use tokio::net::TcpListener;
use tokio_util::task::TaskTracker;
use tracing::{error, info, warn};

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
    data_dir::ensure(&config.data_dir)?;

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

    let started_at = now_timestamp()?;
    let secret = SecretToken::generate().map_err(StartupError::Token)?;
    let token_path = token::token_path(&config.data_dir)?;
    token::write_token(&token_path, &secret)?;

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

    let record = EngineRecord::new(port, &token_path, started_at);
    let record_path = EngineRecord::path(&config.data_dir)?;
    record.write_atomic(&record_path)?;

    let state = Arc::new(AppState::new(
        config.data_dir.clone(),
        port,
        secret,
        started_at,
        config.test_hooks,
    ));

    // Supervised background tasks: one `CancellationToken`-aware signal watcher. The tracker is the
    // drain barrier, and `TaskTracker` (tokio-util's `rt` feature) is the research's open item #1 —
    // discharged by compiling and draining it here.
    let tracker = TaskTracker::new();
    {
        let state = Arc::clone(&state);
        tracker.spawn(async move { watch_shutdown_signals(state).await });
    }

    state.set_engine_state(EngineState::Ready);
    info!(
        port,
        record = %record_path,
        token_path = %token_path,
        test_hooks = config.test_hooks,
        "engine_listening"
    );

    let router = build_router(Arc::clone(&state), &config);
    let server = axum::serve(listener, router)
        .with_graceful_shutdown(state.cancel.clone().cancelled_owned());
    let served = tokio::time::timeout(config.shutdown_deadline, server.into_future()).await;

    state.cancel.cancel();
    match served {
        Ok(Ok(())) => {
            info!("engine_shutdown_graceful");
        }
        Ok(Err(server_error)) => {
            warn!(error = %server_error, "engine_server_error");
        }
        Err(_elapsed) => {
            warn!(
                deadline_ms = config.shutdown_deadline.as_millis(),
                "engine_shutdown_forced"
            );
            state.request_shutdown(crate::http::ShutdownReason::Forced);
        }
    }

    tracker.close();
    if tokio::time::timeout(DRAIN_DEADLINE, tracker.wait())
        .await
        .is_err()
    {
        warn!("engine_drain_timeout");
    }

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
/// anywhere else (a background task, the writer thread in step 4) where the log is the only record.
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
