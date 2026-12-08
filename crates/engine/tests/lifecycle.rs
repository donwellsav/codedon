//! The scaffold step-3 gate: the real `codedond` binary over a real loopback socket.
//!
//! Each test owns a temporary data directory and spawns the compiled binary. Nothing is mocked, so
//! the assertions are about the artefacts the Tauri shell and the CLI will actually see: the
//! discovery record, the HTTP status codes, the exit codes and the files on disk.
//!
//! Gate coverage (architecture §14 step 3 and research E12):
//!
//! | test | proves |
//! | --- | --- |
//! | `engine_publishes_record_health_and_bounded_logs` | `engine.json` fields, token file shape/mode, health 200, log file |
//! | `a_second_engine_on_the_same_data_dir_exits_20` | single instance, exit 20, owner named |
//! | `a_bad_token_is_401_before_any_side_effect` | token guard ordering |
//! | `a_foreign_origin_is_403_before_any_side_effect` | CSRF guard ordering (Origin and Sec-Fetch-Site) |
//! | `a_foreign_host_is_403_before_any_side_effect` | Host allow-list (DNS rebinding) |
//! | `a_wrong_or_missing_contract_is_426_before_any_side_effect` | contract handshake |
//! | `an_authorized_request_reaches_the_handler` | the ordering tests are meaningful (200 + marker) |
//! | `shutdown_is_authenticated_and_cleans_up` | POST /v1/shutdown, exit 0, record/token removed |
//! | `shutdown_cancels_an_open_long_request` | cancel-before-drain (research §4.4) |
//! | `half_open_sockets_do_not_prevent_shutdown` | the 3 s forced-shutdown deadline |
//! | `a_handler_panic_is_a_500_and_the_engine_survives` | CatchPanicLayer + panic=unwind |
//! | `an_oversized_body_is_refused` | 16 MiB body cap |
//! | `a_trickled_body_is_refused_at_the_deadline` | total request deadline |
//! | `the_token_is_in_no_file_but_the_token_file` | no token in logs/records (risk Q9) |
//! | `status_and_stop_report_honest_exit_codes` | 0/3/4 mapping, contract mismatch |
//! | `doctor_prints_paths_lock_and_contract` | doctor output |
//! | `a_stale_record_is_not_reported_as_running` | no pid signalling: liveness is HTTP |
//! | `exactly_one_of_three_racing_engines_wins` | kernel lock under a real race |
//! | `codedon_data_dir_env_var_is_honoured` | CODEDON_DATA_DIR |

mod support;

use std::io::{Read, Write};
use std::process::Command;
use std::time::Duration;

use codedon_api::{ApiErrorBody, CONTRACT_VERSION, EngineState, ErrorCode, HealthResponse};
use codedond::client::{HttpRequest, send};
use codedond::record::EngineRecord;
use codedond::token::permissions;
use support::{
    EngineProcess, TestDataDir, authenticated, exit_code, health_ok, marker_exists, open_socket,
    request, run_cli, run_cli_env,
};

fn json(body: &[u8]) -> serde_json::Value {
    serde_json::from_slice(body).expect("response is JSON")
}

fn api_error(body: &[u8]) -> ApiErrorBody {
    serde_json::from_slice(body).expect("response is the error envelope")
}

fn new_dir() -> TestDataDir {
    TestDataDir::new()
}

// ── discovery, token, log ──────────────────────────────────────────────────────────────────

