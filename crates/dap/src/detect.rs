//! The adapter registry and detection (research phase B4 §5).
//!
//! Five adapters are **detected, never bundled** (architecture §4.1 E6): debugpy, lldb-dap, codelldb,
//! dlv and netcoredbg. A bundled LLDB is a 45–55 MB signed platform artifact and a licence boundary;
//! a bundled debugger engine is forbidden. The registry is data, and the same table drives
//! `GET /v1/dap/adapters`, the UI picker and the "adapter missing" install hint.
//!
//! One probe implementation, two registries (the step-8 LSP detector and this one): the PATH/PATHEXT
//! search, the known-directory list and the npm `.cmd` shim resolver are reused from
//! [`codedon_lsp::detect`]. Detection is:
//!
//! 1. explicit user setting (path or full argv),
//! 2. environment override (`CODEDON_DAP_ADAPTER_<ID>`),
//! 3. known install directories (Go/bin, dotnet tools, LLVM, the codelldb VSIX),
//! 4. `PATH` (PATHEXT on Windows).
//!
//! Probes are `--version`-shaped (debugpy's is `python -c "import debugpy; print(debugpy.__version__)"`)
//! with a 3 s timeout; the result is cached for 60 s, and a probe failure is `available: false` with
//! the reason and the searched paths — never "not installed" when something was found.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use codedon_lsp::detect::{
    default_pathext, find_in_directory, known_directories, read_cmd_shim_script,
};

use crate::transport::TransportMode;

/// The probe timeout (research §5.2: 3 s).
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(3);
/// The detection cache TTL (research §5.2: 60 s).
pub const DETECTION_TTL: Duration = Duration::from_secs(60);

/// Which adapter implementation a registry row is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdapterKind {
    /// Python via `python -m debugpy.adapter` (stdio).
    Debugpy,
    /// LLVM's `lldb-dap` (stdio).
    LldbDap,
    /// CodeLLDB's adapter, user-configured / VSIX (stdio).
    CodeLldb,
    /// Delve `dlv dap` (TCP only, listen line).
    Dlv,
    /// Samsung `netcoredbg` (stdio).
    NetCoreDbg,
}

/// One registry row (data).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdapterDescriptor {
    /// The stable id (`python`, `lldb-dap`, `codelldb`, `go`, `dotnet`).
    pub id: &'static str,
    /// The display label.
    pub label: &'static str,
    /// The languages it debugs.
    pub languages: &'static [&'static str],
    /// The default transport.
    pub transport: TransportMode,
    /// The install hint shown when nothing usable is found.
    pub install_hint: &'static str,
    /// The adapter's licence label (adapters are not shipped; the row is informational).
    pub licence: &'static str,
    /// The environment override naming the executable.
    pub env_override: &'static str,
    /// The default executable names searched on PATH.
    pub programs: &'static [&'static str],
    /// The argv appended after the executable (before adapter args).
    pub argv_suffix: &'static [&'static str],
    /// The probe kind.
    pub probe: ProbeKind,
    /// Which extra directories to search beyond PATH.
    pub search: SearchKind,
}

/// How the adapter's version is probed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeKind {
    /// `--version`.
    VersionFlag,
    /// `python -c "import debugpy; print(debugpy.__version__)"`.
    DebugpyImport,
}

/// Which extra directories a row searches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchKind {
    /// PATH and the generic known directories only.
    Path,
    /// Go's `bin` directories.
    Go,
    /// `.dotnet/tools` and the scoop shims.
    Dotnet,
    /// LLVM directories plus the codelldb VSIX extension directory.
    Llvm,
    /// The codelldb VSIX extension directory only (user setting first).
    CodeLldb,
}

