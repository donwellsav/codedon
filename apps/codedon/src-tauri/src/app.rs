//! The Tauri application: argument parsing, the window/menu, plugin wiring and the run loop.
//!
//! Boot order is deliberate (phase B7 added the mutable-root, staging and crash steps):
//!
//! 1. arguments (`--data-dir <mutable root>`, `--engine-bin`, `--smoke*`, `--crash-demo`);
//! 2. Rust logging;
//! 3. the mutable root ([`crate::paths`]) — resolved, created, and migrated once from the pre-B7
//!    `%LOCALAPPDATA%\codedon` directory. **Nothing mutable lives in the install directory**;
//! 4. the versioned runtime staging ([`crate::runtime`]): engine, terminal daemon, terminal CLI and
//!    crash monitor copied to `runtime/<sha8>/`, the MCP server to the stable `bin/` path, then the
//!    sweep that keeps the live/current builds and one rollback;
//! 5. the supervisor (pointed at the staged engine and the new data/terminald paths);
//! 6. the terminal transport (attach to a live daemon from any build; spawn the staged build);
//! 7. the crash monitor + hook, then the Tauri builder: single-instance first, the Rust-only
//!    plugins, the typed command handler, the native menu, and finally the update state;
//! 8. the window stays hidden until the webview reports [`crate::commands::app::ReadyReport`]
//!    (`app_ready`), with a 4 s fallback so a broken frontend can never leave an invisible app.
//!
//! The engine token never leaves this process (research §10.4): the webview receives only
//! `EngineStatus`, typed command results and `Channel` frames.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use tauri::Manager;

use crate::commands::AppState;
use crate::crash::CrashState;
use crate::engine::{SupervisorConfig, SupervisorHandle};
use crate::menu;
use crate::paths::{self, AppPaths};
use crate::platform;
use crate::runtime::{self, SWEEP_GRACE_MS, StagedSet};
use crate::smoke::{self, SmokeOptions};
use crate::terminal::TerminalState;
use crate::update::UpdateState;

/// Parsed command-line arguments.
#[derive(Debug, Default, Clone)]
pub struct Args {
    /// `--smoke`: launch, prove the window/engine, write a report, exit.
    pub smoke: bool,
    /// `--smoke-report <path>`: where the smoke JSON report goes.
    pub smoke_report: Option<PathBuf>,
    /// `--smoke-timeout <seconds>`: the smoke's bounded lifetime (default 60 s).
    pub smoke_timeout_secs: Option<u64>,
    /// `--data-dir <path>`: override the **mutable root** (tests, smoke, an operator).
    ///
    /// Before B7 this was the engine data directory and the installer wrote into it; it is now the
    /// root that holds `data/`, `terminald/`, `runtime/`, `bin/`, `crashes/`, `update/` and `run/`.
    pub data_dir: Option<PathBuf>,
    /// `--engine-bin <path>`: use this `codedond` binary instead of the staged/discovered one.
    pub engine_bin: Option<PathBuf>,
    /// `--crash-demo`: start the crash monitor, install the hook, trigger a real platform exception
    /// and abort. Used by the B7 crash-record gate; never a user-facing mode.
    pub crash_demo: bool,
}

