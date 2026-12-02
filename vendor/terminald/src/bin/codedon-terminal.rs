// Adapted from Orca (MIT), native/orca-terminal-host, commit bea9cdd3be.
// Copyright (c) 2026 Lovecast Inc. See LICENSES/orca-MIT.txt.
//
// codedon-terminal — the operator/agent client for codedon-terminald.
//
// Upstream's daemon was driven only by Orca's Electron app. This client is codedon's own: it
// speaks the same authenticated local IPC protocol (Hello → RPC over NDJSON on a `control`
// connection, protocol version from the library) and exposes the daemon's contract as a small
// command line. It shares the crate's endpoint, framing and protocol code, so a protocol change
// cannot drift between the two binaries.
//
// Commands: daemon start|stop|status, list, create, read, send, wait, close. `--json` on every
// command. Exit codes: 0 ok, 1 usage/error, 2 no daemon, 3 session not found, 4 timeout.

use codedon_terminald::cli::{
    default_data_dir, default_endpoint, default_log_path, default_pid_path, default_token_path,
};
use codedon_terminald::endpoint::{connect_endpoint, DaemonReadHalf, DaemonWriteHalf};
use codedon_terminald::framing::{read_bounded_line, write_ndjson_line, MAX_FRAME_BYTES};
use codedon_terminald::protocol::{DaemonPidRecord, PROTOCOL_MINOR, PROTOCOL_VERSION};
use serde_json::{json, Value};
use std::fs::{self, OpenOptions};
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::process::{ExitCode, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use uuid::Uuid;

const EXIT_OK: u8 = 0;
const EXIT_ERROR: u8 = 1;
const EXIT_NO_DAEMON: u8 = 2;
const EXIT_NOT_FOUND: u8 = 3;
const EXIT_TIMEOUT: u8 = 4;

const DEFAULT_COLS: u16 = 80;
const DEFAULT_ROWS: u16 = 24;
const DEFAULT_WAIT_TIMEOUT: Duration = Duration::from_secs(30);
const DEFAULT_IDLE_MS: u64 = 500;
const POLL_INTERVAL: Duration = Duration::from_millis(100);
const START_TIMEOUT: Duration = Duration::from_secs(10);
const STOP_TIMEOUT: Duration = Duration::from_secs(10);

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    match run(&argv) {
        Ok(code) => ExitCode::from(code),
        Err(err) => {
            eprintln!("codedon-terminal: {}", err.message());
            ExitCode::from(err.code())
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Errors and exit codes
// ---------------------------------------------------------------------------------------------

#[derive(Debug)]
enum CliError {
    Usage(String),
    Io(String),
    Protocol(String),
    NoDaemon(String),
    NotFound(String),
    Timeout(String),
}

impl CliError {
    fn code(&self) -> u8 {
        match self {
            Self::Usage(_) | Self::Io(_) | Self::Protocol(_) => EXIT_ERROR,
            Self::NoDaemon(_) => EXIT_NO_DAEMON,
            Self::NotFound(_) => EXIT_NOT_FOUND,
            Self::Timeout(_) => EXIT_TIMEOUT,
        }
    }

    fn message(&self) -> String {
        match self {
            Self::Usage(m) | Self::Io(m) | Self::Protocol(m) | Self::NoDaemon(m) => m.clone(),
            Self::NotFound(m) => format!("{m} (session not found)"),
            Self::Timeout(m) => format!("{m} (timed out)"),
        }
    }
}

impl std::fmt::Display for CliError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message())
    }
}

type Result<T> = std::result::Result<T, CliError>;

/// Maps a daemon error string onto a client exit code.
fn classify_daemon_error(message: &str) -> CliError {
    if message.contains("not found") || message.contains("not been") {
        CliError::NotFound(message.to_string())
    } else {
        CliError::Protocol(message.to_string())
    }
}

// ---------------------------------------------------------------------------------------------
// Argument parsing
// ---------------------------------------------------------------------------------------------

struct Global {
    json: bool,
    data_dir: PathBuf,
    socket: Option<String>,
    token: Option<PathBuf>,
    pid_record: Option<PathBuf>,
    help: bool,
    version: bool,
}

fn split_globals(argv: &[String]) -> Result<(Global, Vec<String>)> {
    let mut global = Global {
        json: false,
        data_dir: default_data_dir(),
        socket: None,
        token: None,
        pid_record: None,
        help: false,
        version: false,
    };
    let mut rest = Vec::new();
    let mut passthrough = false;
    let mut i = 0;
    while i < argv.len() {
        let arg = argv[i].as_str();
        if passthrough {
            rest.push(argv[i].clone());
            i += 1;
            continue;
        }
        match arg {
            "--json" => {
                global.json = true;
                i += 1;
            }
            "--help" | "-h" => {
                global.help = true;
                i += 1;
            }
            "--version" => {
                global.version = true;
                i += 1;
            }
            "--" => {
                passthrough = true;
                i += 1;
            }
            "--data-dir" | "--socket" | "--token" | "--pid-record" => {
                let value = argv
                    .get(i + 1)
                    .ok_or_else(|| CliError::Usage(format!("missing value for {arg}")))?;
                match arg {
                    "--data-dir" => global.data_dir = PathBuf::from(value),
                    "--socket" => global.socket = Some(value.clone()),
                    "--token" => global.token = Some(PathBuf::from(value)),
                    _ => global.pid_record = Some(PathBuf::from(value)),
                }
                i += 2;
            }
            _ => {
                rest.push(argv[i].clone());
                i += 1;
            }
        }
    }
    Ok((global, rest))
}

/// Resolves the endpoint/token/pid paths for one client invocation.
struct ClientConfig {
    data_dir: PathBuf,
    socket: String,
    token_path: PathBuf,
    pid_path: PathBuf,
}

