//! The `codedond` command line: `serve` (the default), `status`, `stop`, `doctor` and `terminal`.
//!
//! Exit codes are a contract, documented in [`crate::error::ExitCode`] and in the step-3 evidence:
//!
//! | code | meaning |
//! | --- | --- |
//! | 0 | clean shutdown / running / doctor passed |
//! | 1 | fatal (bad data dir, unreadable record or token, bind failure, failed stop) |
//! | 3 | no engine is running for this data directory |
//! | 4 | the engine answered but refused us (bad token or contract mismatch) |
//! | 5 | `doctor` found a failed check |
//! | 20 | another engine owns the data directory |
//!
//! The `terminal` group adds its own documented mapping on top (0 observed, 1 fatal, 2 usage,
//! 3 no terminal daemon/engine or session not found, 4 refused/timeout); see
//! [`crate::terminal_cli`].
//!
//! There is **no pid signalling** anywhere below: `stop` is an authenticated
//! `POST /v1/shutdown`, and `status` is a discovery-file read plus an unauthenticated health check
//! (research §7.1 / architecture E6).

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use clap::{Parser, Subcommand};
use codedon_api::CONTRACT_VERSION;
use codedon_model::AbsolutePath;

use crate::client::{DEFAULT_TIMEOUT, EngineClient, pretty_json};
use crate::config::{self, STOP_POLL, STOP_WAIT, ServeConfig};
use crate::doctor;
use crate::error::{ExitCode, StartupError};
use crate::lock::{self, EngineLock, LockError};
use crate::record::EngineRecord;
use crate::terminal_cli;
use crate::token;

/// `codedond` — the codedon engine daemon.
#[derive(Debug, Parser)]
#[command(
    name = "codedond",
    version,
    about = "codedon engine daemon: loopback /v1 HTTP, bearer auth, lifecycle, single instance",
    long_about = "Runs the codedon engine (default command), reports whether one is running, stops it \
                  with an authenticated POST /v1/shutdown, or checks the local installation.",
    propagate_version = true
)]
pub struct Cli {
    /// Data directory to use (default: the platform per-user data directory, or CODEDON_DATA_DIR).
    #[arg(long, global = true, value_name = "PATH")]
    pub data_dir: Option<PathBuf>,

    /// Also write human logs to stderr when it is not a terminal.
    #[arg(long, short, global = true)]
    pub verbose: bool,

    /// What to do (default: serve).
    #[command(subcommand)]
    pub command: Option<Command>,
}

/// The four commands.
#[derive(Debug, PartialEq, Eq, Subcommand)]
pub enum Command {
    /// Run the engine daemon (the default when no command is given).
    Serve,

    /// Report whether an engine is running for this data directory.
    ///
    /// Exit 0 = running, 3 = not running, 4 = running but refused the contract handshake.
    Status {
        /// Print one JSON object instead of human lines.
        #[arg(long)]
        json: bool,
    },

    /// Ask the running engine to shut down (an authenticated POST /v1/shutdown).
    ///
    /// Exit 0 = stopped, 3 = not running, 4 = the engine refused our token/contract.
    Stop {
        /// How long to wait for the engine to release the data directory, in seconds.
        #[arg(long, value_name = "SECONDS", default_value_t = STOP_WAIT.as_secs())]
        wait: u64,
    },

    /// Check the local installation: paths, lock, token permissions, port, contract, log.
    ///
    /// Exit 0 = every check passed, 5 = at least one check failed.
    Doctor {
        /// Print one JSON object instead of human lines.
        #[arg(long)]
        json: bool,
    },

    /// Control durable terminal sessions (the operator/agent terminal CLI).
    ///
    /// Session verbs talk straight to the running `codedon-terminald` over its authenticated local
    /// socket; `rename`/`focus` use the running engine's presentation store. Exit codes: 0 observed,
    /// 1 fatal, 2 usage, 3 no daemon/engine or session not found, 4 refused/timeout.
    Terminal(terminal_cli::TerminalCli),
}

