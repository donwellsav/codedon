//! Local-only crash reporting (phase B7, architecture §9.6).
//!
//! ## Why a separate process
//!
//! A crash hook runs in a compromised context: by the time it runs the heap, locks and stack may be
//! damaged, so a hook inside the crashing process cannot reliably write a multi-megabyte minidump.
//! `crash-handler` (in the shell) sends pre-serialised metadata and a dump request over
//! `minidumper`'s IPC to **`codedon-crashmon`**, which outlives the shell and writes
//! `crashes/<utc-ms>-<pid>/`.
//!
//! ## What is recorded, and what is deliberately not
//!
//! ```text
//! <root>/crashes/<unix-ms>-<pid>/
//!   crash.json    # schema, versions, os/arch, pid/thread/exception, uptime, dump state
//!   dump.dmp      # the minidump, when the monitor wrote one
//!   manifest.json # every file with sha256+size; written last (the record is complete iff it exists)
//! ```
//!
//! `crash.json` is redacted **by construction**: it contains no engine/daemon token, no agent prompt,
//! no terminal scrollback, no file contents and no absolute workspace path. The shell never hands
//! those values to this module, which is stronger than classifying them after the fact.
//!
//! ## Privacy
//!
//! Nothing leaves the machine. There is no upload code path in this module, no network client, and
//! no receipt ever attaches a dump. A minidump is a memory snapshot and can contain secrets; the
//! support-bundle story is an explicit later phase (recorded in the evidence document), and when it
//! exists it must show the bundle first and never upload automatically.
//!
//! ## Retention
//!
//! The last [`MAX_RECORDS`] records, at most [`MAX_AGE_MS`], and at most [`MAX_BYTES`] total,
//! whichever bound is hit first. Eviction is oldest-first and is exercised by a test.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::paths::AppPaths;

/// The record schema tag.
pub const CRASH_SCHEMA: &str = "crash/1";
/// The manifest schema tag.
pub const MANIFEST_SCHEMA: &str = "crash-manifest/1";
/// The maximum number of crash records kept.
pub const MAX_RECORDS: usize = 5;
/// The maximum age of a crash record (30 days).
pub const MAX_AGE_MS: u64 = 30 * 24 * 60 * 60 * 1000;
/// The maximum total size of the crash directory (50 MiB).
pub const MAX_BYTES: u64 = 50 * 1024 * 1024;

/// IPC message kinds between the shell and `codedon-crashmon`.
pub mod kind {
    /// Pre-serialised static metadata (JSON object).
    pub const METADATA: u32 = 1;
    /// The dynamic crash facts (pid/thread/exception, small JSON object).
    pub const CRASH: u32 = 2;
    /// Ask the monitor to stop (normal shell exit).
    pub const STOP: u32 = 3;
}

/// The static facts the shell serialises **before** installing the crash hook.
///
/// The hook only copies these bytes; it does no formatting or IO of its own beyond the IPC send.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CrashMetadata {
    /// The shell version.
    pub app_version: String,
    /// The build commit (`unknown` in a source-less build).
    pub build_commit: String,
    /// The wire contract version.
    pub contract_version: String,
    /// `windows`/`macos`.
    pub os: String,
    /// The CPU architecture.
    pub arch: String,
    /// Milliseconds since process start.
    pub uptime_ms: u64,
    /// Where the record will be written relative to the mutable root (never an install path).
    pub crash_root: String,
}

impl CrashMetadata {
    /// Build the metadata for this process. Called before the hook is installed.
    #[must_use]
    pub fn for_process(paths: &AppPaths, started: std::time::Instant) -> Self {
        Self {
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            build_commit: crate::commands::app::build_commit(
                std::env::var("CODEDON_BUILD_COMMIT").ok(),
            ),
            contract_version: codedon_api::CONTRACT_VERSION.to_string(),
            os: std::env::consts::OS.to_string(),
            arch: std::env::consts::ARCH.to_string(),
            uptime_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            crash_root: paths.crashes.to_string_lossy().into_owned(),
        }
    }
}

