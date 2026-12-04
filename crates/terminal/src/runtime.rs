//! Daemon data directory, the SHA-staged runtime directory, executable resolution and spawn.
//!
//! ## Two directories, deliberately different (§7.10)
//!
//! - The **data directory** (`%LOCALAPPDATA%\codedon\terminald`, XDG state, …) holds the token, the
//!   pid record and the log. It survives app updates so a running daemon and its sessions are still
//!   found by the next app build.
//! - The **runtime directory** (`…/codedon/runtime/<sha8>/codedon-terminald[.exe]`) holds the staged
//!   executable. The app never spawns the daemon from its install directory: Windows locks a running
//!   image, so an installer that overwrote `$INSTDIR\codedon-terminald.exe` would either fail the
//!   update or end live sessions. Staging by content hash makes the update rule auditable: the sweep
//!   can see exactly which build a live daemon is running, and must not delete a live staged
//!   directory.
//!
//! ## Resolution (§7.10 rule 3)
//!
//! The shell resolves the daemon **by hash**, not by "the newest file":
//! `CODEDON_TERMINALD_BIN` (explicit override, tests/capture) → the requested staged hash →
//! any staged build marked current → beside the running app (a packaged sidecar in development) →
//! `PATH`. A live daemon that answers with an older build is **attached to**, never killed.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use codedon_terminald::cli::{
    default_data_dir, default_endpoint, default_log_path, default_pid_path, default_token_path,
};
use codedon_terminald::protocol::DaemonPidRecord;

use crate::{Result, TerminalError};

/// Environment override for the daemon executable (the capture harnesses and the survive proof).
pub const DAEMON_BIN_ENV: &str = "CODEDON_TERMINALD_BIN";
/// Environment override for the data directory (the vendored crate's own variable).
pub const DATA_DIR_ENV: &str = "CODEDON_TERMINALD_HOME";
/// Name of the daemon executable on this platform.
pub const DAEMON_BINARY_NAME: &str = if cfg!(windows) {
    "codedon-terminald.exe"
} else {
    "codedon-terminald"
};
/// The operator CLI executable name (packaged next to the daemon for the agent tools).
pub const CLI_BINARY_NAME: &str = if cfg!(windows) {
    "codedon-terminal.exe"
} else {
    "codedon-terminal"
};
/// The marker file that names the staged build the last app launch chose.
pub const CURRENT_MARKER: &str = "current.json";
/// How long the shell waits for a spawned daemon's token file before declaring failure.
pub const SPAWN_READY_TIMEOUT: Duration = Duration::from_secs(10);

/// The daemon's files inside its data directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalPaths {
    /// Data directory (token, pid record, log).
    pub data_dir: PathBuf,
    /// Endpoint string (Unix socket path or Windows named pipe).
    pub endpoint: String,
    /// Token file.
    pub token_path: PathBuf,
    /// Pid record file.
    pub pid_path: PathBuf,
    /// Launch log file (written by `codedon-terminal daemon start`, not by the daemon itself).
    pub log_path: PathBuf,
}

impl TerminalPaths {
    /// Resolve the paths the same way the vendored daemon and CLI do.
    pub fn resolve(explicit_data_dir: Option<&Path>) -> Self {
        let data_dir = explicit_data_dir
            .map(Path::to_path_buf)
            .unwrap_or_else(default_data_dir);
        Self {
            endpoint: default_endpoint(&data_dir),
            token_path: default_token_path(&data_dir),
            pid_path: default_pid_path(&data_dir),
            log_path: default_log_path(&data_dir),
            data_dir,
        }
    }

    /// Read the daemon's pid record, if one exists (a stale record is possible; the caller must
    /// probe liveness).
    pub fn pid_record(&self) -> Option<DaemonPidRecord> {
        let raw = fs::read_to_string(&self.pid_path).ok()?;
        serde_json::from_str(&raw).ok()
    }