impl ClientConfig {
    fn resolve(global: &Global) -> Self {
        let data_dir = global.data_dir.clone();
        let pid_path = global
            .pid_record
            .clone()
            .unwrap_or_else(|| default_pid_path(&data_dir));
        // A daemon records the endpoint and token file it actually used in its pid record, so a
        // client that only knows the data directory can still find a daemon started with
        // non-default paths. Explicit flags always win over the record.
        let record = read_pid_record(&pid_path);
        let socket = global
            .socket
            .clone()
            // An explicit environment override beats the pid record: it is how a second
            // profile (or a capture/proof harness) keeps its daemon on its own endpoint.
            .or_else(codedon_terminald::cli::endpoint_from_env)
            .or_else(|| {
                record
                    .as_ref()
                    .and_then(|record| record.endpoint.clone())
                    .filter(|endpoint| !endpoint.is_empty())
            })
            .unwrap_or_else(|| default_endpoint(&data_dir));
        let token_path = global
            .token
            .clone()
            .or_else(|| {
                record
                    .as_ref()
                    .and_then(|record| record.token_path.clone())
                    .map(PathBuf::from)
                    .filter(|path| !path.as_os_str().is_empty())
            })
            .unwrap_or_else(|| default_token_path(&data_dir));
        Self {
            data_dir,
            socket,
            token_path,
            pid_path,
        }
    }

    fn log_path(&self) -> PathBuf {
        default_log_path(&self.data_dir)
    }

    fn read_token(&self) -> Result<String> {
        let raw = fs::read_to_string(&self.token_path).map_err(|_| {
            CliError::NoDaemon(format!(
                "no daemon: token file {} is missing; run `codedon-terminal daemon start`",
                self.token_path.display()
            ))
        })?;
        let token = raw.trim().to_string();
        if token.is_empty() {
            return Err(CliError::NoDaemon(format!(
                "no daemon: token file {} is empty; run `codedon-terminal daemon start`",
                self.token_path.display()
            )));
        }
        Ok(token)
    }
}

fn usage() -> &'static str {
    r#"codedon-terminal — client for the codedon terminal daemon (codedon-terminald)

USAGE:
  codedon-terminal [--json] [--data-dir <dir>] [--socket <path>] [--token <path>] <command>
  codedon-terminal daemon start [--foreground] [--timeout <secs>]
  codedon-terminal daemon stop  [--timeout <secs>]
  codedon-terminal daemon status
  codedon-terminal list [--include-exited] [--workspace <ws-...>] [--include-untagged]
  codedon-terminal create [--cwd <dir>] [--cols <n>] [--rows <n>] [--command <cmd>]
                          [--shell <path>] [--env K=V]... [--id <id>] [--workspace <ws-...>]
  codedon-terminal read <id> [--offset <n>] [--limit <n>] [--scrollback] [--ansi] [--pending]
  codedon-terminal send <id> [<text>...] [--submit] [--interrupt]
  codedon-terminal wait <id> --for exit|idle|attention [--timeout <secs>] [--idle-ms <ms>]
  codedon-terminal close <id>

GLOBAL:
  --json              one JSON object per command on stdout
  --data-dir <dir>    data directory (default $CODEDON_TERMINALD_HOME or the OS state dir)
  --socket <path>     endpoint override (Unix socket path / Windows named pipe)
  --token <path>      auth token file override
  --pid-record <path> daemon pid record override

WORKSPACE (protocol minor >= 2):
  --workspace <ws-...>  create: tag the session; list: only that workspace's sessions
  --include-untagged    list: also show sessions created before the tag existed

EXIT CODES:
  0 ok   1 usage or protocol error   2 no daemon   3 session not found   4 timeout

NOTE: `--json`, `--data-dir`, `--socket`, `--token` and `--pid-record` are recognised anywhere;
put `--` before literal text that starts with `-` (e.g. `send s1 -- --help`)."#
}

fn run(argv: &[String]) -> Result<u8> {
    let (global, rest) = split_globals(argv)?;
    if global.version {
        println!("codedon-terminal {}", env!("CARGO_PKG_VERSION"));
        return Ok(EXIT_OK);
    }
    if global.help || rest.is_empty() {
        println!("{}", usage());
        return Ok(if global.help { EXIT_OK } else { EXIT_ERROR });
    }
    let config = ClientConfig::resolve(&global);
    let command = rest[0].as_str();
    let args = &rest[1..];
    match command {
        "daemon" => cmd_daemon(&global, &config, args),
        "list" | "ls" => cmd_list(&global, &config, args),
        "create" | "new" => cmd_create(&global, &config, args),
        "read" => cmd_read(&global, &config, args),
        "send" | "write" => cmd_send(&global, &config, args),
        "wait" => cmd_wait(&global, &config, args),
        "close" | "kill" => cmd_close(&global, &config, args),
        other => Err(CliError::Usage(format!(
            "unknown command `{other}`; run `codedon-terminal --help`"
        ))),
    }
}

// ---------------------------------------------------------------------------------------------
// Control connection
// ---------------------------------------------------------------------------------------------

struct Control {
    reader: BufReader<DaemonReadHalf>,
    writer: DaemonWriteHalf,
    hello: Value,
    next_id: u64,
}

impl Control {
    /// Connects, authenticates and returns the daemon's Hello response.
    fn open(config: &ClientConfig) -> Result<Self> {
        let token = config.read_token()?;
        let stream = connect_endpoint(&config.socket).map_err(|err| {
            CliError::NoDaemon(format!(
                "no daemon listening at {} ({err}); run `codedon-terminal daemon start`",
                config.socket
            ))
        })?;
        let (read_half, write_half) = stream
            .into_split()
            .map_err(|err| CliError::Io(format!("split daemon connection: {err}")))?;
        let mut control = Self {
            reader: BufReader::new(read_half),
            writer: write_half,
            hello: Value::Null,
            next_id: 0,
        };
        let client_id = format!("codedon-terminal-{}-{}", std::process::id(), short_id());
        let hello = json!({
            "type": "hello",
            "version": PROTOCOL_VERSION,
            // codedon P7: the minor we understand. An old daemon ignores the field and answers
            // without `protocolMinor`, which a client reads as minor 0.
            "protocolMinor": PROTOCOL_MINOR,
            "token": token,
            "clientId": client_id,
            "role": "control",
        });
        write_ndjson_line(&mut control.writer, &hello)
            .map_err(|err| CliError::Io(format!("write hello: {err}")))?;
        let reply = control.read_json_line()?;
        if reply["ok"] != Value::Bool(true) {
            let message = reply["error"]
                .as_str()
                .unwrap_or("unknown error")
                .to_string();
            if message.contains("authentication") || message.contains("token") {
                return Err(CliError::NoDaemon(format!(
                    "no daemon: {} rejected the token ({message}); the token file {} may be stale",
                    config.socket,
                    config.token_path.display()
                )));
            }
            return Err(CliError::Protocol(format!(
                "daemon refused hello: {message}"
            )));
        }
        control.hello = reply;
        Ok(control)
    }

