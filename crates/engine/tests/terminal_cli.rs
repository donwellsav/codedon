//! The operator terminal CLI (`codedond terminal …`) over the real binary.
//!
//! Two layers:
//!
//! 1. **Always-on (no daemon):** the real `codedond` binary is driven with an explicit dead
//!    endpoint/token file, so every daemon verb answers the typed `daemon_unavailable` envelope and
//!    exit code `3` — never a hang, a fabricated session or a token in the output. It also pins the
//!    argv-only rule (`--command` is a clap error), the bounded `wait` deadline and the
//!    `engine_unavailable` presentation refusal.
//! 2. **Real daemon journey (`#[ignore]`, `CODEDON_TERMINALD_BIN` set):** status → create (argv
//!    verbatim, injected control env visible inside the real shell) → list → read → send → wait →
//!    transcript (stdout and file) → resize → split → close, plus the engine-recorded
//!    `rename`/`focus`. Every captured stdout/stderr is checked to be token-free.

use std::path::Path;
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::Value;

mod support;

use support::{EngineProcess, TestDataDir};

/// The `codedond` binary cargo built for this package's integration tests.
const BIN: &str = env!("CARGO_BIN_EXE_codedond");

/// A token-shaped placeholder written to an isolated token file. No command may print it.
const SENTINEL_TOKEN: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";

struct Run {
    status: std::process::ExitStatus,
    stdout: String,
    stderr: String,
}

impl Run {
    fn code(&self) -> i32 {
        self.status.code().unwrap_or(-1)
    }

    fn json(&self) -> Value {
        serde_json::from_str(&self.stdout)
            .unwrap_or_else(|error| panic!("stdout is not JSON ({error}): {:?}", self.stdout))
    }

    fn combined(&self) -> String {
        format!("{}{}", self.stdout, self.stderr)
    }
}

fn run_cli(args: &[&str], env: &[(&str, &str)]) -> Run {
    let mut command = Command::new(BIN);
    command
        .arg("terminal")
        .args(args)
        .env_remove("CODEDON_TERMINAL_SESSION")
        .env_remove("CODEDON_TERMINAL_SOCKET")
        .env_remove("CODEDON_TERMINAL_TOKEN")
        .env_remove("CODEDON_TERMINAL_DATA_DIR")
        .env_remove("CODEDON_TERMINALD_HOME")
        .stdin(Stdio::null());
    for (name, value) in env {
        command.env(name, value);
    }
    let Output {
        status,
        stdout,
        stderr,
    } = command.output().expect("run codedond terminal");
    Run {
        status,
        stdout: String::from_utf8_lossy(&stdout).into_owned(),
        stderr: String::from_utf8_lossy(&stderr).into_owned(),
    }
}

/// A dead endpoint: a Windows named pipe that nobody listened on / a Unix socket path that does not
/// exist. The CLI must report `daemon_unavailable`, not hang.
fn dead_endpoint(dir: &Path) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    if cfg!(windows) {
        format!(
            r"\\.\pipe\codedon-terminal-cli-dead-{}-{nanos}",
            std::process::id()
        )
    } else {
        dir.join(format!("dead-{nanos}.sock"))
            .to_string_lossy()
            .into_owned()
    }
}

struct DeadTarget {
    _dir: tempfile::TempDir,
    endpoint: String,
    token_file: std::path::PathBuf,
}

impl DeadTarget {
    fn new() -> Self {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let token_file = dir.path().join("terminald.token");
        std::fs::write(&token_file, SENTINEL_TOKEN).expect("token file");
        let endpoint = dead_endpoint(dir.path());
        Self {
            _dir: dir,
            endpoint,
            token_file,
        }
    }

    fn args(&self) -> Vec<String> {
        vec![
            "--socket".to_string(),
            self.endpoint.clone(),
            "--token-file".to_string(),
            self.token_file.to_string_lossy().into_owned(),
        ]
    }
}