/// Dispatch the parsed command. This is the only place that decides the process exit code.
pub fn run(cli: Cli) -> ExitCode {
    match cli.command.unwrap_or(Command::Serve) {
        Command::Serve => serve(cli.data_dir.as_deref(), cli.verbose),
        Command::Status { json } => status(cli.data_dir.as_deref(), json),
        Command::Stop { wait } => stop(cli.data_dir.as_deref(), Duration::from_secs(wait)),
        Command::Doctor { json } => doctor_command(cli.data_dir.as_deref(), json),
        Command::Terminal(terminal) => terminal_cli::run(terminal, cli.data_dir.as_deref()),
    }
}

fn serve(data_dir_override: Option<&Path>, verbose: bool) -> ExitCode {
    let config = match ServeConfig::resolve(data_dir_override, verbose) {
        Ok(config) => config,
        Err(error) => return report_fatal(&error),
    };
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(source) => {
            eprintln!("codedond: cannot start the async runtime: {source}");
            return ExitCode::Fatal;
        }
    };
    match runtime.block_on(crate::serve::run(config)) {
        Ok(code) => code,
        Err(error) => {
            let code = report_fatal(&error);
            if matches!(error, StartupError::LockHeld { .. }) {
                eprintln!(
                    "hint: `codedond status` reports the running engine; `codedond stop` stops it"
                );
            }
            code
        }
    }
}

fn status(data_dir_override: Option<&Path>, json: bool) -> ExitCode {
    let (data_dir, _source) = match crate::data_dir::resolve_with_source(data_dir_override) {
        Ok(resolved) => resolved,
        Err(error) => return report_fatal(&StartupError::DataDir(error)),
    };
    let record_path = match EngineRecord::path(&data_dir) {
        Ok(path) => path,
        Err(error) => return report_fatal(&StartupError::Record(error)),
    };
    let record = match EngineRecord::read(&record_path) {
        Ok(Some(record)) => record,
        Ok(None) => return not_running(&data_dir, json),
        Err(error) => return report_fatal(&StartupError::Record(error)),
    };

    if record.contract_version != CONTRACT_VERSION {
        eprintln!(
            "codedond: the running engine speaks contract {} but this binary speaks {CONTRACT_VERSION}; \
             update the engine or the app",
            record.contract_version
        );
        return ExitCode::AuthOrContract;
    }

    let client = EngineClient::new(record.port, DEFAULT_TIMEOUT);
    match client.health() {
        Ok(health) => {
            if health.contract.version != CONTRACT_VERSION {
                eprintln!(
                    "codedond: the engine answered with contract {} but this binary speaks \
                     {CONTRACT_VERSION}",
                    health.contract.version
                );
                return ExitCode::AuthOrContract;
            }
            if json {
                let value = serde_json::json!({
                    "running": true,
                    "data_dir": data_dir.as_str(),
                    "pid": record.pid,
                    "port": record.port,
                    "engine_version": record.version,
                    "contract": {
                        "version": health.contract.version,
                        "schema_revision": health.contract.schema_revision,
                    },
                    "state": health.state.as_str(),
                    "uptime_ms": health.engine.uptime_ms,
                });
                println!("{}", pretty_json(&value));
            } else {
                println!(
                    "codedond is running on 127.0.0.1:{} (pid {}, engine {}, contract v{} schema {}, \
                     state {}, uptime {} ms)",
                    record.port,
                    record.pid,
                    record.version,
                    health.contract.version.trim_start_matches('v'),
                    health.contract.schema_revision,
                    health.state.as_str(),
                    health.engine.uptime_ms
                );
                println!("data directory: {}", data_dir.as_str());
            }
            ExitCode::Ok
        }
        Err(error) if error.is_no_engine_answer() => {
            eprintln!(
                "codedond: engine.json is present but no engine answers on 127.0.0.1:{} \
                 ({error}); the record is stale",
                record.port
            );
            ExitCode::NotRunning
        }
        Err(error) => report_client_failure(&error),
    }
}

