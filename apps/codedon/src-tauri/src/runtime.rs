//! Versioned staging of every shipped executable, the stable MCP-server path, and the runtime sweep.
//!
//! ## Why stage at all
//!
//! Windows locks a running image: an installer that overwrites `$INSTDIR\codedond.exe` while the
//! shell's engine is running either fails the update or ends the process. B7 therefore never runs
//! anything from the install directory except the shell itself:
//!
//! * `codedond`, `codedon-terminald`, `codedon-terminal` and `codedon-crashmon` are copied into
//!   `<root>/runtime/<sha8>/` (content-addressed) and spawned from there;
//! * `codedon-mcp` cannot be content-addressed because **third-party agent configs reference its
//!   path**, so it lives at the stable `<root>/bin/codedon-mcp[.exe]` and is replaced by
//!   temp-write → rename-old-aside → rename-in (a live MCP server keeps running from the renamed
//!   file; Windows image sections are mapped with delete sharing).
//!
//! Staging is verified: the copy's SHA-256 is recomputed and compared before it is used, and a
//! mismatch deletes the bad copy and reports a typed error. The unified `runtime/current.json`
//! marker names one build per role; the sweep keeps the marker's builds, the live builds the caller
//! names, and one recent build for rollback, and deletes only directories older than the grace
//! period. The installer never deletes `runtime/`.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::paths::AppPaths;

/// The unified marker file under the runtime root.
pub const CURRENT_MARKER: &str = "current.json";
/// The marker schema.
pub const MARKER_SCHEMA: &str = "runtime/1";
/// How long an unused staged build is kept before the sweep may delete it (rollback window).
pub const SWEEP_GRACE_MS: u64 = 24 * 60 * 60 * 1000;
/// Environment overrides for the bundled sources (tests and advanced operators only).
pub const ENGINE_BIN_ENV: &str = "CODEDON_ENGINE_BIN";
/// The crash monitor binary override.
pub const CRASHMON_BIN_ENV: &str = "CODEDON_CRASHMON_BIN";
/// The stable MCP sibling name (`codedon-mcp` / `codedon-mcp.exe`).
pub fn binary_name(role: &str) -> String {
    format!("{role}{}", std::env::consts::EXE_SUFFIX)
}

/// Which executable a staged build is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// `codedond`, the engine daemon.
    Engine,
    /// `codedon-terminald`, the durable terminal daemon.
    TerminalDaemon,
    /// `codedon-terminal`, the operator CLI.
    TerminalCli,
    /// `codedon-crashmon`, the out-of-process crash monitor.
    CrashMonitor,
}

impl Role {
    /// The executable stem.
    #[must_use]
    pub fn stem(self) -> &'static str {
        match self {
            Self::Engine => "codedond",
            Self::TerminalDaemon => "codedon-terminald",
            Self::TerminalCli => "codedon-terminal",
            Self::CrashMonitor => "codedon-crashmon",
        }
    }

    /// The marker key.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::Engine => "engine",
            Self::TerminalDaemon => "terminald",
            Self::TerminalCli => "terminal",
            Self::CrashMonitor => "crashmon",
        }
    }

    /// The roles in staging order.
    #[must_use]
    pub fn all() -> [Self; 4] {
        [
            Self::Engine,
            Self::TerminalDaemon,
            Self::TerminalCli,
            Self::CrashMonitor,
        ]
    }
}

/// A staged, hash-verified executable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StagedBinary {
    /// Which role.
    pub role: Role,
    /// Full SHA-256, lowercase hex.
    pub sha256: String,
    /// The first eight hex characters (the runtime directory name).
    pub sha8: String,
    /// The staged path.
    pub path: PathBuf,
}

/// One role in the marker file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarkerEntry {
    /// The executable stem (so a reader knows what is in the directory).
    pub role: String,
    /// Full SHA-256.
    pub sha256: String,
    /// The eight-character directory.
    pub sha8: String,
    /// The staged path.
    pub path: String,
}

/// The unified runtime marker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeMarker {
    /// The schema tag.
    pub schema: String,
    /// When the marker was written.
    pub staged_at_ms: u64,
    /// One entry per role.
    pub builds: BTreeMap<String, MarkerEntry>,
}