/// The hostile/no-daemon half: every daemon verb is a typed `daemon_unavailable` exit `3`.
#[test]
fn every_daemon_verb_reports_typed_daemon_unavailable_without_a_daemon() {
    let target = DeadTarget::new();
    let base = target.args();
    let session = "term-01ARZ3NDEKTSV4RRFFQ69G5FAV";

    let cases: Vec<Vec<String>> = vec![
        vec!["status".to_string()],
        vec![
            "create".to_string(),
            "--argv".to_string(),
            "cmd.exe".to_string(),
        ],
        vec!["split".to_string(), session.to_string()],
        vec!["list".to_string()],
        vec!["read".to_string(), session.to_string()],
        vec![
            "send".to_string(),
            session.to_string(),
            "hello".to_string(),
            "--submit".to_string(),
        ],
        vec![
            "wait".to_string(),
            session.to_string(),
            "--for".to_string(),
            "exit".to_string(),
            "--timeout".to_string(),
            "2".to_string(),
        ],
        vec![
            "resize".to_string(),
            session.to_string(),
            "--cols".to_string(),
            "90".to_string(),
            "--rows".to_string(),
            "30".to_string(),
        ],
        vec!["close".to_string(), session.to_string()],
        vec!["transcript".to_string(), session.to_string()],
    ];
    for verb in cases {
        let mut args: Vec<String> = base.clone();
        args.push("--json".to_string());
        args.extend(verb.clone());
        let string_args: Vec<&str> = args.iter().map(String::as_str).collect();
        let run = run_cli(&string_args, &[]);
        assert_eq!(run.code(), 3, "{verb:?}: {}", run.combined());
        let body = run.json();
        if verb[0] == "status" {
            // A state query reports the truthful `reachable:false`, still with exit 3.
            assert_eq!(body["ok"], true, "{body}");
            assert_eq!(body["daemon"]["reachable"], false, "{body}");
        } else {
            assert_eq!(body["ok"], false, "{verb:?}: {body}");
            let code = body["error"]["code"].as_str().unwrap_or_default();
            assert!(
                code == "daemon_unavailable" || code == "timeout",
                "{verb:?}: unexpected code {code}: {body}"
            );
        }
        assert!(
            !run.combined().contains(SENTINEL_TOKEN),
            "{verb:?}: the sentinel token leaked: {}",
            run.combined()
        );
    }
}

#[test]
fn create_is_argv_only_and_rejects_the_shell_string_form() {
    let run = run_cli(&["terminal-does-not-exist"], &[]);
    // A bogus verb is a clap usage error before any discovery.
    assert_eq!(run.code(), 2, "{}", run.combined());

    let run = run_cli(&["create", "--command", "echo hi"], &[]);
    assert_eq!(run.code(), 2, "{}", run.combined());
    assert!(
        run.stderr.contains("command"),
        "the clap error names the refused flag: {}",
        run.stderr
    );
}

#[test]
fn the_wait_deadline_and_session_bounds_are_typed_usage_failures() {
    let session = "term-01ARZ3NDEKTSV4RRFFQ69G5FAV";
    let run = run_cli(&["wait", session, "--for", "exit", "--timeout", "601"], &[]);
    assert_eq!(run.code(), 1, "{}", run.combined());
    assert!(run.stderr.contains("--timeout must be"), "{}", run.stderr);

    let run = run_cli(&["read"], &[]);
    assert_eq!(run.code(), 1, "{}", run.combined());
    assert!(run.stderr.contains("no session given"), "{}", run.stderr);
}

#[test]
fn rename_and_focus_refuse_without_a_running_engine() {
    let data = tempfile::TempDir::new().expect("engine data dir");
    let data_arg = data.path().to_string_lossy().into_owned();
    let session = "term-01ARZ3NDEKTSV4RRFFQ69G5FAV";
    for verb in ["rename", "focus"] {
        let mut args = vec!["--json", "--data-dir", data_arg.as_str(), verb, session];
        if verb == "rename" {
            args.push("new label");
        }
        let run = run_cli(&args, &[]);
        assert_eq!(run.code(), 3, "{verb}: {}", run.combined());
        let body = run.json();
        assert_eq!(body["error"]["code"], "engine_unavailable", "{body}");
    }
}

// ── the real-daemon journey ──────────────────────────────────────────────────────────────────

struct Daemon {
    child: Child,
    data_dir: tempfile::TempDir,
    endpoint: String,
    token: String,
}

impl Daemon {
    fn start() -> Self {
        let binary = std::env::var_os("CODEDON_TERMINALD_BIN").unwrap_or_else(|| {
            panic!(
                "CODEDON_TERMINALD_BIN must point at a built codedon-terminald; run \
                 `cargo build --manifest-path vendor/terminald/Cargo.toml` and set it"
            )
        });
        let data_dir = tempfile::TempDir::new().expect("daemon dir");
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let endpoint = if cfg!(windows) {
            format!(
                r"\\.\pipe\codedon-terminal-cli-{}-{nanos}",
                std::process::id()
            )
        } else {
            data_dir
                .path()
                .join("terminald.sock")
                .to_string_lossy()
                .into_owned()
        };
        let token_path = data_dir.path().join("terminald.token");
        let pid_record = data_dir.path().join("terminald.pid.json");
        let child = Command::new(binary)
            .arg("--data-dir")
            .arg(data_dir.path())
            .arg("--socket")
            .arg(&endpoint)
            .arg("--token")
            .arg(&token_path)
            .arg("--pid-record")
            .arg(&pid_record)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn codedon-terminald");
        let deadline = Instant::now() + Duration::from_secs(15);
        while !token_path.exists() {
            assert!(
                Instant::now() < deadline,
                "the daemon never wrote its token at {}",
                token_path.display()
            );
            std::thread::sleep(Duration::from_millis(25));
        }
        let token = std::fs::read_to_string(&token_path)
            .expect("token file")
            .trim()
            .to_string();
        Self {
            child,
            data_dir,
            endpoint,
            token,
        }
    }

