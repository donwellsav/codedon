//! A **test double**: a tiny `codedond`-shaped engine used by the supervisor integration tests.
//!
//! It is not a stub in the product path. It exists because the step-6 gate must prove the real
//! supervisor behaviour — spawn a child, read `engine.json`/`engine.token`, health-probe it, kill it,
//! watch the restart state machine — on a machine where building and running the *real* engine
//! binary is a separate (slower) test. The double speaks the same discovery files and the same
//! `/v1/health` JSON, so the shell code under test is unmodified production code.
//!
//! It is also exercised end-to-end by the launch smoke when `--engine-bin` points at it, which
//! keeps the "app launches and shows ready" evidence runnable without a 2-minute engine build.
//!
//! Behaviour (environment):
//!
//! | variable | effect |
//! | --- | --- |
//! | `FAKE_ENGINE_DATA_DIR` | the data directory to write `engine.json`/`engine.token` into (required) |
//! | `FAKE_ENGINE_FAIL=1` | exit 1 immediately (fail every start attempt) |
//! | `FAKE_ENGINE_CONTRACT=v2` | report a different contract version (fatal mismatch) |
//! | `FAKE_ENGINE_HEALTH_STATE=degraded` | report `degraded` instead of `ready` |
//! | `FAKE_ENGINE_EXIT_AFTER_PROBES=n` | exit after `n` health probes (a crash mid-run) |
//!
//! Deliberately no dependencies: a hand-written HTTP/1.1 server over `std::net::TcpListener` is a few
//! dozen lines and keeps the test double honest about the wire (it writes raw JSON, not serde).
//!
//! The engine's real routes used by the smoke are `GET /v1/health` and `POST /v1/shutdown`; events
//! are not needed for the supervisor tests.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::exit;
use std::sync::atomic::{AtomicU64, Ordering};

fn main() {
    // Speak the real engine's CLI for the one argument the shell passes: `serve --data-dir <path>`.
    let data_dir = data_dir_from_arguments()
        .or_else(|| std::env::var_os("FAKE_ENGINE_DATA_DIR").map(PathBuf::from));
    let Some(data_dir) = data_dir else {
        eprintln!("fake-engine: --data-dir <path> or FAKE_ENGINE_DATA_DIR is required");
        exit(2);
    };
    if std::env::var("FAKE_ENGINE_FAIL").is_ok() {
        eprintln!("fake-engine: asked to fail (FAKE_ENGINE_FAIL)");
        exit(1);
    }
    if let Err(error) = run(&data_dir) {
        eprintln!("fake-engine: {error}");
        exit(1);
    }
}

/// `--data-dir <path>` (or `--data-dir=<path>`), matching `codedond serve --data-dir`.
fn data_dir_from_arguments() -> Option<PathBuf> {
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        if let Some(value) = argument.strip_prefix("--data-dir=") {
            return Some(PathBuf::from(value));
        }
        if argument == "--data-dir" {
            return arguments.next().map(PathBuf::from);
        }
    }
    None
}

fn run(data_dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(data_dir)?;
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let port = listener.local_addr()?.port();
    let token = fake_token();
    let token_path = data_dir.join("engine.token");
    std::fs::write(&token_path, format!("{token}\n"))?;
    write_record(data_dir, port, &token_path)?;

    let exit_after_probes = std::env::var("FAKE_ENGINE_EXIT_AFTER_PROBES")
        .ok()
        .and_then(|value| value.parse::<u64>().ok());
    let probes = AtomicU64::new(0);

    for stream in listener.incoming() {
        let mut stream = match stream {
            Ok(stream) => stream,
            Err(_) => continue,
        };
        let mut reader = BufReader::new(stream.try_clone()?);
        let mut request_line = String::new();
        if reader.read_line(&mut request_line)? == 0 {
            continue;
        }
        // Consume the headers (and any body, which the routes used here do not have).
        let mut content_length = 0_usize;
        loop {
            let mut header = String::new();
            if reader.read_line(&mut header)? == 0 {
                break;
            }
            let trimmed = header.trim_end();
            if trimmed.is_empty() {
                break;
            }
            if let Some((name, value)) = trimmed.split_once(':')
                && name.eq_ignore_ascii_case("content-length")
            {
                content_length = value.trim().parse().unwrap_or(0);
            }
        }
        if content_length > 0 {
            let mut body = vec![0_u8; content_length];
            let _ = reader.read_exact(&mut body);
        }

        let mut parts = request_line.split_whitespace();
        let method = parts.next().unwrap_or("");
        let path = parts.next().unwrap_or("");
        let health_state =
            std::env::var("FAKE_ENGINE_HEALTH_STATE").unwrap_or_else(|_| "ready".to_string());
        let contract = std::env::var("FAKE_ENGINE_CONTRACT").unwrap_or_else(|_| "v1".to_string());

        match (method, path) {
            ("GET", "/v1/health") => {
                let seen = probes.fetch_add(1, Ordering::SeqCst) + 1;
                let body = format!(
                    "{{\"ok\":true,\"state\":\"{health_state}\",\"contract\":{{\"version\":\"{contract}\",\"schema_revision\":3}},\"engine\":{{\"version\":\"fake-0.1.0\",\"pid\":{},\"started_at\":\"2026-12-02T11:41:42.000Z\",\"uptime_ms\":{}}},\"data_dir\":\"{}\",\"core\":{{\"registered_workspaces\":0,\"open_workspaces\":0,\"ring_entries\":0,\"ring_bytes\":0,\"subscribers\":0,\"watcher_roots\":0,\"watcher_degraded\":false}}}}",
                    std::process::id(),
                    seen * 10,
                    data_dir.to_string_lossy().replace('\\', "/"),
                );
                respond(&mut stream, 200, "application/json", &body)?;
                if let Some(limit) = exit_after_probes
                    && seen >= limit
                {
                    // Simulate a crash: the process disappears between probes.
                    exit(0);
                }
            }
            ("POST", "/v1/shutdown") => {
                respond(
                    &mut stream,
                    200,
                    "application/json",
                    "{\"ok\":true,\"state\":\"stopping\"}",
                )?;
                exit(0);
            }
            _ => {
                respond(
                    &mut stream,
                    404,
                    "application/json",
                    "{\"ok\":false,\"code\":\"not_found\",\"message\":\"fake-engine: route not implemented\"}",
                )?;
            }
        }
    }
    Ok(())
}

fn respond(
    stream: &mut std::net::TcpStream,
    status: u16,
    content_type: &str,
    body: &str,
) -> std::io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status} X\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )?;
    stream.flush()
}

fn fake_token() -> String {
    // 64 lowercase hex characters: the engine's exact token shape.
    let mut hex = String::with_capacity(64);
    for index in 0..32_u32 {
        hex.push_str(&format!("{:02x}", (index * 7 + 3) % 256));
    }
    hex
}

fn write_record(data_dir: &Path, port: u16, token_path: &Path) -> std::io::Result<()> {
    let record = format!(
        "{{\"pid\":{},\"port\":{},\"token_path\":\"{}\",\"contract_version\":\"v1\",\"started_at\":\"2026-12-02T11:41:42.000Z\",\"version\":\"fake-0.1.0\",\"schema\":{{\"db_user_version\":3}}}}\n",
        std::process::id(),
        port,
        token_path.to_string_lossy().replace('\\', "/"),
    );
    std::fs::write(data_dir.join("engine.json"), record)
}
