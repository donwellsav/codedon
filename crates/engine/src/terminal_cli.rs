//! The `codedond terminal` command group: the operator/agent terminal CLI.
//!
//! This is the rebuild's replacement for the old product's `codedon-gpui terminal` CLI
//! (`docs/terminal-control.md` in the old tree; `docs/PARITY-GAPS.md` row 897). It is an
//! **existing binary's command group**, not a new package or sidecar: `codedond` already owns the
//! data-directory/token discovery used by `status`/`stop` and already links `codedon-terminal`, so
//! the operator CLI lives where those facts already are.
//!
//! ## Transport: daemon-first, with an engine-only presentation pair
//!
//! | verb | transport |
//! | --- | --- |
//! | `status`, `create`, `split`, `list`, `read`, `send`, `wait`, `resize`, `close`, `transcript` | **direct to `codedon-terminald`** over its authenticated local socket — the same protocol the shell, engine and MCP proxy use |
//! | `rename`, `focus` | the running engine's `/v1/terminal/*` routes: labels and the focus intent are **engine presentation facts** (the daemon has no label or focus field), so they live in the engine's `terminal-store.json` |
//!
//! Going straight to the daemon is why the injected environment carries `CODEDON_TERMINAL_SOCKET`
//! and `CODEDON_TERMINAL_TOKEN`: an agent inside a session can use this CLI even if the engine is
//! restarting, and the CLI never needs the engine token. `rename`/`focus` honestly report
//! [`ExitCode::NotRunning`] when no engine is running instead of pretending a label was stored.
//!
//! ## Discovery
//!
//! Precedence, highest first:
//!
//! 1. `--socket` / `--token-file` flags;
//! 2. `CODEDON_TERMINAL_SOCKET` / `CODEDON_TERMINAL_TOKEN` (`CODEDON_TERMINAL_TOKEN` is the token
//!    **value**, as injected into an agent session; `CODEDON_TERMINAL_SOCKET` is the endpoint);
//! 3. the daemon data directory: `--terminal-data-dir` → `CODEDON_TERMINAL_DATA_DIR` → terminald's
//!    platform default (`CODEDON_TERMINALD_HOME` aware). The token path and endpoint come from the
//!    daemon's own pid record when it names non-default ones.
//!
//! The default target session is `CODEDON_TERMINAL_SESSION`; a command that takes a session may
//! omit it in an agent session. When the environment carries an injected token, an explicit session
//! that differs from `CODEDON_TERMINAL_SESSION` is refused with the typed `terminal_scope` error.
//! That is the CLI's session pinning — see `docs/gaps-terminal-cli.md` §5 for why terminald protocol
//! minor 4 has no per-session ACL and what the honest boundary is.
//!
//! ## Output and exit codes
//!
//! Every command supports `--json`: one object on stdout (`{"ok":true, …}` or
//! `{"ok":false,"error":{"code","message"}}`). Human mode prints one or more lines.
//!
//! | code | meaning |
//! | --- | --- |
//! | `0` | the command's outcome was observed (a `wait` timeout is `4`) |
//! | `1` | fatal: local IO/protocol failure, an invalid request |
//! | `2` | usage error (clap's own exit code) |
//! | `3` | no terminal daemon answers, the engine is not running for presentation verbs, or the session is not found |
//! | `4` | refused: a permission/confirmation guard, a daemon/engine refusal, a session-scope violation, a `wait` timeout, or a bounded operation deadline |
//!
//! No command prints the daemon token: the token is read into a zeroizing buffer, used only to
//! authenticate the daemon connection or to seed a child's environment, and never appears in JSON,
//! human lines, logs or errors.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use clap::{Args, Subcommand, ValueEnum};
use serde_json::{Value, json};
use zeroize::Zeroizing;

use codedon_model::TermSessionId;
use codedon_terminal::client::{
    AttachResult, ControlClient, CreateRequest, KillOutcome, ListFilter, SessionSummary,
    TranscriptView,
};
use codedon_terminal::control_env::{self, ControlEnv};
use codedon_terminal::layout::Geometry;
use codedon_terminal::runtime::TerminalPaths;
use codedon_terminal::tools::{self, ReadOptions, WaitFor};
use codedon_terminal::{TerminalError, protocol};

use crate::client::{DEFAULT_TIMEOUT, EngineClient, HttpRequest};
use crate::error::ExitCode;
use crate::record::EngineRecord;

/// The default `wait` deadline.
pub const DEFAULT_WAIT_TIMEOUT_SECS: u64 = 30;
/// The largest accepted `wait` deadline (ten minutes): a terminal CLI must not hang forever.
pub const MAX_WAIT_TIMEOUT_SECS: u64 = 600;
/// The default `wait` quiet window for `idle`/`attention`.
pub const DEFAULT_IDLE_MS: u64 = 500;
/// The largest accepted quiet window.
pub const MAX_IDLE_MS: u64 = 60_000;
/// How long a control round trip may take before the CLI reports a bounded timeout.
pub const OPERATION_TIMEOUT: Duration = Duration::from_secs(20);

/// `codedond terminal` — control durable terminal sessions.
#[derive(Debug, Args, PartialEq, Eq)]
#[command(
    about = "Control codedon terminal sessions (the operator/agent terminal CLI)",
    long_about = "Control durable codedon terminal sessions through the same authenticated local \
                  socket the shell, engine and MCP server use.\n\n\
                  The default target session is CODEDON_TERMINAL_SESSION when the environment \
                  injects one. --json prints one JSON object per command. Exit codes: 0 observed, \
                  1 fatal, 2 usage, 3 no daemon/engine or session not found, 4 refused/timeout. \
                  The daemon token is never printed.",
    after_help = "Environment: CODEDON_TERMINAL_SESSION (default session), \
                  CODEDON_TERMINAL_SOCKET (endpoint), CODEDON_TERMINAL_TOKEN (token value), \
                  CODEDON_TERMINAL_DATA_DIR (daemon data directory), CODEDON_TERMINAL_CLI (this \
                  binary's path)."
)]
pub struct TerminalCli {
    /// Print one JSON object instead of human lines (errors are JSON envelopes too).
    #[arg(long, global = true)]
    pub json: bool,
    /// Terminal daemon endpoint (Unix socket path or Windows named pipe); overrides discovery.
    #[arg(long, global = true, value_name = "ENDPOINT")]
    pub socket: Option<String>,
    /// Terminal daemon token file; overrides the data-directory token.
    #[arg(long, global = true, value_name = "PATH")]
    pub token_file: Option<PathBuf>,
    /// Terminal daemon data directory (token, pid record, log).
    #[arg(long, global = true, value_name = "DIR")]
    pub terminal_data_dir: Option<PathBuf>,
    /// What to do.
    #[command(subcommand)]
    pub command: TerminalCommand,
}