    fn read_json_line(&mut self) -> Result<Value> {
        let mut buf = Vec::new();
        let line = read_bounded_line(&mut self.reader, &mut buf, MAX_FRAME_BYTES)
            .map_err(|err| CliError::Io(format!("read from daemon: {err}")))?;
        let line =
            line.ok_or_else(|| CliError::Protocol("daemon closed the connection".to_string()))?;
        serde_json::from_str(line.trim())
            .map_err(|err| CliError::Protocol(format!("invalid JSON from daemon: {err}")))
    }

    /// Sends one RPC and waits for the response with the matching id.
    fn call(&mut self, req_type: &str, payload: Value) -> Result<Value> {
        self.next_id += 1;
        let id = format!("c{}", self.next_id);
        let envelope = json!({ "id": id, "type": req_type, "payload": payload });
        write_ndjson_line(&mut self.writer, &envelope)
            .map_err(|err| CliError::Io(format!("write {req_type}: {err}")))?;
        loop {
            let reply = self.read_json_line()?;
            if reply["id"].as_str() != Some(id.as_str()) {
                // Control connections only see responses to their own requests; ignore anything
                // else rather than failing a valid reply.
                continue;
            }
            if reply["ok"] == Value::Bool(true) {
                return Ok(reply["payload"].clone());
            }
            let message = reply["error"]
                .as_str()
                .unwrap_or("daemon returned an error")
                .to_string();
            return Err(classify_daemon_error(&message));
        }
    }

    fn daemon_pid(&self) -> Option<u64> {
        self.hello["daemonIdentity"]["pid"].as_u64()
    }
}

fn short_id() -> String {
    Uuid::new_v4().simple().to_string()[..8].to_string()
}

fn endpoint_reachable(config: &ClientConfig) -> bool {
    Control::open(config).is_ok()
}

// ---------------------------------------------------------------------------------------------
// daemon start | stop | status
// ---------------------------------------------------------------------------------------------

fn cmd_daemon(global: &Global, config: &ClientConfig, args: &[String]) -> Result<u8> {
    let sub = args.first().map(String::as_str).unwrap_or("");
    match sub {
        "start" => cmd_daemon_start(global, config, &args[1..]),
        "stop" => cmd_daemon_stop(global, config, &args[1..]),
        "status" => cmd_daemon_status(global, config),
        other => Err(CliError::Usage(format!(
            "unknown daemon subcommand `{other}`; expected start, stop or status"
        ))),
    }
}

fn cmd_daemon_start(global: &Global, config: &ClientConfig, args: &[String]) -> Result<u8> {
    let mut foreground = false;
    let mut timeout = START_TIMEOUT;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--foreground" => {
                foreground = true;
                i += 1;
            }
            "--timeout" => {
                timeout = parse_seconds(args.get(i + 1).map(String::as_str), "--timeout")?;
                i += 2;
            }
            other => {
                return Err(CliError::Usage(format!(
                    "unknown daemon start option `{other}`"
                )))
            }
        }
    }

    if let Ok(mut control) = Control::open(config) {
        control.call("ping", json!({})).ok();
        let pid = control.daemon_pid();
        if global.json {
            println!(
                "{}",
                json!({
                    "started": false,
                    "alreadyRunning": true,
                    "running": true,
                    "pid": pid,
                    "socket": config.socket,
                    "dataDir": config.data_dir,
                    "log": config.log_path(),
                })
            );
        } else {
            println!(
                "already running (pid {}) at {}",
                pid.map(|p| p.to_string()).unwrap_or_else(|| "?".into()),
                config.socket
            );
        }
        return Ok(EXIT_OK);
    }

    let daemon_exe = daemon_executable()?;
    fs::create_dir_all(&config.data_dir).map_err(|err| {
        CliError::Io(format!(
            "create data directory {}: {err}",
            config.data_dir.display()
        ))
    })?;
    let log_path = config.log_path();
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .map_err(|err| CliError::Io(format!("open log {}: {err}", log_path.display())))?;
    let stderr = log
        .try_clone()
        .map_err(|err| CliError::Io(format!("clone log handle: {err}")))?;

    let mut command = std::process::Command::new(&daemon_exe);
    command
        .arg("--data-dir")
        .arg(&config.data_dir)
        .arg("--socket")
        .arg(&config.socket)
        .arg("--token")
        .arg(&config.token_path)
        .arg("--pid-record")
        .arg(&config.pid_path)
        .arg("--launch-nonce")
        .arg(Uuid::new_v4().to_string())
        .arg("--app-version")
        .arg(env!("CARGO_PKG_VERSION"))
        .arg("--entry-path")
        .arg(&daemon_exe)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(stderr));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: the detached daemon must not flash a console window.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: setsid() has no memory-safety preconditions; it detaches the daemon from the
        // client's session so closing the terminal never SIGHUPs a live session.
        unsafe {
            command.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
    }

    if foreground {
        let status = command
            .status()
            .map_err(|err| daemon_spawn_error(&daemon_exe, &err))?;
        return Ok(if status.success() {
            EXIT_OK
        } else {
            EXIT_ERROR
        });
    }

    let mut child = command
        .spawn()
        .map_err(|err| daemon_spawn_error(&daemon_exe, &err))?;
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child
            .try_wait()
            .map_err(|err| CliError::Io(format!("poll daemon process: {err}")))?
        {
            return Err(CliError::Io(format!(
                "codedon-terminald exited during startup with {status}; log {}:\n{}",
                log_path.display(),
                tail_lines(&log_path, 12)
            )));
        }
        if let Ok(mut control) = Control::open(config) {
            if control.call("ping", json!({})).is_ok() {
                let pid = control.daemon_pid();
                if global.json {
                    println!(
                        "{}",
                        json!({
                            "started": true,
                            "alreadyRunning": false,
                            "running": true,
                            "pid": pid,
                            "socket": config.socket,
                            "dataDir": config.data_dir,
                            "log": log_path,
                        })
                    );
                } else {
                    println!(
                        "started codedon-terminald (pid {}) at {}",
                        pid.map(|p| p.to_string()).unwrap_or_else(|| "?".into()),
                        config.socket
                    );
                    println!("log: {}", log_path.display());
                }
                return Ok(EXIT_OK);
            }
        }
        if Instant::now() >= deadline {
            return Err(CliError::Timeout(format!(
                "daemon did not answer on {} within {}s; log {}:\n{}",
                config.socket,
                timeout.as_secs(),
                log_path.display(),
                tail_lines(&log_path, 12)
            )));
        }
        thread::sleep(POLL_INTERVAL);
    }
}

