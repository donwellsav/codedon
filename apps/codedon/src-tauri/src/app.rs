//! The Tauri application: argument parsing, the window/menu, plugin wiring and the run loop.
//!
//! Boot order is deliberate:
//!
//! 1. arguments (`--data-dir`, `--engine-bin`, `--smoke*`) — the smoke path is the same `main`;
//! 2. Rust logging;
//! 3. the data directory (explicit → `CODEDON_DATA_DIR` → platform default) and the supervisor,
//!    which starts connecting immediately;
//! 4. the Tauri builder: single-instance first, then the other Rust-only plugins, then the typed
//!    command handler (the allowlist in [`crate::commands::allowlist`]), then the native menu;
//! 5. the window stays hidden until the webview reports [`crate::commands::app::ReadyReport`]
//!    (`app_ready`), with a 4 s fallback so a broken frontend can never leave an invisible app.
//!
//! The engine token never leaves this process (research §10.4): the webview receives only
//! `EngineStatus`, typed command results and `Channel` frames.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use tauri::Manager;

use crate::commands::AppState;
use crate::engine::{SupervisorConfig, SupervisorHandle, data_dir};
use crate::menu;
use crate::platform;
use crate::smoke::{self, SmokeOptions};

/// Parsed command-line arguments.
#[derive(Debug, Default, Clone)]
pub struct Args {
    /// `--smoke`: launch, prove the window/engine, write a report, exit.
    pub smoke: bool,
    /// `--smoke-report <path>`: where the smoke JSON report goes.
    pub smoke_report: Option<PathBuf>,
    /// `--smoke-timeout <seconds>`: the smoke's bounded lifetime (default 60 s).
    pub smoke_timeout_secs: Option<u64>,
    /// `--data-dir <path>`: override the platform data directory.
    pub data_dir: Option<PathBuf>,
    /// `--engine-bin <path>`: use this `codedond` binary instead of discovering one.
    pub engine_bin: Option<PathBuf>,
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

    let resolved_data_dir = match data_dir::resolve(args.data_dir.clone()) {
        Ok(dir) => dir,
        Err(error) => {
            eprintln!("codedon: {error}");
            return 2;
        }
    };
    if let Err(error) = std::fs::create_dir_all(&resolved_data_dir) {
        eprintln!(
            "codedon: cannot create the data directory {}: {error}",
            resolved_data_dir.display()
        );
        return 2;
    }

    let mut config = SupervisorConfig::new(&resolved_data_dir);
    config.program = args.engine_bin.clone();
    let supervisor = match tauri::async_runtime::block_on(async { SupervisorHandle::start(config) })
    {
        Ok(supervisor) => supervisor,
        Err(error) => {
            eprintln!("codedon: cannot start the engine supervisor: {error}");
            return 3;
        }
    };
    let engine_binary = args.engine_bin.clone().or_else(|| {
        crate::engine::discover_engine_binary(None)
            .ok()
            .map(|program| program.program)
    });

    let state = AppState::new(supervisor, engine_binary);
    // Scaffold step 9: start the durable terminal transport before the window exists. Attach-first:
    // a live daemon (even one from the previous app build) is used; only silence spawns a new one,
    // and the bundled sidecar is staged into the versioned runtime directory when this build has one.
    let staged_sidecar = crate::terminal::bundled_sidecar_candidates()
        .into_iter()
        .find(|candidate| candidate.is_file());
    let terminal = crate::terminal::TerminalState::start(staged_sidecar, None);
    let status_for_events = state.supervisor().subscribe();
    let status_for_smoke = state.supervisor().subscribe();
    let ready_for_smoke = state.ready();
    let smoke_options = args.smoke.then(|| SmokeOptions {
        report_path: args.smoke_report.clone(),
        timeout: Duration::from_secs(args.smoke_timeout_secs.unwrap_or(60)),
    });

    let builder = platform::init(tauri::Builder::default());
    let result = builder
        .manage(state)
        .manage(terminal)
        .invoke_handler(crate::codedon_commands!())
        .setup(move |app| {
            let handle = app.handle().clone();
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
    fn unknown_arguments_fail_loudly() {
        assert!(parse_args(["--nope".to_string()].into_iter()).is_err());
        assert!(parse_args(["--data-dir".to_string()].into_iter()).is_err());
        assert!(
            parse_args(["--smoke-timeout".to_string(), "soon".to_string()].into_iter()).is_err()
        );
    }
}