    /// Read the per-start authentication token into a zeroizing buffer. The token never reaches the
    /// webview: every call that needs it is Rust-side.
    pub fn read_token(&self) -> Result<Zeroizing<String>> {
        let raw = fs::read_to_string(&self.token_path).map_err(|err| {
            TerminalError::DaemonUnavailable(format!(
                "no daemon token at {}: {err}",
                self.token_path.display()
            ))
        })?;
        let token = raw.trim().to_string();
        if token.is_empty() {
            return Err(TerminalError::DaemonUnavailable(format!(
                "empty daemon token at {}",
                self.token_path.display()
            )));
        }
        Ok(Zeroizing::new(token))
    }

    /// The token file this *specific* pid record says the daemon wrote, falling back to the
    /// data-directory default (a daemon started with non-default `--token` is still discoverable).
    #[must_use]
    pub fn token_path_for(&self, record: Option<&DaemonPidRecord>) -> PathBuf {
        record
            .and_then(|record| record.token_path.as_deref())
            .map(PathBuf::from)
            .unwrap_or_else(|| self.token_path.clone())
    }

    /// The endpoint this *specific* pid record says the daemon listens on.
    #[must_use]
    pub fn endpoint_for(&self, record: Option<&DaemonPidRecord>) -> String {
        record
            .and_then(|record| record.endpoint.as_deref())
            .map(str::to_string)
            .unwrap_or_else(|| self.endpoint.clone())
    }
}

/// The user-writable runtime root that staged daemons live in.
///
/// Phase B7 moved this to Tauri's identifier-named root: `%LOCALAPPDATA%\dev.codedon.desktop\runtime`
/// on Windows, `~/Library/Application Support/dev.codedon.desktop/runtime` on macOS,
/// `$XDG_DATA_HOME/dev.codedon.desktop/runtime` elsewhere. The shell passes its already-staged
/// executable explicitly (and `CODEDON_RUNTIME_DIR` still overrides), so this default is the
/// fallback for standalone CLI/dev use — never the installer directory.
#[must_use]
pub fn runtime_root() -> PathBuf {
    if let Some(explicit) = std::env::var_os("CODEDON_RUNTIME_DIR").filter(|v| !v.is_empty()) {
        return PathBuf::from(explicit);
    }
    #[cfg(windows)]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
            return PathBuf::from(local)
                .join("dev.codedon.desktop")
                .join("runtime");
        }
        std::env::temp_dir().join("codedon-runtime")
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("dev.codedon.desktop")
                .join("runtime");
        }
        std::env::temp_dir().join("codedon-runtime")
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(data) = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(data)
                .join("dev.codedon.desktop")
                .join("runtime");
        }
        if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(home)
                .join(".local")
                .join("share")
                .join("dev.codedon.desktop")
                .join("runtime");
        }
        std::env::temp_dir().join("codedon-runtime")
    }
}

/// A content-addressed staged daemon build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StagedDaemon {
    /// Full SHA-256 of the binary, lowercase hex.
    pub sha256: String,
    /// The first 8 hex characters: the runtime directory name.
    pub sha8: String,
    /// The staged executable path.
    pub path: PathBuf,
}

/// What the current-build marker records (the last staged build the app chose, and when).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeMarker {
    /// Full SHA-256 of the chosen build.
    pub sha256: String,
    /// The 8-character directory.
    pub sha8: String,
    /// The executable path that build was staged at.
    pub path: String,
    /// Unix milliseconds when the marker was written.
    pub staged_at_ms: u64,
}