fn daemon_spawn_error(exe: &Path, err: &std::io::Error) -> CliError {
    if err.kind() == std::io::ErrorKind::NotFound {
        CliError::Io(format!(
            "codedon-terminald not found at {}; build it with tools/build-terminald.ps1",
            exe.display()
        ))
    } else {
        CliError::Io(format!("spawn {}: {err}", exe.display()))
    }
}

fn daemon_executable() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("CODEDON_TERMINALD_BIN").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(path));
    }
    let name = if cfg!(windows) {
        "codedon-terminald.exe"
    } else {
        "codedon-terminald"
    };
    let current = std::env::current_exe()
        .map_err(|err| CliError::Io(format!("resolve current executable: {err}")))?;
    let sibling = current.with_file_name(name);
    if sibling.is_file() {
        return Ok(sibling);
    }
    // Fall back to PATH; Command::new reports a clear not-found error.
    Ok(PathBuf::from(name))
}

fn cmd_daemon_stop(global: &Global, config: &ClientConfig, args: &[String]) -> Result<u8> {
    let mut timeout = STOP_TIMEOUT;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--timeout" => {
                timeout = parse_seconds(args.get(i + 1).map(String::as_str), "--timeout")?;
                i += 2;
            }
            other => {
                return Err(CliError::Usage(format!(
                    "unknown daemon stop option `{other}`"
                )))
            }
        }
    }

    let mut control = match Control::open(config) {
        Ok(control) => control,
        Err(CliError::NoDaemon(_)) => {
            if global.json {
                println!(
                    "{}",
                    json!({ "stopped": false, "wasRunning": false, "socket": config.socket })
                );
            } else {
                println!("daemon was not running");
            }
            return Ok(EXIT_OK);
        }
        Err(err) => return Err(err),
    };
    let pid = control.daemon_pid();
    control.call("shutdown", json!({ "killSessions": true }))?;
    drop(control);

    let deadline = Instant::now() + timeout;
    loop {
        if !endpoint_reachable(config) {
            if global.json {
                println!(
                    "{}",
                    json!({
                        "stopped": true,
                        "wasRunning": true,
                        "pid": pid,
                        "socket": config.socket,
                    })
                );
            } else {
                println!(
                    "stopped codedon-terminald (pid {})",
                    pid.map(|p| p.to_string()).unwrap_or_else(|| "?".into())
                );
            }
            return Ok(EXIT_OK);
        }
        if Instant::now() >= deadline {
            return Err(CliError::Timeout(format!(
                "daemon at {} did not stop within {}s",
                config.socket,
                timeout.as_secs()
            )));
        }
        thread::sleep(POLL_INTERVAL);
    }
}

fn cmd_daemon_status(global: &Global, config: &ClientConfig) -> Result<u8> {
    let pid_record = read_pid_record(&config.pid_path);
    match Control::open(config) {
        Ok(mut control) => {
            let pong = control
                .call("ping", json!({}))
                .map(|payload| payload["pong"] == Value::Bool(true))
                .unwrap_or(false);
            let sessions = control
                .call("listSessions", json!({}))
                .ok()
                .and_then(|payload| payload["sessions"].as_array().map(Vec::len))
                .unwrap_or(0);
            let identity = &control.hello["daemonIdentity"];
            let started_at_ms = identity["startedAtMs"].as_u64().unwrap_or(0);
            let uptime_ms = now_ms().saturating_sub(started_at_ms);
            if global.json {
                println!(
                    "{}",
                    json!({
                                "running": true,
                                "healthy": pong,
                                "pid": control.daemon_pid(),
                                "startedAtMs": started_at_ms,
                                "uptimeMs": uptime_ms,
                                "protocolVersion": PROTOCOL_VERSION,
                    "protocolMinor": control.hello["protocolMinor"].as_u64().unwrap_or(0),
                    "features": control.hello["features"].clone(),
                                "appVersion": identity["appVersion"],
                                "launchNonce": identity["launchNonce"],
                                "sessions": sessions,
                                "socket": config.socket,
                                "tokenPath": config.token_path,
                                "pidPath": config.pid_path,
                                "dataDir": config.data_dir,
                                "log": config.log_path(),
                            })
                );
            } else {
                println!(
                    "running  pid={}  uptime={}s  sessions={sessions}  protocol={PROTOCOL_VERSION}  healthy={pong}",
                    control
                        .daemon_pid()
                        .map(|p| p.to_string())
                        .unwrap_or_else(|| "?".into()),
                    uptime_ms / 1000
                );
                println!("socket: {}", config.socket);
                println!("data:   {}", config.data_dir.display());
                println!("log:    {}", config.log_path().display());
            }
            Ok(EXIT_OK)
        }
        Err(CliError::NoDaemon(_)) => {
            if global.json {
                println!(
                    "{}",
                    json!({
                        "running": false,
                        "socket": config.socket,
                        "tokenPath": config.token_path,
                        "pidPath": config.pid_path,
                        "dataDir": config.data_dir,
                        "lastPid": pid_record.map(|record| record.pid),
                    })
                );
            } else {
                println!("not running (no daemon at {})", config.socket);
                if let Some(record) = pid_record {
                    println!("last daemon pid {}", record.pid);
                }
            }
            Ok(EXIT_NO_DAEMON)
        }
        Err(err) => Err(err),
    }
}

