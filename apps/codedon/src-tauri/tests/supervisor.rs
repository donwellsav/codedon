#![cfg(feature = "fake-engine")]

//! The engine supervisor's integration gate (step-6 gate G6-1/G6-2/G6-9/G6-11).
//!
//! These tests spawn a real child process — the `codedon-fake-engine` test double, which writes the
//! real `engine.json`/`engine.token` discovery files and speaks the real `/v1/health` JSON) — and
//! drive the **production** supervisor against it. They prove:
//!
//! - spawn → read record/token → `ready`, with `Source::Spawned`;
//! - attach to an engine the shell did not start (`Source::Attached`) and stop it with
//!   `POST /v1/shutdown` (never a pid signal);
//! - kill the engine mid-run → `restarting` (with the documented backoff) → `ready` again, with a new
//!   pid and the window-independent state machine intact;
//! - a contract mismatch is fatal on the first failure (no retry loop);
//! - five failures inside the window end in `failed` with diagnostics;
//! - a restart is deferred while an activity lease is held, then runs when the lease is released;
//! - the token never appears in any status/diagnostics JSON.
//!
//! The real `codedond` binary is exercised by the launch smoke (`scripts/smoke.mjs` +
//! `docs/scaffold-step6-evidence.md`), where the app is a real window with a real engine.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use codedon_shell::engine::{
    ActivityGate, BackoffPolicy, ConnectionState, EngineSource, EngineStatus, SupervisorConfig,
    SupervisorHandle,
};

const READY_TIMEOUT: Duration = Duration::from_secs(15);

fn fake_engine_program() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_codedon-fake-engine"))
}

fn test_config(data_dir: &Path) -> SupervisorConfig {
    let mut config = SupervisorConfig::new(data_dir);
    config.program = Some(fake_engine_program());
    // Short probes so a crash is noticed quickly, but a visible restart window: the first backoff step
    // is long enough that `restarting` is observable (the gate requires the transition, not just the
    // end state).
    config.probe_interval = Duration::from_millis(50);
    config.start_timeout = Duration::from_secs(10);
    config.backoff = BackoffPolicy::new(vec![
        Duration::from_millis(300),
        Duration::from_millis(600),
        Duration::from_millis(900),
    ]);
    config.failure_window = Duration::from_secs(30);
    config.failure_threshold = 3;
    config
}