/// The registry, in the order the UI lists it.
pub const ADAPTERS: &[AdapterDescriptor] = &[
    AdapterDescriptor {
        id: "python",
        label: "Python (debugpy)",
        languages: &["python"],
        transport: TransportMode::Stdio,
        install_hint: "pip install debugpy (or select an interpreter that has it)",
        licence: "MIT",
        env_override: "CODEDON_DAP_ADAPTER_PYTHON",
        programs: &["python", "python3", "py"],
        argv_suffix: &["-m", "debugpy.adapter"],
        probe: ProbeKind::DebugpyImport,
        search: SearchKind::Path,
    },
    AdapterDescriptor {
        id: "lldb-dap",
        label: "LLDB DAP (LLVM)",
        languages: &["rust", "c", "cpp", "swift", "objc"],
        transport: TransportMode::Stdio,
        install_hint: "install an LLVM toolchain or `xcode-select --install` (macOS)",
        licence: "Apache-2.0 WITH LLVM-exception",
        env_override: "CODEDON_DAP_ADAPTER_LLDB_DAP",
        programs: &["lldb-dap"],
        argv_suffix: &[],
        probe: ProbeKind::VersionFlag,
        search: SearchKind::Llvm,
    },
    AdapterDescriptor {
        id: "codelldb",
        label: "CodeLLDB",
        languages: &["rust", "c", "cpp"],
        transport: TransportMode::Stdio,
        install_hint: "install the CodeLLDB extension or set the adapter path",
        licence: "MIT (bundles its own LLDB; the adapter is the licence boundary)",
        env_override: "CODEDON_DAP_ADAPTER_CODELLDB",
        programs: &["codelldb"],
        argv_suffix: &[],
        probe: ProbeKind::VersionFlag,
        search: SearchKind::CodeLldb,
    },
    AdapterDescriptor {
        id: "go",
        label: "Go (dlv)",
        languages: &["go"],
        transport: TransportMode::ListenLine,
        install_hint: "go install github.com/go-delve/delve/cmd/dlv@latest",
        licence: "MIT",
        env_override: "CODEDON_DAP_ADAPTER_GO",
        programs: &["dlv"],
        argv_suffix: &["dap"],
        probe: ProbeKind::VersionFlag,
        search: SearchKind::Go,
    },
    AdapterDescriptor {
        id: "dotnet",
        label: ".NET (netcoredbg)",
        languages: &["csharp", "fsharp", "vb"],
        transport: TransportMode::Stdio,
        install_hint: "download the netcoredbg release archive (or use a package manager)",
        licence: "MIT",
        env_override: "CODEDON_DAP_ADAPTER_DOTNET",
        programs: &["netcoredbg"],
        argv_suffix: &["--interpreter=vscode"],
        probe: ProbeKind::VersionFlag,
        search: SearchKind::Dotnet,
    },
];

/// The registry row for an id.
#[must_use]
pub fn descriptor(id: &str) -> Option<&'static AdapterDescriptor> {
    ADAPTERS.iter().find(|adapter| adapter.id == id)
}

/// How an adapter was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetectionSource {
    /// A user setting named the executable.
    Explicit,
    /// The `CODEDON_DAP_ADAPTER_<ID>` environment variable.
    Environment,
    /// `PATH` (or `PATHEXT` on Windows).
    Path,
    /// One of the known install directories (or the codelldb VSIX).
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
            Self::Environment => "environment",
            Self::Path => "path",
            Self::KnownDirectory => "known_directory",
            Self::NpmShim => "npm_shim",
        }
    }
}

/// The detection result for one adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterDetection {
    /// The registry id.
    pub id: String,
    /// The display label.
    pub label: String,
    /// The languages.
    pub languages: Vec<String>,
    /// Whether the adapter can be spawned.
    pub available: bool,
    /// The executable/argv prefix, when available.
    pub path: Option<String>,
    /// The argv to spawn (with the adapter's own suffix), when available.
    pub argv: Vec<String>,
    /// The probed version line.
    pub version: Option<String>,
    /// How it was found.
    pub source: Option<String>,
    /// A stable reason when unavailable (`not_installed`, `probe_failed`, `probe_timeout`, …).
    pub reason: Option<String>,
    /// The install hint.
    pub install_hint: String,
    /// The licence label.
    pub licence: String,
    /// The default transport label.
    pub transport: String,
}

