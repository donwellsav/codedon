//! Server detection: PATH, then the known install directories, then the Windows npm `.cmd` shim.
//!
//! Detection is a per-OS problem, not a `which` call (research E89):
//!
//! - **Windows** resolves through `PATHEXT` (`.EXE`, `.CMD`, `.BAT`) and the tools people install
//!   through npm/rustup/scoop live outside a GUI process's PATH — so `%APPDATA%\npm`,
//!   `%USERPROFILE%\.cargo\bin` and `%USERPROFILE%\scoop\shims` are probed explicitly.
//! - **macOS** is worse: a Finder-launched app inherits launchd's minimal
//!   `/usr/bin:/bin:/usr/sbin:/sbin`, so `/opt/homebrew/bin`, `/usr/local/bin`, `~/.cargo/bin` and
//!   `~/.local/bin` are probed even when `PATH` says otherwise.
//! - **npm `.cmd` shims** cannot be executed argv-only: running one means `cmd.exe /C`, which
//!   reintroduces shell parsing in a product that bans it. The shim is therefore *read* and
//!   resolved to `node <script.mjs>` when the package layout allows it, and reported
//!   `cmd_shim_unresolved` otherwise — an honest "install the native binary" answer.
//!
//! Probes are `--version`-shaped and run with a **3 s timeout**; the result is cached for **60 s**
//! (architecture's measured policy). A probe failure is `Unavailable { reason }`, never "not
//! installed" — the two produce different UI copy and different user actions.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::registry::{LspConfig, ServerDescriptor};

/// The probe timeout (research §4.4: 3 s).
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(3);
/// The detection cache TTL (research §4.4: 60 s).
pub const DETECTION_TTL: Duration = Duration::from_secs(60);

/// How a server was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetectionSource {
    /// A user setting named the executable.
    Explicit,
    /// `PATH` (or `PATHEXT` on Windows).
    Path,
    /// One of the known install directories.
    KnownDirectory,
    /// An npm `.cmd` shim resolved to `node <script>`.
    NpmShim,
}

impl DetectionSource {
    /// The wire string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Explicit => "explicit",
            Self::Path => "path",
            Self::KnownDirectory => "known_directory",
            Self::NpmShim => "npm_shim",
        }
    }
}

/// The detection result for one server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Detection {
    /// Found: the argv to spawn and the probed version line.
    Available {
        /// The executable and its arguments (already including the registry args).
        argv: Vec<String>,
        /// The first line of `--version`, when the probe succeeded.
        version: Option<String>,
        /// How it was found.
        source: DetectionSource,
    },
    /// Not usable, with the honest reason (`not_installed`, `probe_failed`, `cmd_shim_unresolved`).
    Unavailable {
        /// A stable reason code.
        reason: String,
    },
}

impl Detection {
    /// True when the server can be spawned.
    #[must_use]
    pub const fn is_available(&self) -> bool {
        matches!(self, Self::Available { .. })
    }

    /// The argv, when available.
    #[must_use]
    pub fn argv(&self) -> Option<&[String]> {
        match self {
            Self::Available { argv, .. } => Some(argv),
            Self::Unavailable { .. } => None,
        }
    }
}

#[derive(Debug, Clone)]
struct Cached {
    at: Instant,
    detection: Detection,
}

/// The detector: an injectable environment so tests can prove PATH/PATHEXT logic without touching
/// the process environment (which is global and racy).
#[derive(Debug)]
pub struct Detector {
    config: LspConfig,
    /// The directories probed after PATH (OS-dependent; injectable).
    known_directories: Vec<PathBuf>,
    /// The PATH value to search (injectable; `std::env` when `None`).
    path_value: Option<std::ffi::OsString>,
    /// `PATHEXT` to append on Windows (injectable; empty on other OSes).
    pathext: Vec<String>,
    cache: Mutex<HashMap<String, Cached>>,
    probes: AtomicU64,
}