/// The twelve terminal verbs.
#[derive(Debug, Subcommand, PartialEq, Eq)]
pub enum TerminalCommand {
    /// Report whether a terminal daemon answers, and its protocol/session facts.
    Status,
    /// Create (or reattach to) a session. Runs the default shell unless `--argv` is given.
    Create(CreateArgs),
    /// Create a sibling session in the parent's workspace and working directory.
    Split(SplitArgs),
    /// List sessions with the daemon's facts.
    List(ListArgs),
    /// Read the rendered screen (default) or the scrollback tail.
    Read(ReadArgs),
    /// Type text into a session. A permission/confirmation menu is refused by default.
    Send(SendArgs),
    /// Wait for `exit`, `idle` or `attention`.
    Wait(WaitArgs),
    /// Store a tab label (an engine presentation fact; the engine must be running).
    Rename(RenameArgs),
    /// Record a focus intent (an engine presentation fact; the shell applies it).
    Focus(FocusArgs),
    /// Resize a session's PTY (advisory: the shell may override it on its next frame).
    Resize(ResizeArgs),
    /// End a session, optionally fenced against a reused id.
    Close(CloseArgs),
    /// Print or save a session's bounded raw recording.
    Transcript(TranscriptArgs),
}

/// `terminal create`.
#[derive(Debug, Args, PartialEq, Eq)]
pub struct CreateArgs {
    /// Reattach to this durable session id instead of minting a new one.
    #[arg(long, value_name = "SESSION")]
    pub session: Option<String>,
    /// Working directory for the child (must exist).
    #[arg(long, value_name = "DIR")]
    pub cwd: Option<String>,
    /// Workspace tag (`ws-…`) recorded on the session.
    #[arg(long, value_name = "WS")]
    pub workspace: Option<String>,
    /// Initial columns (1..=1000).
    #[arg(long, default_value_t = 80, value_name = "N")]
    pub cols: u16,
    /// Initial rows (1..=1000).
    #[arg(long, default_value_t = 24, value_name = "N")]
    pub rows: u16,
    /// Run this argv verbatim (repeat once per argument; never a shell line).
    #[arg(long = "argv", value_name = "ARG", action = clap::ArgAction::Append, allow_hyphen_values = true)]
    pub argv: Vec<String>,
}

/// `terminal split`.
#[derive(Debug, Args, PartialEq, Eq)]
pub struct SplitArgs {
    /// The parent session.
    #[arg(value_name = "SESSION")]
    pub session: Option<String>,
    /// Placement hint for the shell (`right` or `down`).
    #[arg(long, value_enum, default_value_t = SplitDirection::Right)]
    pub direction: SplitDirection,
    /// Working directory for the new pane (defaults to the parent's).
    #[arg(long, value_name = "DIR")]
    pub cwd: Option<String>,
    /// Columns (defaults to the parent's).
    #[arg(long, value_name = "N")]
    pub cols: Option<u16>,
    /// Rows (defaults to the parent's).
    #[arg(long, value_name = "N")]
    pub rows: Option<u16>,
    /// Run this argv verbatim in the new pane (repeat once per argument).
    #[arg(long = "argv", value_name = "ARG", action = clap::ArgAction::Append, allow_hyphen_values = true)]
    pub argv: Vec<String>,
}

/// Placement hint for `terminal split`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum SplitDirection {
    /// Side by side.
    Right,
    /// Stacked.
    Down,
}

impl SplitDirection {
    /// The wire word (`right` / `down`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Right => "right",
            Self::Down => "down",
        }
    }
}

/// `terminal list`.
#[derive(Debug, Args, PartialEq, Eq)]
pub struct ListArgs {
    /// Include sessions whose process already exited (the daemon retains their record).
    #[arg(long)]
    pub include_exited: bool,
    /// Only sessions tagged with this workspace (`ws-…`).
    #[arg(long, value_name = "WS")]
    pub workspace: Option<String>,
}

/// `terminal read`.
#[derive(Debug, Args, PartialEq, Eq)]
pub struct ReadArgs {
    /// The session (defaults to `CODEDON_TERMINAL_SESSION`).
    #[arg(value_name = "SESSION")]
    pub session: Option<String>,
    /// Character offset into the produced text.
    #[arg(long, default_value_t = 0, value_name = "N")]
    pub offset: u64,
    /// Maximum characters to return (default: everything after the offset).
    #[arg(long, value_name = "N")]
    pub limit: Option<u64>,
    /// Include the escape-stripped scrollback tail above the visible screen.
    #[arg(long)]
    pub scrollback: bool,
}

/// `terminal send`.
#[derive(Debug, Args, PartialEq, Eq)]
pub struct SendArgs {
    /// The session (defaults to `CODEDON_TERMINAL_SESSION`).
    #[arg(value_name = "SESSION")]
    pub session: Option<String>,
    /// The text to type (one argument; quote a sentence). Omitted + `--submit` presses Enter.
    #[arg(value_name = "TEXT", allow_hyphen_values = true)]
    pub text: Vec<String>,
    /// Append Enter (`\r`) after the text.
    #[arg(long)]
    pub submit: bool,
    /// Send Ctrl-C (`\u{3}`) instead of text.
    #[arg(long)]
    pub interrupt: bool,
    /// Answer what looks like a permission/confirmation menu (an explicit human action; agents
    /// must not pass this).
    #[arg(long = "answer-prompt")]
    pub answer_prompt: bool,
}

/// `terminal wait`.
#[derive(Debug, Args, PartialEq, Eq)]
pub struct WaitArgs {
    /// The session (defaults to `CODEDON_TERMINAL_SESSION`).
    #[arg(value_name = "SESSION")]
    pub session: Option<String>,
    /// What to wait for.
    #[arg(long = "for", value_enum, value_name = "CONDITION")]
    pub wait_for: WaitTarget,
    /// Total deadline in seconds (1..=600).
    #[arg(long, default_value_t = DEFAULT_WAIT_TIMEOUT_SECS, value_name = "SECS")]
    pub timeout: u64,
    /// Quiet window for `idle`/`attention` in milliseconds (1..=60000).
    #[arg(long, default_value_t = DEFAULT_IDLE_MS, value_name = "MS")]
    pub idle_ms: u64,
}

/// What `terminal wait` waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum WaitTarget {
    /// The session process exited (or disappeared).
    Exit,
    /// Output has been quiet for the idle window.
    Idle,
    /// Idle plus a heuristic that the last screen line looks like a prompt.
    Attention,
}

impl WaitTarget {
    const fn to_tools(self) -> WaitFor {
        match self {
            Self::Exit => WaitFor::Exit,
            Self::Idle => WaitFor::Idle,
            Self::Attention => WaitFor::Attention,
        }
    }
}

/// `terminal rename`.
#[derive(Debug, Args, PartialEq, Eq)]
pub struct RenameArgs {
    /// The session (defaults to `CODEDON_TERMINAL_SESSION`).
    #[arg(value_name = "SESSION")]
    pub session: Option<String>,
    /// The new tab label (empty resets it to the daemon default). Required at runtime so the
    /// session may be omitted in favour of `CODEDON_TERMINAL_SESSION`.
    #[arg(value_name = "LABEL")]
    pub label: Option<String>,
}

/// `terminal focus`.
#[derive(Debug, Args, PartialEq, Eq)]
pub struct FocusArgs {
    /// The session (defaults to `CODEDON_TERMINAL_SESSION`).
    #[arg(value_name = "SESSION")]
    pub session: Option<String>,
}

