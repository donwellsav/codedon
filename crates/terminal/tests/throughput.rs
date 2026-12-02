//! The measured half of the step-9 throughput gate: daemon → client frame decoding → coalescing.
//!
//! This harness measures the hop **inside the shell** (real daemon over the real local transport,
//! real `binary-v1` frames, the real coalescer), and records the number. The last hop (Tauri
//! `Channel` → WebView) needs a real webview and is measured by `tools/bench-terminal-ipc` inside
//! the app; its design target is the same 10 MB/s. The step evidence states which number came from
//! which harness.
//!
//! `#[ignore]`d: it needs the built daemon. Run:
//! `pwsh -NoProfile -File tools/terminald-survive.ps1 -Bench`
//! or set `CODEDON_TERMINALD_BIN` and run `cargo test -p codedon-terminal --test throughput -- --ignored --nocapture`.

use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use codedon_model::TermSessionId;
use codedon_terminal::client::{ControlClient, CreateRequest, StreamClient};
use codedon_terminal::coalesce::Coalescer;
use codedon_terminal::frame::StreamFrame;
use codedon_terminal::layout::Geometry;

const FLOOD_BYTES: usize = 1024 * 1024;
const FLOOD_SECONDS: f64 = 4.0;

fn daemon_path() -> std::path::PathBuf {
    std::env::var_os("CODEDON_TERMINALD_BIN")
        .map(std::path::PathBuf::from)
        .expect("CODEDON_TERMINALD_BIN must point at the built codedon-terminald")
}