impl Detector {
    /// Build a detector from the real process environment and a configuration.
    #[must_use]
    pub fn new(config: LspConfig) -> Self {
        Self::with_environment(config, known_directories(), None, default_pathext())
    }

    /// Build a detector with an injected environment (tests, and a GUI launch that has no PATH).
    #[must_use]
    pub fn with_environment(
        config: LspConfig,
        known_directories: Vec<PathBuf>,
        path_value: Option<std::ffi::OsString>,
        pathext: Vec<String>,
    ) -> Self {
        Self {
            config,
            known_directories,
            path_value,
            pathext,
            cache: Mutex::new(HashMap::new()),
            probes: AtomicU64::new(0),
        }
    }

    /// How many probe commands have run (the cache test asserts the second detection is a no-op).
    #[must_use]
    pub fn probe_count(&self) -> u64 {
        self.probes.load(Ordering::Relaxed)
    }

    /// Detect one registry server, using the 60 s cache.
    ///
    /// The cache is keyed by server id; a broken install that the user fixes within the TTL is
    /// re-probed on the next call after 60 s (or the user restarts the server, which clears it).
    pub fn detect(&self, id: &str) -> Detection {
        {
            let cache = self
                .cache
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(entry) = cache.get(id)
                && entry.at.elapsed() < DETECTION_TTL
            {
                return entry.detection.clone();
            }
        }
        let detection = self.detect_uncached(id);
        let mut cache = self
            .cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        cache.insert(
            id.to_string(),
            Cached {
                at: Instant::now(),
                detection: detection.clone(),
            },
        );
        detection
    }

    /// Clear the cache (restart / re-detect).
    pub fn invalidate(&self) {
        self.cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
    }

    fn detect_uncached(&self, id: &str) -> Detection {
        let Some(descriptor) = crate::registry::descriptor(id) else {
            return Detection::Unavailable {
                reason: "unknown_server".to_string(),
            };
        };
        let override_args: Vec<String> = self
            .config
            .override_for(id)
            .map(|override_| override_.args.clone())
            .unwrap_or_default();
        // The **spawn** argv is the registry's server command plus any user args; the **probe** argv
        // is the descriptor's `version_argv` behind the same executable prefix. The two were the
        // same value in the first implementation, which meant detection ran the server itself
        // (`rust-analyzer`, `typescript-language-server --stdio`) with stdin closed and waited for
        // it to exit: a real server waits for a client forever, so every real install timed out
        // after 3 s and was reported `probe_timeout` (the fake server exits on stdin EOF, which is
        // why the fake matrix never caught it). Found by the real-server run (docs/gaps-real-lsp.md).
        let spawn_argv = |prefix: &[String]| -> Vec<String> {
            spawn_argv_for(descriptor, prefix, &override_args)
        };
        let probe_argv = |prefix: &[String]| -> Vec<String> { probe_argv_for(descriptor, prefix) };
        if let Some(override_) = self.config.override_for(id)
            && let Some(path) = &override_.path
        {
            let prefix = vec![path.to_string_lossy().to_string()];
            return self.probe(
                descriptor,
                spawn_argv(&prefix),
                probe_argv(&prefix),
                DetectionSource::Explicit,
            );
        }
        if let Some(found) = self.search_path(descriptor.argv[0]) {
            match self.resolve_executable(&found) {
                Ok(argv_prefix) => {
                    let source = if argv_prefix.len() > 1 {
                        DetectionSource::NpmShim
                    } else {
                        DetectionSource::Path
                    };
                    return self.probe(
                        descriptor,
                        spawn_argv(&argv_prefix),
                        probe_argv(&argv_prefix),
                        source,
                    );
                }
                Err(reason) => return Detection::Unavailable { reason },
            }
        }
        for directory in &self.known_directories {
            if let Some(found) = find_in_directory(directory, descriptor.argv[0], &self.pathext) {
                match self.resolve_executable(&found) {
                    Ok(argv_prefix) => {
                        return self.probe(
                            descriptor,
                            spawn_argv(&argv_prefix),
                            probe_argv(&argv_prefix),
                            DetectionSource::KnownDirectory,
                        );
                    }
                    Err(reason) => return Detection::Unavailable { reason },
                }
            }
        }
        Detection::Unavailable {
            reason: "not_installed".to_string(),
        }
    }

