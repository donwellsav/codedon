//! The mutable-root layout (phase B7) and the one-time migration from the pre-B7 data directory.
//!
//! ## Why the root moved
//!
//! Before B7 the engine's data directory and the NSIS per-user install directory were the **same**
//! path (`%LOCALAPPDATA%\codedon`), and the installer's "delete app data" checkbox removed
//! `%LOCALAPPDATA%\<identifier>` — a third directory nothing wrote. That is three problems at once:
//! an upgrade writes into a directory holding the live SQLite database, a user "clean reinstall"
//! deletes their work, and the uninstaller's checkbox is a lie.
//!
//! B7 separates the two:
//!
//! ```text
//! $INSTDIR (installer only, never mutable)      mutable root (Tauri app_local_data_dir)
//!   codedon.exe                                   data/          engine: DB, settings, receipts, logs
//!   codedond.exe etc. (bundle copies only)        terminald/     daemon token, pid record, log
//!   resources/, uninstall.exe                     runtime/<sha8>/ staged engine/daemon/CLI/crashmon
//!                                                 bin/           stable codedon-mcp path (agent configs)
//!                                                 crashes/       local crash records (never uploaded)
//!                                                 update/        downloaded artifacts + verification temp
//!                                                 run/           lock, cohort, update state, crash socket
//! ```
//!
//! The root is Tauri's identifier-named local data directory: `%LOCALAPPDATA%\dev.codedon.desktop` on
//! Windows, `~/Library/Application Support/dev.codedon.desktop` on macOS. Nothing in the install
//! directory is mutable, so NSIS's delete-app-data path now deletes the real directory and an
//! installer upgrade never touches a live database.
//!
//! ## Migration
//!
//! B7 is the last window in which the directory can be renamed without a migration being a breaking
//! change (the app has never been released). [`migrate_legacy`] copies — never moves, never deletes —
//! the known data entries from the old root into the new layout and writes a `.layout.json` marker so
//! the copy runs once. Executables and unknown installer files are deliberately skipped: after a B7
//! install the legacy path is `$INSTDIR`, and copying a `.exe` into the data root would be both
//! wasteful and a second executable the app might run by mistake.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The Tauri bundle identifier. This is also the mutable-root directory name and (on macOS) the
/// TCC identity the computer-use helper will rely on later.
pub const IDENTIFIER: &str = "dev.codedon.desktop";

/// The pre-B7 data directory name. Read only during migration.
pub const LEGACY_DIR_NAME: &str = "codedon";

/// The environment variable that overrides the mutable root (tests, the smoke, the reload logic).
pub const ROOT_ENV: &str = "CODEDON_APP_DATA_DIR";

/// The marker file that makes migration run once.
pub const LAYOUT_MARKER: &str = ".layout.json";

/// Why the mutable root could not be resolved.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PathsError {
    /// A relative or empty path was given.
    #[error("the codedon data root must be an absolute path, found {path:?}")]
    NotAbsolute {
        /// The offending path.
        path: String,
    },
    /// No platform base directory could be found.
    #[error("cannot determine the codedon data root: {reason}")]
    Unresolved {
        /// What was missing.
        reason: String,
    },
}

/// Every mutable path the shell uses, derived from one root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPaths {
    /// The mutable root (`app_local_data_dir()`).
    pub root: PathBuf,
    /// The engine's data directory (`--data-dir`).
    pub engine_data: PathBuf,
    /// The terminal daemon's `--data-dir`.
    pub terminald: PathBuf,
    /// Versioned staged executables.
    pub runtime: PathBuf,
    /// The stable MCP-server path directory.
    pub bin: PathBuf,
    /// Local crash records.
    pub crashes: PathBuf,
    /// Downloaded update artifacts and verification temp.
    pub update: PathBuf,
    /// Shell runtime state: lock, cohort, update state, crash socket.
    pub run: PathBuf,
    /// Shell logs.
    pub logs: PathBuf,
}