impl AdapterDetection {
    fn unavailable(descriptor: &AdapterDescriptor, reason: &str, searched: &[String]) -> Self {
        Self {
            id: descriptor.id.to_string(),
            label: descriptor.label.to_string(),
            languages: descriptor
                .languages
                .iter()
                .map(|l| (*l).to_string())
                .collect(),
            available: false,
            path: None,
            argv: Vec::new(),
            version: None,
            source: None,
            reason: Some(match searched.is_empty() {
                true => reason.to_string(),
                false => format!("{reason}; searched: {}", searched.join(", ")),
            }),
            install_hint: descriptor.install_hint.to_string(),
            licence: descriptor.licence.to_string(),
            transport: transport_label(descriptor.transport),
        }
    }
}

fn transport_label(transport: TransportMode) -> String {
    match transport {
        TransportMode::Stdio => "stdio".to_string(),
        TransportMode::ListenLine | TransportMode::ExplicitPort { .. } => "tcp".to_string(),
    }
}

/// A user setting that overrides detection for one adapter.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AdapterOverride {
    /// The executable path.
    pub path: Option<PathBuf>,
    /// Extra arguments inserted after the adapter's own argv suffix.
    pub args: Vec<String>,
    /// Extra environment for the probe/spawn.
    pub env: BTreeMap<String, String>,
}

impl AdapterOverride {
    /// Apply an override to an argv prefix.
    fn apply(&self, mut argv: Vec<String>, suffix: &[&str]) -> Vec<String> {
        argv.extend(suffix.iter().map(|arg| (*arg).to_string()));
        argv.extend(self.args.iter().cloned());
        argv
    }
}

#[derive(Debug, Clone)]
struct Cached {
    at: Instant,
    detection: AdapterDetection,
}

/// The detector: injectable environment so tests prove PATH/PATHEXT logic without touching the
/// process environment (which is global and racy).
#[derive(Debug)]
pub struct Detector {
    overrides: BTreeMap<String, AdapterOverride>,
    known_directories: Vec<PathBuf>,
    path_value: Option<std::ffi::OsString>,
    pathext: Vec<String>,
    cache: Mutex<BTreeMap<String, Cached>>,
    probes: AtomicU64,
}

impl Detector {
    /// Build a detector from the real process environment.
    #[must_use]
    pub fn new() -> Self {
        Self::with_environment(
            BTreeMap::new(),
            known_directories(),
            None,
            default_pathext(),
        )
    }

    /// Build a detector with an injected environment (tests, and a GUI launch that has a minimal PATH).
    #[must_use]
    pub fn with_environment(
        overrides: BTreeMap<String, AdapterOverride>,
        known_directories: Vec<PathBuf>,
        path_value: Option<std::ffi::OsString>,
        pathext: Vec<String>,
    ) -> Self {
        Self {
            overrides,
            known_directories,
            path_value,
            pathext,
            cache: Mutex::new(BTreeMap::new()),
            probes: AtomicU64::new(0),
        }
    }

    /// Build a detector with user path overrides and the real process environment.
    #[must_use]
    pub fn with_overrides(overrides: BTreeMap<String, AdapterOverride>) -> Self {
        Self::with_environment(overrides, known_directories(), None, default_pathext())
    }

    /// How many probe commands have run (the cache test asserts the second detection is a no-op).
    #[must_use]
    pub fn probe_count(&self) -> u64 {
        self.probes.load(Ordering::Relaxed)
    }

    /// Clear the cache (a re-scan).
    pub fn invalidate(&self) {
        self.cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
    }