/// The result of one staging pass: every role that could be located and staged.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StagedSet {
    /// The engine.
    pub engine: Option<StagedBinary>,
    /// The terminal daemon.
    pub terminald: Option<StagedBinary>,
    /// The terminal CLI.
    pub terminal: Option<StagedBinary>,
    /// The crash monitor.
    pub crashmon: Option<StagedBinary>,
    /// The stable MCP path, when the bundled server was located and installed.
    pub mcp: Option<PathBuf>,
    /// Non-fatal problems, one line each (logged; never silently dropped).
    pub problems: Vec<String>,
}

impl StagedSet {
    /// The live staged build hashes (used by the sweep's keep-set).
    #[must_use]
    pub fn sha8s(&self) -> Vec<String> {
        [
            self.engine.as_ref(),
            self.terminald.as_ref(),
            self.terminal.as_ref(),
            self.crashmon.as_ref(),
        ]
        .into_iter()
        .flatten()
        .map(|binary| binary.sha8.clone())
        .collect()
    }
}

/// SHA-256 of a file, streamed.
pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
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

/// The eight-character runtime directory name.
#[must_use]
pub fn short_hash(sha256: &str) -> String {
    sha256.chars().take(8).collect()
}

/// Candidate sources for a bundled executable.
///
/// `exe_dir` is the directory of the running app/test binary; `manifest_dir` is the shell crate's
/// `CARGO_MANIFEST_DIR` (so a development build finds `target/{debug,release}/`), `triple` is the
/// target triple for Tauri's `binaries/<name>-<triple>` dev layout.
#[must_use]
pub fn bundled_candidates(
    stem: &str,
    exe_dir: Option<&Path>,
    manifest_dir: &Path,
    triple: &str,
) -> Vec<PathBuf> {
    let file = binary_name(stem);
    let mut candidates = Vec::new();
    if let Some(directory) = exe_dir {
        candidates.push(directory.join(&file));
        // `target/debug/deps` is the integration-test exe's directory; the sibling binaries live
        // one level up.
        candidates.push(directory.join("..").join(&file));
        if !triple.is_empty() {
            let suffixed = if triple.is_empty() {
                file.clone()
            } else {
                format!("{stem}-{triple}{}", std::env::consts::EXE_SUFFIX)
            };
            candidates.push(directory.join("binaries").join(suffixed));
        }
    }
    for profile in ["debug", "release"] {
        candidates.push(
            manifest_dir
                .join("..")
                .join("..")
                .join("..")
                .join("target")
                .join(profile)
                .join(&file),
        );
    }
    candidates
}

/// Locate a bundled executable (the first existing candidate), with the per-role env override first.
#[must_use]
pub fn discover_bundled(role: Role, manifest_dir: &Path) -> Option<PathBuf> {
    let override_name = match role {
        Role::Engine => Some(ENGINE_BIN_ENV),
        Role::CrashMonitor => Some(CRASHMON_BIN_ENV),
        _ => None,
    };
    if let Some(name) = override_name
        && let Some(value) = std::env::var_os(name)
    {
        let path = PathBuf::from(value);
        if path.is_file() {
            return Some(path);
        }
    }
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf));
    let triple = std::env::var("TARGET").unwrap_or_default();
    bundled_candidates(role.stem(), exe_dir.as_deref(), manifest_dir, &triple)
        .into_iter()
        .find(|candidate| candidate.is_file())
}

/// Stage one executable under `runtime_root/<sha8>/<name>` and verify the copy.
pub fn stage_binary(
    role: Role,
    source: &Path,
    runtime_root: &Path,
) -> std::io::Result<StagedBinary> {
    let sha256 = sha256_file(source)?;
    let sha8 = short_hash(&sha256);
    let directory = runtime_root.join(&sha8);
    std::fs::create_dir_all(&directory)?;
    let file_name = source.file_name().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("no file name in {}", source.display()),
        )
    })?;
    let destination = directory.join(file_name);
    let up_to_date = destination
        .is_file()
        .then(|| sha256_file(&destination).ok())
        .flatten()
        .as_deref()
        == Some(sha256.as_str());
    if !up_to_date {
        let temporary = directory.join(format!(".{}.tmp", file_name.to_string_lossy()));
        std::fs::copy(source, &temporary)?;
        let copied = sha256_file(&temporary)?;
        if copied != sha256 {
            let _ = std::fs::remove_file(&temporary);
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!(
                    "staged copy of {} hashes to {copied}, expected {sha256}",
                    source.display()
                ),
            ));
        }
        std::fs::rename(&temporary, &destination)?;
    }
    Ok(StagedBinary {
        role,
        sha256,
        sha8,
        path: destination,
    })
}

