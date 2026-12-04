//! The documented **terminal-control environment** a created terminal session receives so an agent
//! running inside it can drive its own session through the `codedond terminal` CLI (or the engine's
//! `terminal_*` MCP tools).
//!
//! This is the rebuild's replacement for the old product's `CODEDON_TERMINAL_URL/TOKEN/ID` injection
//! into every PTY (`docs/terminal-control.md` in the old tree): the identities changed because the
//! new architecture has a real terminal daemon and a real operator CLI, so the environment names the
//! daemon endpoint and its per-start token rather than the old in-app control server.
//!
//! | variable | value | when |
//! | --- | --- | --- |
//! | [`SESSION_ENV`] | the durable session id (`term-<ULID>`) | always |
//! | [`SOCKET_ENV`] | the daemon endpoint (Unix socket path / Windows named pipe) | daemon sessions |
//! | [`TOKEN_ENV`] | the daemon's per-start authentication token | daemon sessions |
//! | [`WORKSPACE_ENV`] | the session's absolute working directory, when the creator knew it | when known |
//! | [`CLI_ENV`] | the absolute `codedond` binary path | when resolvable |
//!
//! ## The security rules this module encodes
//!
//! 1. **The token is a secret.** [`ControlEnv`] redacts it in `Debug`, never implements
//!    `Serialize`, and [`scrub`] removes it from an environment map before anything durable (the
//!    fallback journal) or user-visible (the UI/diagnostics) is built. A session with no daemon
//!    (the in-process PTY fallback) gets the session/workspace/CLI variables and **no** socket/token:
//!    that backend has no daemon control channel, and the environment says so by omission.
//! 2. **The token is scoped by the CLI, not by the protocol.** `codedond terminal` pins the target
//!    to [`SESSION_ENV`] when the environment carries an injected token, but terminald protocol
//!    minor 4 authenticates with one per-daemon token and has no per-session ACL. The honest
//!    boundary is the OS user; `docs/gaps-terminal-cli.md` §5 states this instead of claiming a
//!    capability the wire does not have.
//! 3. **The raw token is never part of a tool result.** No command returns the environment map; this
//!    type is only used to build a child's environment and to scrub/redact it.

use std::collections::BTreeMap;
use std::fmt;

use zeroize::Zeroizing;

/// The session id the agent should address by default (`term-<ULID>`).
pub const SESSION_ENV: &str = "CODEDON_TERMINAL_SESSION";
/// The terminal daemon endpoint (Unix socket path or Windows named pipe).
pub const SOCKET_ENV: &str = "CODEDON_TERMINAL_SOCKET";
/// The terminal daemon's per-start authentication token.
pub const TOKEN_ENV: &str = "CODEDON_TERMINAL_TOKEN";
/// The session's absolute working directory, when the creator knew it.
pub const WORKSPACE_ENV: &str = "CODEDON_WORKSPACE";
/// The absolute path of the `codedond` binary that carries the `terminal` command group.
pub const CLI_ENV: &str = "CODEDON_TERMINAL_CLI";

/// Every variable this module documents, in documentation order.
pub const ALL_VARS: [&str; 5] = [SESSION_ENV, SOCKET_ENV, TOKEN_ENV, WORKSPACE_ENV, CLI_ENV];

/// The control environment for one session.
///
/// Construct it with [`ControlEnv::daemon`] for a daemon-backed session and
/// [`ControlEnv::in_process`] for the honest in-process fallback (which has no daemon control
/// channel). Apply it to a child environment with [`ControlEnv::apply`].
pub struct ControlEnv {
    session: String,
    socket: Option<String>,
    token: Option<Zeroizing<String>>,
    workspace: Option<String>,
    cli: Option<String>,
}

impl ControlEnv {
    /// A daemon-backed session: session id, daemon endpoint and token, plus the optional workspace
    /// root and CLI path.
    #[must_use]
    pub fn daemon(
        session: impl Into<String>,
        endpoint: impl Into<String>,
        token: impl Into<String>,
        workspace: Option<String>,
        cli: Option<String>,
    ) -> Self {
        Self {
            session: session.into(),
            socket: Some(endpoint.into()),
            token: Some(Zeroizing::new(token.into())),
            workspace: workspace.filter(|value| !value.is_empty()),
            cli: cli.filter(|value| !value.is_empty()),
        }
    }

    /// An in-process fallback session: session id, optional workspace root and CLI path. There is
    /// deliberately **no** socket/token because the fallback PTY lives in the shell process and has
    /// no daemon control channel; the CLI reports `daemon_unavailable`, never a fake control.
    #[must_use]
    pub fn in_process(
        session: impl Into<String>,
        workspace: Option<String>,
        cli: Option<String>,
    ) -> Self {
        Self {
            session: session.into(),
            socket: None,
            token: None,
            workspace: workspace.filter(|value| !value.is_empty()),
            cli: cli.filter(|value| !value.is_empty()),
        }
    }

    /// Whether this session can be controlled through the CLI/MCP (i.e. it is daemon-backed).
    #[must_use]
    pub fn is_daemon_controllable(&self) -> bool {
        self.socket.is_some() && self.token.is_some()
    }

    /// The session id this environment pins.
    #[must_use]
    pub fn session(&self) -> &str {
        &self.session
    }