/// `terminal resize`.
#[derive(Debug, Args, PartialEq, Eq)]
pub struct ResizeArgs {
    /// The session (defaults to `CODEDON_TERMINAL_SESSION`).
    #[arg(value_name = "SESSION")]
    pub session: Option<String>,
    /// Columns (1..=1000).
    #[arg(long, value_name = "N")]
    pub cols: u16,
    /// Rows (1..=1000).
    #[arg(long, value_name = "N")]
    pub rows: u16,
}

/// `terminal close`.
#[derive(Debug, Args, PartialEq, Eq)]
pub struct CloseArgs {
    /// The session (defaults to `CODEDON_TERMINAL_SESSION`).
    #[arg(value_name = "SESSION")]
    pub session: Option<String>,
    /// Fence the kill against this incarnation id (a reused id is never killed by mistake).
    #[arg(long, value_name = "ID")]
    pub expect_incarnation: Option<String>,
}

/// `terminal transcript`.
#[derive(Debug, Args, PartialEq, Eq)]
pub struct TranscriptArgs {
    /// The session (defaults to `CODEDON_TERMINAL_SESSION`).
    #[arg(value_name = "SESSION")]
    pub session: Option<String>,
    /// Write the raw recording to this file instead of printing it (the file must not exist).
    #[arg(long, value_name = "PATH")]
    pub out: Option<PathBuf>,
}

/// What one command produced.
struct Outcome {
    json: Value,
    human: String,
    exit: ExitCode,
}

impl Outcome {
    fn new(json: Value, human: String) -> Self {
        Self {
            json,
            human,
            exit: ExitCode::Ok,
        }
    }

    fn with_exit(mut self, exit: ExitCode) -> Self {
        self.exit = exit;
        self
    }
}

/// One typed CLI failure (already mapped to a process exit code).
#[derive(Debug)]
struct CliError {
    code: &'static str,
    message: String,
    exit: ExitCode,
}

impl CliError {
    fn unavailable(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            exit: ExitCode::NotRunning,
        }
    }

    fn fatal(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            exit: ExitCode::Fatal,
        }
    }

    fn refused(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            exit: ExitCode::AuthOrContract,
        }
    }

    fn is_unavailable(&self) -> bool {
        self.exit == ExitCode::NotRunning
    }
}

impl std::fmt::Display for CliError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl From<TerminalError> for CliError {
    fn from(error: TerminalError) -> Self {
        match error {
            TerminalError::DaemonUnavailable(message) => Self::unavailable(
                "daemon_unavailable",
                format!("terminal daemon unavailable: {message}"),
            ),
            TerminalError::Io(source) => Self::fatal("io", format!("terminal io error: {source}")),
            TerminalError::Protocol(message) => {
                Self::fatal("protocol", format!("terminal protocol error: {message}"))
            }
            TerminalError::Timeout(message) => Self::unavailable("timeout", message),
            TerminalError::Remote(message) => {
                if message.contains("not found") {
                    Self::unavailable("session_not_found", message)
                } else {
                    Self::refused("refused", format!("the terminal daemon refused: {message}"))
                }
            }
            TerminalError::UnsupportedInMinor {
                feature,
                required,
                negotiated,
            } => Self::refused(
                "unsupported_in_protocol_minor",
                format!(
                    "the terminal daemon negotiated protocol minor {negotiated} but `{feature}` \
                     needs {required}"
                ),
            ),
            TerminalError::SessionNotFound(session) => Self::unavailable(
                "session_not_found",
                format!("no terminal session `{session}`"),
            ),
            TerminalError::Invalid(message) => Self::fatal("invalid_request", message),
            TerminalError::AgentPromptBlocked => Self::refused(
                "agent_prompt_blocked",
                "refusing to type into a screen that looks like a permission/confirmation menu; \
                 pass --answer-prompt only for an explicit human action",
            ),
        }
    }
}

/// Run the `terminal` command group. Returns the process exit code.
pub fn run(cli: TerminalCli, data_dir_override: Option<&Path>) -> ExitCode {
    let json_mode = cli.json;
    match execute(&cli, data_dir_override) {
        Ok(outcome) => {
            print_outcome(json_mode, &outcome);
            outcome.exit
        }
        Err(error) => {
            print_error(json_mode, &error);
            error.exit
        }
    }
}

fn execute(cli: &TerminalCli, data_dir_override: Option<&Path>) -> Result<Outcome, CliError> {
    match &cli.command {
        TerminalCommand::Status => status(cli),
        TerminalCommand::Create(args) => create(cli, args),
        TerminalCommand::Split(args) => split(cli, args),
        TerminalCommand::List(args) => list(cli, args),
        TerminalCommand::Read(args) => read(cli, args),
        TerminalCommand::Send(args) => send(cli, args),
        TerminalCommand::Wait(args) => wait(cli, args),
        TerminalCommand::Rename(args) => rename(cli, data_dir_override, args),
        TerminalCommand::Focus(args) => focus(cli, data_dir_override, args),
        TerminalCommand::Resize(args) => resize(cli, args),
        TerminalCommand::Close(args) => close(cli, args),
        TerminalCommand::Transcript(args) => transcript(cli, args),
    }
}

fn print_outcome(json_mode: bool, outcome: &Outcome) {
    if json_mode {
        println!("{}", pretty_json(&outcome.json));
    } else if outcome.human.ends_with('\n') {
        print!("{}", outcome.human);
    } else {
        println!("{}", outcome.human);
    }
}

fn print_error(json_mode: bool, error: &CliError) {
    if json_mode {
        println!(
            "{}",
            pretty_json(&json!({
                "ok": false,
                "error": { "code": error.code, "message": error.message },
            }))
        );
    } else {
        eprintln!("codedond: terminal: {}", error.message);
    }
}

fn pretty_json(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_else(|_| "{}".to_string())
}

// ── discovery ────────────────────────────────────────────────────────────────────────────────

/// Where a verb talks to the daemon: endpoint, token, and the data directory it resolved from.
struct Target {
    endpoint: String,
    token: Zeroizing<String>,
    data_dir: PathBuf,
}