fn read_pid_record(path: &Path) -> Option<DaemonPidRecord> {
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

// ---------------------------------------------------------------------------------------------
// list
// ---------------------------------------------------------------------------------------------

fn cmd_list(global: &Global, config: &ClientConfig, args: &[String]) -> Result<u8> {
    // `--include-exited` reports the bounded ring of naturally exited sessions too (their last
    // output, exit code, transcript and declared status stay available for a reattaching UI).
    // Without it the historical "a natural exit prunes the session" contract is unchanged,
    // which is what `wait --for exit` relies on.
    let include_exited = args.iter().any(|arg| arg == "--include-exited");
    let include_untagged = args.iter().any(|arg| arg == "--include-untagged");
    let workspace = flag_value(args, "--workspace");
    let mut control = Control::open(config)?;
    let mut list_payload = json!({ "includeExited": include_exited });
    if let Some(ref workspace) = workspace {
        list_payload["workspace"] = Value::String(workspace.clone());
        list_payload["includeUntagged"] = Value::Bool(include_untagged);
    }
    let payload = control.call("listSessions", list_payload)?;
    let sessions = payload["sessions"].as_array().cloned().unwrap_or_default();
    if global.json {
        println!("{}", json!({ "sessions": sessions }));
        return Ok(EXIT_OK);
    }
    if sessions.is_empty() {
        println!("no sessions");
        return Ok(EXIT_OK);
    }
    println!(
        "{:<38} {:>7} {:>10} {:<9} {:<18} {:<16} CWD",
        "ID", "PID", "SIZE", "STATE", "FOREGROUND", "WORKSPACE"
    );
    for session in &sessions {
        let size = format!(
            "{}x{}",
            session["cols"].as_u64().unwrap_or(0),
            session["rows"].as_u64().unwrap_or(0)
        );
        println!(
            "{:<38} {:>7} {:>10} {:<9} {:<18} {:<16} {}",
            session["sessionId"].as_str().unwrap_or("?"),
            session["pid"]
                .as_u64()
                .map(|p| p.to_string())
                .unwrap_or_else(|| "-".into()),
            size,
            session["state"].as_str().unwrap_or("?"),
            session["foregroundProcess"].as_str().unwrap_or("-"),
            session["workspace"].as_str().unwrap_or("-"),
            session["cwd"].as_str().unwrap_or("-"),
        );
    }
    Ok(EXIT_OK)
}

// ---------------------------------------------------------------------------------------------
// create
// ---------------------------------------------------------------------------------------------

struct CreateOptions {
    id: Option<String>,
    cwd: Option<String>,
    cols: u16,
    rows: u16,
    command: Option<String>,
    shell: Option<String>,
    env: Vec<(String, String)>,
    workspace: Option<String>,
}

impl CreateOptions {
    fn parse(args: &[String]) -> Result<Self> {
        let mut options = Self {
            id: None,
            cwd: None,
            cols: DEFAULT_COLS,
            rows: DEFAULT_ROWS,
            command: None,
            shell: None,
            env: Vec::new(),
            workspace: None,
        };
        let mut i = 0;
        while i < args.len() {
            let flag = args[i].as_str();
            let value = args.get(i + 1);
            match flag {
                "--id" => {
                    options.id = Some(require_value(value, flag)?.clone());
                    i += 2;
                }
                "--cwd" | "--cwd-dir" => {
                    options.cwd = Some(require_value(value, flag)?.clone());
                    i += 2;
                }
                "--cols" => {
                    options.cols = parse_dimension(value, flag)?;
                    i += 2;
                }
                "--rows" => {
                    options.rows = parse_dimension(value, flag)?;
                    i += 2;
                }
                "--command" | "--cmd" => {
                    options.command = Some(require_value(value, flag)?.clone());
                    i += 2;
                }
                "--shell" => {
                    options.shell = Some(require_value(value, flag)?.clone());
                    i += 2;
                }
                "--env" => {
                    let raw = require_value(value, flag)?;
                    let (key, val) = raw.split_once('=').ok_or_else(|| {
                        CliError::Usage(format!("--env expects KEY=VALUE, got `{raw}`"))
                    })?;
                    options.env.push((key.to_string(), val.to_string()));
                    i += 2;
                }
                "--workspace" => {
                    let raw = require_value(value, flag)?.clone();
                    codedon_terminald::protocol::validate_workspace_tag(&raw)
                        .map_err(CliError::Usage)?;
                    options.workspace = Some(raw);
                    i += 2;
                }
                other => return Err(CliError::Usage(format!("unknown create option `{other}`"))),
            }
        }
        if options.cols == 0 || options.rows == 0 {
            return Err(CliError::Usage(
                "columns and rows must be at least 1".to_string(),
            ));
        }
        if options.cols > 1000 || options.rows > 1000 {
            return Err(CliError::Usage(
                "columns and rows are capped at 1000 by the daemon protocol".to_string(),
            ));
        }
        Ok(options)
    }
}

fn cmd_create(global: &Global, config: &ClientConfig, args: &[String]) -> Result<u8> {
    let options = CreateOptions::parse(args)?;
    let session_id = options
        .id
        .clone()
        .unwrap_or_else(|| Uuid::new_v4().to_string());
    let cwd = match options.cwd.clone() {
        Some(cwd) => cwd,
        None => std::env::current_dir()
            .map(|path| path.to_string_lossy().into_owned())
            .map_err(|err| CliError::Io(format!("resolve current directory: {err}")))?,
    };
    let mut payload = json!({
        "sessionId": session_id,
        "cols": options.cols,
        "rows": options.rows,
        "cwd": cwd,
    });
    if let Some(command) = options.command.as_deref().filter(|c| !c.is_empty()) {
        payload["command"] = Value::String(command.to_string());
    }
    if let Some(shell) = options.shell.as_deref().filter(|s| !s.is_empty()) {
        payload["shellOverride"] = Value::String(shell.to_string());
    }
    if !options.env.is_empty() {
        let mut env = serde_json::Map::new();
        for (key, value) in &options.env {
            env.insert(key.clone(), Value::String(value.clone()));
        }
        payload["env"] = Value::Object(env);
    }
    if let Some(ref workspace) = options.workspace {
        payload["workspace"] = Value::String(workspace.clone());
    }

    let mut control = Control::open(config)?;
    let created = control.call("createOrAttach", payload)?;
    if global.json {
        println!(
            "{}",
            json!({
                "sessionId": session_id,
                "isNew": created["isNew"],
                "pid": created["pid"],
                "incarnationId": created["incarnationId"],
                "cols": options.cols,
                "rows": options.rows,
                "cwd": cwd,
                "workspace": created["workspace"],
                "shellState": created["shellState"],
            })
        );
    } else {
        let pid = created["pid"]
            .as_u64()
            .map(|p| p.to_string())
            .unwrap_or_else(|| "-".into());
        if created["isNew"] == Value::Bool(true) {
            println!(
                "created {session_id}  pid={pid}  size={}x{}  cwd={cwd}",
                options.cols, options.rows
            );
        } else {
            println!(
                "attached {session_id}  pid={pid}  size={}x{}  cwd={cwd} (existing session)",
                options.cols, options.rows
            );
        }
        if let Some(incarnation) = created["incarnationId"].as_str() {
            println!("incarnation: {incarnation}");
        }
    }
    Ok(EXIT_OK)
}

// ---------------------------------------------------------------------------------------------
// read
// ---------------------------------------------------------------------------------------------

struct ReadOptions {
    id: String,
    offset: usize,
    limit: Option<usize>,
    scrollback: bool,
    ansi: bool,
    pending: bool,
}

impl ReadOptions {
    fn parse(args: &[String]) -> Result<Self> {
        let id = args
            .first()
            .filter(|arg| !arg.starts_with("--"))
            .cloned()
            .ok_or_else(|| CliError::Usage("read needs a session id".to_string()))?;
        let mut options = Self {
            id,
            offset: 0,
            limit: None,
            scrollback: false,
            ansi: false,
            pending: false,
        };
        let mut i = 1;
        while i < args.len() {
            let flag = args[i].as_str();
            let value = args.get(i + 1);
            match flag {
                "--offset" => {
                    options.offset = parse_usize(value, flag)?;
                    i += 2;
                }
                "--limit" => {
                    options.limit = Some(parse_usize(value, flag)?);
                    i += 2;
                }
                "--scrollback" => {
                    options.scrollback = true;
                    i += 1;
                }
                "--ansi" => {
                    options.ansi = true;
                    options.scrollback = true;
                    i += 1;
                }
                "--pending" => {
                    options.pending = true;
                    i += 1;
                }
                other => return Err(CliError::Usage(format!("unknown read option `{other}`"))),
            }
        }
        Ok(options)
    }
}

fn cmd_read(global: &Global, config: &ClientConfig, args: &[String]) -> Result<u8> {
    let options = ReadOptions::parse(args)?;
    let mut control = Control::open(config)?;
    if options.pending {
        let records = control.call(
            "takePendingOutput",
            json!({ "sessionId": options.id, "includeSnapshot": false }),
        )?;
        if global.json {
            println!(
                "{}",
                json!({ "sessionId": options.id, "mode": "pending", "pending": records })
            );
        } else {
            print_pending_records(&records);
        }
        return Ok(EXIT_OK);
    }

    let snapshot_payload = control.call("getSnapshot", json!({ "sessionId": options.id }))?;
    let snapshot = &snapshot_payload["snapshot"];
    if snapshot.is_null() {
        return Err(CliError::NotFound(format!(
            "session {} not found",
            options.id
        )));
    }

    let (mode, text) = if options.scrollback {
        let scrollback = snapshot["scrollbackAnsi"].as_str().unwrap_or("");
        let screen = snapshot["snapshotAnsi"].as_str().unwrap_or("");
        let raw = format!("{scrollback}{screen}");
        let stripped = if options.ansi { raw } else { strip_ansi(&raw) };
        let mode = if options.ansi { "ansi" } else { "scrollback" };
        (mode, stripped)
    } else {
        let projection_payload = control.call(
            "getSnapshot",
            json!({ "sessionId": options.id, "visibleProjection": true }),
        )?;
        let projection = &projection_payload["snapshot"]["visibleProjection"]["lines"];
        let lines: Vec<String> = projection
            .as_array()
            .map(|rows| {
                rows.iter()
                    .map(|row| row.as_str().unwrap_or("").to_string())
                    .collect()
            })
            .unwrap_or_default();
        ("screen", lines.join("\n"))
    };

    let total = text.chars().count();
    let offset = options.offset.min(total);
    let remaining = total - offset;
    let take = options
        .limit
        .map_or(remaining, |limit| limit.min(remaining));
    let window: String = text.chars().skip(offset).take(take).collect();
    let next_offset = offset + take;
    let truncated = next_offset < total;

    if global.json {
        println!(
            "{}",
            json!({
                "sessionId": options.id,
                "mode": mode,
                "text": window,
                "offset": offset,
                "nextOffset": next_offset,
                "totalChars": total,
                "truncated": truncated,
                "cwd": snapshot["cwd"],
                "lastTitle": snapshot["lastTitle"],
                "outputSequence": snapshot["outputSequence"],
            })
        );
    } else {
        println!("{window}");
    }
    Ok(EXIT_OK)
}

fn print_pending_records(records: &Value) {
    let Some(list) = records["records"]
        .as_array()
        .or_else(|| records["drainedRecords"].as_array())
    else {
        return;
    };
    for record in list {
        match record["kind"].as_str() {
            Some("output") => print!("{}", record["data"].as_str().unwrap_or("")),
            Some("resize") => println!(
                "[resize {}x{}]",
                record["cols"].as_u64().unwrap_or(0),
                record["rows"].as_u64().unwrap_or(0)
            ),
            Some("clear") => println!("[clear]"),
            _ => {}
        }
    }
}

// ---------------------------------------------------------------------------------------------
// send
// ---------------------------------------------------------------------------------------------

fn cmd_send(global: &Global, config: &ClientConfig, args: &[String]) -> Result<u8> {
    let mut id: Option<String> = None;
    let mut submit = false;
    let mut interrupt = false;
    let mut words: Vec<String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--submit" | "--enter" => {
                submit = true;
                i += 1;
            }
            "--interrupt" => {
                interrupt = true;
                i += 1;
            }
            value if value.starts_with("--") && id.is_none() => {
                return Err(CliError::Usage(format!("unknown send option `{value}`")));
            }
            value => {
                if id.is_none() {
                    id = Some(value.to_string());
                } else {
                    words.push(value.to_string());
                }
                i += 1;
            }
        }
    }
    let id = id.ok_or_else(|| CliError::Usage("send needs a session id".to_string()))?;
    let mut data = words.join(" ");
    if submit {
        data.push('\r');
    }
    if interrupt {
        data.push('\u{3}');
    }
    if data.is_empty() {
        return Err(CliError::Usage(
            "send needs text, --submit or --interrupt".to_string(),
        ));
    }
    let mut control = Control::open(config)?;
    control.call("write", json!({ "sessionId": id, "data": data }))?;
    if global.json {
        println!(
            "{}",
            json!({ "sessionId": id, "sent": true, "bytesWritten": data.len(), "submitted": submit })
        );
    } else {
        println!("sent {} bytes to {id}", data.len());
    }
    Ok(EXIT_OK)
}