/// SHA-256 of a file, streamed so a large binary is never fully buffered.
pub fn sha256_file(path: &Path) -> Result<String> {
    let mut file = fs::File::open(path).map_err(|err| {
        TerminalError::Io(std::io::Error::new(
            err.kind(),
            format!("open {}: {err}", path.display()),
        ))
    })?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Take the first 8 hex characters of a SHA-256 as the runtime directory name.
#[must_use]
pub fn short_hash(sha256: &str) -> String {
    sha256.chars().take(8).collect()
}

/// Stage `source` into `runtime_root()/<sha8>/<name>` and mark it current.
///
/// Idempotent and verified: if the destination already exists with the same hash it is reused; if it
/// exists with *different* bytes it is replaced (a truncated copy or a corrupted disk). The copy goes
/// through a temporary file in the same directory and is renamed into place, so a crash never leaves
/// a half-written executable named as a valid build.
pub fn stage_sidecar(source: &Path) -> Result<StagedDaemon> {
    let sha256 = sha256_file(source)?;
    let sha8 = short_hash(&sha256);
    stage_sidecar_with_hash(source, &sha256, &runtime_root()).inspect(|staged| {
        debug_assert_eq!(staged.sha8, sha8);
    })
}

/// The explicit-directory form of [`stage_sidecar`] (tests and the packaging script use it).
pub fn stage_sidecar_with_hash(source: &Path, sha256: &str, root: &Path) -> Result<StagedDaemon> {
    let sha8 = short_hash(sha256);
    let dir = root.join(&sha8);
    fs::create_dir_all(&dir)?;
    let file_name = source
        .file_name()
        .ok_or_else(|| TerminalError::Invalid(format!("no file name in {}", source.display())))?;
    let destination = dir.join(file_name);
    let up_to_date = destination
        .exists()
        .then(|| sha256_file(&destination).ok())
        .flatten()
        .as_deref()
        == Some(sha256);
    if !up_to_date {
        let temporary = dir.join(format!(".{}.tmp", file_name.to_string_lossy()));
        fs::copy(source, &temporary)?;
        let copied = sha256_file(&temporary)?;
        if copied != sha256 {
            let _ = fs::remove_file(&temporary);
            return Err(TerminalError::Invalid(format!(
                "staged copy of {} hashes to {copied}, expected {sha256}",
                source.display()
            )));
        }
        fs::rename(&temporary, &destination)?;
    }
    let marker = RuntimeMarker {
        sha256: sha256.to_string(),
        sha8: sha8.clone(),
        path: destination.to_string_lossy().into_owned(),
        staged_at_ms: unix_ms(),
    };
    write_marker(root, &marker)?;
    Ok(StagedDaemon {
        sha256: sha256.to_string(),
        sha8,
        path: destination,
    })
}

fn write_marker(root: &Path, marker: &RuntimeMarker) -> Result<()> {
    fs::create_dir_all(root)?;
    let temporary = root.join(format!("{CURRENT_MARKER}.tmp"));
    let json = serde_json::to_vec_pretty(marker)
        .map_err(|err| TerminalError::Invalid(format!("serialise runtime marker: {err}")))?;
    fs::write(&temporary, &json)?;
    fs::rename(&temporary, root.join(CURRENT_MARKER))?;
    Ok(())
}

/// Read the current-build marker from the default runtime root, if one exists.
#[must_use]
pub fn current_marker() -> Option<RuntimeMarker> {
    current_marker_in(&runtime_root())
}

/// Read the current-build marker from an explicit runtime root (tests, packaging script).
#[must_use]
pub fn current_marker_in(root: &Path) -> Option<RuntimeMarker> {
    let raw = fs::read_to_string(root.join(CURRENT_MARKER)).ok()?;
    serde_json::from_str(&raw).ok()
}

/// A resolved daemon executable and where it came from (the caller prints this in diagnostics).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedDaemon {
    /// The executable path to spawn.
    pub path: PathBuf,
    /// `override`, `staged`, `beside-app` or `path`.
    pub source: DaemonSource,
    /// The binary's SHA-256, when it was hashed for the decision.
    pub sha256: Option<String>,
}