fn write_marker(runtime_root: &Path, staged: &StagedSet) -> std::io::Result<()> {
    let mut builds = BTreeMap::new();
    for binary in [
        staged.engine.as_ref(),
        staged.terminald.as_ref(),
        staged.terminal.as_ref(),
        staged.crashmon.as_ref(),
    ]
    .into_iter()
    .flatten()
    {
        builds.insert(
            binary.role.key().to_string(),
            MarkerEntry {
                role: binary.role.stem().to_string(),
                sha256: binary.sha256.clone(),
                sha8: binary.sha8.clone(),
                path: binary.path.to_string_lossy().into_owned(),
            },
        );
    }
    let marker = RuntimeMarker {
        schema: MARKER_SCHEMA.to_string(),
        staged_at_ms: unix_ms(),
        builds,
    };
    std::fs::create_dir_all(runtime_root)?;
    let temporary = runtime_root.join(format!("{CURRENT_MARKER}.tmp"));
    let bytes = serde_json::to_vec_pretty(&marker)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    std::fs::write(&temporary, bytes)?;
    std::fs::rename(&temporary, runtime_root.join(CURRENT_MARKER))
}

/// Read the unified marker, if one exists.
#[must_use]
pub fn read_marker(runtime_root: &Path) -> Option<RuntimeMarker> {
    let raw = std::fs::read_to_string(runtime_root.join(CURRENT_MARKER)).ok()?;
    serde_json::from_str(&raw).ok()
}

/// Stage every bundled executable and the stable MCP path.
///
/// Missing executables are recorded in [`StagedSet::problems`] rather than aborting the launch: the
/// shell's diagnostics line and doctor say what is missing, and the engine supervisor reports the
/// discovery failure when it tries to spawn. A staging *mismatch* (a corrupt copy) is also a problem
/// line, because the verified copy is discarded.
#[must_use]
pub fn stage_all(paths: &AppPaths, manifest_dir: &Path) -> StagedSet {
    let discover = |role: Role| discover_bundled(role, manifest_dir);
    stage_all_with(
        paths,
        &|role| discover(role),
        discover_bundled_mcp(manifest_dir),
    )
}

/// The injectable form of [`stage_all`]: the discovery outputs are parameters so the failure paths
/// are testable without depending on which binaries happen to be built in the test profile.
#[must_use]
pub fn stage_all_with(
    paths: &AppPaths,
    discover: &dyn Fn(Role) -> Option<PathBuf>,
    discover_mcp: Option<PathBuf>,
) -> StagedSet {
    let mut staged = StagedSet::default();
    for role in Role::all() {
        let Some(source) = discover(role) else {
            staged
                .problems
                .push(format!("{}: not found in the bundle", role.stem()));
            continue;
        };
        match stage_binary(role, &source, &paths.runtime) {
            Ok(binary) => match role {
                Role::Engine => staged.engine = Some(binary),
                Role::TerminalDaemon => staged.terminald = Some(binary),
                Role::TerminalCli => staged.terminal = Some(binary),
                Role::CrashMonitor => staged.crashmon = Some(binary),
            },
            Err(error) => staged
                .problems
                .push(format!("{}: staging failed: {error}", role.stem())),
        }
    }
    if let Some(source) = discover_mcp {
        match install_stable_mcp(paths, &source) {
            Ok(path) => staged.mcp = Some(path),
            Err(error) => staged
                .problems
                .push(format!("codedon-mcp: staging failed: {error}")),
        }
    } else {
        staged
            .problems
            .push("codedon-mcp: not found in the bundle".to_string());
    }
    if let Err(error) = write_marker(&paths.runtime, &staged) {
        staged.problems.push(format!("runtime marker: {error}"));
    }
    staged
}

fn discover_bundled_mcp(manifest_dir: &Path) -> Option<PathBuf> {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf));
    let triple = std::env::var("TARGET").unwrap_or_default();
    bundled_candidates("codedon-mcp", exe_dir.as_deref(), manifest_dir, &triple)
        .into_iter()
        .find(|candidate| candidate.is_file())
}