// ---------------------------------------------------------------------------------------------
// wait
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum WaitCondition {
    Exit,
    Idle,
    Attention,
}

impl WaitCondition {
    fn parse(value: &str) -> Result<Self> {
        match value {
            "exit" | "exited" => Ok(Self::Exit),
            "idle" => Ok(Self::Idle),
            "attention" | "needs-attention" | "needs_attention" => Ok(Self::Attention),
            other => Err(CliError::Usage(format!(
                "unknown wait condition `{other}`; expected exit, idle or attention"
            ))),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Exit => "exit",
            Self::Idle => "idle",
            Self::Attention => "attention",
        }
    }
}

fn cmd_wait(global: &Global, config: &ClientConfig, args: &[String]) -> Result<u8> {
    let mut id: Option<String> = None;
    let mut condition: Option<WaitCondition> = None;
    let mut timeout: Option<Duration> = None;
    let mut idle_ms = DEFAULT_IDLE_MS;
    let mut i = 0;
    while i < args.len() {
        let flag = args[i].as_str();
        match flag {
            "--for" => {
                let value = require_value(args.get(i + 1), flag)?;
                condition = Some(WaitCondition::parse(value)?);
                i += 2;
            }
            "--timeout" => {
                timeout = Some(parse_seconds(args.get(i + 1).map(String::as_str), flag)?);
                i += 2;
            }
            "--idle-ms" => {
                idle_ms = parse_u64(args.get(i + 1).map(String::as_str), flag)?;
                i += 2;
            }
            other if other.starts_with("--") && id.is_none() => {
                return Err(CliError::Usage(format!("unknown wait option `{other}`")));
            }
            other => {
                if id.is_none() {
                    id = Some(other.to_string());
                } else {
                    return Err(CliError::Usage(format!(
                        "unexpected wait argument `{other}`"
                    )));
                }
                i += 1;
            }
        }
    }
    let id = id.ok_or_else(|| CliError::Usage("wait needs a session id".to_string()))?;
    let condition = condition
        .ok_or_else(|| CliError::Usage("wait needs --for exit|idle|attention".to_string()))?;
    let started = Instant::now();
    let timeout = timeout.or(match condition {
        WaitCondition::Exit => None,
        WaitCondition::Idle | WaitCondition::Attention => Some(DEFAULT_WAIT_TIMEOUT),
    });

    let mut control = Control::open(config)?;
    let mut last_sequence: Option<u64> = None;
    let mut stable_since = Instant::now();
    loop {
        match condition {
            WaitCondition::Exit => match session_exists(&mut control, &id) {
                Ok(true) => {}
                Ok(false) => {
                    return finish_wait(global, &id, condition, true, started, None);
                }
                Err(CliError::NotFound(_)) => {
                    return finish_wait(global, &id, condition, true, started, None);
                }
                Err(err) => return Err(err),
            },
            WaitCondition::Idle | WaitCondition::Attention => {
                let snapshot = control.call(
                    "getSnapshot",
                    json!({ "sessionId": id, "visibleProjection": true }),
                )?;
                let projection = &snapshot["snapshot"];
                if projection.is_null() {
                    return Err(CliError::NotFound(format!("session {id} not found")));
                }
                let sequence = projection["outputSequence"].as_u64().unwrap_or(0);
                if last_sequence != Some(sequence) {
                    last_sequence = Some(sequence);
                    stable_since = Instant::now();
                }
                let stable_for = stable_since.elapsed();
                let last_line = projection["visibleProjection"]["lines"]
                    .as_array()
                    .and_then(|lines| {
                        lines
                            .iter()
                            .rev()
                            .filter_map(|line| line.as_str())
                            .find(|line| !line.trim().is_empty())
                    })
                    .unwrap_or("")
                    .to_string();
                let idle_ready = stable_for >= Duration::from_millis(idle_ms);
                let mut evidence = json!({
                    "lastLine": last_line,
                    "outputSequence": sequence,
                });
                if condition == WaitCondition::Attention {
                    let inspection = control
                        .call("inspectProcess", json!({ "sessionId": id }))
                        .unwrap_or(Value::Null);
                    let prompt_ready = prompt_like(&last_line);
                    let idle_shell = inspection["idleShellProven"] == Value::Bool(true);
                    evidence["foregroundProcess"] = inspection["foregroundProcess"].clone();
                    evidence["idleShellProven"] = inspection["idleShellProven"].clone();
                    evidence["promptLike"] = Value::Bool(prompt_ready);
                    if idle_ready && (idle_shell || prompt_ready) {
                        return finish_wait(global, &id, condition, true, started, Some(evidence));
                    }
                } else if idle_ready {
                    return finish_wait(global, &id, condition, true, started, Some(evidence));
                }
            }
        }
        if let Some(limit) = timeout {
            if started.elapsed() >= limit {
                return finish_wait(global, &id, condition, false, started, None);
            }
        }
        thread::sleep(POLL_INTERVAL);
    }
}