#[test]
#[ignore = "needs the built daemon; run tools/terminald-survive.ps1 -Bench"]
#[allow(clippy::zombie_processes)] // the daemon outlives the harness on purpose
fn daemon_stream_to_coalescer_throughput_is_above_the_ten_megabyte_gate() {
    let dir = tempfile::tempdir().expect("tempdir");
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let endpoint = if cfg!(windows) {
        format!(
            r"\\.\pipe\codedon-terminald-bench-{}-{nanos}",
            std::process::id()
        )
    } else {
        dir.path()
            .join("terminald.sock")
            .to_string_lossy()
            .into_owned()
    };
    let token_path = dir.path().join("terminald.token");
    Command::new(daemon_path())
        .arg("--socket")
        .arg(&endpoint)
        .arg("--token")
        .arg(&token_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn daemon");
    let deadline = Instant::now() + Duration::from_secs(10);
    while !token_path.exists() {
        assert!(Instant::now() < deadline, "daemon token not written");
        std::thread::sleep(Duration::from_millis(25));
    }
    let token = std::fs::read_to_string(&token_path)
        .expect("token")
        .trim()
        .to_string();
    let mut control =
        ControlClient::connect_endpoint(&endpoint, &token, "bench-control").expect("control");
    let session = TermSessionId::mint();
    // A generator that writes a lot of bytes as fast as the PTY will take them.
    // A file streamed by the OS is fast and deterministic; generating lines with a shell loop is
    // ~100x slower on the Windows PTY and would measure the generator, not the transport.
    let flood_path = dir.path().join("flood.txt");
    let line = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\r\n";
    let mut flood = String::with_capacity(2 * 1024 * 1024 + line.len());
    while flood.len() < 2 * 1024 * 1024 {
        flood.push_str(line);
    }
    std::fs::write(&flood_path, flood.as_bytes()).expect("write flood fixture");
    let command = if cfg!(windows) {
        format!("cmd /c \"type {}\"", flood_path.display())
    } else {
        format!("cat '{}'", flood_path.display())
    };
    control
        .create_or_attach(&CreateRequest {
            command: Some(command),
            ..CreateRequest::shell(
                session.clone(),
                Geometry::new(200, 60).expect("geometry"),
                None,
            )
        })
        .expect("create flood session");
    let mut stream =
        StreamClient::connect_endpoint(&endpoint, &token, "bench-control").expect("stream");
    let mut coalescer = Coalescer::new();
    let mut total_bytes = 0usize;
    let mut frames = 0u64;
    let mut chunks = 0u64;
    let mut chunk_sizes: Vec<usize> = Vec::new();
    let started = Instant::now();
    let mut last_report = started;
    let mut saw_exit = false;
    while !saw_exit
        && started.elapsed() < Duration::from_secs_f64(FLOOD_SECONDS)
        && total_bytes < FLOOD_BYTES
    {
        let frame = match stream.next_frame() {
            Ok(Some(frame)) => frame,
            Ok(None) => break,
            Err(error) => {
                eprintln!("stream ended: {error}");
                break;
            }
        };
        if let StreamFrame::Event(event) = &frame {
            if event["event"] == "exit" {
                saw_exit = true;
            }
            continue;
        }
        if let StreamFrame::Data(data) = frame {
            total_bytes += data.bytes.len();
            frames += 1;
            let now = Instant::now();
            if let Some(chunk) = coalescer.push(&data.bytes, now) {
                chunks += 1;
                chunk_sizes.push(chunk.bytes.len());
            }
            if let Some(chunk) = coalescer.poll_quiet(now) {
                chunks += 1;
                chunk_sizes.push(chunk.bytes.len());
            }
            if now.duration_since(last_report) >= Duration::from_secs(1) {
                last_report = now;
                let elapsed = started.elapsed().as_secs_f64();
                eprintln!(
                    "t={elapsed:.1}s bytes={total_bytes} frames={frames} chunks={chunks} \
                     MiB/s={:.2}",
                    (total_bytes as f64 / (1024.0 * 1024.0)) / elapsed
                );
            }
        }
    }
    if let Some(chunk) = coalescer.drain() {
        chunks += 1;
        chunk_sizes.push(chunk.bytes.len());
    }
    let elapsed = started.elapsed().as_secs_f64();
    let mib_per_second = (total_bytes as f64 / (1024.0 * 1024.0)) / elapsed;
    let max_chunk = chunk_sizes.iter().copied().max().unwrap_or(0);
    let min_chunk = chunk_sizes.iter().copied().min().unwrap_or(0);
    let avg_chunk = if chunk_sizes.is_empty() {
        0
    } else {
        chunk_sizes.iter().sum::<usize>() / chunk_sizes.len()
    };
    eprintln!(
        "RESULT daemon-stream-to-coalescer: {mib_per_second:.2} MiB/s over {elapsed:.2}s, \
         {total_bytes} bytes, {frames} frames, {chunks} chunks, chunk min/avg/max = \
         {min_chunk}/{avg_chunk}/{max_chunk} bytes, dropped={} gaps={}",
        coalescer.dropped_bytes(),
        coalescer.gap_events()
    );
    // Write a machine-readable record next to the evidence if the caller asked for it.
    if let Some(path) = std::env::var_os("CODEDON_BENCH_JSON") {
        let record = serde_json::json!({
            "harness": "crates/terminal/tests/throughput.rs",
            "measurement": "daemon binary-v1 stream -> frame decode -> coalescer (shell hop)",
            "mib_per_second": mib_per_second,
            "elapsed_seconds": elapsed,
            "bytes": total_bytes,
            "frames": frames,
            "chunks": chunks,
            "chunk_min": min_chunk,
            "chunk_avg": avg_chunk,
            "chunk_max": max_chunk,
            "dropped_bytes": coalescer.dropped_bytes(),
            "gap_events": coalescer.gap_events(),
            "dropped_frames": 0,
        });
        std::fs::write(path, serde_json::to_vec_pretty(&record).expect("json")).expect("write");
    }
    assert!(
        mib_per_second >= 10.0,
        "the daemon/coalescer hop must be at least 10 MB/s, measured {mib_per_second:.2} MiB/s"
    );
    assert!(min_chunk >= 1, "every flushed chunk is non-empty");
    assert_eq!(
        coalescer.gap_events(),
        0,
        "a draining consumer must not gap"
    );
}
