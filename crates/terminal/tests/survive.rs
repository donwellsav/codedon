//! The step-9 survive proof, against the **real** daemon binary.
//!
//! These tests spawn `vendor/terminald`'s built `codedon-terminald` and drive it exactly as the
//! shell does: control connection, binary-v1 stream, snapshot seeding, then a CLI read. They are
//! `#[ignore]`d because they need the daemon and CLI binaries built first; run them with
//! `pwsh -NoProfile -File tools/terminald-survive.ps1`, which builds the binaries, sets the paths,
//! and records the transcript. That is the gate evidence (G9-4/G9-10).
//!
//! What the tests prove, and what they do not:
//!
//! - **Prove**: a session created by a "UI" attachment keeps running when that attachment's sockets
//!   close (the shell process dying closes exactly these sockets); a `codedon-terminal` read sees
//!   the marker **while the UI is attached**; a relaunch reattaches the **same** `term-<ULID>` and
//!   the same incarnation; the snapshot still carries the earlier output; and DATA frames at or
//!   below the snapshot watermark are never forwarded (the double-print rule).
//! - **Do not prove**: a kernel-level reboot (the daemon is not a persistence layer, by design), or
//!   the WebView2 WebView hop (measured by `tools/bench-terminal-ipc`).

use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use codedon_model::TermSessionId;
use codedon_terminal::client::{
    ControlClient, CreateRequest, ListFilter, StreamClient, should_forward,
};
use codedon_terminal::frame::StreamFrame;
use codedon_terminal::layout::Geometry;

const MARKER: &str = "SURVIVE_MARKER_12345";

fn env_path(name: &str) -> std::path::PathBuf {
    let value = std::env::var_os(name).unwrap_or_else(|| {
        panic!(
            "{name} must be set; run tools/terminald-survive.ps1 (it builds the daemon and CLI and \
             sets both paths)"
        )
    });
    std::path::PathBuf::from(value)
}

struct Harness {
    dir: tempfile::TempDir,
    endpoint: String,
    token_path: std::path::PathBuf,
}

impl Harness {
    // The daemon is deliberately not waited on: it must outlive this harness, and `Drop` stops it
    // through the CLI before the temp directory is removed (clippy::zombie_processes is the point).
    #[allow(clippy::zombie_processes)]
    fn start() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let daemon_exe = env_path("CODEDON_TERMINALD_BIN");
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let endpoint = if cfg!(windows) {
            format!(
                r"\\.\pipe\codedon-terminald-survive-{}-{nanos}",
                std::process::id()
            )
        } else {
            dir.path()
                .join("terminald.sock")
                .to_string_lossy()
                .into_owned()
        };
        let token_path = dir.path().join("terminald.token");
        Command::new(&daemon_exe)
            .arg("--socket")
            .arg(&endpoint)
            .arg("--token")
            .arg(&token_path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn codedon-terminald");
        let deadline = Instant::now() + Duration::from_secs(10);
        while !token_path.exists() {
            assert!(
                Instant::now() < deadline,
                "the daemon never wrote its token"
            );
            std::thread::sleep(Duration::from_millis(25));
        }
        Self {
            dir,
            endpoint,
            token_path,
        }
    }

    fn token(&self) -> String {
        std::fs::read_to_string(&self.token_path)
            .expect("token")
            .trim()
            .to_string()
    }

    fn control(&self, client_id: &str) -> ControlClient {
        ControlClient::connect_endpoint(&self.endpoint, &self.token(), client_id)
            .expect("control connection")
    }

    fn stream(&self, client_id: &str) -> StreamClient {
        StreamClient::connect_endpoint(&self.endpoint, &self.token(), client_id)
            .expect("stream connection")
    }