fn finish_wait(
    global: &Global,
    id: &str,
    condition: WaitCondition,
    satisfied: bool,
    started: Instant,
    evidence: Option<Value>,
) -> Result<u8> {
    let waited_ms = started.elapsed().as_millis() as u64;
    if global.json {
        let mut out = json!({
            "sessionId": id,
            "condition": condition.as_str(),
            "satisfied": satisfied,
            "waitedMs": waited_ms,
        });
        if let Some(evidence) = evidence {
            if let Some(object) = out.as_object_mut() {
                for (key, value) in evidence.as_object().into_iter().flatten() {
                    object.insert(key.clone(), value.clone());
                }
            }
        }
        println!("{out}");
    } else if satisfied {
        println!(
            "wait satisfied: {} for {id} after {}ms",
            condition.as_str(),
            waited_ms
        );
    } else {
        println!(
            "wait timed out: {} for {id} not satisfied after {}ms",
            condition.as_str(),
            waited_ms
        );
    }
    Ok(if satisfied { EXIT_OK } else { EXIT_TIMEOUT })
}

fn session_exists(control: &mut Control, id: &str) -> Result<bool> {
    let payload = control.call("listSessions", json!({}))?;
    let sessions = payload["sessions"].as_array().cloned().unwrap_or_default();
    Ok(sessions.iter().any(|session| {
        session["sessionId"].as_str() == Some(id) && session["isAlive"] != Value::Bool(false)
    }))
}

// ---------------------------------------------------------------------------------------------
// close
// ---------------------------------------------------------------------------------------------