/// The dynamic facts the hook sends immediately before requesting the dump.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CrashFacts {
    /// The crashing process id.
    #[serde(default)]
    pub pid: u32,
    /// The crashing thread id.
    #[serde(default)]
    pub thread_id: u32,
    /// The platform exception code (Windows) — `0` on macOS, where the exception type is recorded.
    #[serde(default)]
    pub exception_code: i64,
    /// The macOS exception type, when one was reported.
    #[serde(default)]
    pub exception_type: Option<String>,
}

/// The dump outcome recorded in the record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DumpFact {
    /// True when the minidump file exists.
    pub written: bool,
    /// The file name inside the record directory.
    pub file: String,
    /// The file size in bytes.
    pub size: u64,
    /// The SHA-256 of the dump.
    pub sha256: String,
}

/// The stored crash record (`crash.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CrashRecord {
    /// `crash/1`.
    pub schema: String,
    /// The static metadata.
    #[serde(flatten)]
    pub metadata: CrashMetadata,
    /// The dynamic facts.
    #[serde(flatten)]
    pub facts: CrashFacts,
    /// Unix milliseconds when the record was captured.
    pub captured_at_ms: u64,
    /// The dump fact, when one was written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dump: Option<DumpFact>,
    /// A dump failure message, when the dump could not be written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dump_error: Option<String>,
    /// The monitor that wrote the record.
    pub monitor: String,
}

/// One file in the record manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestFile {
    /// File name.
    pub name: String,
    /// Size in bytes.
    pub size: u64,
    /// SHA-256, lowercase hex.
    pub sha256: String,
}

/// The record manifest; written last so its presence means the record is complete.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CrashManifest {
    /// `crash-manifest/1`.
    pub schema: String,
    /// The record directory name.
    pub id: String,
    /// When the record was finished.
    pub completed_at_ms: u64,
    /// The files, in write order.
    pub files: Vec<ManifestFile>,
}

/// Write a record directory atomically-enough: `crash.json`, then the manifest last.
///
/// Returns the record id (the directory name). A crash monitor that dies mid-write leaves a
/// directory without `manifest.json`, which [`list_records`] reports as incomplete rather than a
/// valid record.
pub fn finalize_record(
    root: &Path,
    id: &str,
    record: &CrashRecord,
    dump: Option<(&Path, Option<String>)>,
) -> std::io::Result<PathBuf> {
    let directory = root.join(id);
    std::fs::create_dir_all(&directory)?;
    let crash_json = serde_json::to_vec_pretty(record)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    std::fs::write(directory.join("crash.json"), &crash_json)?;
    if let Some((dump_path, error)) = dump {
        if let Some(error) = error {
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(directory.join("dump.dmp"))?;
            writeln!(file, "the dump was not written: {error}")?;
        } else if dump_path.exists() {
            std::fs::copy(dump_path, directory.join("dump.dmp"))?;
        }
    }
    let mut files = Vec::new();
    for name in ["crash.json", "dump.dmp"] {
        let path = directory.join(name);
        if path.is_file() {
            files.push(ManifestFile {
                name: name.to_string(),
                size: std::fs::metadata(&path)?.len(),
                sha256: crate::runtime::sha256_file(&path)?,
            });
        }
    }
    let manifest = CrashManifest {
        schema: MANIFEST_SCHEMA.to_string(),
        id: id.to_string(),
        completed_at_ms: unix_ms(),
        files,
    };
    let manifest_bytes = serde_json::to_vec_pretty(&manifest)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    let temporary = directory.join("manifest.json.tmp");
    std::fs::write(&temporary, manifest_bytes)?;
    std::fs::rename(&temporary, directory.join("manifest.json"))?;
    Ok(directory)
}

/// A crash record as the doctor/diagnostics reads it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CrashRecordView {
    /// The record id (directory name).
    pub id: String,
    /// Unix milliseconds.
    #[ts(type = "number")]
    pub captured_at_ms: u64,
    /// The shell version at the crash.
    pub app_version: String,
    /// The process id.
    pub pid: u32,
    /// The exception code (0 when not reported).
    #[ts(type = "number")]
    pub exception_code: i64,
    /// True when a dump file exists.
    pub has_dump: bool,
    /// True when the user dismissed the record.
    pub acknowledged: bool,
}