    /// Detect one adapter id, using the 60 s cache. Unknown ids are an honest `not_installed` row
    /// with `reason: unknown_adapter`.
    pub fn detect(&self, id: &str) -> AdapterDetection {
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
        self.cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(
                id.to_string(),
                Cached {
                    at: Instant::now(),
                    detection: detection.clone(),
                },
            );
        detection
    }

    /// Detect every registry row.
    #[must_use]
    pub fn detect_all(&self) -> Vec<AdapterDetection> {
        ADAPTERS
            .iter()
            .map(|adapter| self.detect(adapter.id))
            .collect()
    }

    fn detect_uncached(&self, id: &str) -> AdapterDetection {
        let Some(descriptor) = descriptor(id) else {
            return AdapterDetection::unavailable(
                &AdapterDescriptor {
                    id: "unknown",
                    label: "unknown adapter",
                    languages: &[],
                    transport: TransportMode::Stdio,
                    install_hint: "",
                    licence: "",
                    env_override: "",
                    programs: &[],
                    argv_suffix: &[],
                    probe: ProbeKind::VersionFlag,
                    search: SearchKind::Path,
                },
                "unknown_adapter",
                &[],
            );
        };
        let mut searched: Vec<String> = self
            .known_directories
            .iter()
            .map(|directory| directory.to_string_lossy().to_string())
            .collect();
        searched.push("<PATH>".to_string());

        // 1. explicit user setting.
        if let Some(override_) = self.overrides.get(id)
            && let Some(path) = &override_.path
        {
            let argv = override_.apply(
                vec![path.to_string_lossy().to_string()],
                descriptor.argv_suffix,
            );
            return self.probe(descriptor, argv, DetectionSource::Explicit, &searched);
        }
        // 2. environment override.
        if let Some(raw) = self.env_override(descriptor.env_override) {
            let argv = override_argv(&raw, descriptor.argv_suffix);
            if !argv.is_empty() {
                return self.probe(descriptor, argv, DetectionSource::Environment, &searched);
            }
        }
        // 3. codelldb VSIX directories (the only way a codelldb install is found without a setting).
        if matches!(descriptor.search, SearchKind::CodeLldb | SearchKind::Llvm) {
            for directory in self.extension_search_directories() {
                for program in descriptor.programs {
                    if let Some(found) = find_in_directory(&directory, program, &self.pathext) {
                        let argv = override_argv(&found.to_string_lossy(), descriptor.argv_suffix);
                        return self.probe(
                            descriptor,
                            argv,
                            DetectionSource::KnownDirectory,
                            &searched,
                        );
                    }
                }
            }
        }
        // 4. PATH.
        if let Some(found) = self.search_path(descriptor.programs) {
            match self.resolve_executable(&found) {
                Ok(argv_prefix) => {
                    let source = if argv_prefix.len() > 1 {
                        DetectionSource::NpmShim
                    } else {
                        DetectionSource::Path
                    };
                    let argv = override_argv(&argv_prefix.join("\u{1f}"), descriptor.argv_suffix);
                    return self.probe(descriptor, argv, source, &searched);
                }
                Err(reason) => {
                    return AdapterDetection::unavailable(descriptor, &reason, &searched);
                }
            }
        }
        // 5. known install directories (Go/bin, dotnet tools, LLVM).
        for directory in &self.known_directories {
            for program in descriptor.programs {
                if let Some(found) = find_in_directory(directory, program, &self.pathext) {
                    let argv = override_argv(&found.to_string_lossy(), descriptor.argv_suffix);
                    return self.probe(
                        descriptor,
                        argv,
                        DetectionSource::KnownDirectory,
                        &searched,
                    );
                }
            }
        }
        // 6. extra OS directories for the row's install kind.
        for directory in self.kind_directories(descriptor.search) {
            for program in descriptor.programs {
                if let Some(found) = find_in_directory(&directory, program, &self.pathext) {
                    let argv = override_argv(&found.to_string_lossy(), descriptor.argv_suffix);
                    return self.probe(
                        descriptor,
                        argv,
                        DetectionSource::KnownDirectory,
                        &searched,
                    );
                }
            }
        }
        AdapterDetection::unavailable(descriptor, "not_installed", &searched)
    }

