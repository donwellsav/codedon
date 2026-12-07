//! Shared helpers for the real-binary integration gate.
//!
//! Every test spawns the actual `codedond` binary against a throw-away data directory and drives it
//! over a real loopback socket. Nothing is mocked: the gate is about the process, the file record,
//! the HTTP transport and the exit codes that the Tauri shell will depend on.

#![allow(dead_code)] // different test files use different subsets

use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::time::{Duration, Instant};

use codedon_api::CONTRACT_VERSION;
use codedon_model::AbsolutePath;
use codedond::client::{HttpRequest, HttpResponse, send};
use codedond::config::TEST_HOOKS_ENV;
use codedond::record::EngineRecord;
use codedond::token::{self, SecretToken};
use tempfile::TempDir;

/// The compiled binary under test.
pub const BIN: &str = env!("CARGO_BIN_EXE_codedond");

/// A throw-away data directory.
pub struct TestDataDir {
    /// Kept alive so the directory exists for the whole test.
    pub temp: TempDir,
    /// The same path as the engine's own validated type.
    pub path: AbsolutePath,
}

impl TestDataDir {
    /// Create a new temporary data directory.
    pub fn new() -> Self {
        let temp = TempDir::new().expect("temp data dir");
        let path =
            AbsolutePath::parse_host(&temp.path().to_string_lossy()).expect("absolute data dir");
        Self { temp, path }
    }

    /// The native path (for `std::fs`, `Command`).
    pub fn native(&self) -> &Path {
        self.temp.path()
    }

    /// `<data-dir>/engine.json`.
    pub fn record_path(&self) -> PathBuf {
        self.temp.path().join("engine.json")
    }

    /// `<data-dir>/engine.token`.
    pub fn token_path(&self) -> PathBuf {
        self.temp.path().join("engine.token")
    }

    /// `<data-dir>/test-effect.marker` (the test-only side effect).
    pub fn marker_path(&self) -> PathBuf {
        self.temp.path().join("test-effect.marker")
    }

    /// `<data-dir>/engine.log`.
    pub fn log_path(&self) -> PathBuf {
        self.temp.path().join("engine.log")
    }

    /// `<data-dir>/codedon.db` (scaffold step 4).
    pub fn db_path(&self) -> PathBuf {
        self.temp.path().join("codedon.db")
    }

    /// `<data-dir>/clean-shutdown` (scaffold step 4).
    pub fn clean_marker_path(&self) -> PathBuf {
        self.temp.path().join("clean-shutdown")
    }

    /// `<data-dir>/drafts`.
    pub fn drafts_dir(&self) -> PathBuf {
        self.temp.path().join("drafts")
    }

    /// `<data-dir>/backups`.
    pub fn backups_dir(&self) -> PathBuf {
        self.temp.path().join("backups")
    }

    /// The whole `engine.log` text (JSON lines; used to assert lifecycle/storage events).
    pub fn log_text(&self) -> String {
        std::fs::read_to_string(self.log_path()).unwrap_or_default()
    }
}

/// A spawned engine, killed on drop if the test forgot to stop it.
pub struct EngineProcess {
    pub child: Child,
    pub data_dir: TestDataDir,
}