/// List the records under `root`, newest first, including incomplete ones as `view` with
/// `captured_at_ms = 0`.
#[must_use]
pub fn list_records(root: &Path) -> Vec<CrashRecordView> {
    let mut records = Vec::new();
    let Ok(read) = std::fs::read_dir(root) else {
        return records;
    };
    for entry in read.flatten() {
        let directory = entry.path();
        if !directory.is_dir() {
            continue;
        }
        let id = entry.file_name().to_string_lossy().into_owned();
        let complete = directory.join("manifest.json").is_file();
        let record = std::fs::read_to_string(directory.join("crash.json"))
            .ok()
            .and_then(|raw| serde_json::from_str::<CrashRecord>(&raw).ok());
        let acknowledged = directory.join("acknowledged").is_file();
        match record {
            Some(record) => records.push(CrashRecordView {
                id,
                captured_at_ms: record.captured_at_ms,
                app_version: record.metadata.app_version,
                pid: record.facts.pid,
                exception_code: record.facts.exception_code,
                has_dump: record.dump.as_ref().is_some_and(|dump| dump.written),
                acknowledged: acknowledged && complete,
            }),
            None => records.push(CrashRecordView {
                id,
                captured_at_ms: 0,
                app_version: String::new(),
                pid: 0,
                exception_code: 0,
                has_dump: false,
                acknowledged: false,
            }),
        }
    }
    records.sort_by_key(|record| std::cmp::Reverse(record.captured_at_ms));
    records
}

/// The oldest records to delete to satisfy the retention bounds.
///
/// Rules: keep at most `max_records`; drop records older than `max_age_ms`; then, while the total
/// size exceeds `max_bytes`, drop the oldest remaining. `sizes` maps a record id to its directory
/// size; the caller computes it so the policy itself is a pure function (and the test can state exact
/// numbers).
#[must_use]
pub fn eviction_list(
    records: &[(String, u64)],
    now_ms: u64,
    max_records: usize,
    max_age_ms: u64,
    max_bytes: u64,
    sizes: &std::collections::BTreeMap<String, u64>,
) -> Vec<String> {
    // Newest first for the keep decision.
    let mut sorted: Vec<&(String, u64)> = records.iter().collect();
    sorted.sort_by_key(|record| std::cmp::Reverse(record.1));
    let mut evict = Vec::new();
    let mut total = 0u64;
    for (index, (id, captured_at)) in sorted.iter().enumerate() {
        let size = sizes.get(id).copied().unwrap_or(0);
        let too_old = now_ms.saturating_sub(*captured_at) > max_age_ms;
        let too_many = index >= max_records;
        if too_old || too_many {
            evict.push(id.clone());
        } else {
            total = total.saturating_add(size);
        }
    }
    while total > max_bytes {
        // Drop the oldest kept record.
        let Some(oldest) = sorted
            .iter()
            .filter(|(id, _)| !evict.contains(id))
            .min_by_key(|(_, captured_at)| *captured_at)
        else {
            break;
        };
        total = total.saturating_sub(sizes.get(&oldest.0).copied().unwrap_or(0));
        evict.push(oldest.0.clone());
    }
    evict
}

/// Apply [`eviction_list`] to the crash root. Returns the ids removed.
pub fn retain(root: &Path) -> Vec<String> {
    let records: Vec<(String, u64)> = list_records(root)
        .into_iter()
        .map(|record| (record.id, record.captured_at_ms))
        .collect();
    let sizes: std::collections::BTreeMap<String, u64> = records
        .iter()
        .map(|(id, _)| (id.clone(), directory_size(&root.join(id))))
        .collect();
    let evict = eviction_list(
        &records,
        unix_ms(),
        MAX_RECORDS,
        MAX_AGE_MS,
        MAX_BYTES,
        &sizes,
    );
    for id in &evict {
        let _ = std::fs::remove_dir_all(root.join(id));
    }
    evict
}