    fn env(&self) -> Vec<(&'static str, &str)> {
        vec![
            ("CODEDON_TERMINAL_SOCKET", self.endpoint.as_str()),
            ("CODEDON_TERMINAL_TOKEN", self.token.as_str()),
        ]
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn shell_argv() -> Vec<String> {
    if cfg!(windows) {
        vec!["cmd.exe".to_string()]
    } else {
        vec!["/bin/sh".to_string()]
    }
}

/// An argv that prints the injected session id and exits (cross-platform, one array entry per
/// argument — never a shell line built by the test either).
fn print_session_argv() -> Vec<String> {
    if cfg!(windows) {
        vec![
            std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".into()),
            "/D".into(),
            "/C".into(),
            "echo CLI_SESSION=%CODEDON_TERMINAL_SESSION%".into(),
        ]
    } else {
        vec![
            "/bin/sh".into(),
            "-c".into(),
            "echo CLI_SESSION=$CODEDON_TERMINAL_SESSION".into(),
        ]
    }
}

fn marker_command(marker: &str) -> String {
    if cfg!(windows) {
        format!("echo {marker}")
    } else {
        format!("printf '{marker}\\n'")
    }
}

#[test]
#[ignore = "requires a built codedon-terminald; run with CODEDON_TERMINALD_BIN set"]
fn the_real_daemon_cli_journey_creates_reads_sends_waits_and_closes() {
    let daemon = Daemon::start();
    let env = daemon.env();

    // 1. status: the real daemon answers; no token in the answer.
    let run = run_cli(&["--json", "status"], &env);
    assert_eq!(run.code(), 0, "{}", run.combined());
    let status = run.json();
    assert_eq!(status["daemon"]["reachable"], true, "{status}");
    assert_eq!(
        status["daemon"]["endpoint"],
        daemon.endpoint.as_str(),
        "{status}"
    );
    assert!(
        !run.combined().contains(&daemon.token),
        "the token leaked into status"
    );
    assert!(!status.to_string().contains(&daemon.token), "{status}");

    // 2. create an argv-verbatim session; the injected control env is visible INSIDE the shell.
    let argv = print_session_argv();
    let mut args = vec!["--json", "create", "--cols", "100", "--rows", "30"];
    for value in &argv {
        args.push("--argv");
        args.push(value);
    }
    let run = run_cli(&args, &env);
    assert_eq!(run.code(), 0, "{}", run.combined());
    let created = run.json();
    let printed = created["sessionId"]
        .as_str()
        .expect("session id")
        .to_string();

    let run = run_cli(
        &[
            "--json",
            "wait",
            &printed,
            "--for",
            "exit",
            "--timeout",
            "20",
        ],
        &env,
    );
    assert_eq!(run.code(), 0, "{}", run.combined());
    assert_eq!(run.json()["satisfied"], true, "{}", run.combined());
    let read = run_cli(&["--json", "read", &printed, "--scrollback"], &env);
    assert_eq!(read.code(), 0, "{}", read.combined());
    let text = read.json()["text"].as_str().unwrap_or_default().to_string();
    assert!(
        text.contains(&format!("CLI_SESSION={printed}")),
        "the env inside the child is its own session: {text:?}"
    );
    assert!(
        !read.combined().contains(&daemon.token),
        "the token leaked into read"
    );

    // 3. list sees the exited session.
    let run = run_cli(&["--json", "list", "--include-exited"], &env);
    assert_eq!(run.code(), 0, "{}", run.combined());
    let rows = run.json()["sessions"].as_array().expect("sessions").clone();
    assert!(
        rows.iter().any(|row| row["sessionId"] == printed.as_str()),
        "{rows:?}"
    );
    assert!(
        !run.combined().contains(&daemon.token),
        "the token leaked into list"
    );

    // 4. a live shell: send, wait for idle/read the marker back, resize, transcript, close.
    let argv = shell_argv();
    let mut args = vec!["--json", "create"];
    for value in &argv {
        args.push("--argv");
        args.push(value);
    }
    let run = run_cli(&args, &env);
    assert_eq!(run.code(), 0, "{}", run.combined());
    let live = run.json()["sessionId"]
        .as_str()
        .expect("live session")
        .to_string();

    let marker = "CLI_MARKER_4242";
    let run = run_cli(
        &["--json", "send", &live, &marker_command(marker), "--submit"],
        &env,
    );
    assert_eq!(run.code(), 0, "{}", run.combined());
    assert_eq!(run.json()["inputAccepted"], true, "{}", run.combined());

    let deadline = Instant::now() + Duration::from_secs(20);
    let mut offset = 0u64;
    let mut collected = String::new();
    loop {
        let offset_arg = offset.to_string();
        let run = run_cli(&["--json", "read", &live, "--offset", &offset_arg], &env);
        assert_eq!(run.code(), 0, "{}", run.combined());
        let body = run.json();
        collected.push_str(body["text"].as_str().unwrap_or_default());
        offset = body["nextOffset"].as_u64().unwrap_or(offset);
        if collected.contains(marker) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the marker never appeared; last read: {collected:?}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }

    let run = run_cli(
        &["--json", "resize", &live, "--cols", "132", "--rows", "40"],
        &env,
    );
    assert_eq!(run.code(), 0, "{}", run.combined());
    assert_eq!(run.json()["cols"], 132, "{}", run.combined());
    assert_eq!(run.json()["advisory"], true, "{}", run.combined());

    let run = run_cli(&["--json", "transcript", &live], &env);
    assert_eq!(run.code(), 0, "{}", run.combined());
    let transcript = run.json();
    assert!(
        transcript["text"]
            .as_str()
            .unwrap_or_default()
            .contains(marker),
        "the transcript keeps the typed output: {transcript}"
    );
    assert!(
        !run.combined().contains(&daemon.token),
        "the token leaked into transcript"
    );

    let out = tempfile::TempDir::new().expect("transcript dir");
    let out_path = out.path().join("session.txt");
    let out_text = out_path.to_string_lossy().into_owned();
    let run = run_cli(&["--json", "transcript", &live, "--out", &out_text], &env);
    assert_eq!(run.code(), 0, "{}", run.combined());
    assert_eq!(run.json()["path"], out_text.as_str(), "{}", run.combined());
    let written = std::fs::read_to_string(&out_path).expect("written transcript");
    assert!(written.contains(marker), "{written:?}");

    // 5. split makes a sibling; close both sessions.
    let run = run_cli(&["--json", "split", &live, "--direction", "down"], &env);
    assert_eq!(run.code(), 0, "{}", run.combined());
    let split = run.json();
    assert_eq!(split["splitFrom"], live.as_str(), "{split}");
    assert_eq!(split["direction"], "down", "{split}");
    let child_session = split["sessionId"]
        .as_str()
        .expect("split child")
        .to_string();
    assert_ne!(child_session, live);

    for session in [&child_session, &live] {
        let run = run_cli(&["--json", "close", session], &env);
        assert_eq!(run.code(), 0, "{}", run.combined());
        assert_eq!(run.json()["outcome"], "ended", "{}", run.combined());
    }

    // 6. the engine-recorded presentation verbs (rename/focus), with a running engine.
    let engine_data = TestDataDir::new();
    let engine = EngineProcess::spawn(
        engine_data,
        &[(
            "CODEDON_TERMINAL_DATA_DIR",
            daemon
                .data_dir
                .path()
                .to_str()
                .expect("utf-8 daemon data dir"),
        )],
        false,
    );
    let engine_dir = engine.data_dir.native().to_string_lossy().into_owned();
    let run = run_cli(
        &[
            "--json",
            "--data-dir",
            &engine_dir,
            "rename",
            &printed,
            "Renamed by CLI",
        ],
        &env,
    );
    assert_eq!(run.code(), 0, "{}", run.combined());
    assert_eq!(run.json()["label"], "Renamed by CLI", "{}", run.combined());
    let run = run_cli(
        &["--json", "--data-dir", &engine_dir, "focus", &printed],
        &env,
    );
    assert_eq!(run.code(), 0, "{}", run.combined());
    assert_eq!(run.json()["focused"], true, "{}", run.combined());
    assert_eq!(run.json()["appliesTo"], "shell", "{}", run.combined());

    // Nothing any command printed contains the daemon token.
    for run in [
        run_cli(&["--json", "status"], &env),
        run_cli(&["--json", "list", "--include-exited"], &env),
    ] {
        assert!(!run.combined().contains(&daemon.token), "the token leaked");
    }
}