#[test]
fn engine_publishes_record_health_and_bounded_logs() {
    let mut engine = EngineProcess::start(new_dir());
    let record = engine.record();
    let child_pid = engine.pid();

    assert_eq!(record.pid, child_pid);
    assert_eq!(record.pid, engine.child.id());
    assert_ne!(record.port, 0);
    assert_eq!(record.contract_version, CONTRACT_VERSION);
    assert_eq!(record.version, env!("CARGO_PKG_VERSION"));
    assert!(record.started_at.as_unix_millis() > 0);
    // Scaffold step 4: the discovery record carries the migrated schema version.
    assert_eq!(
        record.schema.db_user_version,
        u32::try_from(codedon_storage::latest_version()).expect("version fits u32")
    );
    assert_eq!(record.token_path().expect("token path").as_str(), {
        let path = codedon_model::AbsolutePath::parse_host(
            &engine.data_dir.token_path().to_string_lossy(),
        )
        .expect("absolute");
        path.as_str().to_string()
    });

    // The token file: 32 random bytes hex, owner-only (Unix) / per-user ACL (Windows).
    let token = engine.token();
    let token_hex = token.to_hex();
    assert_eq!(token_hex.len(), 64);
    assert!(engine.data_dir.token_path().exists());
    let token_path = record.token_path().expect("token path");
    assert!(
        permissions(&token_path)
            .expect("permissions")
            .is_owner_only()
    );

    // The record is 0600 on Unix too (it points at the token file).
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(engine.data_dir.record_path())
            .expect("record metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "engine.json must be owner-only");
    }

    // Health is unauthenticated and carries the contract identity + process facts.
    let response = request(record.port, &HttpRequest::get("/v1/health"));
    assert_eq!(response.status, 200);
    let health: HealthResponse = response.json().expect("health json");
    assert!(health.ok);
    assert_eq!(health.state, EngineState::Ready);
    assert_eq!(health.contract.version, CONTRACT_VERSION);
    assert_eq!(
        health.contract.schema_revision,
        codedon_api::SCHEMA_REVISION
    );
    assert_eq!(health.engine.pid, Some(child_pid));
    assert_eq!(health.engine.version, env!("CARGO_PKG_VERSION"));
    assert!(health.engine.uptime_ms < 60_000);
    assert_eq!(
        health.data_dir.expect("data dir").as_str(),
        engine.data_dir.path.as_str()
    );

    // The log exists and is the bounded file.
    assert!(engine.data_dir.log_path().exists());

    engine.shutdown_if_running();
    let status = engine.wait_for_exit(Duration::from_secs(10));
    assert_eq!(status.code(), Some(0));
}

#[test]
fn a_second_engine_on_the_same_data_dir_exits_20() {
    let mut first = EngineProcess::start(new_dir());
    let output = Command::new(support::BIN)
        .arg("serve")
        .arg("--data-dir")
        .arg(first.data_dir.native())
        .env_remove("CODEDON_LOG")
        .env_remove("RUST_LOG")
        .output()
        .expect("run second engine");

    assert_eq!(
        exit_code(&output),
        20,
        "a second engine must exit 20; stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("already owns this data directory"),
        "the loser must name the owner (from engine.json): {stderr}"
    );
    assert!(
        stderr.contains(&first.pid().to_string()),
        "the loser must print the owner pid: {stderr}"
    );
    assert!(health_ok(first.port()), "the winner must keep serving");
    first.shutdown_if_running();
    let _ = first.wait_for_exit(Duration::from_secs(10));
}

// ── the guards refuse before any side effect ──────────────────────────────────────────────

#[test]
fn a_bad_token_is_401_before_any_side_effect() {
    let mut engine = EngineProcess::start(new_dir());
    let port = engine.port();
    let bad_token = HttpRequest::post("/v1/_test/effect")
        .with_header(
            "Authorization",
            "Bearer 0000000000000000000000000000000000000000000000000000000000000000",
        )
        .with_header("X-Codedon-Contract", CONTRACT_VERSION)
        .with_body(b"should-never-arrive");

    let response = request(port, &bad_token);
    assert_eq!(response.status, 401);
    assert_eq!(api_error(&response.body).code(), ErrorCode::Unauthorized);
    assert!(!marker_exists(&engine.data_dir), "the handler must not run");
    assert!(health_ok(port), "the refusal must not hurt the engine");

    // A missing header is the same refusal.
    let response = request(
        port,
        &HttpRequest::post("/v1/_test/effect")
            .with_header("X-Codedon-Contract", CONTRACT_VERSION)
            .with_body(b"nope"),
    );
    assert_eq!(response.status, 401);
    assert!(!marker_exists(&engine.data_dir));

    engine.shutdown_if_running();
    let _ = engine.wait_for_exit(Duration::from_secs(10));
}