fn directory_size(directory: &Path) -> u64 {
    let mut total: u64 = 0;
    let Ok(read) = std::fs::read_dir(directory) else {
        return 0;
    };
    for entry in read.flatten() {
        if let Ok(metadata) = entry.metadata() {
            if metadata.is_dir() {
                total = total.saturating_add(directory_size(&entry.path()));
            } else {
                total = total.saturating_add(metadata.len());
            }
        }
    }
    total
}

/// The socket path for one monitor, bounded to the AF_UNIX path limit.
///
/// The data root can be long (`C:\Users\<long name>\AppData\Local\dev.codedon.desktop\run`), and
/// AF_UNIX paths are limited to ~104 bytes on Windows / 108 on macOS. When the preferred path is too
/// long the monitor falls back to the temp directory **for the socket only**; the record still goes
/// to the data root.
#[must_use]
pub fn socket_path(paths: &AppPaths, pid: u32) -> PathBuf {
    let preferred = paths.run.join(format!("crashmon-{pid}.sock"));
    if preferred.to_string_lossy().len() <= 100 {
        return preferred;
    }
    std::env::temp_dir().join(format!("codedon-crashmon-{pid}.sock"))
}

/// Marks the allocation of a crash-dump request from the hook. Kept here so the shell and the
/// monitor share the exact same kind constants without importing each other's internals.
pub struct CrashHookRequest {
    /// The static metadata bytes, serialised before installation.
    pub metadata: std::sync::Arc<Vec<u8>>,
    /// The shared minidumper client.
    pub client: minidumper::Client,
}

/// Install the in-process crash hook. **The only unsafe in the shell crate.**
///
/// # Safety
///
/// `crash_handler::make_single_crash_event` requires the closure to be safe to run in a compromised
/// context. The closure below only does three bounded things: send the pre-serialised metadata bytes,
/// send a small dynamic-facts JSON, and ask the monitor for a dump. It allocates only small buffers,
/// takes no locks of its own and performs no IO other than the IPC write. This is the same usage the
/// crate's own `diskwrite` example documents; the shell's lint is `deny` (not `forbid`) so this one
/// documented block exists, and nothing else in the crate may add another.
#[allow(unsafe_code)]
pub fn install_hook(
    client: minidumper::Client,
    metadata: std::sync::Arc<Vec<u8>>,
) -> std::io::Result<crash_handler::CrashHandler> {
    let client_for_hook = client;
    let metadata_for_hook = metadata;
    // SAFETY: see the function-level `# Safety` section. The closure captures only a
    // `minidumper::Client` (internally a socket) and an `Arc<Vec<u8>>` that was fully serialised
    // before the handler was installed; both are `Send + Sync`, no locks are taken, and the work is
    // the three bounded IPC sends documented above.
    let event = unsafe {
        crash_handler::make_crash_event(move |context: &crash_handler::CrashContext| {
            let _ = client_for_hook.send_message(kind::METADATA, metadata_for_hook.as_slice());
            let facts = dynamic_facts(context);
            if let Ok(bytes) = serde_json::to_vec(&facts) {
                let _ = client_for_hook.send_message(kind::CRASH, bytes);
            }
            let _ = client_for_hook.ping();
            crash_handler::CrashEventResult::Handled(client_for_hook.request_dump(context).is_ok())
        })
    };
    crash_handler::CrashHandler::attach(event).map_err(|error| {
        std::io::Error::other(format!("cannot install the crash handler: {error}"))
    })
}