impl EngineProcess {
    /// Give up ownership of the directory guard (after the process has exited), so a test can
    /// restart an engine on the same directory or inspect the files without borrowing.
    ///
    /// The placeholder keeps `Drop` (which kills a still-running child and reaps it) in charge of
    /// the process; the returned guard owns the real temp directory.
    pub fn take_data_dir(&mut self) -> TestDataDir {
        std::mem::replace(&mut self.data_dir, TestDataDir::new())
    }
    /// Spawn `codedond serve` (explicitly, or as the default command) against `data_dir`.
    ///
    /// The test-only routes are enabled so ordering can be proven with the effect route; the engine
    /// writes its stderr to `<data-dir>/engine.stderr` for post-mortem.
    pub fn spawn(
        data_dir: TestDataDir,
        extra_env: &[(&str, &str)],
        use_serve_subcommand: bool,
    ) -> Self {
        let stderr = std::fs::File::create(data_dir.native().join("engine.stderr"))
            .expect("create stderr file");
        let mut command = Command::new(BIN);
        if use_serve_subcommand {
            command.arg("serve");
        }
        command
            .arg("--data-dir")
            .arg(data_dir.native())
            .env(TEST_HOOKS_ENV, "1")
            .env_remove("CODEDON_LOG")
            .env_remove("RUST_LOG")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::from(stderr));
        for (key, value) in extra_env {
            command.env(key, value);
        }
        let child = command.spawn().expect("spawn codedond");
        let mut engine = Self { child, data_dir };
        engine.wait_until_ready(Duration::from_secs(15));
        engine
    }

    /// Spawn the engine with the test hooks on and the default (`serve`) command.
    pub fn start(data_dir: TestDataDir) -> Self {
        Self::spawn(data_dir, &[], false)
    }

    fn wait_until_ready(&mut self, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(status) = self.child.try_wait().expect("try_wait") {
                panic!(
                    "the engine exited during startup with {status}:\n{}",
                    self.stderr_text()
                );
            }
            if self.read_record().is_some() {
                let port = self.port();
                if let Ok(response) = send(
                    port,
                    &HttpRequest::get("/v1/health"),
                    Duration::from_millis(500),
                ) && response.status == 200
                {
                    return;
                }
            }
            assert!(
                Instant::now() < deadline,
                "the engine was not ready within {timeout:?}:\n{}",
                self.stderr_text()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The parsed discovery record, if it is published.
    pub fn read_record(&self) -> Option<EngineRecord> {
        let path = AbsolutePath::parse_host(&self.data_dir.record_path().to_string_lossy())
            .expect("record path");
        EngineRecord::read(&path).expect("record parses")
    }

    /// The record (panics if the engine did not publish one).
    pub fn record(&self) -> EngineRecord {
        self.read_record().expect("engine.json exists")
    }

    /// The bound port.
    pub fn port(&self) -> u16 {
        self.record().port
    }

    /// The `codedond` pid.
    pub fn pid(&self) -> u32 {
        self.record().pid
    }

    /// The bearer token for this run.
    pub fn token(&self) -> SecretToken {
        let record = self.record();
        let token_path = record.token_path().expect("token path");
        token::read_token(&token_path).expect("token file")
    }

    /// True when the child process is still running.
    pub fn is_alive(&mut self) -> bool {
        self.child.try_wait().expect("try_wait").is_none()
    }

    /// Wait for the process to exit, returning its status.
    pub fn wait_for_exit(&mut self, timeout: Duration) -> ExitStatus {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(status) = self.child.try_wait().expect("try_wait") {
                return status;
            }
            assert!(
                Instant::now() < deadline,
                "the engine did not exit within {timeout:?}:\n{}",
                self.stderr_text()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The engine's stderr file content (diagnostics on failure).
    pub fn stderr_text(&self) -> String {
        std::fs::read_to_string(self.data_dir.native().join("engine.stderr")).unwrap_or_default()
    }

    /// Stop the engine if it is still running (used by the `Drop` impl and by tests that have
    /// already asserted an exit).
    pub fn shutdown_if_running(&mut self) {
        if !self.is_alive() {
            return;
        }
        let port = self.port();
        let token = self.token();
        let request = authenticated(&token, HttpRequest::post("/v1/shutdown"));
        let _ = send(port, &request, Duration::from_secs(2));
        let _ = self.wait_for_exit(Duration::from_secs(10));
    }
}

impl Drop for EngineProcess {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Add the bearer token and contract header to a request.
pub fn authenticated(token: &SecretToken, request: HttpRequest) -> HttpRequest {
    request
        .with_header("Authorization", format!("Bearer {}", token.to_hex()))
        .with_header("X-Codedon-Contract", CONTRACT_VERSION)
}

/// Send a request to a running engine. The deadline is a client-test guard, not an engine claim:
/// ten seconds keeps a loaded full-suite run from mistaking scheduler delay for a product hang.
pub fn request(port: u16, request: &HttpRequest) -> HttpResponse {
    send(port, request, Duration::from_secs(10)).expect("request")
}

/// Run a `codedond` subcommand against a data directory, capturing output and exit code.
pub fn run_cli(args: &[&str], data_dir: &TestDataDir) -> Output {
    Command::new(BIN)
        .args(args)
        .arg("--data-dir")
        .arg(data_dir.native())
        .env_remove("CODEDON_LOG")
        .env_remove("RUST_LOG")
        .output()
        .expect("run codedond")
}

/// Run `codedond serve` and wait for it to exit (used by the startup-failure gates, where the
/// engine is expected to refuse and exit 1 before publishing a record).
pub fn run_serve_until_exit(data_dir: &TestDataDir) -> Output {
    Command::new(BIN)
        .arg("serve")
        .arg("--data-dir")
        .arg(data_dir.native())
        .env(TEST_HOOKS_ENV, "1")
        .env_remove("CODEDON_LOG")
        .env_remove("RUST_LOG")
        .stdin(Stdio::null())
        .output()
        .expect("run codedond serve")
}

/// Run `codedond serve` with an explicit raw `--data-dir` argument (not a `TestDataDir`), used by
/// the non-local-volume refusal gate which must point at a path that is never created.
pub fn run_serve_with_raw_data_dir(raw_data_dir: &str) -> Output {
    Command::new(BIN)
        .arg("serve")
        .arg("--data-dir")
        .arg(raw_data_dir)
        .env_remove("CODEDON_LOG")
        .env_remove("RUST_LOG")
        .stdin(Stdio::null())
        .output()
        .expect("run codedond serve")
}

/// Run a subcommand with no `--data-dir` (inherits `CODEDON_DATA_DIR`).
pub fn run_cli_env(args: &[&str], env: &[(&str, &str)]) -> Output {
    let mut command = Command::new(BIN);
    command.args(args);
    for (key, value) in env {
        command.env(key, value);
    }
    command
        .env_remove("CODEDON_LOG")
        .env_remove("RUST_LOG")
        .output()
        .expect("run codedond")
}

/// The exit code as `i32` (`-1` if the process was killed).
pub fn exit_code(output: &Output) -> i32 {
    output.status.code().unwrap_or(-1)
}

/// True when a marker file exists.
pub fn marker_exists(data_dir: &TestDataDir) -> bool {
    data_dir.marker_path().exists()
}

/// The engine answered a side-effect-free health check with 200.
pub fn health_ok(port: u16) -> bool {
    matches!(
        send(port, &HttpRequest::get("/v1/health"), Duration::from_secs(2)),
        Ok(response) if response.status == 200
    )
}

/// Read the record JSON without the engine's validation (for tests that write their own record).
pub fn write_raw_record(data_dir: &TestDataDir, contents: &str) {
    std::fs::write(data_dir.record_path(), contents).expect("write record");
}

/// Open a raw HTTP request socket and return it, sending nothing.
pub fn open_socket(port: u16) -> TcpStream {
    TcpStream::connect(("127.0.0.1", port)).expect("connect")
}

pub mod library_fixture;
pub mod mcp;