#[test]
fn a_foreign_origin_is_403_before_any_side_effect() {
    let mut engine = EngineProcess::start(new_dir());
    let port = engine.port();
    let token = engine.token();

    let foreign_origin = authenticated(&token, HttpRequest::post("/v1/_test/effect"))
        .with_header("Origin", "https://evil.example")
        .with_body(b"should-never-arrive");
    let response = request(port, &foreign_origin);
    assert_eq!(
        response.status,
        403,
        "a foreign Origin must be refused; body: {}",
        response.text()
    );
    assert_eq!(api_error(&response.body).code(), ErrorCode::ForbiddenOrigin);
    assert!(!marker_exists(&engine.data_dir), "the handler must not run");

    // `Sec-Fetch-Site: cross-site` is rejected too (the other half of the CSRF scheme).
    let cross_site = authenticated(&token, HttpRequest::post("/v1/_test/effect"))
        .with_header("Sec-Fetch-Site", "cross-site")
        .with_body(b"should-never-arrive");
    let response = request(port, &cross_site);
    assert_eq!(response.status, 403);
    assert!(!marker_exists(&engine.data_dir));

    // An Origin that matches the effective host is the one allowed shape (a same-origin browser
    // request); it documents upstream's rule rather than forking the layer.
    let same_origin = authenticated(&token, HttpRequest::post("/v1/_test/effect"))
        .with_header("Origin", format!("http://127.0.0.1:{port}"))
        .with_body(b"same-origin");
    let response = request(port, &same_origin);
    assert_eq!(response.status, 200);

    engine.shutdown_if_running();
    let _ = engine.wait_for_exit(Duration::from_secs(10));
}

#[test]
fn a_foreign_host_is_403_before_any_side_effect() {
    let mut engine = EngineProcess::start(new_dir());
    let port = engine.port();
    let token = engine.token();

    for host in [
        format!("evil.example:{port}"),
        format!("127.0.0.1:{}", port.saturating_add(1)),
        "127.0.0.2:1".to_string(),
    ] {
        let foreign = authenticated(&token, HttpRequest::post("/v1/_test/effect"))
            .with_header("Host", &host)
            .with_body(b"should-never-arrive");
        let response = request(port, &foreign);
        assert_eq!(response.status, 403, "Host {host} must be refused");
        assert_eq!(api_error(&response.body).code(), ErrorCode::ForbiddenOrigin);
        assert!(!marker_exists(&engine.data_dir), "the handler must not run");
    }

    // Health is Host-guarded too: a rebinding page must not even read liveness.
    let response = request(
        port,
        &HttpRequest::get("/v1/health").with_header("Host", "evil.example"),
    );
    assert_eq!(response.status, 403);

    // The loopback aliases are allowed (localhost is accepted only with the bound port).
    for host in [
        format!("127.0.0.1:{port}"),
        format!("localhost:{port}"),
        format!("LOCALHOST:{port}"),
    ] {
        let allowed =
            authenticated(&token, HttpRequest::get("/v1/health")).with_header("Host", &host);
        assert_eq!(
            request(port, &allowed).status,
            200,
            "Host {host} must be allowed"
        );
    }

    engine.shutdown_if_running();
    let _ = engine.wait_for_exit(Duration::from_secs(10));
}

#[test]
fn a_wrong_or_missing_contract_is_426_before_any_side_effect() {
    let mut engine = EngineProcess::start(new_dir());
    let port = engine.port();
    let token = engine.token();

    let wrong = authenticated(&token, HttpRequest::post("/v1/_test/effect"))
        .with_header("X-Codedon-Contract", "v2")
        .with_body(b"should-never-arrive");
    let response = request(port, &wrong);
    assert_eq!(response.status, 426);
    assert_eq!(
        api_error(&response.body).code(),
        ErrorCode::ContractMismatch
    );
    assert!(!marker_exists(&engine.data_dir));

    let missing = HttpRequest::post("/v1/_test/effect")
        .with_header("Authorization", format!("Bearer {}", token.to_hex()))
        .with_body(b"should-never-arrive");
    let response = request(port, &missing);
    assert_eq!(
        response.status, 426,
        "an undeclared contract is refused too"
    );
    assert!(!marker_exists(&engine.data_dir));

    engine.shutdown_if_running();
    let _ = engine.wait_for_exit(Duration::from_secs(10));
}