impl AppPaths {
    /// Derive the layout from a root.
    #[must_use]
    pub fn new(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        Self {
            engine_data: root.join("data"),
            terminald: root.join("terminald"),
            runtime: root.join("runtime"),
            bin: root.join("bin"),
            crashes: root.join("crashes"),
            update: root.join("update"),
            run: root.join("run"),
            logs: root.join("logs"),
            root,
        }
    }

    /// Resolve the root: explicit argument, then `CODEDON_APP_DATA_DIR`, then the platform default
    /// (`app_local_data_dir()`'s rule: `data_local_dir()/<identifier>`).
    pub fn resolve(explicit: Option<PathBuf>) -> Result<Self, PathsError> {
        Self::resolve_with(explicit, &|name| std::env::var_os(name))
    }

    /// The injectable form of [`AppPaths::resolve`] (tests never mutate the process environment).
    pub fn resolve_with(
        explicit: Option<PathBuf>,
        env_lookup: &dyn Fn(&str) -> Option<OsString>,
    ) -> Result<Self, PathsError> {
        let candidate = if let Some(path) = explicit {
            path
        } else if let Some(value) = env_lookup(ROOT_ENV) {
            PathBuf::from(value)
        } else {
            platform_default(env_lookup)?
        };
        if !candidate.is_absolute() {
            return Err(PathsError::NotAbsolute {
                path: candidate.to_string_lossy().into_owned(),
            });
        }
        Ok(Self::new(candidate))
    }

    /// Create the root and every subdirectory. Fails loudly: a half-created root is a failed launch,
    /// not a silently degraded one.
    pub fn ensure(&self) -> std::io::Result<()> {
        for directory in [
            &self.root,
            &self.engine_data,
            &self.terminald,
            &self.runtime,
            &self.bin,
            &self.crashes,
            &self.update,
            &self.run,
            &self.logs,
        ] {
            std::fs::create_dir_all(directory)?;
        }
        Ok(())
    }

    /// The `.layout.json` marker path.
    #[must_use]
    pub fn layout_marker(&self) -> PathBuf {
        self.root.join(LAYOUT_MARKER)
    }

    /// The legacy pre-B7 root, when it can be derived from the same platform base.
    #[must_use]
    pub fn legacy_root(&self) -> Option<PathBuf> {
        self.root
            .parent()
            .map(|parent| parent.join(LEGACY_DIR_NAME))
    }
}

#[cfg(target_os = "windows")]
fn platform_default(env_lookup: &dyn Fn(&str) -> Option<OsString>) -> Result<PathBuf, PathsError> {
    let base = env_lookup("LOCALAPPDATA").ok_or_else(|| PathsError::Unresolved {
        reason: "LOCALAPPDATA is not set".to_string(),
    })?;
    Ok(PathBuf::from(base).join(IDENTIFIER))
}

#[cfg(target_os = "macos")]
fn platform_default(env_lookup: &dyn Fn(&str) -> Option<OsString>) -> Result<PathBuf, PathsError> {
    let home = env_lookup("HOME").ok_or_else(|| PathsError::Unresolved {
        reason: "HOME is not set".to_string(),
    })?;
    Ok(PathBuf::from(home)
        .join("Library")
        .join("Application Support")
        .join(IDENTIFIER))
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn platform_default(env_lookup: &dyn Fn(&str) -> Option<OsString>) -> Result<PathBuf, PathsError> {
    if let Some(base) = env_lookup("XDG_DATA_HOME") {
        return Ok(PathBuf::from(base).join(IDENTIFIER));
    }
    let home = env_lookup("HOME").ok_or_else(|| PathsError::Unresolved {
        reason: "HOME is not set".to_string(),
    })?;
    Ok(PathBuf::from(home)
        .join(".local")
        .join("share")
        .join(IDENTIFIER))
}

/// The entries under the legacy root that are data (copied) and the ones that are install files
/// (never copied). Kept as data so the migration and its test read the same list.
const ENGINE_DATA_FILES: &[&str] = &[
    "codedon.db",
    "codedon.db-wal",
    "codedon.db-shm",
    "engine.json",
    "engine.token",
    "engine.lock",
    "engine.log",
    "settings.json",
    "keymap.json",
];

/// Data directories under the legacy root, copied recursively into the new layout.
const ENGINE_DATA_DIRS: &[&str] = &["sessions", "receipts", "drafts", "backups", "logs", "b5"];

/// What a migration did. The evidence document and doctor read this report; nothing here is
/// inferred.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MigrationReport {
    /// The legacy root that was read.
    pub from: Option<PathBuf>,
    /// True when the legacy root existed and was inspected.
    pub legacy_present: bool,
    /// True when a migration actually copied something (false when already migrated).
    pub migrated: bool,
    /// Files/directories copied, relative to the legacy root.
    pub copied: Vec<String>,
    /// Entries deliberately left behind (executables, unknown install files).
    pub skipped: Vec<String>,
    /// A non-fatal copy failure, recorded instead of losing the migration report.
    pub error: Option<String>,
}