    /// Search PATH (the injected value, or the process's).
    fn search_path(&self, program: &str) -> Option<PathBuf> {
        let path_value = match &self.path_value {
            Some(value) => value.clone(),
            None => std::env::var_os("PATH")?,
        };
        for directory in std::env::split_paths(&path_value) {
            if let Some(found) = find_in_directory(&directory, program, &self.pathext) {
                return Some(found);
            }
        }
        None
    }

    /// Turn a found path into the argv prefix to spawn: the executable itself, or
    /// `node <script>` for an npm `.cmd` shim. `Err` is a stable reason code.
    fn resolve_executable(&self, path: &Path) -> Result<Vec<String>, String> {
        let extension = path
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if extension != "cmd" && extension != "bat" {
            return Ok(vec![path.to_string_lossy().to_string()]);
        }
        let script = read_cmd_shim_script(path).ok_or_else(|| "cmd_shim_unresolved".to_string())?;
        let node = self
            .search_path("node")
            .ok_or_else(|| "cmd_shim_unresolved".to_string())?;
        Ok(vec![
            node.to_string_lossy().to_string(),
            script.to_string_lossy().to_string(),
        ])
    }

    /// Run the `--version` probe with a 3 s timeout and build the detection.
    ///
    /// `spawn_argv` is what the pool will actually run; `probe_argv` is the descriptor's
    /// `version_argv` behind the same executable prefix. The probe must never be the server
    /// invocation: a real language server waits for a client on stdin and only exits on `exit`, so
    /// probing it means waiting for the 3 s timeout and reporting every installed server as broken.
    fn probe(
        &self,
        descriptor: &ServerDescriptor,
        spawn_argv: Vec<String>,
        probe_argv: Vec<String>,
        source: DetectionSource,
    ) -> Detection {
        self.probes.fetch_add(1, Ordering::Relaxed);
        let Some(program) = probe_argv.first() else {
            return Detection::Unavailable {
                reason: "not_installed".to_string(),
            };
        };
        let mut command = Command::new(program);
        codedon_core::process::hide_console(&mut command);
        command
            .args(probe_argv.iter().skip(1))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(override_) = self.config.override_for(descriptor.id) {
            for (key, value) in &override_.env {
                command.env(key, value);
            }
        }
        match run_with_timeout(&mut command, PROBE_TIMEOUT) {
            ProbeRun::Finished {
                success: true,
                stdout,
                stderr,
            } => {
                let version = stdout
                    .lines()
                    .chain(stderr.lines())
                    .find(|line| !line.trim().is_empty())
                    .map(|line| line.trim().to_string());
                Detection::Available {
                    argv: spawn_argv,
                    version,
                    source,
                }
            }
            ProbeRun::Finished { success: false, .. } => Detection::Unavailable {
                reason: "probe_failed".to_string(),
            },
            ProbeRun::SpawnFailed => Detection::Unavailable {
                reason: "probe_spawn_failed".to_string(),
            },
            ProbeRun::TimedOut => Detection::Unavailable {
                reason: "probe_timeout".to_string(),
            },
        }
    }
}

/// The outcome of one `--version` probe child.
enum ProbeRun {
    /// The child finished; `success` is its exit status, with the captured stdio.
    Finished {
        /// Whether the child exited zero.
        success: bool,
        /// Captured stdout.
        stdout: String,
        /// Captured stderr.
        stderr: String,
    },
    /// The executable could not be spawned (a shell script with no interpreter, a bad path, …).
    SpawnFailed,
    /// The child did not exit within the probe timeout (it may not be a version command).
    TimedOut,
}