#[test]
fn an_authorized_request_reaches_the_handler() {
    let mut engine = EngineProcess::start(new_dir());
    let port = engine.port();
    let token = engine.token();
    assert!(!marker_exists(&engine.data_dir));

    let response = request(
        port,
        &authenticated(&token, HttpRequest::post("/v1/_test/effect")).with_body(b"reached"),
    );
    assert_eq!(response.status, 200);
    assert_eq!(json(&response.body)["bytes"], 7);
    assert_eq!(
        std::fs::read(engine.data_dir.marker_path()).expect("marker"),
        b"reached"
    );
    assert!(health_ok(port));

    engine.shutdown_if_running();
    let _ = engine.wait_for_exit(Duration::from_secs(10));
}

// ── shutdown ──────────────────────────────────────────────────────────────────────────────

#[test]
fn shutdown_is_authenticated_and_cleans_up() {
    let mut engine = EngineProcess::start(new_dir());
    let port = engine.port();
    let token = engine.token();

    // Unauthenticated shutdown is refused and does not stop the engine.
    let response = request(port, &HttpRequest::post("/v1/shutdown"));
    assert_eq!(response.status, 401);
    assert!(health_ok(port));

    let response = request(
        port,
        &authenticated(&token, HttpRequest::post("/v1/shutdown")),
    );
    assert_eq!(response.status, 202);
    let body: codedon_api::ShutdownResponse = response.json().expect("shutdown json");
    assert!(body.ok);
    assert_eq!(body.state, EngineState::Stopping);

    let status = engine.wait_for_exit(Duration::from_secs(10));
    assert_eq!(status.code(), Some(0), "a clean stop exits 0");
    assert!(
        !engine.data_dir.record_path().exists(),
        "engine.json is removed"
    );
    assert!(
        !engine.data_dir.token_path().exists(),
        "the token file is removed"
    );
}

#[test]
fn shutdown_cancels_an_open_long_request() {
    let mut engine = EngineProcess::start(new_dir());
    let port = engine.port();
    let token = engine.token();

    // Open a request that would otherwise run for 30 s (the hold hook), and leave it in flight.
    let mut held = open_socket(port);
    held.set_read_timeout(Some(Duration::from_secs(5)))
        .expect("read timeout");
    let head = format!(
        "GET /v1/_test/hold HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {}\r\nX-Codedon-Contract: {CONTRACT_VERSION}\r\n\r\n",
        token.to_hex()
    );
    held.write_all(head.as_bytes()).expect("write held request");
    std::thread::sleep(Duration::from_millis(150));

    // Shutdown from another connection: the root token cancels the held handler, so the server
    // future can finish instead of waiting for it (research §4.4).
    let response = request(
        port,
        &authenticated(&token, HttpRequest::post("/v1/shutdown")),
    );
    assert_eq!(response.status, 202);

    let started = std::time::Instant::now();
    let status = engine.wait_for_exit(Duration::from_secs(5));
    assert_eq!(status.code(), Some(0));
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "shutdown must not wait for the 30 s request"
    );

    // The held connection is closed by the engine.
    let mut buffer = Vec::new();
    let _ = held.read_to_end(&mut buffer);
}