/// Migrate the pre-B7 root into `paths` exactly once.
///
/// * runs only when the new root has no `.layout.json` marker;
/// * copies — never moves and never deletes — the known data files and directories;
/// * skips executables and unknown installer files (after B7 the legacy path is `$INSTDIR`);
/// * writes the marker last, so a crash mid-copy reruns the (idempotent, destination-exists-aware)
///   copy next launch instead of being recorded as complete.
#[must_use]
pub fn migrate_legacy(paths: &AppPaths, legacy: Option<&Path>) -> MigrationReport {
    let mut report = MigrationReport {
        from: legacy.map(Path::to_path_buf),
        ..MigrationReport::default()
    };
    let Some(legacy) = legacy else {
        return report;
    };
    report.legacy_present = legacy.is_dir();
    if !report.legacy_present || paths.layout_marker().is_file() {
        return report;
    }

    for name in ENGINE_DATA_FILES {
        let source = legacy.join(name);
        if !source.is_file() {
            continue;
        }
        let destination = paths.engine_data.join(name);
        if destination.exists() {
            continue;
        }
        match std::fs::copy(&source, &destination) {
            Ok(_) => report.copied.push(format!("data/{name}")),
            Err(error) => {
                report.error = Some(format!("copy {name}: {error}"));
                return report;
            }
        }
    }
    for name in ENGINE_DATA_DIRS {
        let source = legacy.join(name);
        if !source.is_dir() {
            continue;
        }
        let destination = paths.engine_data.join(name);
        if destination.exists() {
            continue;
        }
        match copy_directory(&source, &destination) {
            Ok(()) => report.copied.push(format!("data/{name}/")),
            Err(error) => {
                report.error = Some(format!("copy {name}/: {error}"));
                return report;
            }
        }
    }

    // The daemon and the staged runtime have their own top-level homes in the new layout.
    for (name, destination) in [("terminald", &paths.terminald), ("runtime", &paths.runtime)] {
        let source = legacy.join(name);
        // `ensure()` created these directories before the migration ran, so "exists" is not
        // "already migrated": copy into an empty destination, skip only a non-empty one.
        let destination_has_content = std::fs::read_dir(destination)
            .map(|mut entries| entries.next().is_some())
            .unwrap_or(false);
        if !source.is_dir() || destination_has_content {
            continue;
        }
        match copy_directory(&source, destination) {
            Ok(()) => report.copied.push(format!("{name}/")),
            Err(error) => {
                report.error = Some(format!("copy {name}/: {error}"));
                return report;
            }
        }
    }

    for entry in std::fs::read_dir(legacy).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let known = ENGINE_DATA_FILES.contains(&name.as_str())
            || ENGINE_DATA_DIRS.contains(&name.as_str())
            || name == "terminald"
            || name == "runtime";
        if !known {
            report.skipped.push(name);
        }
    }
    report.skipped.sort();

    let marker = serde_json::json!({
        "schema": "layout/1",
        "root": paths.root.to_string_lossy(),
        "migratedFrom": legacy.to_string_lossy(),
        "migratedAtMs": unix_ms(),
        "copied": report.copied,
        "skipped": report.skipped,
    });
    if let Err(error) = write_json_atomic(&paths.layout_marker(), &marker) {
        report.error = Some(format!("write the layout marker: {error}"));
        return report;
    }
    report.migrated = true;
    report
}