/// Parse the process arguments (everything after `argv[0]`).
pub fn parse_args(arguments: impl Iterator<Item = String>) -> Result<Args, String> {
    let mut args = Args::default();
    let mut rest = arguments.peekable();
    while let Some(argument) = rest.next() {
        let mut take_value =
            |name: &str| rest.next().ok_or_else(|| format!("{name} needs a value"));
        match argument.as_str() {
            "--smoke" => args.smoke = true,
            "--smoke-report" => {
                args.smoke_report = Some(PathBuf::from(take_value("--smoke-report")?))
            }
            "--smoke-timeout" => {
                let value = take_value("--smoke-timeout")?;
                args.smoke_timeout_secs = Some(
                    value
                        .parse::<u64>()
                        .map_err(|_| format!("--smoke-timeout is not a number: {value}"))?,
                );
            }
            "--data-dir" => args.data_dir = Some(PathBuf::from(take_value("--data-dir")?)),
            "--engine-bin" => args.engine_bin = Some(PathBuf::from(take_value("--engine-bin")?)),
            "--crash-demo" => args.crash_demo = true,
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    Ok(args)
}

/// The process entry point. Returns the process exit code.
pub fn main() -> i32 {
    let started = Instant::now();
    let args = match parse_args(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(error) => {
            eprintln!("codedon: {error}");
            return 2;
        }
    };
    platform::init_tracing();
    platform::install_crypto_provider();

    let paths = match AppPaths::resolve(args.data_dir.clone()) {
        Ok(paths) => paths,
        Err(error) => {
            eprintln!("codedon: {error}");
            return 2;
        }
    };
    if let Err(error) = paths.ensure() {
        eprintln!(
            "codedon: cannot create the data root {}: {error}",
            paths.root.display()
        );
        return 2;
    }
    let migration = paths::migrate_legacy(&paths, paths.legacy_root().as_deref());
    if migration.migrated {
        tracing::info!(
            from = ?migration.from,
            copied = migration.copied.len(),
            skipped = migration.skipped.len(),
            "paths.migrated_legacy_data"
        );
    } else if let Some(error) = &migration.error {
        tracing::warn!(error = %error, "paths.migration_failed");
    }

    if args.crash_demo {
        return crate::crash::run_crash_demo(&paths, started);
    }

    let staged = runtime::stage_all(&paths, Path::new(env!("CARGO_MANIFEST_DIR")));
    for problem in &staged.problems {
        tracing::warn!(problem = %problem, "runtime.stage_problem");
    }

    let mut config = SupervisorConfig::new(&paths.engine_data);
    config.program = args
        .engine_bin
        .clone()
        .or_else(|| staged.engine.as_ref().map(|binary| binary.path.clone()));
    // The engine reaches the same daemon the shell does, and the stable MCP path rather than its
    // own bundle sibling (agent configs reference the stable path).
    config.engine_env.push((
        "CODEDON_TERMINALD_HOME".to_string(),
        paths.terminald.to_string_lossy().into_owned(),
    ));
    if let Some(mcp) = &staged.mcp {
        config.engine_env.push((
            "CODEDON_MCP_BIN".to_string(),
            mcp.to_string_lossy().into_owned(),
        ));
    }
    let engine_binary = config.program.clone();
    let supervisor = match tauri::async_runtime::block_on(async { SupervisorHandle::start(config) })
    {
        Ok(supervisor) => supervisor,
        Err(error) => {
            eprintln!("codedon: cannot start the engine supervisor: {error}");
            return 3;
        }
    };

    let state = AppState::new(supervisor, engine_binary.clone());
    // Scaffold step 9 / B7: start the durable terminal transport before the window exists.
    // Attach-first: a live daemon (even one from the previous app build) is used; only silence spawns
    // a new one, from the versioned staged copy.
    let terminal = TerminalState::start_background(
        staged.terminald.as_ref().map(|binary| binary.path.clone()),
        None,
        Some(paths.terminald.clone()),
        paths.root.join("terminal"),
        // The same `codedond` the supervisor runs carries the `terminal` command group; injecting
        // its absolute path as CODEDON_TERMINAL_CLI is what lets an agent inside a session drive its
        // own terminal without relying on `PATH`.
        engine_binary.clone(),
    );
    // Runtime sweeping waits for the background terminal probe, so app boot never waits on it.
    let sweep_terminal = terminal.clone();
    let sweep_paths = paths.clone();
    let sweep_staged = staged.clone();
    std::thread::Builder::new()
        .name("runtime-sweep".to_string())
        .spawn(move || sweep_runtime(&sweep_paths, &sweep_staged, &sweep_terminal))
        .expect("the runtime sweep thread spawns");

    let crash_state = CrashState::new();
    let crash_executable = staged.crashmon.as_ref().map(|binary| binary.path.clone());
    let setup_paths = paths.clone();
    let status_for_events = state.supervisor().subscribe();
    let status_for_smoke = state.supervisor().subscribe();
    let ready_for_smoke = state.ready();
    let smoke_options = args.smoke.then(|| SmokeOptions {
        report_path: args.smoke_report.clone(),
        timeout: Duration::from_secs(args.smoke_timeout_secs.unwrap_or(60)),
    });

    let builder = platform::init(tauri::Builder::default())
        .manage(state)
        .manage(paths.clone())
        .manage(terminal)
        .manage(crash_state);
    let result = builder
        .invoke_handler(crate::codedon_commands!())
        .setup(move |app| {
            let handle = app.handle().clone();
            // B7: the crash monitor and hook start before any other long-lived work, so a crash
            // during boot is still recorded.
            app.state::<CrashState>()
                .start(&setup_paths, crash_executable.as_deref(), started);
            // B7: the update state is built here because it reads the merged Tauri config (the
            // release overlay is the only place the feed endpoint/key are configured).
            app.manage(UpdateState::load(&handle, &setup_paths));
            // gaps-adapter-install: the digest-pinned debug-adapter installer. The root is the
            // engine's data directory (`<data>/dap/adapters`), so the engine detects a fetched
            // adapter exactly like a user-configured one.
            app.manage(crate::dap_adapters::DapInstallState::new(
                setup_paths.engine_data.clone(),
            ));

            // Phase B6: the menu accelerators are resolved from the user keymap, so a rebind is
            // visible natively as well (research §5.7). The event handler is registered once.
            let keymap = menu::startup_snapshot(&handle);
            menu::install(&handle, &keymap)?;
            menu::install_event_handler(&handle);

            // Forward supervisor status changes to the webview (low-rate app events; the event
            // stream itself is a Channel — research §3.4).
            let mut status_for_events = status_for_events;
            let event_handle = handle.clone();
            tauri::async_runtime::spawn(async move {
                use tauri::Emitter;
                loop {
                    if status_for_events.changed().await.is_err() {
                        return;
                    }
                    let status = status_for_events.borrow().clone();
                    if let Err(error) = event_handle.emit(menu::ENGINE_STATE_EVENT, &status) {
                        tracing::debug!(error = %error, "engine.state_emit_failed");
                    }
                }
            });

            // Show-on-ready with a bounded fallback: a frontend that fails to boot must not leave
            // an invisible process (research §3.6).
            let fallback_handle = handle.clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(Duration::from_secs(4)).await;
                if let Some(window) = fallback_handle.get_webview_window("main") {
                    let _ = window.show();
                }
            });

            if let Some(options) = smoke_options {
                smoke::spawn(handle, status_for_smoke, ready_for_smoke, options, started);
            }
            Ok(())
        })
        .run(tauri::generate_context!());

    match result {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("codedon: the application failed to run: {error}");
            3
        }
    }
}