/// The argv the pool spawns for a found executable prefix (the registry's server command plus the
/// user's extra args).
fn spawn_argv_for(
    descriptor: &ServerDescriptor,
    prefix: &[String],
    override_args: &[String],
) -> Vec<String> {
    let mut argv = prefix.to_vec();
    argv.extend(descriptor.argv.iter().skip(1).map(|arg| (*arg).to_string()));
    argv.extend(override_args.iter().cloned());
    argv
}

/// The argv the **version probe** runs: the descriptor's `version_argv` behind the found prefix.
///
/// Kept separate from [`spawn_argv_for`] on purpose (see `probe`): a real language server started
/// with its server args waits for a client and never exits, so reusing the spawn argv made the
/// 3 s probe time out for every real install.
fn probe_argv_for(descriptor: &ServerDescriptor, prefix: &[String]) -> Vec<String> {
    let mut argv = prefix.to_vec();
    argv.extend(
        descriptor
            .version_argv
            .iter()
            .skip(1)
            .map(|arg| (*arg).to_string()),
    );
    argv
}

/// `(success, stdout, stderr)` of a finished child, or the failure class.
fn run_with_timeout(command: &mut Command, timeout: Duration) -> ProbeRun {
    let Ok(mut child) = command.spawn() else {
        return ProbeRun::SpawnFailed;
    };
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let mut stdout = String::new();
                let mut stderr = String::new();
                if let Some(mut pipe) = child.stdout.take() {
                    use std::io::Read as _;
                    let _ = pipe.read_to_string(&mut stdout);
                }
                if let Some(mut pipe) = child.stderr.take() {
                    use std::io::Read as _;
                    let _ = pipe.read_to_string(&mut stderr);
                }
                return ProbeRun::Finished {
                    success: status.success(),
                    stdout,
                    stderr,
                };
            }
            Ok(None) => {
                if started.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    return ProbeRun::TimedOut;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => {
                let _ = child.kill();
                return ProbeRun::SpawnFailed;
            }
        }
    }
}

/// Find `program` in one directory, honouring `PATHEXT` and the platform executable suffix.
///
/// Windows npm prefixes contain **both** an extensionless POSIX shell script (`.bin/<tool>`) and the
/// `.cmd` shim. The extensionless file must not win: it is not a Windows executable, so spawning it
/// fails and the server is reported undetectable. PATHEXT candidates are therefore searched first on
/// Windows (the same order `where` uses); on Unix `pathext` is empty and the direct name is the only
/// candidate, exactly as before.
#[must_use]
pub fn find_in_directory(directory: &Path, program: &str, pathext: &[String]) -> Option<PathBuf> {
    for extension in pathext {
        let candidate = directory.join(format!("{program}{extension}"));
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    let direct = directory.join(program);
    if direct.is_file() {
        return Some(direct);
    }
    None
}

/// The PATHEXT extensions to try (Windows). On other platforms an empty list is right: a Unix
/// program is either the exact name or has no extension convention.
#[must_use]
pub fn default_pathext() -> Vec<String> {
    if cfg!(windows) {
        if let Some(pathext) = std::env::var_os("PATHEXT") {
            let text = pathext.to_string_lossy();
            let list: Vec<String> = text
                .split(';')
                .filter(|entry| !entry.is_empty())
                .map(|entry| entry.to_ascii_lowercase())
                .collect();
            if !list.is_empty() {
                return list;
            }
        }
        vec![".exe".to_string(), ".cmd".to_string(), ".bat".to_string()]
    } else {
        Vec::new()
    }
}

/// The directories a GUI-launched process must probe beyond `PATH`.
#[must_use]
pub fn known_directories() -> Vec<PathBuf> {
    let mut directories = Vec::new();
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from);
    if cfg!(windows) {
        for variable in ["APPDATA", "LOCALAPPDATA"] {
            if let Some(base) = std::env::var_os(variable) {
                let base = PathBuf::from(base);
                if variable == "APPDATA" {
                    directories.push(base.join("npm"));
                } else {
                    directories.push(base.join("Programs"));
                }
            }
        }
        if let Some(home) = &home {
            directories.push(home.join(".cargo").join("bin"));
            directories.push(home.join("scoop").join("shims"));
        }
    } else {
        if let Some(home) = &home {
            directories.push(home.join(".cargo").join("bin"));
            directories.push(home.join(".local").join("bin"));
        }
        directories.push(PathBuf::from("/opt/homebrew/bin"));
        directories.push(PathBuf::from("/usr/local/bin"));
        directories.push(PathBuf::from("/opt/local/bin"));
    }
    directories
}