#[test]
fn half_open_sockets_do_not_prevent_shutdown() {
    let mut engine = EngineProcess::start(new_dir());
    let port = engine.port();
    let token = engine.token();

    // 100 sockets that send nothing: the slowloris-header case axum 0.8 does not bound itself
    // (research risk Q14). The forced-shutdown deadline must win.
    let mut sockets = Vec::new();
    for _ in 0..100 {
        sockets.push(open_socket(port));
    }
    std::thread::sleep(Duration::from_millis(100));

    let response = request(
        port,
        &authenticated(&token, HttpRequest::post("/v1/shutdown")),
    );
    assert_eq!(response.status, 202);
    let status = engine.wait_for_exit(Duration::from_secs(8));
    assert_eq!(
        status.code(),
        Some(0),
        "the engine exits 0 even when forced"
    );
    assert!(!engine.data_dir.record_path().exists());
    drop(sockets);
}

#[test]
fn a_handler_panic_is_a_500_and_the_engine_survives() {
    let mut engine = EngineProcess::start(new_dir());
    let port = engine.port();
    let token = engine.token();

    // These real-binary tests can be scheduled late under a full-suite load; the assertion is
    // about the daemon's 500, so give the local socket a load-tolerant deadline.
    let response = send(
        port,
        &authenticated(&token, HttpRequest::get("/v1/_test/panic")),
        Duration::from_secs(15),
    )
    .expect("panic request");
    assert_eq!(response.status, 500);
    assert_eq!(api_error(&response.body).code(), ErrorCode::Internal);
    // The panic message is logged, never echoed to the client.
    assert!(!response.text().contains("intentional"));

    assert!(engine.is_alive(), "the daemon survives a handler panic");
    assert!(health_ok(port));

    engine.shutdown_if_running();
    let _ = engine.wait_for_exit(Duration::from_secs(10));
}

// ── body limits ───────────────────────────────────────────────────────────────────────────

#[test]
fn an_oversized_body_is_refused() {
    let mut engine = EngineProcess::start(new_dir());
    let port = engine.port();
    let token = engine.token();

    let oversized = vec![b'x'; 16 * 1024 * 1024 + 1];
    let request = authenticated(&token, HttpRequest::post("/v1/_test/effect")).with_body(oversized);
    let response = send(port, &request, Duration::from_secs(15)).expect("oversize response");
    assert_eq!(response.status, 413, "the 16 MiB cap is a 413");
    assert!(!marker_exists(&engine.data_dir), "no side effect on a 413");
    assert!(health_ok(port));

    engine.shutdown_if_running();
    let _ = engine.wait_for_exit(Duration::from_secs(10));
}

#[test]
fn a_trickled_body_is_refused_at_the_deadline() {
    // The real deadline is 30 s; the test-only override makes it 400 ms so the gate stays fast.
    let mut engine =
        EngineProcess::spawn(new_dir(), &[("CODEDON_TEST_BODY_DEADLINE_MS", "400")], true);
    let port = engine.port();
    let token = engine.token();

    let mut socket = open_socket(port);
    socket
        .set_read_timeout(Some(Duration::from_secs(3)))
        .expect("read timeout");
    let head = format!(
        "POST /v1/_test/effect HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {}\r\nX-Codedon-Contract: {CONTRACT_VERSION}\r\nContent-Length: 1000\r\n\r\n",
        token.to_hex()
    );
    socket.write_all(head.as_bytes()).expect("write head");
    socket.write_all(b"0123456789").expect("write a trickle");
    socket.flush().expect("flush");

    std::thread::sleep(Duration::from_millis(900));
    let mut response = Vec::new();
    let _ = socket.read_to_end(&mut response);
    let response_text = String::from_utf8_lossy(&response);
    assert!(
        response_text.is_empty() || response_text.starts_with("HTTP/1.1 408"),
        "a trickled body must be refused at the deadline, got: {response_text:?}"
    );
    assert!(
        !marker_exists(&engine.data_dir),
        "no side effect after a timeout"
    );
    assert!(health_ok(port), "the engine survives a slow body");

    engine.shutdown_if_running();
    let _ = engine.wait_for_exit(Duration::from_secs(10));
}

// ── token hygiene ────────────────────────────────────────────────────────────────────────