/// Where a resolved daemon came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DaemonSource {
    /// `CODEDON_TERMINALD_BIN` was set.
    EnvironmentOverride,
    /// A staged build in the runtime directory.
    Staged,
    /// Next to the running app (development / packaged sidecar in an unpacked build).
    BesideApp,
    /// Found on `PATH`.
    Path,
}

impl DaemonSource {
    /// The diagnostics word for this source.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::EnvironmentOverride => "override",
            Self::Staged => "staged",
            Self::BesideApp => "beside-app",
            Self::Path => "path",
        }
    }
}

/// Resolve which daemon to start, in the documented order. `requested_sha8` is the build the app
/// itself was packaged with; `beside` is the app executable's directory.
pub fn resolve_daemon_executable(
    requested_sha8: Option<&str>,
    beside: Option<&Path>,
) -> Option<ResolvedDaemon> {
    let overridden = std::env::var_os(DAEMON_BIN_ENV)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from);
    let marker = current_marker();
    resolve_daemon_executable_in(
        overridden.as_deref(),
        requested_sha8,
        beside,
        &runtime_root(),
        marker.as_ref(),
    )
}

/// The pure core of [`resolve_daemon_executable`]: every input is a parameter, so the resolution
/// order is unit-testable without mutating the process environment.
pub fn resolve_daemon_executable_in(
    environment_override: Option<&Path>,
    requested_sha8: Option<&str>,
    beside: Option<&Path>,
    root: &Path,
    marker: Option<&RuntimeMarker>,
) -> Option<ResolvedDaemon> {
    if let Some(overridden) = environment_override.filter(|path| path.is_file()) {
        return Some(ResolvedDaemon {
            sha256: sha256_file(overridden).ok(),
            path: overridden.to_path_buf(),
            source: DaemonSource::EnvironmentOverride,
        });
    }

    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(sha8) = requested_sha8 {
        candidates.push(root.join(sha8).join(DAEMON_BINARY_NAME));
    }
    if let Some(marker) = marker {
        candidates.push(root.join(&marker.sha8).join(DAEMON_BINARY_NAME));
        candidates.push(PathBuf::from(&marker.path));
    }
    for candidate in candidates {
        if candidate.is_file() {
            return Some(ResolvedDaemon {
                sha256: sha256_file(&candidate).ok(),
                path: candidate,
                source: DaemonSource::Staged,
            });
        }
    }

    if let Some(beside) = beside {
        let candidate = beside.join(DAEMON_BINARY_NAME);
        if candidate.is_file() {
            return Some(ResolvedDaemon {
                sha256: sha256_file(&candidate).ok(),
                path: candidate,
                source: DaemonSource::BesideApp,
            });
        }
    }

    if let Some(found) = find_on_path(DAEMON_BINARY_NAME) {
        return Some(ResolvedDaemon {
            sha256: sha256_file(&found).ok(),
            path: found,
            source: DaemonSource::Path,
        });
    }
    None
}

/// Find an executable on `PATH` (the daemon may be installed globally by a developer).
#[must_use]
pub fn find_on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

/// A daemon process this shell started. Dropping the handle does **not** kill it on purpose: the
/// product promise is that quitting/crashing the UI leaves sessions running.
#[derive(Debug)]
pub struct SpawnedDaemon {
    /// The daemon pid.
    pub pid: u32,
    /// The executable it was started from.
    pub executable: PathBuf,
    /// The data directory it was given.
    pub data_dir: PathBuf,
}