fn not_running(data_dir: &AbsolutePath, json: bool) -> ExitCode {
    // A held lock with no record is a first start that has not published yet, not a healthy engine.
    match lock::is_held(data_dir) {
        Ok(true) => {
            if json {
                println!(
                    "{}",
                    pretty_json(&serde_json::json!({"running": false, "starting": true}))
                );
            } else {
                eprintln!(
                    "codedond: an engine owns {} but has not published engine.json yet (starting)",
                    data_dir.as_str()
                );
            }
            ExitCode::NotRunning
        }
        Ok(false) => {
            if json {
                println!(
                    "{}",
                    pretty_json(
                        &serde_json::json!({"running": false, "data_dir": data_dir.as_str()})
                    )
                );
            } else {
                println!("codedond is not running ({})", data_dir.as_str());
            }
            ExitCode::NotRunning
        }
        Err(error) => {
            eprintln!("codedond: cannot probe the engine lock: {error}");
            ExitCode::Fatal
        }
    }
}

fn stop(data_dir_override: Option<&Path>, wait: Duration) -> ExitCode {
    let (data_dir, _source) = match crate::data_dir::resolve_with_source(data_dir_override) {
        Ok(resolved) => resolved,
        Err(error) => return report_fatal(&StartupError::DataDir(error)),
    };
    let record_path = match EngineRecord::path(&data_dir) {
        Ok(path) => path,
        Err(error) => return report_fatal(&StartupError::Record(error)),
    };
    let record = match EngineRecord::read(&record_path) {
        Ok(Some(record)) => record,
        Ok(None) => {
            eprintln!("codedond: no engine is running for {}", data_dir.as_str());
            return ExitCode::NotRunning;
        }
        Err(error) => return report_fatal(&StartupError::Record(error)),
    };

    // The lock is authoritative about whether an engine owns the directory; `engine.json` is only a
    // discovery hint. A record without the lock is stale (the engine crashed or was killed), so
    // there is nothing to stop and no token worth reading.
    match lock::is_held(&data_dir) {
        Ok(true) => {}
        Ok(false) => {
            eprintln!(
                "codedond: engine.json exists but no engine owns {} (stale record); nothing to stop",
                data_dir.as_str()
            );
            return ExitCode::NotRunning;
        }
        Err(error) => {
            eprintln!("codedond: cannot probe the engine lock: {error}");
            return ExitCode::Fatal;
        }
    }

    let client = match EngineClient::from_record(&record, DEFAULT_TIMEOUT) {
        Ok(client) => client,
        Err(error) => {
            eprintln!(
                "codedond: cannot read the engine token from engine.json: {error}; \
                 the data directory may be corrupt"
            );
            return ExitCode::Fatal;
        }
    };
    match client.shutdown() {
        Ok(response) => {
            println!(
                "codedond: shutdown accepted by 127.0.0.1:{} (state {})",
                record.port,
                response.state.as_str()
            );
            wait_for_exit(&data_dir, wait)
        }
        Err(error) if error.is_auth_or_contract_refusal() => report_client_failure(&error),
        Err(error) if error.is_connect_failure() => {
            eprintln!(
                "codedond: engine.json is present but no engine answers on 127.0.0.1:{}; \
                 the record is stale (nothing to stop)",
                record.port
            );
            ExitCode::NotRunning
        }
        Err(error) => report_client_failure(&error),
    }
}