/// Install the MCP server at its stable path, replacing the old file by rename.
///
/// A running MCP server keeps the old handle, so the rename succeeds on Windows; the previous file
/// is left as `.<name>.old-<sha8>` and deleted by [`sweep`] on a later launch (never while replacing).
pub fn install_stable_mcp(paths: &AppPaths, source: &Path) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(&paths.bin)?;
    let destination = paths.bin.join(source.file_name().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "the MCP source has no file name",
        )
    })?);
    let source_hash = sha256_file(source)?;
    if destination.is_file() && sha256_file(&destination)? == source_hash {
        return Ok(destination);
    }
    let temporary = paths.bin.join(format!(
        ".{}.tmp",
        destination
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "codedon-mcp".to_string())
    ));
    std::fs::copy(source, &temporary)?;
    if sha256_file(&temporary)? != source_hash {
        let _ = std::fs::remove_file(&temporary);
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "the staged MCP copy does not hash to the bundled server",
        ));
    }
    if destination.exists() {
        let aside = paths.bin.join(format!(
            ".{}.old-{}",
            destination
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "codedon-mcp".to_string()),
            short_hash(&source_hash)
        ));
        std::fs::rename(&destination, &aside)?;
    }
    std::fs::rename(&temporary, &destination)?;
    Ok(destination)
}

/// What a sweep removed (the bounds test reads this).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SweepReport {
    /// Runtime directories removed.
    pub removed: Vec<String>,
    /// Runtime directories kept.
    pub kept: Vec<String>,
    /// Removal failures (a locked file is expected on Windows; retried next launch).
    pub failures: Vec<String>,
    /// Stale MCP files removed from `bin/`.
    pub stale_mcp: Vec<String>,
}

/// Sweep the runtime root.
///
/// Keep-set: the builds named in `runtime/current.json`, the `live_sha8` the caller reports (the
/// daemon that answered `ping`, the staged engine the supervisor is running), the **one** most
/// recent other directory (rollback), and anything younger than `grace_ms`. Everything else is
/// removed; a removal failure is recorded and retried on the next launch. A directory whose daemon
/// is live is never deleted, even if it is old — that is the step-9 rule.
#[must_use]
pub fn sweep(paths: &AppPaths, live_sha8: &[String], now_ms: u64, grace_ms: u64) -> SweepReport {
    let mut report = SweepReport::default();
    let marker = read_marker(&paths.runtime);
    let mut keep: Vec<String> = live_sha8.to_vec();
    if let Some(marker) = &marker {
        keep.extend(marker.builds.values().map(|entry| entry.sha8.clone()));
    }
    let mut entries: Vec<(u64, String, PathBuf)> = Vec::new();
    if let Ok(read) = std::fs::read_dir(&paths.runtime) {
        for entry in read.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let modified_ms = entry
                .metadata()
                .ok()
                .and_then(|metadata| metadata.modified().ok())
                .and_then(|modified| modified.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|duration| duration.as_millis() as u64)
                .unwrap_or(0);
            entries.push((modified_ms, name, path));
        }
    }
    entries.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let mut kept_one_recent = false;
    for (modified_ms, name, path) in entries {
        let is_marker_build = keep.contains(&name);
        let recent_enough = now_ms.saturating_sub(modified_ms) < grace_ms;
        if is_marker_build || recent_enough {
            report.kept.push(name);
            continue;
        }
        if !kept_one_recent {
            kept_one_recent = true;
            report.kept.push(name);
            continue;
        }
        match std::fs::remove_dir_all(&path) {
            Ok(()) => report.removed.push(name),
            Err(error) => report.failures.push(format!("{name}: {error}")),
        }
    }

    // Stale MCP replacements: the previous stable file is only deleted after the new one is in
    // place, so a live server is never surprised by a missing path.
    if let Ok(read) = std::fs::read_dir(&paths.bin) {
        for entry in read.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') && name.contains(".old-") {
                match std::fs::remove_file(entry.path()) {
                    Ok(()) => report.stale_mcp.push(name),
                    Err(error) => report.failures.push(format!("{name}: {error}")),
                }
            }
        }
    }
    report
}