    /// The daemon endpoint, when this is a daemon session.
    #[must_use]
    pub fn endpoint(&self) -> Option<&str> {
        self.socket.as_deref()
    }

    /// Insert every variable this environment defines into `env` (replacing an inherited value).
    ///
    /// The token is only inserted for a daemon-backed session. Callers must not log `env` after this
    /// call; use [`scrub`] first when the map is going anywhere durable.
    pub fn apply(&self, env: &mut BTreeMap<String, String>) {
        env.insert(SESSION_ENV.to_string(), self.session.clone());
        if let Some(socket) = &self.socket {
            env.insert(SOCKET_ENV.to_string(), socket.clone());
        }
        if let Some(workspace) = &self.workspace {
            env.insert(WORKSPACE_ENV.to_string(), workspace.clone());
        }
        if let Some(cli) = &self.cli {
            env.insert(CLI_ENV.to_string(), cli.clone());
        }
        if let Some(token) = &self.token {
            env.insert(TOKEN_ENV.to_string(), token.to_string());
        }
    }

    /// The redacted one-line description the UI/diagnostics may show: it never contains the token.
    #[must_use]
    pub fn describe(&self) -> &'static str {
        if self.is_daemon_controllable() {
            "daemon control env (session/socket/token/workspace/CLI; token hidden)"
        } else {
            "session env only (no daemon control channel: in-process fallback)"
        }
    }
}

impl fmt::Debug for ControlEnv {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ControlEnv")
            .field("session", &self.session)
            .field("socket", &self.socket)
            .field("token", &self.token.as_ref().map(|_| "<redacted>"))
            .field("workspace", &self.workspace)
            .field("cli", &self.cli)
            .finish()
    }
}

/// Remove the token variable from an environment map.
///
/// The fallback journal persists a bounded environment so a Reopen can preserve a launch; a token
/// must never reach it (the fallback has none today, but the journal is not the place to depend on
/// that). The UI and logs never receive an environment map at all.
pub fn scrub(env: &mut BTreeMap<String, String>) {
    env.remove(TOKEN_ENV);
}

/// Remove the token variable from an optional map (a no-op for `None`).
pub fn scrub_optional(env: &mut Option<BTreeMap<String, String>>) {
    if let Some(map) = env.as_mut() {
        scrub(map);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn daemon_env() -> ControlEnv {
        ControlEnv::daemon(
            "term-01ARZ3NDEKTSV4RRFFQ69G5FAV",
            "/tmp/terminald.sock",
            "0f8fad5b-d9cb-469f-a165-70867728950e",
            Some("/work/project".to_string()),
            Some("/opt/codedon/codedond".to_string()),
        )
    }

    #[test]
    fn a_daemon_environment_carries_every_documented_variable() {
        let mut env = BTreeMap::new();
        daemon_env().apply(&mut env);
        assert_eq!(env[SESSION_ENV], "term-01ARZ3NDEKTSV4RRFFQ69G5FAV");
        assert_eq!(env[SOCKET_ENV], "/tmp/terminald.sock");
        assert_eq!(env[TOKEN_ENV], "0f8fad5b-d9cb-469f-a165-70867728950e");
        assert_eq!(env[WORKSPACE_ENV], "/work/project");
        assert_eq!(env[CLI_ENV], "/opt/codedon/codedond");
    }

    #[test]
    fn the_in_process_fallback_has_no_control_channel_variables() {
        let control = ControlEnv::in_process(
            "term-01ARZ3NDEKTSV4RRFFQ69G5FAV",
            Some("/work/project".to_string()),
            None,
        );
        assert!(!control.is_daemon_controllable());
        let mut env = BTreeMap::new();
        control.apply(&mut env);
        assert!(env.contains_key(SESSION_ENV));
        assert_eq!(env[WORKSPACE_ENV], "/work/project");
        assert!(!env.contains_key(SOCKET_ENV));
        assert!(!env.contains_key(TOKEN_ENV));
        assert!(!env.contains_key(CLI_ENV));
    }

    #[test]
    fn the_token_is_redacted_from_debug_and_describe() {
        let control = daemon_env();
        let debug = format!("{control:?}");
        assert!(
            !debug.contains("0f8fad5b-d9cb-469f-a165-70867728950e"),
            "{debug}"
        );
        assert!(debug.contains("<redacted>"), "{debug}");
        assert!(
            !control.describe().contains("0f8fad5b"),
            "{}",
            control.describe()
        );
        assert!(control.describe().contains("token hidden"));
    }

    #[test]
    fn scrub_removes_only_the_token() {
        let mut env = BTreeMap::new();
        daemon_env().apply(&mut env);
        scrub(&mut env);
        assert!(!env.contains_key(TOKEN_ENV));
        assert!(env.contains_key(SESSION_ENV));
        assert!(env.contains_key(SOCKET_ENV));
        assert!(env.contains_key(WORKSPACE_ENV));
        assert!(env.contains_key(CLI_ENV));
    }

    #[test]
    fn empty_optionals_are_not_injected_as_empty_variables() {
        let control = ControlEnv::in_process("term-x", Some(String::new()), Some(String::new()));
        let mut env = BTreeMap::new();
        control.apply(&mut env);
        assert!(!env.contains_key(WORKSPACE_ENV));
        assert!(!env.contains_key(CLI_ENV));
    }
}
