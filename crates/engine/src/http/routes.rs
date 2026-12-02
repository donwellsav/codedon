//! The handlers: `GET /v1/health`, `POST /v1/shutdown`, and the test-only hooks.
//!
//! The production surface at step 3 is deliberately tiny — health and shutdown — because the
//! workspace/file/event routes need storage (step 4) and the workspace registry and event ring
//! (step 5). Mounting them now as stubs would be a lie about what the engine can do, and the
//! contract's route table is already the record of what will exist.
//!
//! The `_test` routes exist only when `CODEDON_TEST_HOOKS=1` ([`crate::config::TEST_HOOKS_ENV`]).
//! They are the step-3 gate's instrument:
//!
//! | route | purpose |
//! | --- | --- |
//! | `POST /v1/_test/effect` | writes a marker file **after** every guard; its absence proves a refusal ran first |
//! | `GET /v1/_test/hold` | a long request that ends only when the root token is cancelled; proves shutdown-cancels-before-drain |
//! | `GET /v1/_test/panic` | panics on purpose; proves `CatchPanicLayer` + `panic = "unwind"` keep the engine alive |

use std::process;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use codedon_api::{EngineInfo, HealthResponse, ShutdownResponse};

use crate::http::error;
use crate::http::{AppState, ShutdownReason};

/// `GET /v1/health` — the route table path.
pub const HEALTH_PATH: &str = "/v1/health";
/// `POST /v1/shutdown`.
pub const SHUTDOWN_PATH: &str = "/v1/shutdown";
/// Test-only: the side-effect marker route.
pub const TEST_EFFECT_PATH: &str = "/v1/_test/effect";
/// Test-only: the long-request route.
pub const TEST_HOLD_PATH: &str = "/v1/_test/hold";
/// Test-only: the panic route.
pub const TEST_PANIC_PATH: &str = "/v1/_test/panic";

/// The marker file name the effect route writes into the data directory.
pub const TEST_EFFECT_MARKER: &str = "test-effect.marker";

/// How long the hold route would wait if it were never cancelled (its cancellation is the point).
const HOLD_SECONDS: u64 = 30;

/// `GET /v1/health` — lifecycle state, contract identity, process facts.
///
/// Unauthenticated by design (architecture §2.3) but still Host-guarded. It reveals only what the
/// handshake needs: no token state, no pid beyond the process itself, no useful path beyond the data
/// directory that `doctor` already prints.
pub async fn health(State(state): State<Arc<AppState>>) -> Response {
    let engine = EngineInfo {
        version: crate::engine_version().to_string(),
        pid: Some(process::id()),
        started_at: state.started_at,
        uptime_ms: state.uptime_ms(),
    };
    let mut body =
        HealthResponse::new(state.engine_state(), engine).with_data_dir(state.data_dir.clone());
    // Phase B3 counters: the live runner's admission state, not a database count.
    let stats = state.b3.jobs.stats();
    body = body.with_jobs(codedon_api::JobHealth {
        running: u64::try_from(stats.running).unwrap_or(0),
        queued: u64::try_from(stats.queued).unwrap_or(0),
        running_checks: u64::try_from(stats.running_checks).unwrap_or(0),
    });
    match state.core.stats() {
        Ok(stats) => {
            let degraded = stats
                .watcher
                .roots
                .iter()
                .any(|root| !matches!(root.status, codedon_core::WatcherStatus::Active));
            body = body.with_core(codedon_api::CoreHealth {
                registered_workspaces: stats.registered_workspaces as u64,
                open_workspaces: stats.open_workspaces as u64,
                ring_entries: stats.ring.retained_entries as u64,
                ring_bytes: stats.ring.retained_bytes as u64,
                subscribers: stats.ring.subscribers as u64,
                watcher_roots: stats.watcher.roots.len() as u64,
                watcher_degraded: degraded,
            });
        }
        Err(core_error) => {
            tracing::warn!(code = core_error.code(), error = %core_error, "health.core_stats_failed");
        }
    }
    error::json_response(StatusCode::OK, &body)
}

/// `POST /v1/shutdown` — accept an authenticated stop request.
///
/// The response is produced before the engine finishes draining: the connection is an in-flight
/// request when axum's graceful shutdown starts, so this `202` is always written. There is no pid
/// signalling anywhere in this path (research §7.1 / architecture E6).
pub async fn shutdown(State(state): State<Arc<AppState>>) -> Response {
    let reason = state.shutdown_reason();
    tracing::info!(
        security = "shutdown_requested",
        previous_reason = reason.map_or("<none>", ShutdownReason::as_str),
        "engine.shutdown_requested"
    );
    state.request_shutdown(ShutdownReason::Api);
    error::json_response(StatusCode::ACCEPTED, &ShutdownResponse::accepted())
}

/// Test-only: write the marker file. Reaching this handler means every guard passed.
pub async fn test_effect(State(state): State<Arc<AppState>>, body: Bytes) -> Response {
    let marker_path = match state.data_dir.join_component(TEST_EFFECT_MARKER) {
        Ok(path) => path,
        Err(error) => {
            return error::error_response(
                codedon_api::ErrorCode::Internal,
                format!("cannot build the test marker path: {error}"),
            );
        }
    };
    match tokio::fs::write(marker_path.to_string(), &body).await {
        Ok(()) => error::json_response(
            StatusCode::OK,
            &serde_json::json!({"ok": true, "bytes": body.len()}),
        ),
        Err(write_error) => error::error_response(
            codedon_api::ErrorCode::Internal,
            format!("cannot write the test marker: {write_error}"),
        ),
    }
}

/// Test-only: a request that never finishes on its own, cancelled by the root token.
pub async fn test_hold(State(state): State<Arc<AppState>>) -> Response {
    let cancelled = tokio::select! {
        () = state.cancel.cancelled() => true,
        () = tokio::time::sleep(Duration::from_secs(HOLD_SECONDS)) => false,
    };
    error::json_response(
        StatusCode::OK,
        &serde_json::json!({"ok": true, "cancelled": cancelled}),
    )
}

/// Test-only: panic on purpose. `CatchPanicLayer` must answer with the 500 envelope and the process
/// must survive.
pub async fn test_panic() -> Response {
    panic!("codedond test hook panic (intentional)");
}

#[cfg(test)]
mod tests {
    use super::{HEALTH_PATH, SHUTDOWN_PATH, TEST_EFFECT_PATH};
    use codedon_api::{ROUTES, Route};

    #[test]
    fn the_production_routes_are_in_the_contract_table() {
        let table: Vec<&Route> = ROUTES
            .iter()
            .filter(|route| route.path == HEALTH_PATH || route.path == SHUTDOWN_PATH)
            .collect();
        assert_eq!(
            table.len(),
            2,
            "health and shutdown must both be contract routes"
        );
        assert_eq!(table[0].repr(), "GET /v1/health");
        assert_eq!(table[1].repr(), "POST /v1/shutdown");
    }

    #[test]
    fn the_test_routes_are_not_in_the_contract() {
        assert!(!TEST_EFFECT_PATH.is_empty());
        assert!(
            !ROUTES
                .iter()
                .any(|route| route.path.starts_with("/v1/_test")),
            "test-only routes must never be part of the wire contract"
        );
    }
}