async fn wait_for_state(
    handle: &SupervisorHandle,
    predicate: impl Fn(&EngineStatus) -> bool,
    timeout: Duration,
) -> EngineStatus {
    let deadline = Instant::now() + timeout;
    loop {
        let status = handle.status();
        if predicate(&status) {
            return status;
        }
        if Instant::now() >= deadline {
            panic!("timed out waiting for status; last = {status:?}");
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

fn record_pid(data_dir: &Path) -> u32 {
    let record = codedon_shell::engine::record::read(data_dir).expect("record");
    record.pid
}

#[cfg(target_os = "windows")]
fn kill_process(pid: u32) {
    let status = std::process::Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/F"])
        .status()
        .expect("taskkill");
    assert!(status.success(), "taskkill failed for pid {pid}");
}

#[cfg(not(target_os = "windows"))]
fn kill_process(pid: u32) {
    let status = std::process::Command::new("kill")
        .args(["-9", &pid.to_string()])
        .status()
        .expect("kill");
    assert!(status.success(), "kill failed for pid {pid}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn spawns_the_engine_reads_the_record_and_becomes_ready() {
    let temp = tempfile::tempdir().expect("tempdir");
    let handle = SupervisorHandle::start(test_config(temp.path())).expect("start");
    let status = wait_for_state(&handle, |status| status.is_ready(), READY_TIMEOUT).await;

    assert_eq!(status.state, ConnectionState::Ready);
    assert_eq!(status.source, Some(EngineSource::Spawned));
    let health = status.health.as_ref().expect("health");
    assert_eq!(health.engine_version, "fake-0.1.0");
    assert_eq!(health.contract_version, "v1");
    assert!(
        temp.path().join("engine.json").is_file(),
        "the record exists"
    );
    assert!(
        temp.path().join("engine.token").is_file(),
        "the token exists"
    );
    assert!(
        status
            .diagnostics
            .as_ref()
            .and_then(|diagnostics| diagnostics.engine_binary.as_ref())
            .is_some(),
        "the diagnostics name the binary the shell spawned"
    );

    handle.shutdown().await;
    // The supervisor task has finished: a further restart cannot even be queued.
    let after_shutdown = handle.restart().await.expect_err("the supervisor is gone");
    assert_eq!(after_shutdown.code(), "engine_not_supervised");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn attaches_to_an_engine_it_did_not_start_and_stops_it_over_http() {
    let temp = tempfile::tempdir().expect("tempdir");
    // Start the double the way a CLI or a previous window would.
    let mut child = tokio::process::Command::new(fake_engine_program())
        .env("FAKE_ENGINE_DATA_DIR", temp.path())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("spawn fake engine");
    let record_path = temp.path().join("engine.json");
    let deadline = Instant::now() + Duration::from_secs(10);
    while !record_path.is_file() {
        assert!(
            Instant::now() < deadline,
            "the fake engine never wrote a record"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let handle = SupervisorHandle::start(test_config(temp.path())).expect("start");
    let status = wait_for_state(&handle, |status| status.is_ready(), READY_TIMEOUT).await;
    assert_eq!(
        status.source,
        Some(EngineSource::Attached),
        "an engine that already answered must be attached to, not spawned beside"
    );

    handle.shutdown().await;
    // The attached engine is stopped with POST /v1/shutdown (the double exits 0), never a pid signal.
    let waited = tokio::time::timeout(Duration::from_secs(10), child.wait()).await;
    assert!(
        waited.is_ok(),
        "the attached engine did not exit after shutdown"
    );
    let _ = child.kill().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn kills_the_engine_and_recovers_through_restarting() {
    let temp = tempfile::tempdir().expect("tempdir");
    let handle = SupervisorHandle::start(test_config(temp.path())).expect("start");
    let ready = wait_for_state(&handle, |status| status.is_ready(), READY_TIMEOUT).await;
    let first_pid = record_pid(temp.path());
    assert_eq!(
        ready.health.as_ref().map(|health| health.pid),
        Some(first_pid)
    );

    // Sample the state machine from before the kill so the `ready → restarting → ready` transition is
    // observed, not just its end state (a fast restart could otherwise hide the middle step).
    let history = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let sampler_handle = handle.subscribe();
    let sampler_history = history.clone();
    let sampler = tokio::spawn(async move {
        let receiver = sampler_handle;
        for _ in 0..4000 {
            let status = receiver.borrow().clone();
            if let Ok(mut history) = sampler_history.lock() {
                let entry = (
                    status.state.as_str().to_string(),
                    status.health.as_ref().map(|h| h.pid),
                );
                if history.last() != Some(&entry) {
                    history.push(entry);
                }
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    });

    kill_process(first_pid);

    let ready_again = wait_for_state(
        &handle,
        |status| {
            status.is_ready() && status.health.as_ref().map(|health| health.pid) != Some(first_pid)
        },
        READY_TIMEOUT,
    )
    .await;
    sampler.abort();
    let observed = history.lock().expect("history").clone();
    assert!(
        observed.iter().any(|(state, _)| state == "restarting"),
        "the ready -> restarting -> ready transition was not observed: {observed:?}"
    );

    let second_pid = record_pid(temp.path());
    assert_ne!(
        first_pid, second_pid,
        "a new engine process must have been spawned"
    );
    assert_eq!(
        ready_again.health.as_ref().map(|health| health.pid),
        Some(second_pid)
    );

    handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_contract_mismatch_is_fatal_without_retries() {
    let temp = tempfile::tempdir().expect("tempdir");
    let mut config = test_config(temp.path());
    config.engine_env = vec![("FAKE_ENGINE_CONTRACT".to_string(), "v2".to_string())];
    let handle = SupervisorHandle::start(config).expect("start");

    let failed = wait_for_state(
        &handle,
        |status| status.state == ConnectionState::Failed,
        READY_TIMEOUT,
    )
    .await;
    let error = failed.last_error.as_ref().expect("the failure is reported");
    assert_eq!(error.code, "engine_contract_mismatch");
    assert!(!error.retryable, "a contract mismatch is not retryable");

    // No retry loop: the state stays failed.
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(handle.status().state, ConnectionState::Failed);

    handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn three_failures_end_in_failed_with_diagnostics() {
    let temp = tempfile::tempdir().expect("tempdir");
    let mut config = test_config(temp.path());
    // A binary that cannot be found fails every attempt without ever answering.
    config.program = Some(temp.path().join("no-such-codedond"));
    let handle = SupervisorHandle::start(config).expect("start");

    let failed = wait_for_state(
        &handle,
        |status| status.state == ConnectionState::Failed,
        READY_TIMEOUT,
    )
    .await;
    let diagnostics = failed.diagnostics.as_ref().expect("diagnostics");
    assert_eq!(
        diagnostics.failures, 3,
        "the failure window counts every attempt"
    );
    assert!(
        diagnostics
            .data_dir
            .contains(&temp.path().to_string_lossy().to_string())
    );
    assert!(failed.last_error.is_some());

    handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn restart_is_deferred_while_an_activity_lease_is_held() {
    let temp = tempfile::tempdir().expect("tempdir");
    let gate = ActivityGate::new();
    let handle =
        SupervisorHandle::start_with(test_config(temp.path()), gate.clone()).expect("start");
    let first = wait_for_state(&handle, |status| status.is_ready(), READY_TIMEOUT).await;
    let first_pid = first.health.as_ref().map(|health| health.pid);

    let lease = handle.lease();
    let refused = handle
        .restart()
        .await
        .expect_err("restart must be deferred");
    assert_eq!(refused.code(), "restart_deferred");
    assert!(refused.is_retryable());
    assert!(
        handle.status().is_ready(),
        "nothing restarted while work is active"
    );

    drop(lease);
    handle
        .restart()
        .await
        .expect("restart after the lease is released");
    // Wait for a *new* engine: the restart is asynchronous, so "still ready with the old pid" is not
    // success.
    let ready = wait_for_state(
        &handle,
        |status| status.is_ready() && status.health.as_ref().map(|health| health.pid) != first_pid,
        READY_TIMEOUT,
    )
    .await;
    let second_pid = ready.health.as_ref().map(|health| health.pid);
    assert_ne!(first_pid, second_pid, "the engine was actually restarted");

    handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_token_never_appears_in_the_status_payload() {
    let temp = tempfile::tempdir().expect("tempdir");
    let handle = SupervisorHandle::start(test_config(temp.path())).expect("start");
    let status = wait_for_state(&handle, |status| status.is_ready(), READY_TIMEOUT).await;

    let token = std::fs::read_to_string(temp.path().join("engine.token")).expect("token file");
    let token = token.trim().to_string();
    assert_eq!(
        token.len(),
        64,
        "the test double writes the engine's token shape"
    );

    let json = serde_json::to_string(&status).expect("status json");
    assert!(
        !json.contains(&token),
        "the engine token leaked into the status payload"
    );
    // The diagnostics may name the *path* of the record, never the token file's contents.
    assert!(
        !json.contains("engine.token"),
        "the token file path leaked into the status"
    );

    handle.shutdown().await;
}