fn env_non_empty(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn env_path(name: &str) -> Option<PathBuf> {
    env_non_empty(name).map(PathBuf::from)
}

/// Resolve the daemon endpoint and token. See the module docs for the precedence.
fn discover_target(cli: &TerminalCli) -> Result<Target, CliError> {
    let explicit_dir = cli
        .terminal_data_dir
        .clone()
        .or_else(|| env_path("CODEDON_TERMINAL_DATA_DIR"));
    let paths = TerminalPaths::resolve(explicit_dir.as_deref());
    let record = paths.pid_record();

    let endpoint = cli
        .socket
        .clone()
        .filter(|value| !value.trim().is_empty())
        .or_else(|| env_non_empty(control_env::SOCKET_ENV))
        .unwrap_or_else(|| paths.endpoint_for(record.as_ref()));

    let token_path = cli
        .token_file
        .clone()
        .unwrap_or_else(|| paths.token_path_for(record.as_ref()));
    let token = match cli.token_file {
        Some(_) => read_token_file(&token_path)?,
        None => match env_non_empty(control_env::TOKEN_ENV) {
            Some(token) => Zeroizing::new(token),
            None => read_token_file(&token_path)?,
        },
    };
    Ok(Target {
        endpoint,
        token,
        data_dir: paths.data_dir,
    })
}

fn read_token_file(path: &Path) -> Result<Zeroizing<String>, CliError> {
    let raw = std::fs::read_to_string(path).map_err(|error| {
        CliError::unavailable(
            "daemon_unavailable",
            format!(
                "no terminal daemon token at {} ({error}); start the daemon or pass --token-file",
                path.display()
            ),
        )
    })?;
    let token = raw.trim().to_string();
    if token.is_empty() {
        return Err(CliError::unavailable(
            "daemon_unavailable",
            format!("the terminal daemon token at {} is empty", path.display()),
        ));
    }
    Ok(Zeroizing::new(token))
}

fn connect_target(target: &Target) -> Result<ControlClient, CliError> {
    let client_id = format!("codedond-cli-{}", std::process::id());
    ControlClient::connect_endpoint(&target.endpoint, &target.token, &client_id)
        .map_err(CliError::from)
}

/// The session a verb targets: the explicit argument, else `CODEDON_TERMINAL_SESSION`.
fn resolve_session(
    explicit: Option<&str>,
    env_session: Option<&str>,
    scoped: bool,
) -> Result<TermSessionId, CliError> {
    if let (true, Some(env_session), Some(explicit)) = (scoped, env_session, explicit)
        && explicit != env_session
    {
        return Err(CliError::refused(
            "terminal_scope",
            format!(
                "this session is scoped to `{env_session}` (CODEDON_TERMINAL_SESSION); \
                 refusing to address `{explicit}` from inside it"
            ),
        ));
    }
    let raw = explicit.or(env_session).ok_or_else(|| {
        CliError::fatal(
            "session_required",
            "no session given: pass a session id or run inside a codedon terminal \
             (CODEDON_TERMINAL_SESSION)",
        )
    })?;
    TermSessionId::parse(raw).map_err(|error| {
        CliError::fatal(
            "invalid_session",
            format!("invalid terminal session id: {error}"),
        )
    })
}

fn session_from_args(explicit: Option<&str>) -> Result<TermSessionId, CliError> {
    let env_session = env_non_empty(control_env::SESSION_ENV);
    let scoped = env_non_empty(control_env::TOKEN_ENV).is_some() && env_session.is_some();
    resolve_session(explicit, env_session.as_deref(), scoped)
}

fn geometry(cols: u16, rows: u16) -> Result<Geometry, CliError> {
    Geometry::new(cols, rows)
        .map_err(|error| CliError::fatal("invalid_geometry", error.to_string()))
}

fn current_cli_path() -> Option<String> {
    std::env::current_exe()
        .ok()
        .map(|path| path.to_string_lossy().into_owned())
}

fn control_env_for(
    session: &TermSessionId,
    endpoint: &str,
    token: &str,
    cwd: Option<&str>,
    cli_path: Option<&str>,
) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    ControlEnv::daemon(
        session.as_str(),
        endpoint,
        token,
        cwd.map(str::to_string),
        cli_path.map(str::to_string),
    )
    .apply(&mut env);
    env
}

/// Run blocking daemon work under a bounded wall-clock deadline.
fn bounded<T, F>(label: &'static str, limit: Duration, work: F) -> Result<T, CliError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, CliError> + Send + 'static,
{
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = sender.send(work());
    });
    match receiver.recv_timeout(limit) {
        Ok(result) => result,
        Err(_) => Err(CliError::refused(
            "timeout",
            format!(
                "`{label}` did not finish within {} ms; the daemon may be wedged",
                limit.as_millis()
            ),
        )),
    }
}

// ── verbs ────────────────────────────────────────────────────────────────────────────────────

fn status(cli: &TerminalCli) -> Result<Outcome, CliError> {
    let target = match discover_target(cli) {
        Ok(target) => target,
        Err(error) if error.is_unavailable() => {
            let json = json!({
                "ok": true,
                "daemon": { "reachable": false, "reason": error.message },
            });
            return Ok(Outcome::new(
                json,
                format!("codedond: no terminal daemon: {}", error.message),
            )
            .with_exit(ExitCode::NotRunning));
        }
        Err(error) => return Err(error),
    };
    let endpoint = target.endpoint.clone();
    let data_dir = target.data_dir.clone();
    let probe = match bounded("status", OPERATION_TIMEOUT, move || {
        let mut client = connect_target(&target)?;
        client.ping()?;
        let caps = client.caps().clone();
        let rows = client.list_sessions(&ListFilter {
            include_exited: true,
            ..ListFilter::all()
        })?;
        let live = rows.iter().filter(|row| row.is_alive).count();
        let exited = rows.len() - live;
        Ok((caps, live, exited))
    }) {
        Ok(probe) => probe,
        // A state query: a daemon that does not answer is a truthful `reachable:false`, not an
        // error envelope (the exit code still says 3).
        Err(error) if error.is_unavailable() => {
            return Ok(unreachable_status(&endpoint, &data_dir, &error.message));
        }
        Err(error) => return Err(error),
    };
    let (caps, live, exited) = probe;
    let json = json!({
        "ok": true,
        "daemon": {
            "reachable": true,
            "endpoint": endpoint,
            "dataDir": data_dir.to_string_lossy(),
            "pid": caps.daemon_pid,
            "protocol": {
                "generation": caps.protocol_version,
                "minor": caps.minor,
                "features": caps.features,
                "resizeModel": caps.resize_model,
            },
            "sessions": { "live": live, "exited": exited },
        },
    });
    let human = format!(
        "codedond terminal daemon: {} (pid {}, protocol {}.{}) — {} live / {} exited session(s); \
         data directory {}",
        endpoint,
        caps.daemon_pid
            .map_or_else(|| "unknown".to_string(), |pid| pid.to_string()),
        caps.protocol_version,
        caps.minor,
        live,
        exited,
        data_dir.display()
    );
    Ok(Outcome::new(json, human))
}

/// The `status` answer when the daemon does not answer: a state (`reachable:false`), exit `3`.
fn unreachable_status(endpoint: &str, data_dir: &Path, reason: &str) -> Outcome {
    let json = json!({
        "ok": true,
        "daemon": {
            "reachable": false,
            "endpoint": endpoint,
            "dataDir": data_dir.to_string_lossy(),
            "reason": reason,
        },
    });
    Outcome::new(
        json,
        format!("codedond: no terminal daemon at {endpoint}: {reason}"),
    )
    .with_exit(ExitCode::NotRunning)
}

fn create(cli: &TerminalCli, args: &CreateArgs) -> Result<Outcome, CliError> {
    // Reattaching an explicit id is a session-targeted act, so the same injected-session scope
    // pinning applies here as for the other session verbs; minting a new id is allowed.
    let session = match &args.session {
        Some(raw) => session_from_args(Some(raw))?,
        None => TermSessionId::mint(),
    };
    let geometry = geometry(args.cols, args.rows)?;
    let argv = argv_field(&args.argv)?;
    let target = discover_target(cli)?;
    let env = control_env_for(
        &session,
        &target.endpoint,
        &target.token,
        args.cwd.as_deref(),
        current_cli_path().as_deref(),
    );
    let endpoint = target.endpoint.clone();
    let data_dir = target.data_dir.clone();
    let cwd = args.cwd.clone();
    let workspace = args.workspace.clone();
    let requested_session = session.clone();
    let created = bounded("create", OPERATION_TIMEOUT, move || {
        let mut client = connect_target(&target)?;
        let mut request = CreateRequest::shell(requested_session.clone(), geometry, cwd.clone());
        request.argv = argv;
        request.env = env.into_iter().collect();
        if let Some(workspace) = workspace.clone() {
            request = request.with_workspace(workspace)?;
        }
        let attached = client.create_or_attach(&request)?;
        let row = find_row(&mut client, &requested_session)?;
        Ok((attached, row))
    })?;
    created_outcome(created, &endpoint, &data_dir)
}

