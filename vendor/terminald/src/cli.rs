// Adapted from Orca (MIT), native/orca-terminal-host, commit bea9cdd3be.
// Copyright (c) 2026 Lovecast Inc. See LICENSES/orca-MIT.txt.
//
// Upstream takes every path on the command line because the Orca app always names them. A
// standalone tool also needs to be runnable without arguments, so this adaptation adds the
// platform default data directory (`CODEDON_TERMINALD_HOME`, else the OS state dir) plus the
// `--data-dir` override. Explicit flags always win; the protocol and endpoint semantics are
// unchanged.

use std::env;
use std::path::{Path, PathBuf};

/// Overrides the default data directory (daemon and client both read it).
pub const DATA_DIR_ENV: &str = "CODEDON_TERMINALD_HOME";
/// Overrides the endpoint for both the daemon and every client. On Windows the default named
/// pipe is stable *per user*, not per data directory, so two `CODEDON_TERMINALD_HOME` profiles
/// would otherwise fight over one pipe; this override is how the capture/proof harnesses (and a
/// user with two profiles) give each daemon its own endpoint. Explicit `--socket` still wins.
pub const SOCKET_ENV: &str = "CODEDON_TERMINALD_SOCKET";
pub const SOCKET_FILE: &str = "terminald.sock";
pub const TOKEN_FILE: &str = "terminald.token";
pub const PID_FILE: &str = "terminald.pid.json";
pub const LOG_FILE: &str = "terminald.log";

/// The endpoint override from the environment, if any (blank is ignored).
pub fn endpoint_from_env() -> Option<String> {
    env::var(SOCKET_ENV)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// `--socket`/`--token` values that the parser fills in from the data directory.
#[derive(Debug, Clone)]
pub struct DaemonArgs {
    pub socket_path: String,
    pub token_path: String,
    pub pid_path: Option<String>,
    pub launch_nonce: Option<String>,
    pub entry_path: Option<String>,
    pub app_version: Option<String>,
    pub spawner_exec_path: Option<String>,
    /// Set when the caller passed `--log-file`; the daemon itself does not write it (its log
    /// stream is stderr) and the `codedon-terminal daemon start` launcher redirects stderr there.
    pub log_file: Option<String>,
    /// Upstream hoisting flags (adopted from Orca; see PROVENANCE.md). The product does not
    /// set them, but the daemon accepts them so a re-vendor stays argument-compatible.
    pub spawn_admission_enforce: bool,
    pub login_session_watch: bool,
    pub fresh_daemon_scope: bool,
}

impl DaemonArgs {
    pub fn parse_from_env() -> Result<Self, String> {
        let args: Vec<String> = env::args().skip(1).collect();
        Self::parse(&args)
    }

    pub fn parse(argv: &[String]) -> Result<Self, String> {
        let mut socket_path = String::new();
        let mut token_path = String::new();
        let mut pid_path = None;
        let mut launch_nonce = None;
        let mut entry_path = None;
        let mut app_version = None;
        let mut spawner_exec_path = None;
        let mut log_file = None;
        let mut data_dir: Option<PathBuf> = None;
        let mut spawn_admission_enforce = false;
        let mut login_session_watch = false;
        let mut fresh_daemon_scope = false;
        let mut i = 0;
        while i < argv.len() {
            let flag = argv[i].as_str();
            match flag {
                "--socket"
                | "--token"
                | "--pid-record"
                | "--launch-nonce"
                | "--entry-path"
                | "--app-version"
                | "--spawner-exec-path"
                | "--log-file"
                | "--spawn-admission"
                | "--data-dir" => {
                    if i + 1 >= argv.len() {
                        return Err(format!("Missing value for {flag}"));
                    }
                    let val = argv[i + 1].clone();
                    match flag {
                        "--socket" => socket_path = val,
                        "--token" => token_path = val,
                        "--pid-record" => pid_path = Some(val),
                        "--launch-nonce" => launch_nonce = Some(val),
                        "--entry-path" => entry_path = Some(val),
                        "--app-version" => app_version = Some(val),
                        "--spawner-exec-path" => spawner_exec_path = Some(val),
                        "--log-file" => log_file = Some(val),
                        "--data-dir" => data_dir = Some(PathBuf::from(val)),
                        "--spawn-admission" => {
                            // Only the literal word `enforce` turns the admission limiter on;
                            // upstream's default is a bounded-but-unenforced controller.
                            spawn_admission_enforce = val == "enforce";
                        }
                        _ => {}
                    }
                    i += 2;
                }
                "--login-session-watch" => {
                    login_session_watch = true;
                    i += 1;
                }
                "--fresh-daemon-scope" => {
                    fresh_daemon_scope = true;
                    i += 1;
                }
                "--help" | "-h" => {
                    return Err(usage());
                }
                _ => {
                    i += 1;
                }
            }
        }

        let data_dir = data_dir.unwrap_or_else(default_data_dir);
        if socket_path.is_empty() {
            socket_path = endpoint_from_env().unwrap_or_else(|| default_endpoint(&data_dir));
        }
        if token_path.is_empty() {
            token_path = default_token_path(&data_dir).to_string_lossy().into_owned();
        }
        if pid_path.is_none() {
            pid_path = Some(default_pid_path(&data_dir).to_string_lossy().into_owned());
        }
        if pid_path.is_some() && launch_nonce.is_none() {
            launch_nonce = Some(uuid::Uuid::new_v4().to_string());
        }
        if socket_path.is_empty() {
            return Err(usage());
        }
        if pid_path.is_some() != launch_nonce.is_some() {
            return Err("Daemon PID record path and launch nonce must be provided together".into());
        }

        Ok(Self {
            socket_path,
            token_path,
            pid_path,
            launch_nonce,
            entry_path,
            app_version,
            spawner_exec_path,
            log_file,
            spawn_admission_enforce,
            login_session_watch,
            fresh_daemon_scope,
        })
    }
}

pub fn usage() -> String {
    "\
Usage: codedon-terminald [--data-dir <dir>] [--socket <path>] [--token <path>] [--pid-record <path>]
                         [--launch-nonce <nonce>] [--entry-path <path>] [--app-version <ver>]
                         [--spawner-exec-path <path>] [--log-file <path>]

Hosts persistent terminal sessions over an authenticated local socket.
Paths default to the platform data directory (CODEDON_TERMINALD_HOME). The daemon logs to stderr;
`codedon-terminal daemon start` redirects it into <data-dir>/terminald.log."
        .to_string()
}

/// The default data directory: `CODEDON_TERMINALD_HOME` if set, else a per-user state
/// directory (`%LOCALAPPDATA%\codedon\terminald` on Windows,
/// `$XDG_STATE_HOME/codedon/terminald` or `~/.local/state/codedon/terminald` elsewhere).
pub fn default_data_dir() -> PathBuf {
    if let Some(dir) = env::var_os(DATA_DIR_ENV).filter(|v| !v.is_empty()) {
        return PathBuf::from(dir);
    }
    platform_data_dir()
}

#[cfg(windows)]
fn platform_data_dir() -> PathBuf {
    if let Some(local) = env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
        return PathBuf::from(local).join("codedon").join("terminald");
    }
    env::temp_dir().join("codedon-terminald")
}