#[test]
fn the_token_is_in_no_file_but_the_token_file() {
    let mut engine = EngineProcess::start(new_dir());
    let port = engine.port();
    let token = engine.token();
    let token_hex = token.to_hex();

    // Exercise health, a successful authenticated request and the failure paths (a bad token and a
    // foreign Origin), all of which are logged.
    assert!(health_ok(port));
    let _ = request(
        port,
        &authenticated(&token, HttpRequest::post("/v1/_test/effect")).with_body(b"ok"),
    );
    let _ = request(
        port,
        &authenticated(&token, HttpRequest::post("/v1/_test/effect"))
            .with_header("Origin", "https://evil.example")
            .with_body(b"blocked"),
    );
    let _ = request(
        port,
        &HttpRequest::post("/v1/_test/effect")
            .with_header("Authorization", format!("Bearer {}", "ab".repeat(32)))
            .with_header("X-Codedon-Contract", CONTRACT_VERSION)
            .with_body(b"blocked"),
    );

    // The token must be in the token file while the engine runs, and nowhere else.
    let token_path = engine.record().token_path().expect("token path");
    let token_file = std::fs::read_to_string(token_path.to_string()).expect("token file");
    assert!(token_file.contains(&token_hex));

    engine.shutdown_if_running();
    let _ = engine.wait_for_exit(Duration::from_secs(10));

    // After a clean shutdown the token file is gone; no remaining file (log, record, stderr) may
    // contain the token: the "no secret in support bundles" rule (research risk Q9).
    let mut scanned = 0;
    for entry in walk(&engine.data_dir) {
        let contents = std::fs::read(&entry).unwrap_or_default();
        let text = String::from_utf8_lossy(&contents);
        assert!(
            !text.contains(&token_hex),
            "{} contains the engine token",
            entry.display()
        );
        scanned += 1;
    }
    assert!(scanned >= 1, "expected at least the engine log to exist");
}

fn walk(data_dir: &TestDataDir) -> Vec<std::path::PathBuf> {
    let mut files = Vec::new();
    let mut queue = vec![data_dir.native().to_path_buf()];
    while let Some(directory) = queue.pop() {
        let Ok(entries) = std::fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                queue.push(path);
            } else {
                files.push(path);
            }
        }
    }
    files
}

// ── CLI: status / stop / doctor ──────────────────────────────────────────────────────────