/// Read an npm `.cmd` shim and resolve the Node script it would run, if the layout is the standard
/// one (`node_modules\<pkg>\<cli>.mjs` next to the shim's directory).
///
/// Why reading is right: executing a `.cmd` requires `cmd.exe /C`, i.e. shell parsing, which the
/// product bans (argv-only). The npm shim is a text file whose last line is
/// `"%_prog%"  "%dp0%\node_modules\…\cli.mjs" %*`; the script path can be recovered deterministically.
#[must_use]
pub fn read_cmd_shim_script(shim: &Path) -> Option<PathBuf> {
    let contents = std::fs::read_to_string(shim).ok()?;
    let directory = shim.parent()?;
    for raw_line in contents.lines() {
        let line = raw_line.trim();
        // Standard npm shims contain `%~dp0\node_modules\...` (or `%dp0%`); some contain a quoted
        // absolute path. Find a token ending in .mjs/.js/.cjs and resolve it against the shim dir.
        for token in line.split(['"', ' ', '\t']) {
            let token = token.trim();
            let without_vars = token.replace("%~dp0\\", "").replace("%dp0%\\", "");
            let without_vars = without_vars.replace("%~dp0/", "").replace("%dp0%/", "");
            let is_script = [".mjs", ".cjs", ".js"]
                .iter()
                .any(|extension| without_vars.to_ascii_lowercase().ends_with(extension));
            if !is_script {
                continue;
            }
            let candidate = if Path::new(&without_vars).is_absolute() && !token.starts_with('%') {
                PathBuf::from(&without_vars)
            } else {
                directory.join(without_vars.replace('/', std::path::MAIN_SEPARATOR_STR))
            };
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// The install hint for a server (`None` when the id is unknown).
#[must_use]
pub fn install_hint(id: &str) -> Option<&'static str> {
    crate::registry::descriptor(id).map(|server| server.install_hint)
}

/// The current time in Unix milliseconds (used by the pool's LRU/idle bookkeeping).
#[must_use]
pub fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| i64::try_from(duration.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exe_name(program: &str) -> String {
        if cfg!(windows) {
            format!("{program}.exe")
        } else {
            program.to_string()
        }
    }

    #[test]
    fn finds_a_binary_in_path_and_known_directories() {
        let temp = tempfile::TempDir::new().expect("temp");
        let bin = temp.path().join("bin");
        std::fs::create_dir_all(&bin).expect("bin");
        let fake = bin.join(exe_name("rust-analyzer"));
        std::fs::write(&fake, b"fake").expect("write");
        let config = LspConfig::default();

        let path = std::env::join_paths([bin.clone()]).expect("path");
        let detector =
            Detector::with_environment(config.clone(), Vec::new(), Some(path), default_pathext());
        let detection = detector.detect("rust-analyzer");
        // The probe fails (the file is not executable/a real program), so the *reason* is
        // probe_failed rather than not_installed: detection found it.
        assert!(
            matches!(detection, Detection::Unavailable { ref reason } if reason != "not_installed")
                || detection.is_available(),
            "{detection:?}"
        );

        // A known directory is searched when PATH misses.
        let detector = Detector::with_environment(
            config,
            vec![bin.clone()],
            Some(std::ffi::OsString::new()),
            default_pathext(),
        );
        let detection = detector.detect("rust-analyzer");
        assert!(
            !matches!(
                detection,
                Detection::Unavailable {
                    ref reason
                } if reason == "not_installed"
            ),
            "{detection:?}"
        );
        let _ = fake;
    }

    #[test]
    fn the_version_probe_is_not_the_server_command() {
        // The regression the real-server run found: the probe used to run the server command, which
        // a real language server answers by waiting for a client until the 3 s probe timeout.
        let ra = crate::registry::descriptor("rust-analyzer").expect("registry");
        let prefix = vec!["C:\\tools\\rust-analyzer.exe".to_string()];
        assert_eq!(
            probe_argv_for(ra, &prefix),
            vec![prefix[0].clone(), "--version".to_string()]
        );
        assert_eq!(spawn_argv_for(ra, &prefix, &[]), prefix);

        // An npm shim prefix is `node <cli.mjs>`; the version flag goes after the script, and the
        // user's extra args stay on the spawn command only.
        let ts = crate::registry::descriptor("typescript-language-server").expect("registry");
        let prefix = vec!["node".to_string(), "/x/cli.mjs".to_string()];
        assert_eq!(
            probe_argv_for(ts, &prefix),
            vec!["node", "/x/cli.mjs", "--version"]
        );
        assert_eq!(
            spawn_argv_for(ts, &prefix, &["--log-level".to_string(), "4".to_string()]),
            vec!["node", "/x/cli.mjs", "--stdio", "--log-level", "4"]
        );
    }

    #[test]
    fn an_unknown_server_and_a_missing_binary_are_typed() {
        let detector = Detector::with_environment(
            LspConfig::default(),
            Vec::new(),
            Some(std::ffi::OsString::new()),
            Vec::new(),
        );
        assert_eq!(
            detector.detect("nope"),
            Detection::Unavailable {
                reason: "unknown_server".into()
            }
        );
        assert_eq!(
            detector.detect("rust-analyzer"),
            Detection::Unavailable {
                reason: "not_installed".into()
            }
        );
    }

    #[test]
    fn the_detection_cache_is_a_60_second_no_op() {
        let detector = Detector::with_environment(
            LspConfig::default(),
            Vec::new(),
            Some(std::ffi::OsString::new()),
            Vec::new(),
        );
        let first = detector.detect("rust-analyzer");
        let probes = detector.probe_count();
        let second = detector.detect("rust-analyzer");
        assert_eq!(first, second);
        assert_eq!(
            detector.probe_count(),
            probes,
            "the second detection is cached"
        );
        detector.invalidate();
        let third = detector.detect("rust-analyzer");
        assert_eq!(third, first);
    }

    #[test]
    fn pathext_is_honoured_case_insensitively() {
        let temp = tempfile::TempDir::new().expect("temp");
        let directory = temp.path();
        let file = directory.join("tool.CMD");
        std::fs::write(&file, b"@echo off\n").expect("write");
        let found = find_in_directory(directory, "tool", &[".cmd".to_string()]);
        assert_eq!(
            found.map(|path| path.to_string_lossy().to_ascii_lowercase()),
            Some(file.to_string_lossy().to_ascii_lowercase())
        );
        assert_eq!(
            find_in_directory(directory, "tool", &[".exe".to_string()]),
            None
        );
    }

    #[test]
    fn an_npm_cmd_shim_resolves_to_its_node_script() {
        let temp = tempfile::TempDir::new().expect("temp");
        let root = temp.path();
        let scripts = root
            .join("node_modules")
            .join("typescript-language-server")
            .join("lib");
        std::fs::create_dir_all(&scripts).expect("scripts");
        let script = scripts.join("cli.mjs");
        std::fs::write(&script, b"// cli\n").expect("script");
        let shim = root.join("typescript-language-server.cmd");
        std::fs::write(
            &shim,
            b"@ECHO off\r\nSETLOCAL\r\n\"%~dp0\\node_modules\\typescript-language-server\\lib\\cli.mjs\" %*\r\n",
        )
        .expect("shim");
        assert_eq!(read_cmd_shim_script(&shim), Some(script));
    }
}