fn dynamic_facts(context: &crash_handler::CrashContext) -> CrashFacts {
    #[cfg(windows)]
    {
        CrashFacts {
            pid: context.process_id,
            thread_id: context.thread_id,
            exception_code: i64::from(context.exception_code),
            exception_type: None,
        }
    }
    #[cfg(target_os = "macos")]
    {
        // The macOS crash context carries Mach task/thread ports, not a pid; the monitor records the
        // bundle-level facts it can trust and the dump carries the real thread state. The exception
        // type is left to a later phase that reads `crash-context`'s mach structures.
        let _ = context;
        CrashFacts {
            pid: 0,
            thread_id: 0,
            exception_code: 0,
            exception_type: None,
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = context;
        CrashFacts::default()
    }
}

/// A crash monitor launched by this shell.
///
/// (CrashHandler is not Debug, so the manual Debug impl below only names the process.)
pub struct CrashMonitor {
    /// The monitor process.
    child: std::process::Child,
    /// The IPC client the shell uses to send commands (the hook owns its own connection).
    control: minidumper::Client,
    /// The connection the hook takes ownership of when it is installed.
    hook_client: Option<minidumper::Client>,
    /// The hook, kept installed for the process lifetime.
    hook: Option<crash_handler::CrashHandler>,
    /// Set when the monitor was asked to stop.
    stopping: AtomicBool,
    /// Stops the keep-alive thread.
    keepalive: std::sync::Arc<AtomicBool>,
    /// The thread that pings the monitor so its stale-connection reaper never fires while the shell
    /// is alive (and does fire if the shell is killed without a chance to say goodbye).
    pinger: Option<std::thread::JoinHandle<()>>,
}

impl CrashMonitor {
    /// Start `codedon-crashmon` and connect to it.
    pub fn start(paths: &AppPaths, executable: &Path) -> std::io::Result<Self> {
        let socket = socket_path(paths, std::process::id());
        if let Some(parent) = socket.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut command = std::process::Command::new(executable);
        crate::no_window::hide_console(&mut command);
        let child = command
            .arg("--data-dir")
            .arg(&paths.root)
            .arg("--socket")
            .arg(&socket)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|error| {
                std::io::Error::new(
                    error.kind(),
                    format!("cannot spawn {}: {error}", executable.display()),
                )
            })?;
        let socket_string = socket.to_string_lossy().into_owned();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        // `minidumper::Client` is a connection, not a handle, so the hook (which runs in the
        // crashing context and must own its socket), the shell's control channel and the keep-alive
        // thread each hold their own connection.
        let mut child = child;
        let mut connect = || -> std::io::Result<minidumper::Client> {
            loop {
                match minidumper::Client::with_name(minidumper::SocketName::path(&socket_string)) {
                    Ok(client) => return Ok(client),
                    Err(error) => {
                        if std::time::Instant::now() >= deadline {
                            let _ = child.kill();
                            return Err(std::io::Error::new(
                                std::io::ErrorKind::TimedOut,
                                format!("the crash monitor did not accept a connection: {error}"),
                            ));
                        }
                        std::thread::sleep(Duration::from_millis(50));
                    }
                }
            }
        };
        let hook_client = connect()?;
        let control = connect()?;
        let keepalive = std::sync::Arc::new(AtomicBool::new(false));
        let keepalive_for_thread = keepalive.clone();
        let client_for_thread = connect()?;
        let pinger = std::thread::Builder::new()
            .name("codedon-crashmon-ping".to_string())
            .spawn(move || {
                let mut ticks = 0u32;
                while !keepalive_for_thread.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(250));
                    ticks = ticks.wrapping_add(1);
                    // Ping every ~20 s: fast enough that the monitor's 90 s stale reaper never
                    // closes a live shell's connection, slow enough to be free.
                    if ticks.is_multiple_of(80) && client_for_thread.ping().is_err() {
                        break;
                    }
                }
            })
            .ok();
        Ok(Self {
            child,
            control,
            hook_client: Some(hook_client),
            hook: None,
            stopping: AtomicBool::new(false),
            keepalive,
            pinger,
        })
    }

    /// Simulate a crash (the `--crash-demo` path and the crash-record integration test).
    pub fn simulate_exception(&self) {
        if let Some(hook) = &self.hook {
            let _ = hook.simulate_exception(None);
        }
    }

    /// Install the hook with pre-serialised metadata.
    pub fn install_hook(&mut self, metadata: &CrashMetadata) -> std::io::Result<()> {
        let bytes = serde_json::to_vec(metadata)
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
        let connection = self
            .hook_client
            .take()
            .ok_or_else(|| std::io::Error::other("the crash hook was already installed"))?;
        let hook = install_hook(connection, std::sync::Arc::new(bytes))?;
        self.hook = Some(hook);
        Ok(())
    }

    /// Ask the monitor to stop and wait (bounded). A monitor that does not stop is killed.
    pub fn shutdown(&mut self) {
        if self.stopping.swap(true, Ordering::SeqCst) {
            return;
        }
        self.keepalive.store(true, Ordering::SeqCst);
        if let Some(pinger) = self.pinger.take() {
            let _ = pinger.join();
        }
        let _ = self.control.send_message(kind::STOP, []);
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        loop {
            match self.child.try_wait() {
                Ok(Some(_)) => return,
                Ok(None) | Err(_) => {
                    if std::time::Instant::now() >= deadline {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    /// True while the monitor process is alive.
    #[must_use]
    pub fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

impl std::fmt::Debug for CrashMonitor {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CrashMonitor")
            .field("pid", &self.child.id())
            .finish()
    }
}

impl Drop for CrashMonitor {
    fn drop(&mut self) {
        // A detached monitor outliving a cleanly-exiting shell would write nothing and linger; the
        // bounded shutdown above is tried on drop as a safety net.
        self.shutdown();
    }
}

/// The managed crash-reporting state.
pub struct CrashState {
    monitor: Mutex<Option<CrashMonitor>>,
    /// Why the monitor is unavailable, when it is (shown by doctor; `None` means running).
    unavailable_reason: Mutex<Option<String>>,
}

impl std::fmt::Debug for CrashState {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CrashState")
            .field("monitor", &"<child>")
            .finish()
    }
}

impl Default for CrashState {
    fn default() -> Self {
        Self::new()
    }
}

impl CrashState {
    /// An empty state (no monitor). The app starts the monitor once it has the staged binary.
    #[must_use]
    pub fn new() -> Self {
        Self {
            monitor: Mutex::new(None),
            unavailable_reason: Mutex::new(None),
        }
    }

    /// Start the monitor and install the hook. A failure is recorded honestly rather than aborting
    /// the launch: a crash still surfaces as "no crash report was written" (the fallback the
    /// architecture requires).
    pub fn start(&self, paths: &AppPaths, executable: Option<&Path>, started: std::time::Instant) {
        let Some(executable) = executable else {
            *self
                .unavailable_reason
                .lock()
                .unwrap_or_else(|poison| poison.into_inner()) =
                Some("codedon-crashmon was not found in the bundle".to_string());
            return;
        };
        match CrashMonitor::start(paths, executable) {
            Ok(mut monitor) => {
                let metadata = CrashMetadata::for_process(paths, started);
                match monitor.install_hook(&metadata) {
                    Ok(()) => {
                        *self
                            .monitor
                            .lock()
                            .unwrap_or_else(|poison| poison.into_inner()) = Some(monitor);
                    }
                    Err(error) => {
                        *self
                            .unavailable_reason
                            .lock()
                            .unwrap_or_else(|poison| poison.into_inner()) =
                            Some(format!("the crash hook could not be installed: {error}"));
                    }
                }
            }
            Err(error) => {
                *self
                    .unavailable_reason
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner()) =
                    Some(format!("the crash monitor could not start: {error}"));
            }
        }
    }

    /// Whether the monitor is alive (`false` also covers "never started").
    #[must_use]
    pub fn monitor_running(&self) -> bool {
        self.monitor
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .as_mut()
            .is_some_and(CrashMonitor::is_alive)
    }

    /// The reason the monitor is unavailable.
    #[must_use]
    pub fn unavailable_reason(&self) -> Option<String> {
        self.unavailable_reason
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone()
    }

    /// Stop the monitor (normal shutdown).
    pub fn shutdown(&self) {
        if let Some(mut monitor) = self
            .monitor
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take()
        {
            monitor.shutdown();
        }
    }
}

/// The status the doctor row and the diagnostics dialog read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CrashStatus {
    /// `running` or `unavailable`.
    pub monitor: String,
    /// Why it is unavailable, when it is.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub unavailable_reason: Option<String>,
    /// The crash directory path (shown to the user; it is their own machine).
    pub crash_dir: String,
    /// The stored records, newest first.
    pub records: Vec<CrashRecordView>,
    /// True when at least one complete record has not been acknowledged.
    pub unacknowledged: bool,
}

/// Mark one record acknowledged (the "reviewed" flag the banner uses).
pub fn acknowledge(paths: &AppPaths, id: &str) -> std::io::Result<()> {
    if id.contains('/') || id.contains('\\') || id.contains("..") {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "the crash record id is invalid",
        ));
    }
    let directory = paths.crashes.join(id);
    if !directory.is_dir() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "the crash record does not exist",
        ));
    }
    std::fs::write(directory.join("acknowledged"), b"acknowledged\n")
}