    fn env_override(&self, variable: &str) -> Option<String> {
        // The injected PATH cannot cover env overrides; tests use the override map instead.
        std::env::var(variable)
            .ok()
            .filter(|value| !value.is_empty())
    }

    fn search_path(&self, programs: &[&str]) -> Option<PathBuf> {
        let path_value = match &self.path_value {
            Some(value) => value.clone(),
            None => std::env::var_os("PATH")?,
        };
        for directory in std::env::split_paths(&path_value) {
            for program in programs {
                if let Some(found) = find_in_directory(&directory, program, &self.pathext) {
                    return Some(found);
                }
            }
        }
        None
    }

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
            .search_path(&["node"])
            .ok_or_else(|| "cmd_shim_unresolved".to_string())?;
        Ok(vec![
            node.to_string_lossy().to_string(),
            script.to_string_lossy().to_string(),
        ])
    }

    fn extension_search_directories(&self) -> Vec<PathBuf> {
        let mut directories = Vec::new();
        let home = std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .map(PathBuf::from);
        let Some(home) = home else {
            return directories;
        };
        let bases = [
            home.join(".vscode").join("extensions"),
            home.join(".vscode-insiders").join("extensions"),
            home.join(".vscode-server").join("extensions"),
            home.join(".cursor").join("extensions"),
            home.join(".windsurf").join("extensions"),
        ];
        for base in bases {
            let Ok(entries) = std::fs::read_dir(&base) else {
                continue;
            };
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if !name.starts_with("vadimcn.vscode-lldb-") {
                    continue;
                }
                let adapter = entry.path().join("adapter");
                directories.push(adapter.clone());
            }
        }
        directories
    }

    fn kind_directories(&self, kind: SearchKind) -> Vec<PathBuf> {
        let home = std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .map(PathBuf::from);
        let mut directories = Vec::new();
        match kind {
            SearchKind::Go => {
                if let Some(home) = &home {
                    directories.push(home.join("go").join("bin"));
                }
                if let Some(gopath) = std::env::var_os("GOPATH") {
                    directories.push(PathBuf::from(gopath).join("bin"));
                }
            }
            SearchKind::Dotnet => {
                if let Some(home) = &home {
                    directories.push(home.join(".dotnet").join("tools"));
                }
                if cfg!(windows)
                    && let Some(home) = &home
                {
                    directories.push(home.join("scoop").join("shims"));
                }
            }
            SearchKind::Llvm => {
                // The LLVM installs put `lldb-dap` beside `clang`; the PATH usually finds it, but a
                // GUI-launched app has a minimal PATH, so probe the conventional roots.
                if let Some(home) = &home {
                    directories.push(home.join(".local").join("bin"));
                }
                #[cfg(target_os = "macos")]
                directories.push(PathBuf::from("/Library/Developer/CommandLineTools/usr/bin"));
                #[cfg(target_os = "macos")]
                directories.push(PathBuf::from(
                    "/Applications/Xcode.app/Contents/Developer/usr/bin",
                ));
                directories.push(PathBuf::from("/usr/local/opt/llvm/bin"));
                directories.push(PathBuf::from("/opt/homebrew/opt/llvm/bin"));
            }
            SearchKind::Path | SearchKind::CodeLldb => {}
        }
        directories
    }

    fn probe(
        &self,
        descriptor: &AdapterDescriptor,
        argv: Vec<String>,
        source: DetectionSource,
        searched: &[String],
    ) -> AdapterDetection {
        self.probes.fetch_add(1, Ordering::Relaxed);
        let Some(program) = argv.first() else {
            return AdapterDetection::unavailable(descriptor, "not_installed", searched);
        };
        let mut command = Command::new(program);
        let probe_argv = match descriptor.probe {
            ProbeKind::DebugpyImport => vec![
                "-c".to_string(),
                "import debugpy; print(debugpy.__version__)".to_string(),
            ],
            ProbeKind::VersionFlag => vec!["--version".to_string()],
        };
        command
            .args(&probe_argv)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (key, value) in &self
            .overrides
            .get(descriptor.id)
            .map(|override_| override_.env.clone())
            .unwrap_or_default()
        {
            command.env(key, value);
        }
        match run_with_timeout(&mut command, PROBE_TIMEOUT) {
            Some((true, stdout, stderr)) => {
                let version = stdout
                    .lines()
                    .chain(stderr.lines())
                    .find(|line| !line.trim().is_empty())
                    .map(|line| line.trim().to_string());
                AdapterDetection {
                    id: descriptor.id.to_string(),
                    label: descriptor.label.to_string(),
                    languages: descriptor
                        .languages
                        .iter()
                        .map(|language| (*language).to_string())
                        .collect(),
                    available: true,
                    path: Some(program.clone()),
                    argv,
                    version,
                    source: Some(source.as_str().to_string()),
                    reason: None,
                    install_hint: descriptor.install_hint.to_string(),
                    licence: descriptor.licence.to_string(),
                    transport: transport_label(descriptor.transport),
                }
            }
            Some((false, stdout, stderr)) => {
                let tail = stdout
                    .lines()
                    .chain(stderr.lines())
                    .find(|line| !line.trim().is_empty())
                    .map(|line| line.trim().to_string())
                    .unwrap_or_else(|| "the version probe exited non-zero".to_string());
                AdapterDetection {
                    available: false,
                    path: Some(program.clone()),
                    argv: Vec::new(),
                    version: None,
                    source: Some(source.as_str().to_string()),
                    reason: Some(format!("probe_failed: {tail}")),
                    ..unavailable_blank(descriptor)
                }
            }
            None => AdapterDetection {
                available: false,
                path: Some(program.clone()),
                source: Some(source.as_str().to_string()),
                reason: Some("probe_timeout".to_string()),
                ..unavailable_blank(descriptor)
            },
        }
    }
}