    fn cli_read(&self, session: &TermSessionId) -> String {
        let cli = env_path("CODEDON_TERMINAL_CLI");
        let output = Command::new(&cli)
            .arg("--json")
            .arg("--socket")
            .arg(&self.endpoint)
            .arg("--token")
            .arg(&self.token_path)
            .arg("read")
            .arg(session.as_str())
            .output()
            .expect("run codedon-terminal read");
        assert!(
            output.status.success(),
            "codedon-terminal read failed: status {:?}\nstdout: {}\nstderr: {}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    fn cli(&self, args: &[&str]) -> std::process::Output {
        let cli = env_path("CODEDON_TERMINAL_CLI");
        Command::new(&cli)
            .arg("--socket")
            .arg(&self.endpoint)
            .arg("--token")
            .arg(&self.token_path)
            .args(args)
            .output()
            .expect("run codedon-terminal")
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = self.cli(&["daemon", "stop", "--timeout", "3"]);
        let _ = &self.dir;
    }
}

fn marker_command() -> String {
    if cfg!(windows) {
        format!("cmd /c \"echo {MARKER} && ping -n 120 127.0.0.1 >nul\"")
    } else {
        format!("sh -c 'echo {MARKER}; sleep 120'")
    }
}

fn read_until_marker(stream: &mut StreamClient, session: &TermSessionId) -> Vec<u8> {
    let deadline = Instant::now() + Duration::from_secs(25);
    let mut collected = Vec::new();
    while Instant::now() < deadline {
        match stream.next_frame().expect("stream frame") {
            Some(StreamFrame::Data(data)) => {
                assert_eq!(data.session_id, session.as_str());
                collected.extend_from_slice(&data.bytes);
                if String::from_utf8_lossy(&collected).contains(MARKER) {
                    return collected;
                }
            }
            Some(StreamFrame::Event(event)) => {
                assert_ne!(
                    event["event"], "exit",
                    "the session exited before the marker"
                );
            }
            None => break,
        }
    }
    panic!(
        "marker not seen on the stream, got: {:?}",
        String::from_utf8_lossy(&collected)
    );
}

#[test]
#[ignore = "requires built daemon + CLI binaries; run tools/terminald-survive.ps1"]
fn close_the_ui_then_read_with_the_cli_then_reattach_the_same_session() {
    let harness = Harness::start();
    let session = TermSessionId::mint();
    let geometry = Geometry::new(100, 30).expect("geometry");

    // ── attach as the UI ─────────────────────────────────────────────────────────────────────
    let mut control = harness.control("survive-shell");
    let created = control
        .create_or_attach(&CreateRequest {
            command: Some(marker_command()),
            ..CreateRequest::shell(
                session.clone(),
                geometry,
                Some(harness.dir.path().to_string_lossy().into_owned()),
            )
        })
        .expect("createOrAttach");
    assert!(created.is_new, "the first attach must create the session");
    assert!(!created.incarnation_id.is_empty());
    let mut stream = harness.stream("survive-shell");
    stream.set_session_hint(session.clone());
    read_until_marker(&mut stream, &session);

    // ── a CLI read sees the marker WHILE the UI is attached (multi-client, G9-10) ─────────────
    let while_attached = harness.cli_read(&session);
    assert!(
        while_attached.contains(MARKER),
        "the CLI must read the marker while the UI is attached:\n{while_attached}"
    );

    // ── snapshot before the UI goes away, for the double-print watermark ─────────────────────
    let snapshot = control.snapshot(&session).expect("snapshot");
    let watermark = snapshot.output_sequence.expect("snapshot watermark");

    // ── close the UI: the shell process dying closes exactly these sockets ───────────────────
    drop(stream);
    drop(control);
    std::thread::sleep(Duration::from_millis(300));
    let after_close = harness.cli_read(&session);
    assert!(
        after_close.contains(MARKER),
        "the session must survive the UI close:\n{after_close}"
    );

    // ── relaunch: same session id, same incarnation, earlier output present ───────────────────
    let mut relaunch = harness.control("survive-shell-relaunch");
    let reattached = relaunch
        .create_or_attach(&CreateRequest::shell(session.clone(), geometry, None))
        .expect("reattach");
    assert!(
        !reattached.is_new,
        "the relaunch must reattach the existing session, not create a second one"
    );
    assert_eq!(
        reattached.incarnation_id, created.incarnation_id,
        "the same session means the same incarnation"
    );
    let snapshot = reattached.snapshot.expect("reattach snapshot");
    let seed = codedon_terminal::client::restore_seed(&snapshot);
    assert!(
        seed.contains(MARKER),
        "the snapshot must still contain the earlier output"
    );
    // The double-print rule: a frame at the watermark is never forwarded.
    assert!(!should_forward(watermark, Some(watermark)));
    let mut stream = harness.stream("survive-shell-relaunch");
    let mut forwarded_at_or_below = 0usize;
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        match stream.next_frame().expect("frame") {
            Some(StreamFrame::Data(data)) => {
                if !should_forward(data.sequence, Some(watermark)) {
                    forwarded_at_or_below += 1;
                }
            }
            Some(StreamFrame::Event(_)) | None => break,
        }
    }
    assert_eq!(
        forwarded_at_or_below, 0,
        "no DATA frame at or below the snapshot watermark may be forwarded"
    );

    // Exactly one session with this id exists after the relaunch.
    let listed = harness
        .control("survive-sessions-list")
        .list_sessions(&ListFilter {
            include_exited: true,
            ..ListFilter::all()
        })
        .expect("list");
    assert_eq!(
        listed
            .iter()
            .filter(|row| row.session_id == session.as_str())
            .count(),
        1,
        "reattaching must not create a second session with the same id"
    );

    // Close the tab (fenced kill), then leave the harness to stop the daemon.
    let outcome = relaunch
        .kill(&session, Some(&created.incarnation_id))
        .expect("kill");
    assert_eq!(
        outcome,
        codedon_terminal::client::KillOutcome::Ended,
        "the fenced kill must end the session"
    );
}

#[test]
#[ignore = "requires built daemon + CLI binaries; run tools/terminald-survive.ps1"]
fn ui_input_reaches_the_pty_and_survives_the_ui_connection_dying() {
    let harness = Harness::start();
    let session = TermSessionId::mint();
    let geometry = Geometry::new(80, 24).expect("geometry");
    let mut control = harness.control("survive-kill-shell");
    control
        .create_or_attach(&CreateRequest::shell(session.clone(), geometry, None))
        .expect("create an interactive shell");
    // Let the shell print its prompt before typing.
    std::thread::sleep(Duration::from_millis(1500));
    control
        .write(&session, "echo UI_INPUT_MARKER_67890\r")
        .expect("write input");
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut seen = false;
    while Instant::now() < deadline && !seen {
        let text = harness.cli_read(&session);
        seen = text.contains("UI_INPUT_MARKER_67890");
        if !seen {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    assert!(seen, "the typed marker must reach the PTY and be readable");
    // Drop the UI's control connection without detaching: the daemon must keep the session.
    drop(control);
    std::thread::sleep(Duration::from_millis(300));
    let after_kill = harness.cli_read(&session);
    assert!(
        after_kill.contains("UI_INPUT_MARKER_67890"),
        "the session must keep running after the UI connection dies:\n{after_kill}"
    );
    // The CLI's list still reports the session alive.
    let list = harness.cli(&["--json", "list"]);
    assert!(list.status.success());
    let text = String::from_utf8_lossy(&list.stdout).into_owned();
    assert!(
        text.contains(session.as_str()) && text.contains("running"),
        "the daemon must still report the session running: {text}"
    );
}