fn wait_for_exit(data_dir: &AbsolutePath, wait: Duration) -> ExitCode {
    let deadline = Instant::now() + wait;
    loop {
        match lock::is_held(data_dir) {
            Ok(false) => break,
            Ok(true) if Instant::now() < deadline => std::thread::sleep(STOP_POLL),
            Ok(true) => {
                eprintln!(
                    "codedond: the engine did not release the data directory within {} s",
                    wait.as_secs()
                );
                return ExitCode::Fatal;
            }
            Err(error) => {
                eprintln!("codedond: cannot probe the engine lock: {error}");
                return ExitCode::Fatal;
            }
        }
    }

    // The engine is gone. If it crashed before cleaning up, remove the stale discovery files —
    // under the lock, so a racing new engine's files are never touched.
    match EngineLock::acquire(data_dir) {
        Ok(lock) => {
            if let Ok(record_path) = EngineRecord::path(data_dir)
                && EngineRecord::read(&record_path).ok().flatten().is_some()
            {
                let _ = EngineRecord::remove(&record_path);
                println!("codedond: removed a stale engine.json");
            }
            if let Ok(token_path) = token::token_path(data_dir) {
                let _ = token::remove_token(&token_path);
            }
            drop(lock);
        }
        Err(LockError::Held { .. }) => {}
        Err(error) => eprintln!("codedond: warning: cannot clean up stale files: {error}"),
    }
    println!("codedond: stopped");
    ExitCode::Ok
}

fn doctor_command(data_dir_override: Option<&Path>, json: bool) -> ExitCode {
    match doctor::run(data_dir_override) {
        Ok(report) => {
            if json {
                println!("{}", report.render_json());
            } else {
                print!("{}", report.render());
            }
            if report.failed() {
                ExitCode::DoctorFailed
            } else {
                ExitCode::Ok
            }
        }
        Err(error) => report_fatal(&error),
    }
}

/// Print a fatal error the way the CLI contract promises (one line on stderr, with the stable code
/// a support bundle can grep) and return its code.
fn report_fatal(error: &StartupError) -> ExitCode {
    eprintln!("codedond: {error} (code: {})", error.code());
    error.exit_code()
}

/// Print a client-side failure and map it to the honest exit code.
fn report_client_failure(error: &crate::client::ClientError) -> ExitCode {
    eprintln!("codedond: {error}");
    if error.is_auth_or_contract_refusal() {
        ExitCode::AuthOrContract
    } else if error.is_connect_failure() {
        ExitCode::NotRunning
    } else {
        ExitCode::Fatal
    }
}

/// The default read timeout used by `status`/`stop` (also re-exported for tests).
pub const CLIENT_TIMEOUT: Duration = DEFAULT_TIMEOUT;

/// The stop wait used when the caller does not override it.
pub const DEFAULT_STOP_WAIT: Duration = config::STOP_WAIT;

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::{Cli, Command};

    #[test]
    fn no_subcommand_means_serve() {
        let cli = Cli::parse_from(["codedond"]);
        assert!(cli.command.is_none());
        assert_eq!(cli.command.unwrap_or(Command::Serve), Command::Serve);
    }

    #[test]
    fn every_subcommand_parses_with_global_options_first_or_last() {
        let cli = Cli::parse_from(["codedond", "--data-dir", "/tmp/x", "status", "--json"]);
        assert!(cli.data_dir.is_some());
        assert!(matches!(cli.command, Some(Command::Status { json: true })));

        let cli = Cli::parse_from(["codedond", "stop", "--wait", "3", "--data-dir", "/tmp/x"]);
        assert!(matches!(cli.command, Some(Command::Stop { wait: 3 })));
        assert!(cli.data_dir.is_some());

        let cli = Cli::parse_from(["codedond", "doctor", "--json"]);
        assert!(matches!(cli.command, Some(Command::Doctor { json: true })));

        let cli = Cli::parse_from(["codedond", "serve", "-v"]);
        assert!(cli.verbose);
        assert!(matches!(cli.command, Some(Command::Serve)));
    }

    #[test]
    fn an_unknown_subcommand_is_a_usage_error() {
        assert!(Cli::try_parse_from(["codedond", "restart"]).is_err());
    }
}