/// Sweep the runtime root, keeping the staged builds and the live daemon's build.
fn sweep_runtime(paths: &AppPaths, staged: &StagedSet, terminal: &TerminalState) {
    let mut keep = staged.sha8s();
    if let Some(hash) = terminal.status().build_sha256
        && hash.len() >= 8
    {
        keep.push(hash[..8].to_string());
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0);
    let report = runtime::sweep(paths, &keep, now, SWEEP_GRACE_MS);
    if !report.removed.is_empty() || !report.failures.is_empty() {
        tracing::info!(
            removed = report.removed.len(),
            failures = report.failures.len(),
            "runtime.swept"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{Args, parse_args};

    fn parse(arguments: &[&str]) -> Args {
        parse_args(arguments.iter().map(|argument| (*argument).to_string())).expect("parse")
    }

    #[test]
    fn no_arguments_means_a_normal_launch() {
        let args = parse(&[]);
        assert!(!args.smoke);
        assert!(!args.crash_demo);
        assert!(args.data_dir.is_none());
        assert!(args.engine_bin.is_none());
    }

    #[test]
    fn the_smoke_flags_parse() {
        let args = parse(&[
            "--smoke",
            "--smoke-report",
            "/tmp/report.json",
            "--smoke-timeout",
            "30",
        ]);
        assert!(args.smoke);
        assert_eq!(
            args.smoke_report.unwrap(),
            std::path::PathBuf::from("/tmp/report.json")
        );
        assert_eq!(args.smoke_timeout_secs, Some(30));
    }

    #[test]
    fn the_paths_parse() {
        let args = parse(&["--data-dir", "/data", "--engine-bin", "/bin/codedond"]);
        assert_eq!(args.data_dir.unwrap(), std::path::PathBuf::from("/data"));
        assert_eq!(
            args.engine_bin.unwrap(),
            std::path::PathBuf::from("/bin/codedond")
        );
    }

    #[test]
    fn the_crash_demo_flag_parses_and_is_off_by_default() {
        assert!(parse(&["--crash-demo"]).crash_demo);
        assert!(!parse(&[]).crash_demo);
    }

    #[test]
    fn unknown_arguments_fail_loudly() {
        assert!(parse_args(["--nope".to_string()].into_iter()).is_err());
        assert!(parse_args(["--data-dir".to_string()].into_iter()).is_err());
        assert!(
            parse_args(["--smoke-timeout".to_string(), "soon".to_string()].into_iter()).is_err()
        );
    }
}
