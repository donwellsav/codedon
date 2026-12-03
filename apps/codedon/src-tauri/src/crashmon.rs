//! `codedon-crashmon` — the out-of-process crash monitor.
//!
//! Spawned by the shell once per launch with `--data-dir <mutable root> --socket <path>`. It speaks
//! `minidumper` IPC with the shell, reads the pre-serialised metadata the shell sends before the
//! crash, requests/writes the minidump, and finalises the record:
//!
//! ```text
//! <root>/crashes/<utc-ms>-<pid>/{crash.json, dump.dmp, manifest.json}
//! ```
//!
//! It exits after one crash (one monitor per launch) and also on the shell's normal `STOP` message.
//! If the shell is killed without saying goodbye, `minidumper`'s stale-client reaper ends the loop
//! after 90 s of silence (the shell pings every 20 s while it is alive).
//!
//! **Nothing is uploaded.** This binary has no network client and no upload path; the record is a
//! file the user can inspect, copy or delete.

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use codedon_shell::crash::{
    CRASH_SCHEMA, CrashFacts, CrashMetadata, CrashRecord, finalize_record, kind, retain,
};

fn main() {
    std::process::exit(run());
}

fn run() -> i32 {
    let mut data_dir: Option<PathBuf> = None;
    let mut socket: Option<PathBuf> = None;
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--data-dir" => data_dir = arguments.next().map(PathBuf::from),
            "--socket" => socket = arguments.next().map(PathBuf::from),
            other => {
                eprintln!("codedon-crashmon: unknown argument {other:?}");
                return 2;
            }
        }
    }
    let Some(data_dir) = data_dir else {
        eprintln!("codedon-crashmon: --data-dir is required");
        return 2;
    };
    let Some(socket) = socket else {
        eprintln!("codedon-crashmon: --socket is required");
        return 2;
    };
    let crashes = data_dir.join("crashes");
    if let Err(error) = std::fs::create_dir_all(&crashes) {
        eprintln!(
            "codedon-crashmon: cannot create {}: {error}",
            crashes.display()
        );
        return 3;
    }
    let socket_text = socket.to_string_lossy().into_owned();
    let mut server = match minidumper::Server::with_name(minidumper::SocketName::path(&socket_text))
    {
        Ok(server) => server,
        Err(error) => {
            eprintln!("codedon-crashmon: cannot listen on {socket_text}: {error}");
            return 3;
        }
    };
    let shutdown = std::sync::Arc::new(AtomicBool::new(false));
    let handler = Box::new(Monitor {
        crashes: crashes.clone(),
        shutdown: shutdown.clone(),
        state: Mutex::new(MonitorState::default()),
    });
    let outcome = server.run(handler, &shutdown, Some(Duration::from_secs(90)));
    let _ = std::fs::remove_file(&socket);
    match outcome {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("codedon-crashmon: the monitor loop failed: {error}");
            3
        }
    }
}

#[derive(Default)]
struct MonitorState {
    metadata: Option<CrashMetadata>,
    facts: CrashFacts,
    id: Option<String>,
    directory: Option<PathBuf>,
    dump_temporary: Option<PathBuf>,
}

struct Monitor {
    crashes: PathBuf,
    shutdown: std::sync::Arc<AtomicBool>,
    state: Mutex<MonitorState>,
}

impl minidumper::ServerHandler for Monitor {
    fn create_minidump_file(&self) -> std::io::Result<(std::fs::File, PathBuf)> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| std::io::Error::other("the monitor state lock is poisoned"))?;
        let pid = if state.facts.pid == 0 {
            std::process::id()
        } else {
            state.facts.pid
        };
        let id = format!("{}-{pid}", unix_ms());
        let directory = self.crashes.join(&id);
        std::fs::create_dir_all(&directory)?;
        // Write the dump to a temporary name; `finalize_record` copies it to `dump.dmp` and the
        // temporary is removed, so a dump that is still being written never looks complete.
        let temporary = directory.join("dump.tmp");
        let file = std::fs::File::create(&temporary)?;
        state.id = Some(id);
        state.directory = Some(directory);
        state.dump_temporary = Some(temporary.clone());
        Ok((file, temporary))
    }

    fn on_minidump_created(
        &self,
        result: Result<minidumper::MinidumpBinary, minidumper::Error>,
    ) -> minidumper::LoopAction {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let id = state
            .id
            .clone()
            .unwrap_or_else(|| format!("{}-unknown", unix_ms()));
        let metadata = state.metadata.take().unwrap_or_else(fallback_metadata);
        let facts = state.facts.clone();
        let mut record = CrashRecord {
            schema: CRASH_SCHEMA.to_string(),
            metadata,
            facts,
            captured_at_ms: unix_ms(),
            dump: None,
            dump_error: None,
            monitor: "codedon-crashmon".to_string(),
        };
        let temporary = state.dump_temporary.take();
        // Keep the dump file alive for the copy inside `finalize_record`.
        let dump_owned: Option<(PathBuf, Option<String>)> = match &result {
            Ok(binary) => {
                record.dump = Some(codedon_shell::crash::DumpFact {
                    written: true,
                    file: "dump.dmp".to_string(),
                    size: binary
                        .file
                        .metadata()
                        .map(|metadata| metadata.len())
                        .unwrap_or(0),
                    sha256: codedon_shell::runtime::sha256_file(&binary.path).unwrap_or_default(),
                });
                Some((binary.path.clone(), None))
            }
            Err(error) => {
                record.dump_error = Some(error.to_string());
                None
            }
        };
        let dump = dump_owned
            .as_ref()
            .map(|(path, error)| (path.as_path(), error.clone()));
        let outcome = finalize_record(&self.crashes, &id, &record, dump);
        if let Some(temporary) = temporary {
            let _ = std::fs::remove_file(temporary);
        }
        if let Some(directory) = state.directory.clone() {
            let _ = std::fs::remove_file(directory.join("dump.tmp"));
        }
        if let Err(error) = outcome {
            eprintln!("codedon-crashmon: cannot write the crash record: {error}");
        }
        retain(&self.crashes);
        self.shutdown.store(true, Ordering::SeqCst);
        minidumper::LoopAction::Exit
    }

    fn on_message(&self, message_kind: u32, buffer: Vec<u8>) {
        match message_kind {
            kind::METADATA => {
                if let Ok(metadata) = serde_json::from_slice::<CrashMetadata>(&buffer)
                    && let Ok(mut state) = self.state.lock()
                {
                    state.metadata = Some(metadata);
                }
            }
            kind::CRASH => {
                if let Ok(facts) = serde_json::from_slice::<CrashFacts>(&buffer)
                    && let Ok(mut state) = self.state.lock()
                {
                    state.facts = facts;
                }
            }
            kind::STOP => self.shutdown.store(true, Ordering::SeqCst),
            _ => {}
        }
    }
}

fn fallback_metadata() -> CrashMetadata {
    CrashMetadata {
        app_version: "unknown".to_string(),
        build_commit: "unknown".to_string(),
        contract_version: "unknown".to_string(),
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        uptime_ms: 0,
        crash_root: String::new(),
    }
}

fn unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}