fn cmd_close(global: &Global, config: &ClientConfig, args: &[String]) -> Result<u8> {
    let id = args
        .iter()
        .find(|arg| !arg.starts_with("--"))
        .cloned()
        .ok_or_else(|| CliError::Usage("close needs a session id".to_string()))?;
    let mut control = Control::open(config)?;
    control.call("kill", json!({ "sessionId": id }))?;
    if global.json {
        println!("{}", json!({ "sessionId": id, "closed": true }));
    } else {
        println!("closed {id}");
    }
    Ok(EXIT_OK)
}

// ---------------------------------------------------------------------------------------------
// Small helpers
// ---------------------------------------------------------------------------------------------

/// Reads `--flag <value>` from a command's argument list (used by the workspace filter, which is
/// optional and order-independent). A missing value is reported as a usage error.
fn flag_value(args: &[String], flag: &str) -> Option<String> {
    let index = args.iter().position(|arg| arg == flag)?;
    args.get(index + 1).cloned()
}

fn require_value<'a>(value: Option<&'a String>, flag: &str) -> Result<&'a String> {
    value.ok_or_else(|| CliError::Usage(format!("missing value for {flag}")))
}

fn parse_seconds(value: Option<&str>, flag: &str) -> Result<Duration> {
    let raw = value.ok_or_else(|| CliError::Usage(format!("missing value for {flag}")))?;
    let seconds: f64 = raw
        .parse()
        .map_err(|_| CliError::Usage(format!("{flag} expects seconds, got `{raw}`")))?;
    if !(0.0..=86_400.0).contains(&seconds) {
        return Err(CliError::Usage(format!(
            "{flag} must be between 0 and 86400 seconds"
        )));
    }
    Ok(Duration::from_secs_f64(seconds))
}

fn parse_usize(value: Option<&String>, flag: &str) -> Result<usize> {
    let raw = require_value(value, flag)?;
    raw.parse::<usize>().map_err(|_| {
        CliError::Usage(format!(
            "{flag} expects a non-negative integer, got `{raw}`"
        ))
    })
}

fn parse_u64(value: Option<&str>, flag: &str) -> Result<u64> {
    let raw = value.ok_or_else(|| CliError::Usage(format!("missing value for {flag}")))?;
    raw.parse::<u64>().map_err(|_| {
        CliError::Usage(format!(
            "{flag} expects a non-negative integer, got `{raw}`"
        ))
    })
}

fn parse_dimension(value: Option<&String>, flag: &str) -> Result<u16> {
    let raw = require_value(value, flag)?;
    raw.parse::<u16>()
        .map_err(|_| CliError::Usage(format!("{flag} expects 1..=1000, got `{raw}`")))
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

fn tail_lines(path: &Path, count: usize) -> String {
    let Ok(raw) = fs::read_to_string(path) else {
        return String::from("(log unavailable)");
    };
    let lines: Vec<&str> = raw.lines().collect();
    let start = lines.len().saturating_sub(count);
    lines[start..].join("\n")
}

/// True when the last non-empty screen line looks like something a human should answer: a shell
/// prompt ending in a prompt character, a question mark, or a known confirmation shape.
fn prompt_like(line: &str) -> bool {
    let trimmed = line.trim_end();
    let Some(last) = trimmed.chars().last() else {
        return false;
    };
    if matches!(last, '>' | '$' | '#' | '%' | ':' | '?' | ')' | ']') {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    [
        "[y/n]",
        "(y/n)",
        "yes/no",
        "press any key",
        "press enter",
        "continue?",
        "overwrite?",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

/// Removes VT escape sequences and normalises line endings in a captured ANSI stream.
///
/// The daemon's `getSnapshot` returns the escape *stream* (scrollback + screen) so it can be fed
/// back into a terminal on reattach. This is the escape-stripped reading of that stream, the
/// same trade-off the reference client documents for its non-screen read: a program that repaints
/// (a shell progress bar, a TUI) appears as stacked fragments rather than a frame. `--screen`
/// (the default) uses the emulator's rendered rows instead.
fn strip_ansi(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        let byte = bytes[i];
        if byte == 0x1b {
            i += 1;
            if i >= bytes.len() {
                break;
            }
            match bytes[i] {
                b'[' => {
                    i += 1;
                    while i < bytes.len() && !(0x40..=0x7e).contains(&bytes[i]) {
                        i += 1;
                    }
                    if i < bytes.len() {
                        i += 1;
                    }
                }
                b']' => {
                    i += 1;
                    while i < bytes.len() {
                        if bytes[i] == 0x07 {
                            i += 1;
                            break;
                        }
                        if bytes[i] == 0x1b && bytes.get(i + 1) == Some(&b'\\') {
                            i += 2;
                            break;
                        }
                        i += 1;
                    }
                }
                b'P' | b'X' | b'^' | b'_' => {
                    i += 1;
                    while i < bytes.len() {
                        if bytes[i] == 0x1b && bytes.get(i + 1) == Some(&b'\\') {
                            i += 2;
                            break;
                        }
                        i += 1;
                    }
                }
                b'(' | b')' | b'*' | b'+' | b'-' | b'.' | b'/' => {
                    i += 2;
                }
                _ => {
                    i += 1;
                }
            }
            continue;
        }
        if byte == b'\r' {
            if bytes.get(i + 1) == Some(&b'\n') {
                out.push('\n');
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        let Some(ch) = input[i..].chars().next() else {
            break;
        };
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_ansi_removes_csi_osc_and_normalises_crlf() {
        let input = "\x1b[32mhi\x1b[0m\r\n\x1b]0;title\x07there\r\n";
        assert_eq!(strip_ansi(input), "hi\nthere\n");
    }

    #[test]
    fn strip_ansi_keeps_multibyte_text_and_drops_lone_cr() {
        let input = "a\rb🐳\x1b[1;1Hc";
        assert_eq!(strip_ansi(input), "ab🐳c");
    }

    #[test]
    fn prompt_like_recognises_prompts_and_questions() {
        assert!(prompt_like("PS C:\\work> "));
        assert!(prompt_like("$ "));
        assert!(prompt_like("overwrite file?"));
        assert!(!prompt_like("running build"));
    }

    #[test]
    fn char_window_is_unicode_safe() {
        let text = "ab🐳cd";
        let total = text.chars().count();
        let window: String = text.chars().skip(2).take(2).collect();
        assert_eq!(total, 5);
        assert_eq!(window, "🐳c");
    }
}