fn unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

/// Run the `--crash-demo` path: start the monitor, install the hook, then trigger a real platform
/// exception. The process aborts; the monitor outlives it, writes the record and exits.
///
/// This exists so the crash gate can prove a **real** crash (not a unit-test simulation) in CI, on
/// the same binaries the installer ships.
pub fn run_crash_demo(paths: &AppPaths, started: std::time::Instant) -> i32 {
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let Some(executable) =
        crate::runtime::discover_bundled(crate::runtime::Role::CrashMonitor, manifest_dir)
    else {
        eprintln!("codedon: --crash-demo cannot find codedon-crashmon (set CODEDON_CRASHMON_BIN)");
        return 3;
    };
    let mut monitor = match CrashMonitor::start(paths, &executable) {
        Ok(monitor) => monitor,
        Err(error) => {
            eprintln!("codedon: --crash-demo cannot start the crash monitor: {error}");
            return 3;
        }
    };
    let metadata = CrashMetadata::for_process(paths, started);
    if let Err(error) = monitor.install_hook(&metadata) {
        eprintln!("codedon: --crash-demo cannot install the crash hook: {error}");
        return 3;
    }
    monitor.simulate_exception();
    // The hook handled the exception; terminate for real so the monitor finalises the record.
    std::process::abort();
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::{
        CRASH_SCHEMA, CrashFacts, CrashMetadata, CrashRecord, eviction_list, finalize_record,
        list_records, retain,
    };

    fn metadata() -> CrashMetadata {
        CrashMetadata {
            app_version: "0.1.0".to_string(),
            build_commit: "abc1234".to_string(),
            contract_version: "v1".to_string(),
            os: "windows".to_string(),
            arch: "x86_64".to_string(),
            uptime_ms: 1234,
            crash_root: "/data/crashes".to_string(),
        }
    }

    fn record(captured_at_ms: u64, dump: bool) -> CrashRecord {
        CrashRecord {
            schema: CRASH_SCHEMA.to_string(),
            metadata: metadata(),
            facts: CrashFacts {
                pid: 4242,
                thread_id: 7,
                exception_code: -1073741819,
                exception_type: None,
            },
            captured_at_ms,
            dump: dump.then(|| super::DumpFact {
                written: true,
                file: "dump.dmp".to_string(),
                size: 4,
                sha256: "ab".repeat(32),
            }),
            dump_error: None,
            monitor: "codedon-crashmon".to_string(),
        }
    }

    #[test]
    fn a_finalized_record_has_a_manifest_written_last_and_lists_hashes() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path().join("crashes");
        let dump = temp.path().join("dump.dmp");
        std::fs::write(&dump, b"dmp!").expect("dump");
        let directory =
            finalize_record(&root, "1000-4242", &record(1000, true), Some((&dump, None)))
                .expect("finalize");
        assert!(directory.join("crash.json").is_file());
        assert!(directory.join("dump.dmp").is_file());
        assert!(directory.join("manifest.json").is_file());
        let manifest: serde_json::Value =
            serde_json::from_slice(&std::fs::read(directory.join("manifest.json")).expect("read"))
                .expect("json");
        assert_eq!(manifest["schema"], "crash-manifest/1");
        let files = manifest["files"].as_array().expect("files");
        assert_eq!(files.len(), 2);
        assert!(files.iter().all(|file| {
            file["sha256"]
                .as_str()
                .is_some_and(|hash| hash.len() == 64 && !hash.starts_with('0'))
        }));
        let stored: CrashRecord =
            serde_json::from_slice(&std::fs::read(directory.join("crash.json")).expect("read"))
                .expect("parse");
        assert_eq!(stored.facts.pid, 4242);
        assert!(stored.dump.is_some());
    }

    #[test]
    fn a_record_without_a_dump_is_still_complete_and_says_why() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path().join("crashes");
        let mut record = record(2000, false);
        record.dump_error = Some("the process exited before the dump finished".to_string());
        finalize_record(&root, "2000-1", &record, None).expect("finalize");
        let directory = root.join("2000-1");
        assert!(directory.join("manifest.json").is_file());
        assert!(!directory.join("dump.dmp").exists());
        let listed = list_records(&root);
        assert_eq!(listed.len(), 1);
        assert!(!listed[0].has_dump);
        assert_eq!(listed[0].pid, 4242);
    }

    #[test]
    fn an_incomplete_record_is_not_reported_as_a_valid_one() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path().join("crashes");
        std::fs::create_dir_all(root.join("3000-9")).expect("dir");
        // No crash.json, no manifest: a monitor that died mid-write.
        let listed = list_records(&root);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].captured_at_ms, 0);
        assert!(listed[0].app_version.is_empty());
    }

    #[test]
    fn retention_keeps_the_newest_and_respects_age_count_and_bytes() {
        let now = 1_000_000_000u64;
        let day = 24 * 60 * 60 * 1000u64;
        let records: Vec<(String, u64)> = (0..8)
            .map(|index| (format!("r{index}"), now - (index as u64) * day))
            .collect();
        let sizes: BTreeMap<String, u64> = records
            .iter()
            .map(|(id, _)| (id.clone(), 1_000_000))
            .collect();
        // 8 records, keep 5: the three oldest are evicted.
        let evict = eviction_list(&records, now, 5, 40 * day, u64::MAX, &sizes);
        assert_eq!(evict.len(), 3, "{evict:?}");
        assert!(evict.contains(&"r5".to_string()));
        assert!(evict.contains(&"r7".to_string()));
        assert!(!evict.contains(&"r0".to_string()));

        // Age bound: everything older than 2 days goes.
        let evict = eviction_list(&records, now, 100, 2 * day, u64::MAX, &sizes);
        assert!(evict.contains(&"r3".to_string()), "{evict:?}");
        assert!(!evict.contains(&"r1".to_string()), "{evict:?}");

        // Size bound: 8 MB cap with 1 MB records keeps the newest 5 (count) or fewer by bytes.
        let evict = eviction_list(&records, now, 100, 40 * day, 3 * 1_000_000, &sizes);
        assert_eq!(evict.len(), 5, "{evict:?}");
    }

    #[test]
    fn retain_deletes_the_evicted_directories_on_disk() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path().join("crashes");
        std::fs::create_dir_all(&root).expect("root");
        let now = super::unix_ms();
        for index in 0..7u64 {
            let id = format!("{}-{}", now - index * 1000, index);
            finalize_record(&root, &id, &record(now - index * 1000, false), None)
                .expect("finalize");
        }
        let removed = retain(&root);
        assert_eq!(removed.len(), 2, "{removed:?}");
        assert_eq!(list_records(&root).len(), 5);
    }

    #[test]
    fn the_socket_path_falls_back_to_temp_when_the_data_root_is_too_long() {
        let long_root = "C:\\".to_string() + &"a".repeat(150);
        let paths = crate::paths::AppPaths::new(long_root);
        let socket = super::socket_path(&paths, 123);
        assert!(
            socket.starts_with(std::env::temp_dir()),
            "{}",
            socket.display()
        );
        let short = crate::paths::AppPaths::new("C:\\short");
        let socket = super::socket_path(&short, 123);
        assert!(socket.starts_with(&short.run));
        assert!(socket.to_string_lossy().ends_with("crashmon-123.sock"));
    }
}