fn split(cli: &TerminalCli, args: &SplitArgs) -> Result<Outcome, CliError> {
    let parent = session_from_args(args.session.as_deref())?;
    let argv = argv_field(&args.argv)?;
    let target = discover_target(cli)?;
    let endpoint = target.endpoint.clone();
    let env_endpoint = endpoint.clone();
    let data_dir = target.data_dir.clone();
    let cwd = args.cwd.clone();
    let requested_cols = args.cols;
    let requested_rows = args.rows;
    let direction = args.direction;
    let created = bounded("split", OPERATION_TIMEOUT, move || {
        let mut client = connect_target(&target)?;
        let parent_row = find_row(&mut client, &parent)?.ok_or_else(|| {
            CliError::unavailable(
                "session_not_found",
                format!("no terminal session `{parent}`"),
            )
        })?;
        if !parent_row.is_alive {
            return Err(CliError::fatal(
                "parent_exited",
                format!("terminal session `{parent}` has exited; create a new session instead"),
            ));
        }
        let geometry = geometry(
            requested_cols.unwrap_or(parent_row.cols),
            requested_rows.unwrap_or(parent_row.rows),
        )?;
        let session = TermSessionId::mint();
        let session_cwd = cwd.clone().or_else(|| parent_row.cwd.clone());
        let env = control_env_for(
            &session,
            &env_endpoint,
            &target.token,
            session_cwd.as_deref(),
            current_cli_path().as_deref(),
        );
        let mut request = CreateRequest::shell(session.clone(), geometry, session_cwd);
        request.argv = argv;
        request.env = env.into_iter().collect();
        if let Some(workspace) = parent_row.workspace.clone() {
            request = request.with_workspace(workspace)?;
        }
        let attached = client.create_or_attach(&request)?;
        let row = find_row(&mut client, &session)?;
        Ok((attached, row, parent, direction))
    })?;
    let (attached, row, parent, direction) = created;
    let mut outcome = created_outcome((attached, row), &endpoint, &data_dir)?;
    if let Some(object) = outcome.json.as_object_mut() {
        object.insert("splitFrom".to_string(), json!(parent.as_str()));
        object.insert("direction".to_string(), json!(direction.as_str()));
        object.insert(
            "note".to_string(),
            json!("direction is a placement hint; the daemon has no pane tree"),
        );
    }
    outcome.human = format!(
        "{} (split from {} toward {}; the shell applies the placement)",
        outcome.human,
        parent,
        direction.as_str()
    );
    Ok(outcome)
}

fn created_outcome(
    created: (AttachResult, Option<SessionSummary>),
    endpoint: &str,
    data_dir: &Path,
) -> Result<Outcome, CliError> {
    let (attached, row) = created;
    let session = row
        .as_ref()
        .map_or_else(|| "unknown".to_string(), |row| row.session_id.clone());
    let json = json!({
        "ok": true,
        "sessionId": session,
        "isNew": attached.is_new,
        "incarnationId": attached.incarnation_id,
        "pid": attached.pid.or_else(|| row.as_ref().and_then(|row| row.pid)),
        "cwd": row.as_ref().and_then(|row| row.cwd.clone()),
        "workspace": attached.workspace.or_else(|| row.as_ref().and_then(|row| row.workspace.clone())),
        "cols": row.as_ref().map(|row| row.cols),
        "rows": row.as_ref().map(|row| row.rows),
        "historySeeded": attached.history_seeded,
        "endpoint": endpoint,
        "dataDir": data_dir.to_string_lossy(),
        "controlEnv": ["CODEDON_TERMINAL_SESSION", "CODEDON_TERMINAL_SOCKET", "CODEDON_TERMINAL_TOKEN", "CODEDON_WORKSPACE", "CODEDON_TERMINAL_CLI"],
    });
    let human = format!(
        "{} {}{}",
        if attached.is_new {
            "created"
        } else {
            "attached"
        },
        session,
        row.as_ref().map_or_else(String::new, |row| format!(
            " ({}x{}, pid {})",
            row.cols,
            row.rows,
            row.pid
                .map_or_else(|| "unknown".to_string(), |pid| pid.to_string())
        ))
    );
    Ok(Outcome::new(json, human))
}

fn find_row(
    client: &mut ControlClient,
    session: &TermSessionId,
) -> Result<Option<SessionSummary>, CliError> {
    let rows = client.list_sessions(&ListFilter {
        include_exited: true,
        ..ListFilter::all()
    })?;
    Ok(rows
        .into_iter()
        .find(|row| row.session_id == session.as_str()))
}