fn copy_directory(source: &Path, destination: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(destination)?;
    for entry in std::fs::read_dir(source)? {
        let entry = entry?;
        let path = entry.path();
        let target = destination.join(entry.file_name());
        if path.is_dir() {
            copy_directory(&path, &target)?;
        } else if path.is_file() && !target.exists() {
            std::fs::copy(&path, &target)?;
        }
    }
    Ok(())
}

/// Write JSON through a temp file + rename so a crash never leaves a half marker.
fn write_json_atomic(path: &Path, value: &serde_json::Value) -> std::io::Result<()> {
    let bytes = serde_json::to_vec_pretty(value)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    let temporary = path.with_extension("json.tmp");
    std::fs::write(&temporary, bytes)?;
    std::fs::rename(&temporary, path)
}

fn unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::ffi::OsString;

    use super::{AppPaths, IDENTIFIER, LAYOUT_MARKER, LEGACY_DIR_NAME, PathsError, migrate_legacy};

    type Lookup = Box<dyn Fn(&str) -> Option<OsString>>;

    fn env(pairs: &[(&str, &str)]) -> Lookup {
        let map: BTreeMap<String, String> = pairs
            .iter()
            .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
            .collect();
        Box::new(move |name| map.get(name).map(|value| OsString::from(value.clone())))
    }

    fn absolute(name: &str) -> std::path::PathBuf {
        if cfg!(windows) {
            std::path::PathBuf::from(format!(r"C:\{name}"))
        } else {
            std::path::PathBuf::from(format!("/{name}"))
        }
    }

    #[test]
    fn the_layout_is_root_relative_and_complete() {
        let paths = AppPaths::new(absolute("app-root"));
        assert_eq!(paths.engine_data, paths.root.join("data"));
        assert_eq!(paths.terminald, paths.root.join("terminald"));
        assert_eq!(paths.runtime, paths.root.join("runtime"));
        assert_eq!(paths.bin, paths.root.join("bin"));
        assert_eq!(paths.crashes, paths.root.join("crashes"));
        assert_eq!(paths.update, paths.root.join("update"));
        assert_eq!(paths.run, paths.root.join("run"));
    }

    #[test]
    fn the_explicit_root_wins_over_the_environment_and_the_platform_default() {
        let lookup = env(&[("CODEDON_APP_DATA_DIR", r"C:\from\env")]);
        let resolved =
            AppPaths::resolve_with(Some(absolute("explicit")), &lookup).expect("resolve");
        assert_eq!(resolved.root, absolute("explicit"));
    }

    #[test]
    fn the_environment_wins_over_the_platform_default() {
        let lookup = env(&[
            (
                "CODEDON_APP_DATA_DIR",
                if cfg!(windows) {
                    r"C:\from\env"
                } else {
                    "/from/env"
                },
            ),
            (
                "LOCALAPPDATA",
                if cfg!(windows) {
                    r"C:\from\platform"
                } else {
                    "/from/platform"
                },
            ),
            ("HOME", "/home/dev"),
        ]);
        let resolved = AppPaths::resolve_with(None, &lookup).expect("resolve");
        assert_eq!(resolved.root, absolute("from/env"));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn the_windows_default_is_localappdata_identifier() {
        let lookup = env(&[("LOCALAPPDATA", r"C:\Users\dev\AppData\Local")]);
        let resolved = AppPaths::resolve_with(None, &lookup).expect("resolve");
        assert_eq!(
            resolved.root,
            std::path::PathBuf::from(r"C:\Users\dev\AppData\Local").join(IDENTIFIER)
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_macos_default_is_application_support_identifier() {
        let lookup = env(&[("HOME", "/Users/dev")]);
        let resolved = AppPaths::resolve_with(None, &lookup).expect("resolve");
        assert_eq!(
            resolved.root,
            std::path::PathBuf::from("/Users/dev/Library/Application Support").join(IDENTIFIER)
        );
    }

    #[test]
    fn a_relative_root_is_refused() {
        let lookup = env(&[("CODEDON_APP_DATA_DIR", "relative/root")]);
        let error = AppPaths::resolve_with(None, &lookup).expect_err("relative refused");
        assert!(matches!(error, PathsError::NotAbsolute { .. }));
    }

    #[test]
    fn a_missing_platform_base_is_a_named_failure() {
        let error = AppPaths::resolve_with(None, &env(&[])).expect_err("no base");
        assert!(matches!(error, PathsError::Unresolved { .. }));
    }

    #[test]
    fn ensure_creates_every_directory() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = AppPaths::new(temp.path().join("root"));
        paths.ensure().expect("ensure");
        for directory in [
            &paths.engine_data,
            &paths.terminald,
            &paths.runtime,
            &paths.bin,
            &paths.crashes,
            &paths.update,
            &paths.run,
            &paths.logs,
        ] {
            assert!(directory.is_dir(), "{} is missing", directory.display());
        }
    }

    #[test]
    fn migration_copies_data_and_skips_executables_then_runs_once() {
        let temp = tempfile::tempdir().expect("tempdir");
        let roots = temp.path();
        let legacy = roots.join(LEGACY_DIR_NAME);
        let new_root = roots.join(IDENTIFIER);
        std::fs::create_dir_all(legacy.join("terminald")).expect("legacy dirs");
        std::fs::create_dir_all(legacy.join("sessions")).expect("legacy sessions");
        std::fs::write(legacy.join("codedon.db"), b"db-bytes").expect("db");
        std::fs::write(legacy.join("engine.json"), b"{}").expect("record");
        std::fs::write(legacy.join("terminald").join("terminald.token"), b"token").expect("token");
        std::fs::write(legacy.join("sessions").join("s1.json"), b"{}").expect("session");
        std::fs::write(legacy.join("codedond.exe"), b"MZ install copy").expect("exe");
        std::fs::write(legacy.join("uninstall.exe"), b"MZ uninstall").expect("uninstall");

        let paths = AppPaths::new(&new_root);
        paths.ensure().expect("ensure");
        let report = migrate_legacy(&paths, Some(&legacy));
        assert!(report.migrated, "{report:?}");
        assert_eq!(
            std::fs::read(paths.engine_data.join("codedon.db")).expect("db copied"),
            b"db-bytes"
        );
        assert!(
            paths.engine_data.join("sessions/s1.json").is_file(),
            "sessions copied"
        );
        assert!(
            paths.terminald.join("terminald.token").is_file(),
            "terminald copied"
        );
        assert!(
            !paths.engine_data.join("codedond.exe").exists(),
            "an installer executable must never be copied into the data root"
        );
        assert!(!paths.engine_data.join("uninstall.exe").exists());
        assert!(paths.layout_marker().is_file());
        let skipped = std::fs::read_to_string(paths.layout_marker()).expect("marker");
        assert!(skipped.contains("codedond.exe"), "{skipped}");
        // The legacy data is never deleted.
        assert!(legacy.join("codedon.db").is_file());

        // A second run is a no-op (the marker short-circuits it) and never overwrites.
        std::fs::write(paths.engine_data.join("codedon.db"), b"newer-bytes").expect("change");
        let second = migrate_legacy(&paths, Some(&legacy));
        assert!(!second.migrated);
        assert_eq!(
            std::fs::read(paths.engine_data.join("codedon.db")).expect("db"),
            b"newer-bytes"
        );
        assert_eq!(
            second.from.as_deref(),
            Some(legacy.as_path()),
            "the report still names the legacy root it looked at"
        );
    }

    #[test]
    fn migration_without_a_legacy_root_is_a_noop() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = AppPaths::new(temp.path().join("root"));
        paths.ensure().expect("ensure");
        let report = migrate_legacy(&paths, Some(&temp.path().join("absent")));
        assert!(!report.migrated);
        assert!(!report.legacy_present);
        assert!(report.from.is_some());
        assert!(!paths.layout_marker().exists());
    }

    #[test]
    fn the_marker_name_is_stable() {
        assert_eq!(LAYOUT_MARKER, ".layout.json");
        assert_eq!(IDENTIFIER, "dev.codedon.desktop");
    }
}