#[cfg(not(windows))]
fn platform_data_dir() -> PathBuf {
    if let Some(state) = env::var_os("XDG_STATE_HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(state).join("codedon").join("terminald");
    }
    if let Some(home) = env::var_os("HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(home)
            .join(".local")
            .join("state")
            .join("codedon")
            .join("terminald");
    }
    env::temp_dir().join(format!("codedon-terminald-{}", current_uid()))
}

/// The default endpoint for a data directory: a Unix socket path, or on Windows a named pipe
/// whose name is stable per user so a client can find the daemon across restarts.
pub fn default_endpoint(data_dir: &Path) -> String {
    #[cfg(windows)]
    {
        let user = env::var("USERNAME")
            .ok()
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "user".to_string());
        let sanitized: String = user
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        let _ = data_dir;
        format!(r"\\.\pipe\codedon-terminald-{sanitized}")
    }
    #[cfg(not(windows))]
    {
        data_dir.join(SOCKET_FILE).to_string_lossy().into_owned()
    }
}

pub fn default_token_path(data_dir: &Path) -> PathBuf {
    data_dir.join(TOKEN_FILE)
}

pub fn default_pid_path(data_dir: &Path) -> PathBuf {
    data_dir.join(PID_FILE)
}

pub fn default_log_path(data_dir: &Path) -> PathBuf {
    data_dir.join(LOG_FILE)
}

#[cfg(unix)]
fn current_uid() -> u32 {
    // SAFETY: getuid has no preconditions and cannot fail; it only reads this process's uid.
    unsafe { libc::getuid() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<DaemonArgs, String> {
        DaemonArgs::parse(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn explicit_paths_win_over_data_dir() {
        let args = parse(&[
            "--data-dir",
            "ignored",
            "--socket",
            "/tmp/x.sock",
            "--token",
            "/tmp/x.token",
            "--launch-nonce",
            "n1",
            "--pid-record",
            "/tmp/x.pid",
        ])
        .expect("parse");
        assert_eq!(args.socket_path, "/tmp/x.sock");
        assert_eq!(args.token_path, "/tmp/x.token");
        assert_eq!(args.pid_path.as_deref(), Some("/tmp/x.pid"));
        assert_eq!(args.launch_nonce.as_deref(), Some("n1"));
    }

    #[test]
    fn data_dir_fills_defaults_and_pid_record_gets_a_nonce() {
        let args = parse(&["--data-dir", "state"]).expect("parse");
        assert!(!args.socket_path.is_empty());
        assert_eq!(
            PathBuf::from(&args.token_path),
            PathBuf::from("state").join(TOKEN_FILE)
        );
        assert_eq!(
            PathBuf::from(args.pid_path.as_deref().unwrap_or_default()),
            PathBuf::from("state").join(PID_FILE)
        );
        assert!(args.launch_nonce.is_some());
    }

    #[test]
    fn pid_record_and_nonce_stay_paired_when_only_the_record_is_given() {
        // Upstream rejects "pid record without launch nonce" because Orca always passed both.
        // A standalone tool may pass only `--pid-record`; the parser then supplies the nonce so
        // the daemon never writes a pid record that cannot be fenced.
        let args = parse(&[
            "--socket",
            "/tmp/s",
            "--token",
            "/tmp/t",
            "--pid-record",
            "/tmp/p",
        ])
        .expect("parse");
        assert_eq!(args.pid_path.as_deref(), Some("/tmp/p"));
        assert!(args.launch_nonce.is_some());
    }
}