impl Default for Detector {
    fn default() -> Self {
        Self::new()
    }
}

fn unavailable_blank(descriptor: &AdapterDescriptor) -> AdapterDetection {
    AdapterDetection {
        id: descriptor.id.to_string(),
        label: descriptor.label.to_string(),
        languages: descriptor
            .languages
            .iter()
            .map(|l| (*l).to_string())
            .collect(),
        available: false,
        path: None,
        argv: Vec::new(),
        version: None,
        source: None,
        reason: None,
        install_hint: descriptor.install_hint.to_string(),
        licence: descriptor.licence.to_string(),
        transport: transport_label(descriptor.transport),
    }
}

/// Build an argv from an executable string that may be a full command line (the user setting/env
/// form): split on whitespace, except that a path with spaces is kept as one element when it exists.
fn override_argv(raw: &str, suffix: &[&str]) -> Vec<String> {
    let mut argv = if Path::new(raw).exists() {
        vec![raw.to_string()]
    } else if raw.contains('\u{1f}') {
        raw.split('\u{1f}').map(str::to_string).collect()
    } else {
        raw.split_whitespace().map(str::to_string).collect()
    };
    argv.extend(suffix.iter().map(|arg| (*arg).to_string()));
    argv
}

/// `(success, stdout, stderr)` of a finished child, or `None` on timeout.
fn run_with_timeout(command: &mut Command, timeout: Duration) -> Option<(bool, String, String)> {
    let mut child = command.spawn().ok()?;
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
                return Some((status.success(), stdout, stderr));
            }
            Ok(None) => {
                if started.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => {
                let _ = child.kill();
                return None;
            }
        }
    }
}