fn unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{
        CURRENT_MARKER, MARKER_SCHEMA, Role, SWEEP_GRACE_MS, StagedSet, binary_name, read_marker,
        sha256_file, short_hash, stage_binary, sweep,
    };
    use crate::paths::AppPaths;

    fn write(path: &Path, bytes: &[u8]) {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
        std::fs::write(path, bytes).expect("write");
    }

    #[test]
    fn staging_is_content_addressed_and_verified() {
        let temp = tempfile::tempdir().expect("tempdir");
        let source = temp.path().join("codedond.exe");
        write(&source, b"engine-build-one");
        let runtime = temp.path().join("runtime");
        let staged = stage_binary(Role::Engine, &source, &runtime).expect("stage");
        assert_eq!(staged.sha256, sha256_file(&source).expect("hash"));
        assert_eq!(staged.sha8, short_hash(&staged.sha256));
        assert_eq!(staged.path, runtime.join(&staged.sha8).join("codedond.exe"));
        assert_eq!(
            std::fs::read(&staged.path).expect("read"),
            b"engine-build-one"
        );

        // Staging the same bytes again reuses the file.
        let again = stage_binary(Role::Engine, &source, &runtime).expect("stage again");
        assert_eq!(again.path, staged.path);

        // A different build gets a different content-addressed directory.
        write(&source, b"engine-build-two");
        let other = stage_binary(Role::Engine, &source, &runtime).expect("stage other");
        assert_ne!(other.sha8, staged.sha8);
        assert_ne!(other.path, staged.path);
    }

    #[test]
    fn a_corrupted_staged_copy_is_replaced() {
        let temp = tempfile::tempdir().expect("tempdir");
        let source = temp.path().join("codedon-terminald.exe");
        write(&source, b"daemon-bytes");
        let runtime = temp.path().join("runtime");
        let staged = stage_binary(Role::TerminalDaemon, &source, &runtime).expect("stage");
        std::fs::write(&staged.path, b"truncated").expect("corrupt");
        let repaired = stage_binary(Role::TerminalDaemon, &source, &runtime).expect("restage");
        assert_eq!(
            std::fs::read(&repaired.path).expect("read"),
            b"daemon-bytes"
        );
    }

    #[test]
    fn the_marker_records_one_build_per_role() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = AppPaths::new(temp.path().join("root"));
        paths.ensure().expect("ensure");
        let sources = temp.path().join("bundle");
        write(&sources.join(binary_name("codedond")), b"engine");
        write(&sources.join(binary_name("codedon-terminald")), b"daemon");
        write(&sources.join(binary_name("codedon-terminal")), b"cli");
        write(&sources.join(binary_name("codedon-crashmon")), b"crashmon");
        write(&sources.join(binary_name("codedon-mcp")), b"mcp");

        let mut set = StagedSet::default();
        for role in Role::all() {
            let source = sources.join(binary_name(role.stem()));
            let staged = stage_binary(role, &source, &paths.runtime).expect("stage");
            match role {
                Role::Engine => set.engine = Some(staged),
                Role::TerminalDaemon => set.terminald = Some(staged),
                Role::TerminalCli => set.terminal = Some(staged),
                Role::CrashMonitor => set.crashmon = Some(staged),
            }
        }
        super::write_marker(&paths.runtime, &set).expect("marker");
        let marker = read_marker(&paths.runtime).expect("marker");
        assert_eq!(marker.schema, MARKER_SCHEMA);
        assert_eq!(marker.builds.len(), 4);
        for role in Role::all() {
            assert!(
                marker.builds.contains_key(role.key()),
                "{} missing",
                role.key()
            );
        }
        assert!(paths.runtime.join(CURRENT_MARKER).is_file());
    }

    #[test]
    fn the_sweep_keeps_marker_builds_live_builds_one_rollback_and_young_dirs() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = AppPaths::new(temp.path().join("root"));
        paths.ensure().expect("ensure");
        let created = super::unix_ms();
        // Pretend everything was created 40 days ago by advancing the clock, not by backdating
        // directories (Windows cannot set a directory mtime without a backup-semantics handle).
        let now = created + 40 * 24 * 60 * 60 * 1000;

        let old = |name: &str| {
            let directory = paths.runtime.join(name);
            std::fs::create_dir_all(&directory).expect("dir");
            std::fs::write(directory.join("codedon-terminald.exe"), name).expect("write");
            directory
        };
        for name in ["aaaaaaaa", "bbbbbbbb", "cccccccc", "dddddddd"] {
            old(name);
        }
        // The marker names the dddddddd build; the caller names a live build with no directory.
        let marker = serde_json::json!({
            "schema": MARKER_SCHEMA,
            "stagedAtMs": created,
            "builds": {
                "terminald": { "role": "codedon-terminald", "sha256": "d", "sha8": "dddddddd", "path": "x" }
            }
        });
        std::fs::write(
            paths.runtime.join(CURRENT_MARKER),
            serde_json::to_vec(&marker).expect("json"),
        )
        .expect("marker");
        let report = sweep(&paths, &["eeeeeeee".to_string()], now, SWEEP_GRACE_MS);
        assert!(report.kept.contains(&"dddddddd".to_string()), "{report:?}");
        // One of the three unmarked builds is kept as the rollback; the other two are removed.
        let old_kept = report
            .kept
            .iter()
            .filter(|name| ["aaaaaaaa", "bbbbbbbb", "cccccccc"].contains(&name.as_str()))
            .count();
        assert_eq!(old_kept, 1, "{report:?}");
        assert_eq!(report.removed.len(), 2, "{report:?}");
        for removed in &report.removed {
            assert!(!paths.runtime.join(removed).exists());
        }
        // A second sweep with the same clock finds nothing new to remove (idempotent).
        let second = sweep(&paths, &["eeeeeeee".to_string()], now, SWEEP_GRACE_MS);
        assert!(second.removed.is_empty(), "{second:?}");
    }

    #[test]
    fn a_young_build_is_never_swept() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = AppPaths::new(temp.path().join("root"));
        paths.ensure().expect("ensure");
        let directory = paths.runtime.join("deadbeef");
        std::fs::create_dir_all(&directory).expect("dir");
        std::fs::write(directory.join("codedond.exe"), b"build").expect("write");
        let report = sweep(&paths, &[], super::unix_ms(), SWEEP_GRACE_MS);
        assert_eq!(report.kept, vec!["deadbeef".to_string()]);
        assert!(directory.is_dir());
    }

    #[test]
    fn the_stable_mcp_path_is_replaced_by_rename_and_keeps_the_previous_file() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = AppPaths::new(temp.path().join("root"));
        paths.ensure().expect("ensure");
        let source = temp.path().join(binary_name("codedon-mcp"));
        write(&source, b"mcp-one");
        let installed = super::install_stable_mcp(&paths, &source).expect("install");
        assert_eq!(installed, paths.bin.join(binary_name("codedon-mcp")));
        assert_eq!(std::fs::read(&installed).expect("read"), b"mcp-one");
        // Same bytes: no churn.
        let again = super::install_stable_mcp(&paths, &source).expect("reinstall");
        assert_eq!(again, installed);
        // A new build: the old file is moved aside, not deleted, so a live server keeps its handle.
        write(&source, b"mcp-two");
        super::install_stable_mcp(&paths, &source).expect("upgrade");
        assert_eq!(std::fs::read(&installed).expect("read"), b"mcp-two");
        let aside = std::fs::read_dir(&paths.bin)
            .expect("bin")
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().contains(".old-"))
            .count();
        assert_eq!(aside, 1);
        let report = sweep(&paths, &[], super::unix_ms(), SWEEP_GRACE_MS);
        assert_eq!(report.stale_mcp.len(), 1, "{report:?}");
    }

    #[test]
    fn stage_all_reports_missing_executables_instead_of_aborting() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = AppPaths::new(temp.path().join("root"));
        paths.ensure().expect("ensure");
        let staged = super::stage_all_with(&paths, &|_role| None, None);
        assert!(staged.engine.is_none());
        assert!(staged.terminald.is_none());
        assert!(staged.crashmon.is_none());
        assert!(staged.mcp.is_none());
        // Four roles + the MCP server: every miss is named, none aborts the launch.
        assert_eq!(staged.problems.len(), 5, "{:?}", staged.problems);
        // A staging pass with nothing available still writes a marker (empty builds map), so a stale
        // marker from an older build is replaced rather than trusted.
        assert!(paths.runtime.join(CURRENT_MARKER).is_file());
    }
}