/// Spawn the daemon for `paths` against `executable` and wait for its token file (≤
/// [`SPAWN_READY_TIMEOUT`]). On Unix the child is placed in its own process group so a terminal
/// signal to the UI does not kill the daemon; the daemon also exits on its own when retired.
pub fn spawn_daemon(paths: &TerminalPaths, executable: &Path) -> Result<SpawnedDaemon> {
    fs::create_dir_all(&paths.data_dir).map_err(|err| {
        TerminalError::DaemonUnavailable(format!(
            "could not create terminal data directory {}: {err}",
            paths.data_dir.display()
        ))
    })?;
    let mut command = std::process::Command::new(executable);
    command
        .arg("--data-dir")
        .arg(&paths.data_dir)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        // CREATE_NO_WINDOW: the shell is a GUI process; the daemon must not flash a console.
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let child = command.spawn().map_err(|err| {
        TerminalError::DaemonUnavailable(format!("could not spawn {}: {err}", executable.display()))
    })?;
    let pid = child.id();
    // The child handle is dropped: the daemon must outlive this process.
    drop(child);

    let started = std::time::Instant::now();
    while started.elapsed() < SPAWN_READY_TIMEOUT {
        if paths.token_path.exists() {
            return Ok(SpawnedDaemon {
                pid,
                executable: executable.to_path_buf(),
                data_dir: paths.data_dir.clone(),
            });
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    Err(TerminalError::DaemonUnavailable(format!(
        "{} did not write a token within {}s (data dir {})",
        executable.display(),
        SPAWN_READY_TIMEOUT.as_secs(),
        paths.data_dir.display()
    )))
}

fn unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn sha256_and_short_hash_are_stable_and_content_addressed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("daemon.bin");
        fs::write(&file, b"codedon-terminald build one").expect("write");
        let first = sha256_file(&file).expect("hash");
        assert_eq!(first.len(), 64);
        assert_eq!(short_hash(&first).len(), 8);
        fs::write(&file, b"codedon-terminald build two").expect("write");
        let second = sha256_file(&file).expect("hash");
        assert_ne!(
            first, second,
            "a changed binary changes the staged directory"
        );
    }

    #[test]
    fn staging_is_idempotent_and_verifies_the_copy() {
        let dir = tempfile::tempdir().expect("tempdir");
        let source = dir.path().join("codedon-terminald");
        fs::write(&source, b"daemon-bytes").expect("write");
        let root = dir.path().join("runtime");
        let staged = stage_sidecar_with_hash(&source, &sha256_file(&source).expect("hash"), &root)
            .expect("stage");
        assert!(staged.path.is_file());
        assert!(staged.path.starts_with(&root));
        assert!(staged.path.to_string_lossy().contains(&staged.sha8));
        assert_eq!(fs::read(&staged.path).expect("read"), b"daemon-bytes");
        let marker = fs::read_to_string(root.join(CURRENT_MARKER)).expect("marker");
        assert!(marker.contains(&staged.sha256));

        // A second call reuses the file instead of copying again.
        let modified = fs::metadata(&staged.path)
            .expect("metadata")
            .modified()
            .expect("mtime");
        let again = stage_sidecar_with_hash(&source, &sha256_file(&source).expect("hash"), &root)
            .expect("stage again");
        assert_eq!(again.path, staged.path);
        assert_eq!(
            fs::metadata(&again.path)
                .expect("metadata")
                .modified()
                .expect("mtime"),
            modified
        );
    }

    #[test]
    fn a_corrupted_staged_copy_is_replaced() {
        let dir = tempfile::tempdir().expect("tempdir");
        let source = dir.path().join("codedon-terminald");
        fs::write(&source, b"correct-bytes").expect("write");
        let root = dir.path().join("runtime");
        let hash = sha256_file(&source).expect("hash");
        let staged = stage_sidecar_with_hash(&source, &hash, &root).expect("stage");
        fs::write(&staged.path, b"truncated").expect("corrupt");
        let repaired = stage_sidecar_with_hash(&source, &hash, &root).expect("restage");
        assert_eq!(fs::read(&repaired.path).expect("read"), b"correct-bytes");
    }

    #[test]
    fn a_mismatched_hash_is_refused() {
        let dir = tempfile::tempdir().expect("tempdir");
        let source = dir.path().join("codedon-terminald");
        fs::write(&source, b"actual").expect("write");
        let error = stage_sidecar_with_hash(
            &source,
            "0000000000000000000000000000000000000000000000000000000000000000",
            &dir.path().join("runtime"),
        )
        .expect_err("must refuse a mismatched hash");
        assert!(error.to_string().contains("hashes to"));
    }

    #[test]
    fn resolution_prefers_the_explicit_override_then_the_requested_build() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("runtime");

        let override_path = dir.path().join("override-daemon");
        fs::write(&override_path, b"override").expect("write");
        let resolved =
            resolve_daemon_executable_in(Some(&override_path), Some("deadbeef"), None, &root, None)
                .expect("resolved");
        assert_eq!(resolved.source, DaemonSource::EnvironmentOverride);
        assert_eq!(resolved.path, override_path);

        // Stage a build and ask for it by hash.
        let source = dir.path().join(DAEMON_BINARY_NAME);
        fs::write(&source, b"staged-build").expect("write");
        let staged = stage_sidecar_with_hash(&source, &sha256_file(&source).expect("hash"), &root)
            .expect("stage");
        let marker = current_marker_in(&root).expect("marker");
        let resolved =
            resolve_daemon_executable_in(None, Some(&staged.sha8), None, &root, Some(&marker))
                .expect("staged");
        assert_eq!(resolved.source, DaemonSource::Staged);
        assert_eq!(resolved.path, staged.path);
        assert_eq!(resolved.sha256.as_deref(), Some(staged.sha256.as_str()));

        // A requested build that is not staged falls back to the marker's current build.
        let resolved =
            resolve_daemon_executable_in(None, Some("00000000"), None, &root, Some(&marker))
                .expect("marker");
        assert_eq!(resolved.path, staged.path);

        // A build beside the app is used when nothing is staged.
        let app_dir = dir.path().join("app");
        fs::create_dir_all(&app_dir).expect("app dir");
        let beside = app_dir.join(DAEMON_BINARY_NAME);
        fs::write(&beside, b"beside").expect("write");
        let resolved = resolve_daemon_executable_in(
            None,
            None,
            Some(&app_dir),
            &dir.path().join("empty-runtime"),
            None,
        )
        .expect("beside");
        assert_eq!(resolved.source, DaemonSource::BesideApp);
    }

    #[test]
    fn paths_resolve_the_vendored_defaults_and_expose_the_record_overrides() {
        let dir = tempfile::tempdir().expect("tempdir");
        let paths = TerminalPaths::resolve(Some(dir.path()));
        assert_eq!(paths.token_path, dir.path().join("terminald.token"));
        assert_eq!(paths.pid_path, dir.path().join("terminald.pid.json"));
        assert_eq!(paths.log_path, dir.path().join("terminald.log"));
        assert!(paths.endpoint.contains("codedon-terminald"));
        let record: DaemonPidRecord = serde_json::from_value(serde_json::json!({
            "pid": 7,
            "startedAtMs": 1,
            "endpoint": "/custom/sock",
            "tokenPath": "/custom/token",
        }))
        .expect("record");
        assert_eq!(paths.endpoint_for(Some(&record)), "/custom/sock");
        assert_eq!(
            paths.token_path_for(Some(&record)),
            PathBuf::from("/custom/token")
        );
        assert_eq!(paths.endpoint_for(None), paths.endpoint);
    }

    #[test]
    fn reading_an_absent_or_empty_token_is_a_daemon_unavailable_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        let paths = TerminalPaths::resolve(Some(dir.path()));
        let error = paths.read_token().expect_err("no token");
        assert!(error.is_daemon_unavailable());
        let mut file = fs::File::create(&paths.token_path).expect("create");
        file.write_all(b"   ").expect("write");
        let error = paths.read_token().expect_err("empty token");
        assert!(error.is_daemon_unavailable());
        fs::write(&paths.token_path, b"secret-token\n").expect("write");
        assert_eq!(paths.read_token().expect("token").as_str(), "secret-token");
    }
}