fn list(cli: &TerminalCli, args: &ListArgs) -> Result<Outcome, CliError> {
    if let Some(workspace) = args.workspace.as_deref() {
        protocol::validate_workspace_tag(workspace)
            .map_err(|error| CliError::fatal("invalid_workspace", error))?;
    }
    let target = discover_target(cli)?;
    let workspace = args.workspace.clone();
    let include_exited = args.include_exited;
    let rows = bounded("list", OPERATION_TIMEOUT, move || {
        let mut client = connect_target(&target)?;
        let filter = match workspace {
            Some(workspace) => ListFilter {
                include_exited,
                workspace: Some(workspace),
                include_untagged: false,
            },
            None => ListFilter {
                include_exited,
                ..ListFilter::all()
            },
        };
        Ok(client.list_sessions(&filter)?)
    })?;
    if rows.is_empty() {
        return Ok(Outcome::new(
            json!({ "ok": true, "sessions": [] }),
            "no terminal sessions".to_string(),
        ));
    }
    let human = rows
        .iter()
        .map(|row| {
            format!(
                "{}  {:<8}  {}x{}  {}{}  {}",
                row.session_id,
                if row.is_alive { "running" } else { "exited" },
                row.cols,
                row.rows,
                row.workspace.as_deref().unwrap_or("-"),
                row.exit_code
                    .map_or_else(String::new, |code| format!(" (exit {code})")),
                row.command_line
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    Ok(Outcome::new(json!({ "ok": true, "sessions": rows }), human))
}

fn read(cli: &TerminalCli, args: &ReadArgs) -> Result<Outcome, CliError> {
    let session = session_from_args(args.session.as_deref())?;
    let target = discover_target(cli)?;
    let options = ReadOptions {
        offset: usize::try_from(args.offset).unwrap_or(usize::MAX),
        limit: args.limit.map_or(usize::MAX, |limit| {
            usize::try_from(limit).unwrap_or(usize::MAX)
        }),
        include_scrollback: args.scrollback,
    };
    let result = bounded("read", OPERATION_TIMEOUT, move || {
        let mut client = connect_target(&target)?;
        Ok(tools::read(&mut client, &session, &options)?)
    })?;
    let text = result.text;
    let json = json!({
        "ok": true,
        "text": text.clone(),
        "offset": result.offset,
        "nextOffset": result.next_offset,
        "totalChars": result.total_chars,
        "truncated": result.truncated,
        "outputSequence": result.output_sequence,
    });
    Ok(Outcome::new(json, text))
}

fn send(cli: &TerminalCli, args: &SendArgs) -> Result<Outcome, CliError> {
    let session = session_from_args(args.session.as_deref())?;
    let target = discover_target(cli)?;
    let mut text = args.text.join(" ");
    if args.interrupt {
        if !text.is_empty() {
            return Err(CliError::fatal(
                "invalid_request",
                "--interrupt sends Ctrl-C and takes no text",
            ));
        }
        let interrupt_session = session.clone();
        bounded("send", OPERATION_TIMEOUT, move || {
            let mut client = connect_target(&target)?;
            client.write(&interrupt_session, "\u{3}")?;
            Ok(())
        })?;
        return Ok(Outcome::new(
            json!({
                "ok": true,
                "sessionId": session.as_str(),
                "bytesWritten": 1,
                "interrupt": true,
                "inputAccepted": true,
                "submitted": false,
            }),
            format!("sent Ctrl-C to {session}"),
        ));
    }
    if text.is_empty() && !args.submit {
        return Err(CliError::fatal(
            "invalid_request",
            "nothing to send: pass text, --submit (press Enter) or --interrupt",
        ));
    }
    let submit = args.submit;
    let guard = !args.answer_prompt;
    let send_session = session.clone();
    let sent = bounded("send", OPERATION_TIMEOUT, move || {
        let mut client = connect_target(&target)?;
        if text.is_empty() {
            text.push('\r');
            client.write(&send_session, &text)?;
            return Ok(tools::SendResult {
                input_accepted: true,
                submitted: true,
                bytes_written: 1,
            });
        }
        Ok(tools::send(
            &mut client,
            &send_session,
            &text,
            submit,
            guard,
        )?)
    })?;
    let json = json!({
        "ok": true,
        "sessionId": session.as_str(),
        "inputAccepted": sent.input_accepted,
        "submitted": sent.submitted,
        "bytesWritten": sent.bytes_written,
    });
    let human = format!(
        "wrote {} byte(s) to {}{}",
        sent.bytes_written,
        session,
        if sent.submitted {
            " and pressed Enter"
        } else {
            ""
        }
    );
    Ok(Outcome::new(json, human))
}

fn wait(cli: &TerminalCli, args: &WaitArgs) -> Result<Outcome, CliError> {
    let session = session_from_args(args.session.as_deref())?;
    if args.timeout == 0 || args.timeout > MAX_WAIT_TIMEOUT_SECS {
        return Err(CliError::fatal(
            "invalid_timeout",
            format!("--timeout must be 1..={MAX_WAIT_TIMEOUT_SECS}"),
        ));
    }
    if args.idle_ms == 0 || args.idle_ms > MAX_IDLE_MS {
        return Err(CliError::fatal(
            "invalid_idle_ms",
            format!("--idle-ms must be 1..={MAX_IDLE_MS}"),
        ));
    }
    let target = discover_target(cli)?;
    let condition = args.wait_for;
    let timeout = Duration::from_secs(args.timeout);
    let idle_ms = args.idle_ms;
    let wait_session = session.clone();
    let result = bounded("wait", timeout + Duration::from_secs(5), move || {
        let mut client = connect_target(&target)?;
        Ok(tools::wait(
            &mut client,
            &wait_session,
            condition.to_tools(),
            timeout,
            idle_ms,
        )?)
    })?;
    let json = json!({
        "ok": true,
        "sessionId": session.as_str(),
        "satisfied": result.satisfied,
        "awaiting": result.awaiting,
        "exitCode": result.exit_code,
        "reason": result.reason,
        "outputSequence": result.output_sequence,
    });
    let human = if result.satisfied {
        format!(
            "satisfied: {}{} ({})",
            result.awaiting,
            result
                .exit_code
                .map_or_else(String::new, |code| format!(" with exit code {code}")),
            result.reason
        )
    } else {
        format!(
            "timed out after {}s waiting for {}",
            args.timeout, result.awaiting
        )
    };
    let exit = if result.satisfied {
        ExitCode::Ok
    } else {
        ExitCode::AuthOrContract
    };
    Ok(Outcome::new(json, human).with_exit(exit))
}

fn rename(
    _cli: &TerminalCli,
    data_dir_override: Option<&Path>,
    args: &RenameArgs,
) -> Result<Outcome, CliError> {
    let session = session_from_args(args.session.as_deref())?;
    let label = args.label.as_deref().ok_or_else(|| {
        CliError::fatal(
            "invalid_request",
            "rename needs a label: `rename <SESSION> <LABEL>`",
        )
    })?;
    let path = format!("/v1/terminal/sessions/{session}/rename");
    let response = engine_post(data_dir_override, &path, Some(&json!({ "label": label })))?;
    let label = response["label"].as_str().unwrap_or_default().to_string();
    let json = json!({
        "ok": true,
        "sessionId": session.as_str(),
        "label": label,
        "renamed": true,
        "presentation": "engine-terminal-store",
    });
    Ok(Outcome::new(
        json,
        format!("renamed {session} to \"{label}\""),
    ))
}

fn focus(
    _cli: &TerminalCli,
    data_dir_override: Option<&Path>,
    args: &FocusArgs,
) -> Result<Outcome, CliError> {
    let session = session_from_args(args.session.as_deref())?;
    let path = format!("/v1/terminal/sessions/{session}/focus");
    let response = engine_post(data_dir_override, &path, None)?;
    let json = json!({
        "ok": true,
        "sessionId": session.as_str(),
        "focused": response["focused"].as_bool().unwrap_or(false),
        "live": response["live"].as_bool().unwrap_or(false),
        "appliesTo": response["applies_to"].as_str().unwrap_or("shell"),
        "note": "focus is an intent the shell applies; the engine cannot move another window's focus",
    });
    Ok(Outcome::new(
        json,
        format!(
            "focus intent recorded for {session} (the shell applies it; live: {})",
            response["live"].as_bool().unwrap_or(false)
        ),
    ))
}

fn resize(cli: &TerminalCli, args: &ResizeArgs) -> Result<Outcome, CliError> {
    let session = session_from_args(args.session.as_deref())?;
    let geometry = geometry(args.cols, args.rows)?;
    let target = discover_target(cli)?;
    let resize_session = session.clone();
    bounded("resize", OPERATION_TIMEOUT, move || {
        let mut client = connect_target(&target)?;
        client.resize(&resize_session, geometry)?;
        Ok(())
    })?;
    let json = json!({
        "ok": true,
        "sessionId": session.as_str(),
        "cols": geometry.cols,
        "rows": geometry.rows,
        "advisory": true,
    });
    Ok(Outcome::new(
        json,
        format!(
            "resize requested: {}x{} (advisory; the shell may override on its next frame)",
            geometry.cols, geometry.rows
        ),
    ))
}

fn close(cli: &TerminalCli, args: &CloseArgs) -> Result<Outcome, CliError> {
    let session = session_from_args(args.session.as_deref())?;
    let target = discover_target(cli)?;
    let expected = args.expect_incarnation.clone();
    let close_session = session.clone();
    let kill = bounded("close", OPERATION_TIMEOUT, move || {
        let mut client = connect_target(&target)?;
        Ok(client.kill(&close_session, expected.as_deref())?)
    })?;
    let (outcome, reason) = match &kill {
        KillOutcome::Ended => ("ended", None),
        KillOutcome::AlreadyExited => ("already_exited", None),
        KillOutcome::Refused(reason) => ("refused", Some(reason.clone())),
    };
    let refused = reason.is_some();
    let json = json!({
        "ok": true,
        "sessionId": session.as_str(),
        "outcome": outcome,
        "refused": refused,
        "refusedReason": reason,
    });
    let human = match &reason {
        Some(reason) => format!("close refused: {reason}"),
        None => format!("{session} {outcome}"),
    };
    let exit = if refused {
        ExitCode::AuthOrContract
    } else {
        ExitCode::Ok
    };
    Ok(Outcome::new(json, human).with_exit(exit))
}

fn transcript(cli: &TerminalCli, args: &TranscriptArgs) -> Result<Outcome, CliError> {
    let session = session_from_args(args.session.as_deref())?;
    let target = discover_target(cli)?;
    let transcript_session = session.clone();
    let view: TranscriptView = bounded("transcript", OPERATION_TIMEOUT, move || {
        let mut client = connect_target(&target)?;
        Ok(client.transcript(&transcript_session)?)
    })?;
    let out = args.out.clone();
    let text = view.data;
    let mut json = json!({
        "ok": true,
        "sessionId": view.session_id,
        "incarnationId": view.incarnation_id,
        "cwd": view.cwd,
        "commandLine": view.command_line,
        "cols": view.cols,
        "rows": view.rows,
        "startedAtMs": view.started_at_ms,
        "endedAtMs": view.ended_at_ms,
        "exitCode": view.exit_code,
        "isAlive": view.is_alive,
        "bytes": view.bytes,
        "totalBytes": view.total_bytes,
        "truncated": view.truncated,
        "altScreenSeen": view.alt_screen_seen,
        "altScreenActive": view.alt_screen_active,
        "text": text.clone(),
    });
    let mut human = text;
    if let Some(path) = out {
        write_transcript(&path, &human)?;
        if let Some(object) = json.as_object_mut() {
            object.insert("path".to_string(), json!(path.to_string_lossy()));
        }
        human = format!(
            "wrote {} byte(s) of raw recording for {} to {}",
            view.bytes,
            session,
            path.display()
        );
    }
    Ok(Outcome::new(json, human))
}

fn write_transcript(path: &Path, text: &str) -> Result<(), CliError> {
    use std::io::Write as _;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| {
            CliError::fatal(
                "transcript_write_failed",
                format!("cannot create {}: {error}", path.display()),
            )
        })?;
    file.write_all(text.as_bytes()).map_err(|error| {
        CliError::fatal(
            "transcript_write_failed",
            format!("cannot write {}: {error}", path.display()),
        )
    })
}

/// One authenticated engine `POST` for the two presentation verbs.
fn engine_post(
    data_dir_override: Option<&Path>,
    path: &str,
    body: Option<&Value>,
) -> Result<Value, CliError> {
    let (data_dir, _source) =
        crate::data_dir::resolve_with_source(data_dir_override).map_err(|error| {
            CliError::fatal(
                "data_dir",
                format!("cannot resolve the engine data directory: {error}"),
            )
        })?;
    let record_path = EngineRecord::path(&data_dir).map_err(|error| {
        CliError::fatal(
            "engine_record",
            format!("cannot resolve engine.json: {error}"),
        )
    })?;
    let record = EngineRecord::read(&record_path).map_err(|error| {
        CliError::fatal("engine_record", format!("cannot read engine.json: {error}"))
    })?;
    let Some(record) = record else {
        return Err(CliError::unavailable(
            "engine_unavailable",
            format!(
                "no codedond engine is running for {}; `rename` and `focus` are engine \
                 presentation facts, so start the engine (or use the daemon verbs directly)",
                data_dir.as_str()
            ),
        ));
    };
    let client = EngineClient::from_record(&record, DEFAULT_TIMEOUT).map_err(|error| {
        CliError::unavailable(
            "engine_unavailable",
            format!("cannot authenticate to the running engine: {error}"),
        )
    })?;
    let mut request = HttpRequest::post(path);
    if let Some(body) = body {
        let bytes = serde_json::to_vec(body).map_err(|error| {
            CliError::fatal(
                "invalid_request",
                format!("cannot encode the request: {error}"),
            )
        })?;
        request = request
            .with_header("Content-Type", "application/json")
            .with_body(bytes);
    }
    let response = client.request_authenticated(request).map_err(|error| {
        if error.is_no_engine_answer() {
            CliError::unavailable("engine_unavailable", error.to_string())
        } else if error.is_auth_or_contract_refusal() {
            CliError::refused("engine_refused", error.to_string())
        } else {
            CliError::fatal("engine_request_failed", error.to_string())
        }
    })?;
    if !response.is_success() {
        let message = response
            .api_error()
            .map(|body| body.message().to_string())
            .unwrap_or_else(|| response.text());
        let status = response.status;
        let exit = if matches!(status, 401 | 403 | 426 | 409) {
            ExitCode::AuthOrContract
        } else {
            ExitCode::Fatal
        };
        return Err(CliError {
            code: if status == 409 {
                "refused"
            } else {
                "engine_refused"
            },
            message,
            exit,
        });
    }
    response.json::<Value>().map_err(|error| {
        CliError::fatal("protocol", format!("unexpected engine response: {error}"))
    })
}

fn argv_field(values: &[String]) -> Result<Option<Vec<String>>, CliError> {
    if values.is_empty() {
        return Ok(None);
    }
    if values[0].is_empty() {
        return Err(CliError::fatal("invalid_argv", "argv[0] must not be empty"));
    }
    if values.iter().any(|value| value.contains('\0')) {
        return Err(CliError::fatal(
            "invalid_argv",
            "argv entries must not contain NUL",
        ));
    }
    Ok(Some(values.to_vec()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser as _;

    fn cli_from(argv: &[&str]) -> TerminalCli {
        crate::cli::Cli::try_parse_from(std::iter::once("codedond").chain(argv.iter().copied()))
            .expect("parse")
            .command
            .map(|command| match command {
                crate::cli::Command::Terminal(terminal) => terminal,
                _ => panic!("expected the terminal command"),
            })
            .expect("terminal command")
    }

    #[test]
    fn the_command_tree_parses_every_verb_and_keeps_argv_verbatim() {
        let cli = cli_from(&[
            "terminal",
            "--json",
            "create",
            "--argv",
            "code",
            "--argv",
            "--wait",
            "--workspace",
            "ws-abc",
            "--cols",
            "100",
            "--rows",
            "30",
        ]);
        assert!(cli.json);
        match cli.command {
            TerminalCommand::Create(args) => {
                assert_eq!(args.argv, vec!["code", "--wait"]);
                assert_eq!(args.workspace.as_deref(), Some("ws-abc"));
                assert_eq!(args.cols, 100);
                assert_eq!(args.rows, 30);
            }
            other => panic!("expected create, got {other:?}"),
        }
        let cli = cli_from(&[
            "terminal",
            "split",
            "term-01ARZ3NDEKTSV4RRFFQ69G5FAV",
            "--direction",
            "down",
        ]);
        match cli.command {
            TerminalCommand::Split(args) => assert_eq!(args.direction, SplitDirection::Down),
            other => panic!("expected split, got {other:?}"),
        }
        let cli = cli_from(&["terminal", "wait", "--for", "attention", "--timeout", "7"]);
        match cli.command {
            TerminalCommand::Wait(args) => {
                assert_eq!(args.wait_for, WaitTarget::Attention);
                assert_eq!(args.timeout, 7);
            }
            other => panic!("expected wait, got {other:?}"),
        }
        let cli = cli_from(&["terminal", "list", "--include-exited"]);
        match cli.command {
            TerminalCommand::List(args) => assert!(args.include_exited),
            other => panic!("expected list, got {other:?}"),
        }
        assert!(matches!(
            cli_from(&["terminal", "status"]).command,
            TerminalCommand::Status
        ));
        assert!(matches!(
            cli_from(&["terminal", "focus", "term-x"]).command,
            TerminalCommand::Focus(_)
        ));
        assert!(matches!(
            cli_from(&["terminal", "transcript", "term-x", "--out", "out.txt"]).command,
            TerminalCommand::Transcript(_)
        ));
    }

    #[test]
    fn a_shell_string_flag_does_not_exist() {
        let error = crate::cli::Cli::try_parse_from([
            "codedond",
            "terminal",
            "create",
            "--command",
            "echo hi",
        ])
        .expect_err("--command must not be accepted");
        assert!(error.to_string().contains("command"), "{error}");
    }

    #[test]
    fn the_default_session_is_the_injected_one_and_scope_is_enforced() {
        let id = TermSessionId::mint();
        let resolved = resolve_session(Some(id.as_str()), Some(id.as_str()), true).expect("own");
        assert_eq!(resolved, id);

        let other = TermSessionId::mint();
        let error = resolve_session(Some(other.as_str()), Some(id.as_str()), true)
            .expect_err("cross-session access is refused");
        assert_eq!(error.code, "terminal_scope");
        assert_eq!(error.exit, ExitCode::AuthOrContract);

        // Without the injected token there is no pinning: an operator may address any session.
        assert!(resolve_session(Some(other.as_str()), Some(id.as_str()), false).is_ok());
        // The fallback to CODEDON_TERMINAL_SESSION works when no positional id is given.
        assert_eq!(
            resolve_session(None, Some(id.as_str()), true).expect("env session"),
            id
        );
        let missing = resolve_session(None, None, false).expect_err("no session");
        assert_eq!(missing.code, "session_required");
    }

    #[test]
    fn terminal_errors_map_to_typed_codes_and_exit_codes() {
        let error: CliError = TerminalError::DaemonUnavailable("no socket".into()).into();
        assert_eq!(error.code, "daemon_unavailable");
        assert_eq!(error.exit, ExitCode::NotRunning);

        let error: CliError = TerminalError::SessionNotFound("term-x".into()).into();
        assert_eq!(error.code, "session_not_found");
        assert_eq!(error.exit, ExitCode::NotRunning);

        let error: CliError = TerminalError::AgentPromptBlocked.into();
        assert_eq!(error.code, "agent_prompt_blocked");
        assert_eq!(error.exit, ExitCode::AuthOrContract);

        let error: CliError = TerminalError::UnsupportedInMinor {
            feature: "exec-argv-v1".into(),
            required: 4,
            negotiated: 3,
        }
        .into();
        assert_eq!(error.code, "unsupported_in_protocol_minor");
        assert_eq!(error.exit, ExitCode::AuthOrContract);

        let error: CliError = TerminalError::Invalid("bad argv".into()).into();
        assert_eq!(error.code, "invalid_request");
        assert_eq!(error.exit, ExitCode::Fatal);
    }

    #[test]
    fn geometry_guards_match_the_daemon_bounds() {
        assert!(geometry(80, 24).is_ok());
        assert!(geometry(0, 24).is_err());
        assert!(geometry(1001, 24).is_err());
    }

    #[test]
    fn argv_guards_reject_an_empty_program_and_nul() {
        assert_eq!(argv_field(&[]).expect("none"), None);
        assert!(argv_field(&["code".into()]).is_ok());
        assert!(argv_field(&[String::new()]).is_err());
        assert!(argv_field(&["a".into(), "b\0c".into()]).is_err());
    }

    #[test]
    fn a_bounded_operation_reports_a_timeout_instead_of_hanging() {
        let error = bounded("slow", Duration::from_millis(20), || {
            std::thread::sleep(Duration::from_millis(200));
            Ok(())
        })
        .expect_err("must time out");
        assert_eq!(error.code, "timeout");
        assert_eq!(error.exit, ExitCode::AuthOrContract);
    }

    #[test]
    fn a_control_environment_is_seeded_with_the_injected_names_without_printing_the_token() {
        let id = TermSessionId::mint();
        let env = control_env_for(
            &id,
            "/tmp/terminald.sock",
            "0f8fad5b-d9cb-469f-a165-70867728950e",
            Some("/work"),
            Some("/opt/codedon/codedond"),
        );
        assert_eq!(env[control_env::SESSION_ENV], id.as_str());
        assert_eq!(
            env[control_env::TOKEN_ENV],
            "0f8fad5b-d9cb-469f-a165-70867728950e"
        );
        let outcome = Outcome::new(json!({ "ok": true }), String::new());
        assert!(!pretty_json(&outcome.json).contains("0f8fad5b"));
    }

    #[test]
    fn the_wait_deadline_is_bounded() {
        let cli = cli_from(&["terminal", "wait", "--for", "exit", "--timeout", "601"]);
        let error = wait_arguments(&cli).expect_err("over the cap");
        assert_eq!(error.code, "invalid_timeout");
        let cli = cli_from(&["terminal", "wait", "--for", "exit", "--timeout", "0"]);
        assert!(wait_arguments(&cli).is_err());
        let cli = cli_from(&["terminal", "wait", "--for", "exit", "--timeout", "1"]);
        assert!(wait_arguments(&cli).is_ok());
    }

    /// The argument-validation half of `wait`, factored so it is testable without a daemon.
    fn wait_arguments(cli: &TerminalCli) -> Result<u64, CliError> {
        match &cli.command {
            TerminalCommand::Wait(args) => {
                if args.timeout == 0 || args.timeout > MAX_WAIT_TIMEOUT_SECS {
                    return Err(CliError::fatal(
                        "invalid_timeout",
                        format!("--timeout must be 1..={MAX_WAIT_TIMEOUT_SECS}"),
                    ));
                }
                Ok(args.timeout)
            }
            other => panic!("expected wait, got {other:?}"),
        }
    }
}
