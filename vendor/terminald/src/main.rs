// Adapted from Orca (MIT), native/orca-terminal-host, commit bea9cdd3be.
// Copyright (c) 2026 Lovecast Inc. See LICENSES/orca-MIT.txt.
//
// codedon-terminald: hosts persistent terminal sessions out-of-process. The modules live in
// the library target (src/lib.rs) so the codedon-terminal client shares this code.
use codedon_terminald::cli::DaemonArgs;
use codedon_terminald::endpoint::{
    write_pid_record, write_secret_file, DaemonListener, EndpointError,
};
use codedon_terminald::protocol::{
    DaemonEndpointIdentity, DaemonPidRecord, DAEMON_EXIT_ENDPOINT_OCCUPIED,
};
use codedon_terminald::server;
#[cfg(unix)]
use codedon_terminald::{handover, process_inspect};
use std::path::Path;
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

fn main() -> ExitCode {
    #[cfg(unix)]
    if let Some(code) = maybe_run_send_handover_cli() {
        return code;
    }

    let args = match DaemonArgs::parse_from_env() {
        Ok(a) => a,
        Err(msg) => {
            eprintln!("[codedon-terminald] {msg}");
            return ExitCode::from(1);
        }
    };

    // Claim endpoint ownership BEFORE writing token/PID files so a competing daemon
    // exiting with code 20 can never clobber a live daemon's auth token.
    let listener = match DaemonListener::bind(&args.socket_path) {
        Ok(l) => l,
        Err(EndpointError::Occupied) => {
            return ExitCode::from(DAEMON_EXIT_ENDPOINT_OCCUPIED as u8);
        }
        Err(EndpointError::Io(err)) => {
            eprintln!("[codedon-terminald] failed to bind endpoint: {err}");
            return ExitCode::from(1);
        }
    };

    let token = Uuid::new_v4().to_string();
    if let Err(err) = write_secret_file(Path::new(&args.token_path), token.as_bytes()) {
        eprintln!("[codedon-terminald] failed to write token file: {err}");
        return ExitCode::from(1);
    }

    let started_at_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let pid = std::process::id();
    let launch_nonce = args
        .launch_nonce
        .clone()
        .unwrap_or_else(|| Uuid::new_v4().to_string());

    if let Some(ref pid_path) = args.pid_path {
        let (linux_start_ticks, boot_id) = codedon_terminald::read_linux_incarnation_evidence();
        let cgroup_unit = if args.fresh_daemon_scope {
            codedon_terminald::read_linux_cgroup_scope_unit()
        } else {
            None
        };
        let record = DaemonPidRecord {
            pid,
            started_at_ms,
            entry_path: args.entry_path.clone(),
            app_version: args.app_version.clone(),
            launch_nonce: Some(launch_nonce.clone()),
            spawner_exec_path: args.spawner_exec_path.clone(),
            // codedon: record the actual endpoint/token file so a client with only the data
            // directory can find a daemon started with non-default paths.
            endpoint: Some(args.socket_path.clone()),
            token_path: Some(args.token_path.clone()),
            linux_start_ticks,
            boot_id,
            cgroup_unit,
        };
        if let Err(err) = write_pid_record(Path::new(pid_path), &record) {
            eprintln!("[codedon-terminald] failed to write pid record: {err}");
            return ExitCode::from(1);
        }
    }

    let identity = DaemonEndpointIdentity {
        pid,
        started_at_ms,
        launch_nonce,
        entry_path: args.entry_path,
        app_version: args.app_version,
        spawner_exec_path: args.spawner_exec_path,
    };

    if let Err(err) = server::run_server(
        listener,
        token,
        identity,
        args.login_session_watch,
        args.spawn_admission_enforce,
    ) {
        eprintln!("[codedon-terminald] server error: {err}");
        return ExitCode::from(1);
    }
    ExitCode::SUCCESS
}

/// Helper CLI mode (`--send-handover --target-socket <sock> --target-token <tok>`):
/// reads a JSON array of `{ fd, ...HandoverSessionMeta }` from stdin and transfers each inherited
/// Unix PTY master FD over SCM_RIGHTS to the target `codedon-terminald` daemon.
#[cfg(unix)]
fn maybe_run_send_handover_cli() -> Option<ExitCode> {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if !argv.iter().any(|a| a == "--send-handover") {
        return None;
    }
    let mut target_socket = String::new();
    let mut target_token = String::new();
    let mut i = 0;
    while i < argv.len() {
        match argv[i].as_str() {
            "--target-socket" if i + 1 < argv.len() => {
                target_socket = argv[i + 1].clone();
                i += 2;
            }
            "--target-token" if i + 1 < argv.len() => {
                target_token = argv[i + 1].clone();
                i += 2;
            }
            _ => i += 1,
        }
    }
    if target_socket.is_empty() || target_token.is_empty() {
        eprintln!(
            "[codedon-terminald] --send-handover requires --target-socket and --target-token"
        );
        return Some(ExitCode::from(1));
    }
    let mut stdin_buf = String::new();
    if let Err(err) = std::io::Read::read_to_string(&mut std::io::stdin(), &mut stdin_buf) {
        eprintln!("[codedon-terminald] failed to read handover manifest: {err}");
        return Some(ExitCode::from(1));
    }
    #[derive(serde::Deserialize)]
    struct ManifestItem {
        fd: std::os::fd::RawFd,
        #[serde(flatten)]
        meta: handover::HandoverSessionMeta,
    }
    let parsed: Vec<ManifestItem> = match serde_json::from_str(&stdin_buf) {
        Ok(items) => items,
        Err(err) => {
            eprintln!("[codedon-terminald] invalid handover manifest JSON: {err}");
            return Some(ExitCode::from(1));
        }
    };
    let items: Vec<(std::os::fd::RawFd, handover::HandoverSessionMeta)> = parsed
        .into_iter()
        .map(|mut it| {
            if it.meta.pid_start_identity.is_none() {
                it.meta.pid_start_identity = it
                    .meta
                    .pid
                    .and_then(process_inspect::process_start_identity);
            }
            (it.fd, it.meta)
        })
        .collect();
    match handover::push_sessions_to_target(&target_socket, &target_token, &items) {
        Ok(sent) => {
            println!("{}", serde_json::json!({ "ok": true, "sent": sent }));
            Some(ExitCode::SUCCESS)
        }
        Err(err) => {
            eprintln!("[codedon-terminald] handover failed: {err}");
            Some(ExitCode::from(1))
        }
    }
}