#[test]
fn status_and_stop_report_honest_exit_codes() {
    let data_dir = new_dir();

    // No engine yet.
    let output = run_cli(&["status"], &data_dir);
    assert_eq!(
        exit_code(&output),
        3,
        "status must exit 3 when nothing runs"
    );
    let output = run_cli(&["stop"], &data_dir);
    assert_eq!(exit_code(&output), 3, "stop must exit 3 when nothing runs");

    let mut engine = EngineProcess::start(data_dir);
    let port = engine.port();
    let original_token = engine.token();

    // Running: status 0, with the port in the output, and a parseable --json form.
    let output = run_cli(&["status"], &engine.data_dir);
    assert_eq!(
        exit_code(&output),
        0,
        "status: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("is running"), "{stdout}");
    assert!(stdout.contains(&port.to_string()), "{stdout}");

    let output = run_cli(&["status", "--json"], &engine.data_dir);
    assert_eq!(exit_code(&output), 0);
    let parsed: serde_json::Value = serde_json::from_slice(&output.stdout).expect("status json");
    assert_eq!(parsed["running"], true);
    assert_eq!(parsed["port"], port);
    assert_eq!(parsed["contract"]["version"], CONTRACT_VERSION);

    // A stale-but-valid contract mismatch in the record is exit 4, not "not running".
    let record = engine.record();
    let mut mismatched = record.clone();
    mismatched.contract_version = "v99".to_string();
    std::fs::write(
        engine.data_dir.record_path(),
        serde_json::to_vec(&mismatched).expect("json"),
    )
    .expect("write mismatched record");
    let output = run_cli(&["status"], &engine.data_dir);
    assert_eq!(exit_code(&output), 4, "a contract mismatch is exit 4");
    std::fs::write(
        engine.data_dir.record_path(),
        serde_json::to_vec(&record).expect("json"),
    )
    .expect("restore record");

    // A wrong token is exit 4 (auth refusal), and the engine keeps running.
    let wrong_token = codedond::SecretToken::generate().expect("token");
    std::fs::write(engine.data_dir.token_path(), wrong_token.to_hex()).expect("overwrite token");
    let output = run_cli(&["stop"], &engine.data_dir);
    assert_eq!(exit_code(&output), 4, "stop with a bad token exits 4");
    assert!(health_ok(port), "a refused stop must not stop the engine");

    // Restore the real token and stop for real.
    std::fs::write(engine.data_dir.token_path(), original_token.to_hex()).expect("restore token");
    let output = run_cli(&["stop"], &engine.data_dir);
    assert_eq!(
        exit_code(&output),
        0,
        "stop: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("stopped"));
    let status = engine.wait_for_exit(Duration::from_secs(10));
    assert_eq!(status.code(), Some(0));
    assert!(!engine.data_dir.record_path().exists());

    // And after stopping, status is honest again.
    let output = run_cli(&["status"], &engine.data_dir);
    assert_eq!(exit_code(&output), 3);
}

#[test]
fn doctor_prints_paths_lock_and_contract() {
    let data_dir = new_dir();
    let mut engine = EngineProcess::start(data_dir);
    let port = engine.port();

    let output = run_cli(&["doctor"], &engine.data_dir);
    assert_eq!(
        exit_code(&output),
        0,
        "doctor: {}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    for expected in [
        "codedond doctor",
        "platform",
        "data_dir",
        "lock",
        "token",
        "health",
        "contract",
        "log",
        "127.0.0.1:",
    ] {
        assert!(
            stdout.contains(expected),
            "doctor output is missing {expected:?}: {stdout}"
        );
    }
    assert!(stdout.contains(&port.to_string()), "{stdout}");
    assert!(
        stdout.contains(&engine.data_dir.path.as_str().to_string()),
        "{stdout}"
    );
    // Never a secret: the token is not printed, not even masked-looking.
    assert!(!stdout.to_lowercase().contains("bearer"));

    let output = run_cli(&["doctor", "--json"], &engine.data_dir);
    assert_eq!(exit_code(&output), 0);
    let parsed: serde_json::Value = serde_json::from_slice(&output.stdout).expect("doctor json");
    assert_eq!(parsed["ok"], true);
    assert_eq!(parsed["contract"]["version"], CONTRACT_VERSION);
    assert!(
        parsed["checks"]
            .as_array()
            .is_some_and(|checks| !checks.is_empty())
    );

    // With the engine stopped, doctor still passes: a fresh install has no engine.
    engine.shutdown_if_running();
    let _ = engine.wait_for_exit(Duration::from_secs(10));
    let output = run_cli(&["doctor"], &engine.data_dir);
    assert_eq!(
        exit_code(&output),
        0,
        "doctor after stop: {}",
        String::from_utf8_lossy(&output.stdout)
    );
}

#[test]
fn a_stale_record_is_not_reported_as_running() {
    let data_dir = new_dir();
    let mut engine = EngineProcess::start(data_dir);
    let record = engine.record();
    engine.shutdown_if_running();
    let _ = engine.wait_for_exit(Duration::from_secs(10));

    // A crash leaves engine.json behind but nothing listens. `status` must not believe the file.
    // Port 1 is a deterministic closed port (nothing in this test suite can own it), so this tests
    // liveness rather than an ephemeral-port race.
    let mut stale = record.clone();
    stale.port = 1;
    std::fs::write(
        engine.data_dir.record_path(),
        serde_json::to_vec(&stale).expect("json"),
    )
    .expect("write stale record");

    let output = run_cli(&["status"], &engine.data_dir);
    assert_eq!(
        exit_code(&output),
        3,
        "a stale record is not a running engine; stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("stale"), "{stderr}");

    let output = run_cli(&["stop"], &engine.data_dir);
    assert_eq!(exit_code(&output), 3, "there is nothing to stop");
}

#[test]
fn codedon_data_dir_env_var_is_honoured() {
    let data_dir = new_dir();
    let path = data_dir.native().to_string_lossy().to_string();
    let mut child = Command::new(support::BIN)
        .env("CODEDON_DATA_DIR", &path)
        .env("CODEDON_TEST_HOOKS", "1")
        .env_remove("RUST_LOG")
        .env_remove("CODEDON_LOG")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("spawn with env data dir");

    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    let mut record = None;
    while std::time::Instant::now() < deadline {
        let record_path =
            codedon_model::AbsolutePath::parse_host(&data_dir.record_path().to_string_lossy())
                .expect("absolute");
        if let Ok(Some(found)) = EngineRecord::read(&record_path) {
            record = Some(found);
            break;
        }
        if let Some(status) = child.try_wait().expect("try_wait") {
            panic!("the engine exited with {status}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let record = record.expect("engine.json under CODEDON_DATA_DIR");
    assert!(health_ok(record.port));

    // Stop it with the CLI pointed at the same env var.
    let output = run_cli_env(&["stop"], &[("CODEDON_DATA_DIR", &path)]);
    assert_eq!(
        exit_code(&output),
        0,
        "stop via env: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let status = child.wait().expect("wait");
    assert_eq!(status.code(), Some(0));
}

#[test]
fn exactly_one_of_three_racing_engines_wins() {
    let data_dir = new_dir();
    let mut children = Vec::new();
    for index in 0..3 {
        let stderr = std::fs::File::create(data_dir.native().join(format!("race-{index}.stderr")))
            .expect("stderr file");
        let child = Command::new(support::BIN)
            .arg("serve")
            .arg("--data-dir")
            .arg(data_dir.native())
            .env("CODEDON_TEST_HOOKS", "1")
            .env_remove("RUST_LOG")
            .env_remove("CODEDON_LOG")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::from(stderr))
            .spawn()
            .expect("spawn racing engine");
        children.push(child);
    }

    // Wait for exactly two losers and one winner.
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    let mut exit_codes = Vec::new();
    let mut alive = Vec::new();
    loop {
        exit_codes.clear();
        alive.clear();
        for child in &mut children {
            match child.try_wait().expect("try_wait") {
                Some(status) => exit_codes.push(status.code().unwrap_or(-1)),
                None => alive.push(child.id()),
            }
        }
        if exit_codes.len() == 2 && alive.len() == 1 {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "racing engines did not settle: codes {exit_codes:?}, alive {alive:?}"
        );
        std::thread::sleep(Duration::from_millis(25));
    }
    assert_eq!(
        exit_codes,
        vec![20, 20],
        "the two losers exit 20, the winner keeps the lock"
    );

    let record_path =
        codedon_model::AbsolutePath::parse_host(&data_dir.record_path().to_string_lossy())
            .expect("absolute");
    // The winner publishes the record after it wins the lock, opens the database and binds; the
    // losers exit as soon as the lock is refused, so this is a small race. Poll for the record
    // instead of assuming the winner got there before the losers exited.
    let record_deadline = std::time::Instant::now() + Duration::from_secs(5);
    let record = loop {
        if let Some(record) = EngineRecord::read(&record_path).expect("record read") {
            break record;
        }
        assert!(
            std::time::Instant::now() < record_deadline,
            "the winner publishes engine.json"
        );
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(record.pid, alive[0], "the record names the winning process");
    assert!(health_ok(record.port));

    // Stop the winner through the CLI, then make sure every child is gone.
    let output = run_cli(&["stop"], &data_dir);
    assert_eq!(
        exit_code(&output),
        0,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    for child in &mut children {
        let _ = child.wait();
    }
}

#[test]
fn the_engine_refuses_to_run_with_a_relative_data_dir() {
    let output = Command::new(support::BIN)
        .arg("serve")
        .arg("--data-dir")
        .arg("relative/path")
        .env_remove("CODEDON_LOG")
        .env_remove("RUST_LOG")
        .output()
        .expect("run");
    assert_eq!(
        exit_code(&output),
        1,
        "a relative data dir is a fatal configuration error"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("absolute path"), "{stderr}");
}