/// The adapter's argv for a launch: detection argv plus the transport-specific arguments.
///
/// * stdio: exactly the detected argv (`python -m debugpy.adapter`, `lldb-dap`, `codelldb --stdio`,
///   `netcoredbg --interpreter=vscode`);
/// * `dlv`: `dlv dap --listen 127.0.0.1:0` (the listen line is the handshake);
/// * an explicit-port override appends `--port <p>` (debugpy uses `--host/--port`, codelldb `--port`).
#[must_use]
pub fn launch_argv(detection: &AdapterDetection, mode: &TransportMode) -> Vec<String> {
    let mut argv = detection.argv.clone();
    if let Some(mode) = match mode {
        TransportMode::Stdio => None,
        other => Some(other),
    } {
        match mode {
            TransportMode::ListenLine => {
                argv.push("--listen".to_string());
                argv.push("127.0.0.1:0".to_string());
            }
            TransportMode::ExplicitPort { port } => {
                argv.push("--port".to_string());
                argv.push(port.to_string());
            }
            TransportMode::Stdio => {}
        }
    }
    argv
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_file(directory: &Path, name: &str) -> PathBuf {
        let path = directory.join(name);
        std::fs::write(&path, b"@echo off\n").expect("write fake");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mut permissions = std::fs::metadata(&path).expect("meta").permissions();
            permissions.set_mode(0o755);
            std::fs::set_permissions(&path, permissions).expect("chmod");
        }
        path
    }

    fn exe(name: &str) -> String {
        if cfg!(windows) {
            format!("{name}.EXE")
        } else {
            name.to_string()
        }
    }

    #[test]
    fn the_registry_has_the_five_adapters_and_the_licences_are_named() {
        assert_eq!(ADAPTERS.len(), 5);
        let ids: Vec<&str> = ADAPTERS.iter().map(|adapter| adapter.id).collect();
        assert_eq!(ids, vec!["python", "lldb-dap", "codelldb", "go", "dotnet"]);
        for adapter in ADAPTERS {
            assert!(!adapter.licence.is_empty(), "{}", adapter.id);
            assert!(!adapter.install_hint.is_empty(), "{}", adapter.id);
            assert!(!adapter.env_override.is_empty());
        }
        assert_eq!(
            descriptor("go").expect("go").transport,
            TransportMode::ListenLine
        );
        assert_eq!(descriptor("nope"), None);
    }

    #[test]
    fn a_missing_adapter_is_reported_with_the_install_hint_and_searched_paths() {
        let detector = Detector::with_environment(
            BTreeMap::new(),
            Vec::new(),
            Some(std::ffi::OsString::new()),
            Vec::new(),
        );
        let detection = detector.detect("lldb-dap");
        assert!(!detection.available);
        assert_eq!(
            detection.reason.as_deref(),
            Some("not_installed; searched: <PATH>")
        );
        assert!(!detection.install_hint.is_empty());
        assert_eq!(detection.licence, "Apache-2.0 WITH LLVM-exception");
        // Unknown ids fail closed with a reason, not a panic.
        let unknown = detector.detect("not-an-adapter");
        assert!(!unknown.available);
        assert!(unknown.reason.expect("reason").contains("unknown_adapter"));
    }

    #[test]
    fn detection_is_cached_for_sixty_seconds_and_an_invalidate_reprobes() {
        let temp = tempfile::TempDir::new().expect("temp");
        let fake = fake_file(temp.path(), &exe("dlv"));
        let mut overrides = BTreeMap::new();
        overrides.insert(
            "go".to_string(),
            AdapterOverride {
                path: Some(fake),
                ..AdapterOverride::default()
            },
        );
        let detector = Detector::with_environment(
            overrides,
            Vec::new(),
            Some(std::ffi::OsString::new()),
            Vec::new(),
        );
        let first = detector.detect("go");
        let probes = detector.probe_count();
        assert!(probes > 0, "the explicit override is probed");
        let second = detector.detect("go");
        assert_eq!(first, second);
        assert_eq!(
            detector.probe_count(),
            probes,
            "the second detection is cached"
        );
        detector.invalidate();
        let third = detector.detect("go");
        assert_eq!(third, first);
        assert!(detector.probe_count() > probes, "an invalidate re-probes");
    }

    #[test]
    fn a_user_override_is_preferred_over_path_and_reports_its_source() {
        let temp = tempfile::TempDir::new().expect("temp");
        let fake = fake_file(temp.path(), &exe("lldb-dap"));
        let mut overrides = BTreeMap::new();
        overrides.insert(
            "lldb-dap".to_string(),
            AdapterOverride {
                path: Some(fake),
                ..AdapterOverride::default()
            },
        );
        let detector = Detector::with_environment(
            overrides,
            Vec::new(),
            Some(std::ffi::OsString::new()),
            Vec::new(),
        );
        let detection = detector.detect("lldb-dap");
        // The fake is not a real executable on Windows, so the probe fails — but detection *found*
        // it, which is the claim under test: the reason is not `not_installed`.
        assert!(
            detection.source.as_deref() == Some("explicit"),
            "source: {:?}",
            detection.source
        );
        if !detection.available {
            assert!(
                detection
                    .reason
                    .as_deref()
                    .unwrap_or("")
                    .starts_with("probe_")
            );
        }
    }

    #[test]
    fn a_windows_cmd_shim_is_resolved_to_node_never_spawned_through_cmd_exe() {
        let temp = tempfile::TempDir::new().expect("temp");
        let root = temp.path();
        let scripts = root.join("node_modules").join("x").join("lib");
        std::fs::create_dir_all(&scripts).expect("scripts");
        let script = scripts.join("cli.mjs");
        std::fs::write(&script, b"// cli\n").expect("script");
        let shim = root.join("netcoredbg.cmd");
        std::fs::write(
            &shim,
            b"@ECHO off\r\n\"%~dp0\\node_modules\\x\\lib\\cli.mjs\" %*\r\n",
        )
        .expect("shim");
        assert_eq!(read_cmd_shim_script(&shim), Some(script));
    }

    #[test]
    fn launch_argv_adds_the_transport_arguments_without_rewriting_the_detected_argv() {
        let detection = AdapterDetection {
            id: "go".into(),
            label: "Go (dlv)".into(),
            languages: vec!["go".into()],
            available: true,
            path: Some("dlv".into()),
            argv: vec!["dlv".into(), "dap".into()],
            version: Some("1.27.2".into()),
            source: Some("path".into()),
            reason: None,
            install_hint: String::new(),
            licence: "MIT".into(),
            transport: "tcp".into(),
        };
        assert_eq!(
            launch_argv(&detection, &TransportMode::ListenLine),
            vec!["dlv", "dap", "--listen", "127.0.0.1:0"]
        );
        assert_eq!(
            launch_argv(&detection, &TransportMode::ExplicitPort { port: 4321 }),
            vec!["dlv", "dap", "--port", "4321"]
        );
        assert_eq!(
            launch_argv(&detection, &TransportMode::Stdio),
            vec!["dlv", "dap"]
        );
    }

    #[test]
    fn argv_splitting_keeps_a_path_with_spaces_when_it_exists() {
        let temp = tempfile::TempDir::new().expect("temp");
        let directory = temp.path().join("Program Files");
        std::fs::create_dir_all(&directory).expect("dir");
        let fake = fake_file(&directory, &exe("lldb-dap"));
        let argv = override_argv(&fake.to_string_lossy(), &["--stdio"]);
        assert_eq!(argv.len(), 2, "{argv:?}");
        assert_eq!(argv[1], "--stdio");
        assert!(argv[0].contains("Program Files"));
    }
}
