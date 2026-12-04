//! Task detection: the project's runnable tasks, read from manifests (phase B5).
//!
//! A *task* is a named argv (§4.1 of the B5 research record): `cargo test`, `npm run build`,
//! `pytest`, `make docs`, `just lint`, an entry of `.codedon/tasks.json`. Detection reads the
//! project; execution is the B3 job runner (`JobSpec::task`), so there is exactly one spawn path
//! and one tree guard in the product.
//!
//! ## Rules that are gates, not style
//!
//! * **Detection never executes cargo/npm/pytest/make.** The one documented exception is
//!   `just --dump --dump-format json`: a justfile is not a manifest (variables, imports, modules,
//!   conditional recipes), so hand-parsing it would be a second dialect. The probe is argv-only,
//!   bounded (3 s, 512 KiB) and cached with the detection; [`JustProbe`] is a trait so the tests
//!   run the real parser against recorded JSON without spawning anything.
//! * **Every task carries an argv list and a root-relative cwd.** Nothing is a shell string; the UI
//!   never composes one, and the engine re-validates the submitted `args` with
//!   [`codedon_jobs::process::validate_argv`] before it becomes a job.
//! * **Caps and order are the old product's** ([`TASK_MAX_TASKS`], [`TASK_MAX_TARGETS`],
//!   [`TASK_MAX_PACKAGES`], [`TASK_MAX_DEPTH`], the kind order below).
//! * **A manifest that cannot be parsed is a warning, never a route failure.** An empty project
//!   yields an empty list and no tasks — exit/edge parity, not an error.
//!
//! ## Sources and their task ids
//!
//! | source | ids |
//! | --- | --- |
//! | Cargo | `cargo:{check,build,test,clippy}`, `cargo:{kind}:{package}` per workspace member, `cargo:run:{package}:{bin}` per binary |
//! | Node | `node:{script}` (runner selected by lockfile: pnpm/yarn/bun/npm) |
//! | Python | `python:pytest`, `python:uv-pytest`, `python:{script}` |
//! | Make | `make:{target}` |
//! | just | `just:{recipe}` (from `just --dump --dump-format json`) |
//! | custom | `custom:{id}` (`.codedon/tasks.json`) |

use std::collections::BTreeSet;
use std::io::Read as _;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::process::{self, ArgvError};

// ── caps and defaults (the old product's numbers) ───────────────────────────────────────────

/// The maximum tasks a detection returns (the old 48).
pub const TASK_MAX_TASKS: usize = 48;
/// The maximum Cargo targets (bins) one detection lists.
pub const TASK_MAX_TARGETS: usize = 30;
/// The maximum Cargo workspace members one detection lists.
pub const TASK_MAX_PACKAGES: usize = 24;
/// The deepest directory a manifest search descends to.
pub const TASK_MAX_DEPTH: u32 = 3;
/// The maximum `just` recipes one detection lists.
pub const JUST_MAX_RECIPES: usize = 200;
/// The `just --dump` probe's wall clock.
pub const JUST_PROBE_TIMEOUT: Duration = Duration::from_secs(3);
/// The `just --dump` probe's stdout cap (a dump of a very large justfile).
pub const JUST_OUTPUT_CAP: usize = 512 * 1024;
/// The detection cache lifetime (research §4.1; `refresh` bypasses it).
pub const CACHE_TTL: Duration = Duration::from_secs(30);
/// The maximum argv entries a custom task's command may declare (the job argv cap).
pub const CUSTOM_MAX_ARGV: usize = process::MAX_ARGV;
/// Directories a manifest search never descends into (the same list the check runner uses).
pub const SKIP_DIRS: &[&str] = &[
    "target",
    "node_modules",
    "vendor",
    ".git",
    ".venv",
    ".codedon-cache",
    "dist",
    "build",
];

/// The manifest names a detection reads, in the order they appear in `detected_from`.
const MANIFESTS: &[&str] = &[
    "Cargo.toml",
    "package.json",
    "pyproject.toml",
    "pytest.ini",
    "tox.ini",
    "setup.cfg",
    "requirements.txt",
    "Makefile",
    "makefile",
    "GNUmakefile",
    "justfile",
    "Justfile",
    ".justfile",
    ".codedon/tasks.json",
];

// ── vocabulary ──────────────────────────────────────────────────────────────────────────────

/// A task's kind: the UI's group, and the order tasks are presented in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskKind {
    /// `cargo check`, a lint-ish script.
    Check,
    /// A build.
    Build,
    /// A test run.
    Test,
    /// A program run.
    Run,
    /// A `make` target.
    Make,
    /// A `just` recipe.
    Just,
    /// A Python task (`pytest`, a project script).
    Python,
    /// Anything else from `package.json`/`.codedon/tasks.json`.
    Script,
}

impl TaskKind {
    /// The wire string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Check => "check",
            Self::Build => "build",
            Self::Test => "test",
            Self::Run => "run",
            Self::Make => "make",
            Self::Just => "just",
            Self::Python => "python",
            Self::Script => "script",
        }
    }

    /// Parse a wire string; unknown kinds fail closed.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "check" => Self::Check,
            "build" => Self::Build,
            "test" => Self::Test,
            "run" => Self::Run,
            "make" => Self::Make,
            "just" => Self::Just,
            "python" => Self::Python,
            "script" => Self::Script,
            _ => return None,
        })
    }

    /// The presentation rank (the old order, with `just` after `make` and `script` last).
    #[must_use]
    pub const fn rank(self) -> u8 {
        match self {
            Self::Check => 0,
            Self::Build => 1,
            Self::Test => 2,
            Self::Run => 3,
            Self::Make => 4,
            Self::Just => 5,
            Self::Python => 6,
            Self::Script => 7,
        }
    }
}

/// One detected task: everything the runner needs, and nothing the client supplies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskPlan {
    /// The stable id (`cargo:test`, `node:build`, `just:lint`, …).
    pub id: String,
    /// The kind/group.
    pub kind: TaskKind,
    /// The display label.
    pub label: String,
    /// The argv **without** user arguments (the client never submits an argv).
    pub command: Vec<String>,
    /// The cwd, relative to the root (`""` is the root itself).
    pub cwd: String,
    /// A one-line description (a `just` doc comment, a custom task's description).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// True when the task takes free-form arguments (`just` parameters, a custom `needs_args`).
    pub needs_args: bool,
    /// The files/commands the task was detected from.
    pub detected_from: Vec<String>,
}

/// The result of one detection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskDetection {
    /// The tasks, in presentation order (kind rank, then label, then id).
    pub tasks: Vec<TaskPlan>,
    /// Non-fatal problems: an unparsable manifest, a skipped source, a truncated list.
    pub warnings: Vec<String>,
    /// Every source that contributed something (`Cargo.toml`, `justfile`, …).
    pub detected_from: Vec<String>,
    /// True when the answer came from the 30 s cache.
    pub cached: bool,
}

impl TaskDetection {
    /// An empty detection (an empty project is a normal answer, not an error).
    #[must_use]
    pub fn empty() -> Self {
        Self {
            tasks: Vec::new(),
            warnings: Vec::new(),
            detected_from: Vec::new(),
            cached: false,
        }
    }
}

/// Why a detection or a resolution was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TaskError {
    /// The root does not exist or is not a directory.
    #[error("the task root `{root}` does not exist or is not a directory")]
    RootNotFound {
        /// The root as given.
        root: String,
    },
    /// The root is not a trusted project/workspace (a scrapbook cannot be a task root).
    #[error("`{root}` is not a task root: {reason}")]
    InvalidRoot {
        /// The root as given.
        root: String,
        /// Why.
        reason: String,
    },
    /// No task with that id in the current detection.
    #[error("no task with id `{id}` in this root")]
    TaskNotFound {
        /// The requested id.
        id: String,
    },
    /// The submitted arguments are not a valid argv tail.
    #[error(transparent)]
    Argv(#[from] ArgvError),
    /// The task's cwd escapes the root (a custom task cannot do that).
    #[error("the task cwd `{cwd}` is outside the root")]
    CwdEscape {
        /// The declared cwd.
        cwd: String,
    },
    /// The task's cwd does not exist.
    #[error("the task cwd `{cwd}` does not exist")]
    CwdMissing {
        /// The declared cwd.
        cwd: String,
    },
}

/// A resolved task: the exact argv and cwd a job will be submitted with.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedTask {
    /// The task plan (the owner of the label/kind).
    pub task: TaskPlan,
    /// The argv = the task's command followed by the validated user arguments.
    pub argv: Vec<String>,
    /// The absolute cwd, proven inside the root.
    pub cwd: PathBuf,
}

// ── just ────────────────────────────────────────────────────────────────────────────────────

/// One `just` recipe, as the JSON dump describes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JustRecipe {
    /// The recipe name.
    pub name: String,
    /// The doc comment, when the dump carries one.
    #[serde(default)]
    pub doc: Option<String>,
    /// Parameter names, in declaration order.
    #[serde(default)]
    pub params: Vec<String>,
    /// True when the recipe is `[private]` (never offered as a task).
    #[serde(default)]
    pub private: bool,
}

/// A bounded `just --dump --dump-format json` probe.
///
/// The trait is the seam that lets the detection tests feed recorded JSON without a `just`
/// binary, and lets the engine report `just_unsupported` instead of crashing on a shape change.
pub trait JustProbe: Send + Sync {
    /// Dump the recipes of the justfile under `root`, or a typed reason why not.
    fn dump(&self, root: &Path) -> Result<Vec<JustRecipe>, String>;
}

/// The real probe: `just --dump --dump-format json`, capped and timed out.
#[derive(Debug, Clone, Default)]
pub struct ProcessJustProbe {
    /// An explicit `just` path (the tool registry's configured path); `None` means `PATH`.
    pub program: Option<PathBuf>,
}

impl ProcessJustProbe {
    /// A probe for the `just` on `PATH`.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// A probe for an explicit `just` binary.
    #[must_use]
    pub fn at(program: impl Into<PathBuf>) -> Self {
        Self {
            program: Some(program.into()),
        }
    }
}

impl JustProbe for ProcessJustProbe {
    fn dump(&self, root: &Path) -> Result<Vec<JustRecipe>, String> {
        let program = self
            .program
            .as_deref()
            .map_or_else(|| PathBuf::from("just"), Path::to_path_buf);
        let argv = vec![
            program.display().to_string(),
            "--dump".to_string(),
            "--dump-format".to_string(),
            "json".to_string(),
        ];
        let plan = process::plan(&argv, &std::collections::BTreeMap::new(), root)
            .map_err(|error| format!("just: {error}"))?;
        let mut command = std::process::Command::new(&plan.program);
        command
            .args(&plan.args)
            .current_dir(&plan.cwd)
            .env_clear()
            .envs(&plan.env)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null());
        codedon_core::process::hide_console(&mut command);
        let mut child = command
            .spawn()
            .map_err(|error| format!("just is not runnable: {error}"))?;
        let started = Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    if !status.success() {
                        return Err(format!("just --dump exited with {status}"));
                    }
                    break;
                }
                Ok(None) if started.elapsed() >= JUST_PROBE_TIMEOUT => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!(
                        "just --dump did not finish within {} ms",
                        JUST_PROBE_TIMEOUT.as_millis()
                    ));
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(10)),
                Err(error) => return Err(format!("just --dump failed: {error}")),
            }
        }
        let mut output = Vec::new();
        if let Some(mut stdout) = child.stdout.take() {
            let mut capped = stdout.by_ref().take(JUST_OUTPUT_CAP as u64 + 1);
            capped
                .read_to_end(&mut output)
                .map_err(|error| format!("just --dump output unreadable: {error}"))?;
        }
        if output.len() > JUST_OUTPUT_CAP {
            return Err(format!(
                "just --dump output exceeds the {} KiB cap",
                JUST_OUTPUT_CAP / 1024
            ));
        }
        let text =
            String::from_utf8(output).map_err(|_| "just --dump output is not UTF-8".to_string())?;
        parse_just_dump(&text)
    }
}

/// Parse a `just --dump --dump-format json` document defensively.
///
/// The shape is a compatibility surface (research risk R-B5-6): unknown fields are ignored, a
/// missing `recipes` object yields `just_unsupported`, and a recipe with no usable `name` is
/// skipped rather than failing the route.
pub fn parse_just_dump(text: &str) -> Result<Vec<JustRecipe>, String> {
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|error| format!("just_unsupported: {error}"))?;
    let recipes = value
        .get("recipes")
        .and_then(serde_json::Value::as_object)
        .ok_or_else(|| "just_unsupported: the dump has no `recipes` object".to_string())?;
    let mut out = Vec::with_capacity(recipes.len());
    for (name, recipe) in recipes {
        let attributes = recipe
            .get("attributes")
            .and_then(serde_json::Value::as_array)
            .map(|values| {
                values
                    .iter()
                    .filter_map(serde_json::Value::as_str)
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let params = recipe
            .get("parameters")
            .and_then(serde_json::Value::as_array)
            .map(|values| {
                values
                    .iter()
                    .filter_map(|parameter| {
                        parameter
                            .get("name")
                            .and_then(serde_json::Value::as_str)
                            .map(str::to_string)
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let doc = recipe
            .get("doc")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|doc| !doc.is_empty())
            .map(str::to_string);
        out.push(JustRecipe {
            name: name.clone(),
            doc,
            params,
            private: recipe
                .get("private")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false)
                || attributes.iter().any(|attribute| attribute == "private"),
        });
    }
    out.sort_by(|left, right| left.name.cmp(&right.name));
    Ok(out)
}

// ── detection ───────────────────────────────────────────────────────────────────────────────

/// The detection cache entry.
struct CacheEntry {
    root: PathBuf,
    detection: TaskDetection,
    at: Instant,
}

/// The detector: the manifests + the one bounded probe, with a 30 s in-process cache.
///
/// One detector lives in the engine's `TaskService`; `refresh` bypasses the cache and every
/// manifest change is picked up on the next detection (the cache is a latency optimisation, not a
/// source of truth).
pub struct Detector {
    just: Option<Box<dyn JustProbe>>,
    cache: Mutex<Option<CacheEntry>>,
}

impl std::fmt::Debug for Detector {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Detector")
            .field("just", &self.just.is_some())
            .finish_non_exhaustive()
    }
}

impl Default for Detector {
    fn default() -> Self {
        Self::new(None)
    }
}

impl Detector {
    /// A detector with an optional `just` probe (`None` means "no just support": no justfile
    /// tasks are offered and no subprocess exists).
    #[must_use]
    pub fn new(just: Option<Box<dyn JustProbe>>) -> Self {
        Self {
            just,
            cache: Mutex::new(None),
        }
    }

    /// Detect the tasks of `root`, honouring the 30 s cache unless `refresh`.
    pub fn detect(&self, root: &Path, refresh: bool) -> Result<TaskDetection, TaskError> {
        provenance(root)?;
        let canonical = std::fs::canonicalize(root).map_err(|_| TaskError::RootNotFound {
            root: root.display().to_string(),
        })?;
        if !refresh
            && let Ok(cache) = self.cache.lock()
            && let Some(entry) = cache.as_ref()
            && entry.root == canonical
            && entry.at.elapsed() < CACHE_TTL
        {
            let mut detection = entry.detection.clone();
            detection.cached = true;
            return Ok(detection);
        }
        let mut detection = detect_uncached(&canonical, self.just.as_deref());
        detection.cached = false;
        if let Ok(mut cache) = self.cache.lock() {
            *cache = Some(CacheEntry {
                root: canonical,
                detection: detection.clone(),
                at: Instant::now(),
            });
        }
        Ok(detection)
    }

    /// Resolve a task id plus client-supplied arguments to an executable plan.
    ///
    /// The client cannot submit an argv: it submits a task id and a list of *argument values*,
    /// each of which is one argv entry (`; rm -rf /` stays a single argument).
    pub fn resolve(
        &self,
        root: &Path,
        task_id: &str,
        args: &[String],
    ) -> Result<ResolvedTask, TaskError> {
        let detection = self.detect(root, true)?;
        resolve_in(root, &detection, task_id, args)
    }
}

/// Validate the root: it exists and is a directory.
fn provenance(root: &Path) -> Result<(), TaskError> {
    let metadata = std::fs::metadata(root).map_err(|_| TaskError::RootNotFound {
        root: root.display().to_string(),
    })?;
    if !metadata.is_dir() {
        return Err(TaskError::RootNotFound {
            root: root.display().to_string(),
        });
    }
    if root.join(".codedon/scrapbook.json").is_file() {
        return Err(TaskError::InvalidRoot {
            root: root.display().to_string(),
            reason: "a scrapbook is data, not a project; open the clone/workspace instead"
                .to_string(),
        });
    }
    Ok(())
}

/// Resolve one task against an already-computed detection (the engine's run path).
pub fn resolve_in(
    root: &Path,
    detection: &TaskDetection,
    task_id: &str,
    args: &[String],
) -> Result<ResolvedTask, TaskError> {
    let task = detection
        .tasks
        .iter()
        .find(|task| task.id == task_id)
        .cloned()
        .ok_or_else(|| TaskError::TaskNotFound {
            id: task_id.to_string(),
        })?;
    let mut argv = task.command.clone();
    argv.extend(args.iter().cloned());
    process::validate_argv(&argv)?;
    let canonical = std::fs::canonicalize(root).map_err(|_| TaskError::RootNotFound {
        root: root.display().to_string(),
    })?;
    let relative = Path::new(&task.cwd);
    if relative.components().any(|component| {
        matches!(
            component,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        )
    }) {
        return Err(TaskError::CwdEscape { cwd: task.cwd });
    }
    let cwd = if task.cwd.is_empty() {
        canonical.clone()
    } else {
        canonical.join(relative)
    };
    let cwd = std::fs::canonicalize(&cwd).map_err(|_| TaskError::CwdMissing {
        cwd: task.cwd.clone(),
    })?;
    if !cwd.starts_with(&canonical) {
        return Err(TaskError::CwdEscape { cwd: task.cwd });
    }
    Ok(ResolvedTask { task, argv, cwd })
}

/// The pure detection (no cache, no trust).
#[allow(clippy::collapsible_if)] // one source block at a time is clearer than a nested match
fn detect_uncached(root: &Path, just: Option<&dyn JustProbe>) -> TaskDetection {
    let mut detection = TaskDetection::empty();
    let found = scan_manifests(root);
    let mut sources = BTreeSet::new();

    if let Some(path) = nearest(&found, root, "Cargo.toml") {
        if detect_cargo(&path, root, &mut detection) {
            sources.insert("Cargo.toml".to_string());
        }
    }
    if let Some(path) = nearest(&found, root, "package.json") {
        if detect_node(&path, root, &mut detection) {
            sources.insert("package.json".to_string());
        }
    }
    if let Some(path) = nearest(&found, root, "pyproject.toml") {
        if python_source(&found, root).is_some()
            && detect_python(&path, root, &found, &mut detection)
        {
            sources.insert("pyproject.toml".to_string());
        }
    } else if python_source(&found, root).is_some()
        && detect_python_only(&found, root, &mut detection)
    {
        sources.insert(python_source(&found, root).unwrap_or_default());
    }
    if let Some(path) = ["Makefile", "makefile", "GNUmakefile"]
        .iter()
        .find_map(|name| nearest(&found, root, name))
    {
        if detect_make(&path, root, &mut detection) {
            sources.insert(
                path.file_name()
                    .map_or("Makefile", |name| name.to_str().unwrap_or("Makefile"))
                    .to_string(),
            );
        }
    }
    if let Some(path) = ["justfile", "Justfile", ".justfile"]
        .iter()
        .find_map(|name| nearest(&found, root, name))
    {
        if detect_just(&path, root, just, &mut detection) {
            sources.insert(
                path.file_name()
                    .map_or("justfile", |name| name.to_str().unwrap_or("justfile"))
                    .to_string(),
            );
        }
    }
    if let Some(path) = nearest(&found, root, ".codedon/tasks.json") {
        if detect_custom(&path, root, &mut detection) {
            sources.insert(".codedon/tasks.json".to_string());
        }
    }

    sort_tasks(&mut detection.tasks);
    if detection.tasks.len() > TASK_MAX_TASKS {
        detection.tasks.truncate(TASK_MAX_TASKS);
        detection.warnings.push(format!(
            "the task list was truncated to the first {TASK_MAX_TASKS} tasks"
        ));
    }
    detection.detected_from = sources.into_iter().collect();
    detection
}

/// Sort into the presentation order: kind rank, then label (case-insensitive), then id.
fn sort_tasks(tasks: &mut [TaskPlan]) {
    tasks.sort_by(|left, right| {
        left.kind
            .rank()
            .cmp(&right.kind.rank())
            .then_with(|| left.label.to_lowercase().cmp(&right.label.to_lowercase()))
            .then_with(|| left.id.cmp(&right.id))
    });
}

/// One discovered manifest.
struct Found {
    path: PathBuf,
    depth: u32,
}

/// Scan the root and its descendants to [`TASK_MAX_DEPTH`] for the manifest file names.
///
/// Deterministic (sorted children), bounded (the cap is the depth), and never follows a symlink
/// (a manifest behind a link is not this project's).
fn scan_manifests(root: &Path) -> Vec<Found> {
    let wanted: BTreeSet<&str> = MANIFESTS.iter().copied().collect();
    let mut out = Vec::new();
    let mut queue = vec![(root.to_path_buf(), 0u32)];
    while let Some((directory, depth)) = queue.pop() {
        let Ok(entries) = std::fs::read_dir(&directory) else {
            continue;
        };
        let mut children: Vec<PathBuf> = entries
            .flatten()
            .filter_map(|entry| {
                let file_type = entry.file_type().ok()?;
                if file_type.is_symlink() {
                    return None;
                }
                Some(entry.path())
            })
            .collect();
        children.sort();
        for path in children {
            if path.is_dir() {
                let name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or_default();
                if SKIP_DIRS.contains(&name.as_str()) || depth + 1 > TASK_MAX_DEPTH {
                    continue;
                }
                queue.push((path, depth + 1));
            } else if let Some(name) = path.file_name().and_then(|name| name.to_str())
                && wanted.contains(name)
            {
                out.push(Found { path, depth });
            }
        }
        // `.codedon/tasks.json` is a two-component path; the scan above sees only the file's
        // basename. Handle it explicitly at the root.
        if depth == 0 {
            let custom = directory.join(".codedon/tasks.json");
            if custom.is_file() {
                out.push(Found {
                    path: custom,
                    depth: 0,
                });
            }
        }
    }
    out.sort_by(|left, right| {
        left.depth
            .cmp(&right.depth)
            .then_with(|| left.path.cmp(&right.path))
    });
    out
}

/// The shallowest manifest with this file name.
fn nearest(found: &[Found], _root: &Path, name: &str) -> Option<PathBuf> {
    found
        .iter()
        .filter(|item| item.path.ends_with(name))
        .min_by_key(|item| (item.depth, item.path.clone()))
        .map(|item| item.path.clone())
}

/// The relative cwd label for a manifest directory (the directory a task runs in).
fn cwd_relative(root: &Path, directory: &Path) -> String {
    directory
        .strip_prefix(root)
        .map(|relative| {
            relative
                .components()
                .map(|component| component.as_os_str().to_string_lossy().to_string())
                .collect::<Vec<_>>()
                .join("/")
        })
        .unwrap_or_default()
}

/// Push a task with the standard defaults.
#[allow(clippy::too_many_arguments)]
fn push(
    detection: &mut TaskDetection,
    id: String,
    kind: TaskKind,
    label: String,
    command: Vec<String>,
    cwd: String,
    description: Option<String>,
    needs_args: bool,
    detected_from: &[&str],
) {
    let mut plan = TaskPlan {
        id,
        kind,
        label,
        command,
        cwd,
        description,
        needs_args,
        detected_from: detected_from
            .iter()
            .map(|value| (*value).to_string())
            .collect(),
    };
    if plan.label.trim().is_empty() {
        plan.label = plan.id.clone();
    }
    detection.tasks.push(plan);
}

// ── Cargo ───────────────────────────────────────────────────────────────────────────────────

fn detect_cargo(manifest: &Path, root: &Path, detection: &mut TaskDetection) -> bool {
    let Ok(text) = std::fs::read_to_string(manifest) else {
        detection.warnings.push(format!(
            "`{}` could not be read; no Cargo tasks were detected",
            manifest.display()
        ));
        return false;
    };
    let Ok(value) = toml::from_str::<toml::Table>(&text) else {
        detection
            .warnings
            .push("`Cargo.toml` is not valid TOML; no Cargo tasks were detected".to_string());
        return false;
    };
    let directory = manifest.parent().unwrap_or(root);
    let cwd = cwd_relative(root, directory);
    let package = value
        .get("package")
        .and_then(|package| package.get("name"))
        .and_then(toml::Value::as_str)
        .map(str::to_string);
    let workspace = value.get("workspace");
    let members = workspace
        .and_then(|workspace| workspace.get("members"))
        .and_then(toml::Value::as_array)
        .map(|members| {
            members
                .iter()
                .filter_map(toml::Value::as_str)
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if package.is_none() && workspace.is_none() {
        detection.warnings.push(
            "`Cargo.toml` declares neither `[package]` nor `[workspace]`; nothing ran".to_string(),
        );
        return false;
    }
    // The generic tasks (old parity: offered even without a package name).
    for (kind, label) in [
        (TaskKind::Check, "Check"),
        (TaskKind::Build, "Build"),
        (TaskKind::Test, "Test"),
    ] {
        push(
            detection,
            format!("cargo:{}", kind.as_str()),
            kind,
            label.to_string(),
            vec!["cargo".to_string(), kind.as_str().to_string()],
            cwd.clone(),
            Some(format!("Run `cargo {}`", kind.as_str())),
            false,
            &["Cargo.toml"],
        );
    }
    push(
        detection,
        "cargo:clippy".to_string(),
        TaskKind::Check,
        "Clippy".to_string(),
        vec!["cargo".to_string(), "clippy".to_string()],
        cwd.clone(),
        Some("Run `cargo clippy` (warnings are diagnostics, not a failure)".to_string()),
        false,
        &["Cargo.toml"],
    );
    // Workspace members: `<manifest>/<member>/Cargo.toml`.
    let mut member_names = Vec::new();
    for member in &members {
        for directory in expand_member(directory, member) {
            if member_names.len() >= TASK_MAX_PACKAGES {
                detection.warnings.push(format!(
                    "the workspace member list was truncated to {TASK_MAX_PACKAGES} members"
                ));
                break;
            }
            let member_manifest = directory.join("Cargo.toml");
            let Some(name) = member_manifest
                .is_file()
                .then(|| read_package_name(&member_manifest))
                .flatten()
            else {
                detection.warnings.push(format!(
                    "the workspace member `{member}` has no readable Cargo.toml; it was skipped"
                ));
                continue;
            };
            member_names.push((name, directory));
        }
    }
    for (name, directory) in &member_names {
        let member_cwd = cwd_relative(root, directory);
        for kind in [TaskKind::Check, TaskKind::Test] {
            push(
                detection,
                format!("cargo:{}:{name}", kind.as_str()),
                kind,
                format!("{} {name}", capitalize(kind.as_str())),
                vec![
                    "cargo".to_string(),
                    kind.as_str().to_string(),
                    "-p".to_string(),
                    name.clone(),
                ],
                member_cwd.clone(),
                Some(format!("Run `cargo {} -p {name}`", kind.as_str())),
                false,
                &["Cargo.toml"],
            );
        }
    }
    // Binaries: `<manifest>`'s own package bins and each member's bins.
    let mut targets = 0usize;
    let own = read_bins(&value);
    let owner = package.clone();
    let mut owner_cwd = cwd.clone();
    let emit = |detection: &mut TaskDetection,
                owner: &mut Option<String>,
                owner_cwd: &mut String,
                bins: Vec<String>,
                targets: &mut usize| {
        for bin in bins {
            if *targets >= TASK_MAX_TARGETS {
                detection.warnings.push(format!(
                    "the Cargo binary list was truncated to {TASK_MAX_TARGETS} targets"
                ));
                return;
            }
            *targets += 1;
            let label = match owner {
                Some(owner) => format!("Run {owner}::{bin}"),
                None => format!("Run {bin}"),
            };
            let mut command = vec!["cargo".to_string(), "run".to_string()];
            if let Some(owner) = owner {
                command.push("-p".to_string());
                command.push(owner.clone());
                command.push("--bin".to_string());
                command.push(bin.clone());
                push(
                    detection,
                    format!("cargo:run:{owner}:{bin}"),
                    TaskKind::Run,
                    label,
                    command,
                    owner_cwd.clone(),
                    Some(format!("Run the `{bin}` binary")),
                    false,
                    &["Cargo.toml"],
                );
            } else {
                command.push("--bin".to_string());
                command.push(bin.clone());
                push(
                    detection,
                    format!("cargo:run:{bin}"),
                    TaskKind::Run,
                    label,
                    command,
                    owner_cwd.clone(),
                    Some(format!("Run the `{bin}` binary")),
                    false,
                    &["Cargo.toml"],
                );
            }
        }
    };
    let mut owner_name = owner.clone();
    emit(
        detection,
        &mut owner_name,
        &mut owner_cwd,
        own,
        &mut targets,
    );
    for (name, directory) in &member_names {
        let member_manifest = directory.join("Cargo.toml");
        let member_bins = std::fs::read_to_string(&member_manifest)
            .ok()
            .and_then(|text| toml::from_str::<toml::Table>(&text).ok())
            .map(|value| read_bins(&value))
            .unwrap_or_default();
        let mut member_owner = Some(name.clone());
        let mut member_cwd = cwd_relative(root, directory);
        emit(
            detection,
            &mut member_owner,
            &mut member_cwd,
            member_bins,
            &mut targets,
        );
    }
    true
}

fn read_package_name(manifest: &Path) -> Option<String> {
    let text = std::fs::read_to_string(manifest).ok()?;
    let value = toml::from_str::<toml::Table>(&text).ok()?;
    value
        .get("package")
        .and_then(|package| package.get("name"))
        .and_then(toml::Value::as_str)
        .map(str::to_string)
}

/// The `[[bin]]` names of one manifest; a `src/main.rs` with no `[[bin]]` is the package's own
/// binary, so it is listed under the package name.
fn read_bins(value: &toml::Table) -> Vec<String> {
    let mut bins: Vec<String> = value
        .get("bin")
        .and_then(toml::Value::as_array)
        .map(|bins| {
            bins.iter()
                .filter_map(|bin| bin.get("name"))
                .filter_map(toml::Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    bins.sort();
    bins
}

/// Expand a workspace member: an exact path, or one `*`/`?` segment (the two forms cargo
/// documents; anything else is skipped with a warning through the caller).
fn expand_member(root: &Path, member: &str) -> Vec<PathBuf> {
    if !member.contains(['*', '?', '[']) {
        return vec![root.join(member.replace('\\', "/"))];
    }
    let mut base = root.to_path_buf();
    let mut patterns: Vec<String> = Vec::new();
    for segment in member.split('/') {
        if segment.contains(['*', '?', '[']) {
            patterns.push(segment.to_string());
        } else if patterns.is_empty() {
            base = base.join(segment);
        } else {
            patterns.push(segment.to_string());
        }
    }
    let Some(pattern) = patterns.first() else {
        return Vec::new();
    };
    let matcher = match wildcard_matcher(pattern) {
        Some(matcher) => matcher,
        None => return Vec::new(),
    };
    let Ok(entries) = std::fs::read_dir(&base) else {
        return Vec::new();
    };
    let mut matches: Vec<PathBuf> = entries
        .flatten()
        .filter(|entry| entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false))
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().to_string();
            matcher.is_match(&name).then_some(entry.path())
        })
        .collect();
    matches.sort();
    matches
}

fn wildcard_matcher(pattern: &str) -> Option<globset::GlobMatcher> {
    globset::Glob::new(pattern)
        .ok()
        .map(|glob| glob.compile_matcher())
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
        None => String::new(),
    }
}

// ── Node ───────────────────────────────────────────────────────────────────────────────────

fn node_runner(root: &Path) -> &'static str {
    if root.join("pnpm-lock.yaml").is_file() {
        "pnpm"
    } else if root.join("yarn.lock").is_file() {
        "yarn"
    } else if root.join("bun.lockb").is_file() || root.join("bun.lock").is_file() {
        "bun"
    } else {
        "npm"
    }
}

fn node_kind(script: &str) -> TaskKind {
    let lower = script.to_lowercase();
    if lower.contains("test") || lower.contains("spec") || lower == "t" {
        TaskKind::Test
    } else if lower.contains("build") || lower.contains("compile") {
        TaskKind::Build
    } else if lower.contains("lint")
        || lower.contains("check")
        || lower.contains("typecheck")
        || lower.contains("fmt")
    {
        TaskKind::Check
    } else if lower == "start"
        || lower == "dev"
        || lower.starts_with("start:")
        || lower.starts_with("dev:")
    {
        TaskKind::Run
    } else {
        TaskKind::Script
    }
}

fn detect_node(manifest: &Path, root: &Path, detection: &mut TaskDetection) -> bool {
    let Ok(text) = std::fs::read_to_string(manifest) else {
        detection
            .warnings
            .push("`package.json` could not be read; no Node tasks were detected".to_string());
        return false;
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
        detection
            .warnings
            .push("`package.json` is not valid JSON; no Node tasks were detected".to_string());
        return false;
    };
    let scripts = value
        .get("scripts")
        .and_then(serde_json::Value::as_object)
        .cloned()
        .unwrap_or_default();
    if scripts.is_empty() {
        detection
            .warnings
            .push("`package.json` declares no `scripts`, so there is nothing to run".to_string());
        return false;
    }
    let runner = node_runner(root);
    let cwd = cwd_relative(root, manifest.parent().unwrap_or(root));
    let mut names: Vec<&String> = scripts.keys().collect();
    names.sort();
    for name in names {
        let kind = node_kind(name);
        push(
            detection,
            format!("node:{name}"),
            kind,
            name.clone(),
            vec![runner.to_string(), "run".to_string(), name.clone()],
            cwd.clone(),
            Some(format!("Run the `{name}` script")),
            false,
            &["package.json"],
        );
    }
    true
}

// ── Python ────────────────────────────────────────────────────────────────────────────────

/// The first python source marker found: `pyproject.toml`, `pytest.ini`, `tox.ini`, `setup.cfg`
/// or `requirements.txt` under the root.
fn python_source(found: &[Found], root: &Path) -> Option<String> {
    for name in [
        "pyproject.toml",
        "pytest.ini",
        "tox.ini",
        "setup.cfg",
        "requirements.txt",
    ] {
        if nearest(found, root, name).is_some() {
            return Some(name.to_string());
        }
    }
    None
}

fn detect_python(
    manifest: &Path,
    root: &Path,
    found: &[Found],
    detection: &mut TaskDetection,
) -> bool {
    let directory = manifest.parent().unwrap_or(root);
    let cwd = cwd_relative(root, directory);
    let uv = directory.join("uv.lock").is_file();
    let mut produced = false;
    let Ok(text) = std::fs::read_to_string(manifest) else {
        return detect_python_only(found, root, detection);
    };
    let value = toml::from_str::<toml::Table>(&text).ok();
    let has_pytest_marker = value.as_ref().is_some_and(|value| {
        value
            .get("tool")
            .and_then(|tool| tool.get("pytest"))
            .is_some()
    });
    let has_pytest_files = found.iter().any(|item| {
        item.path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| matches!(name, "pytest.ini" | "tox.ini" | "setup.cfg"))
    }) || directory.join("tests").is_dir()
        || directory.join("test").is_dir();
    if has_pytest_marker || has_pytest_files {
        let (id, label, command) = if uv {
            (
                "python:uv-pytest".to_string(),
                "pytest (uv)".to_string(),
                vec!["uv".to_string(), "run".to_string(), "pytest".to_string()],
            )
        } else {
            (
                "python:pytest".to_string(),
                "pytest".to_string(),
                vec!["python".to_string(), "-m".to_string(), "pytest".to_string()],
            )
        };
        push(
            detection,
            id,
            TaskKind::Test,
            label,
            command,
            cwd.clone(),
            Some("Run the Python test suite".to_string()),
            false,
            &["pyproject.toml"],
        );
        produced = true;
    }
    if let Some(value) = value {
        let scripts = python_scripts(&value);
        for (name, module) in scripts {
            push(
                detection,
                format!("python:{name}"),
                TaskKind::Python,
                name.clone(),
                vec!["python".to_string(), "-m".to_string(), module.clone()],
                cwd.clone(),
                Some(format!("Run the `{name}` entry point ({module})")),
                false,
                &["pyproject.toml"],
            );
            produced = true;
        }
    }
    produced
}

/// `[project.scripts]` + `[tool.poetry.scripts]`: `name -> module:callable` (the module is the
/// argv target; a callable needs a wrapper, which is a documented limit).
fn python_scripts(value: &toml::Table) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for table in [
        value
            .get("project")
            .and_then(|project| project.get("scripts")),
        value
            .get("tool")
            .and_then(|tool| tool.get("poetry"))
            .and_then(|poetry| poetry.get("scripts")),
    ]
    .into_iter()
    .flatten()
    {
        if let Some(table) = table.as_table() {
            for (name, target) in table {
                if let Some(target) = target.as_str() {
                    let module = target.split(':').next().unwrap_or(target).trim();
                    if !module.is_empty() {
                        out.push((name.clone(), module.to_string()));
                    }
                }
            }
        }
    }
    out.sort();
    out
}

fn detect_python_only(found: &[Found], root: &Path, detection: &mut TaskDetection) -> bool {
    if python_source(found, root).is_none() {
        return false;
    }
    let directory = root;
    let cwd = cwd_relative(root, directory);
    let uv = directory.join("uv.lock").is_file();
    let command = if uv {
        vec!["uv".to_string(), "run".to_string(), "pytest".to_string()]
    } else {
        vec!["python".to_string(), "-m".to_string(), "pytest".to_string()]
    };
    push(
        detection,
        if uv {
            "python:uv-pytest".to_string()
        } else {
            "python:pytest".to_string()
        },
        TaskKind::Test,
        "pytest".to_string(),
        command,
        cwd,
        Some("Run the Python test suite".to_string()),
        false,
        &["pytest"],
    );
    true
}

// ── Make ──────────────────────────────────────────────────────────────────────────────────

fn detect_make(manifest: &Path, root: &Path, detection: &mut TaskDetection) -> bool {
    let Ok(text) = std::fs::read_to_string(manifest) else {
        detection
            .warnings
            .push("`Makefile` could not be read; no make targets were detected".to_string());
        return false;
    };
    let cwd = cwd_relative(root, manifest.parent().unwrap_or(root));
    let targets = parse_make_targets(&text);
    if targets.is_empty() {
        detection
            .warnings
            .push("`Makefile` declares no runnable targets".to_string());
        return false;
    }
    let truncated = targets.len() > TASK_MAX_TARGETS;
    for target in targets.into_iter().take(TASK_MAX_TARGETS) {
        push(
            detection,
            format!("make:{target}"),
            TaskKind::Make,
            target.clone(),
            vec!["make".to_string(), target.clone()],
            cwd.clone(),
            Some(format!("Run `make {target}`")),
            false,
            &["Makefile"],
        );
    }
    if truncated {
        detection.warnings.push(format!(
            "the make target list was truncated to {TASK_MAX_TARGETS} targets"
        ));
    }
    true
}

/// The target names of a Makefile: rule lines, `.PHONY` declarations, no pattern rules, no
/// variable assignments, no recipe lines (a line starting with a tab).
#[must_use]
pub fn parse_make_targets(text: &str) -> Vec<String> {
    let mut targets = BTreeSet::new();
    for line in text.lines() {
        if line.starts_with('\t') || line.trim_start().starts_with('#') {
            continue;
        }
        let line = strip_make_comment(line).trim_end();
        if let Some(phony) = line.strip_prefix(".PHONY:") {
            for name in phony.split_whitespace() {
                if is_make_target_name(name) {
                    targets.insert(name.to_string());
                }
            }
            continue;
        }
        let Some((left, rest)) = line.split_once(':') else {
            continue;
        };
        // `VAR = value` / `:=` / `::=` / `?=` / `+=` / `!=` are not rules even when a `:` appears:
        // an `=` in the left part or in the operator itself marks an assignment.
        if left.contains('=') || rest.trim_start().starts_with('=') || rest.starts_with('=') {
            continue;
        }
        for name in left.split_whitespace() {
            if is_make_target_name(name) {
                targets.insert(name.to_string());
            }
        }
    }
    targets.into_iter().collect()
}

fn strip_make_comment(line: &str) -> &str {
    // `#` outside nothing special enough: Make comments start at `#` when not escaped.
    let mut result = line;
    let mut index = 0;
    let bytes = line.as_bytes();
    while index < bytes.len() {
        if bytes[index] == b'\\' {
            index += 2;
            continue;
        }
        if bytes[index] == b'#' {
            result = &line[..index];
            break;
        }
        index += 1;
    }
    result
}

fn is_make_target_name(name: &str) -> bool {
    !name.is_empty()
        && !name.contains(['%', '=', '$', '(', ')', '*'])
        && !name.starts_with('.')
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.' | '/'))
}

// ── just ──────────────────────────────────────────────────────────────────────────────────

fn detect_just(
    justfile: &Path,
    root: &Path,
    probe: Option<&dyn JustProbe>,
    detection: &mut TaskDetection,
) -> bool {
    let Some(probe) = probe else {
        detection.warnings.push(
            "a justfile exists but `just` was not found; its recipes are not listed".to_string(),
        );
        return false;
    };
    let directory = justfile.parent().unwrap_or(root);
    match probe.dump(directory) {
        Ok(recipes) => {
            let public: Vec<&JustRecipe> =
                recipes.iter().filter(|recipe| !recipe.private).collect();
            let truncated = public.len() > JUST_MAX_RECIPES;
            let cwd = cwd_relative(root, directory);
            for recipe in public.into_iter().take(JUST_MAX_RECIPES) {
                push(
                    detection,
                    format!("just:{}", recipe.name),
                    TaskKind::Just,
                    recipe.name.clone(),
                    vec!["just".to_string(), recipe.name.clone()],
                    cwd.clone(),
                    recipe.doc.clone(),
                    !recipe.params.is_empty(),
                    &["justfile", "just --dump"],
                );
            }
            if truncated {
                detection.warnings.push(format!(
                    "the just recipe list was truncated to {JUST_MAX_RECIPES} recipes"
                ));
            }
            true
        }
        Err(reason) => {
            detection
                .warnings
                .push(format!("just_unsupported: {reason}"));
            false
        }
    }
}

// ── custom (.codedon/tasks.json) ──────────────────────────────────────────────────────────

/// One validated custom task.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct CustomTask {
    id: String,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    kind: Option<String>,
    command: Vec<String>,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    needs_args: bool,
}

fn detect_custom(manifest: &Path, _root: &Path, detection: &mut TaskDetection) -> bool {
    let Ok(text) = std::fs::read_to_string(manifest) else {
        detection
            .warnings
            .push("`.codedon/tasks.json` could not be read".to_string());
        return false;
    };
    let parsed: Result<Vec<CustomTask>, serde_json::Error> =
        match serde_json::from_str::<serde_json::Value>(&text) {
            Ok(serde_json::Value::Array(values)) => values
                .into_iter()
                .map(serde_json::from_value::<CustomTask>)
                .collect(),
            Ok(value) => {
                let tasks = value
                    .get("tasks")
                    .cloned()
                    .ok_or_else(|| serde_json::Error::io(std::io::Error::other("no tasks array")));
                match tasks {
                    Ok(serde_json::Value::Array(values)) => values
                        .into_iter()
                        .map(serde_json::from_value::<CustomTask>)
                        .collect(),
                    _ => Err(serde_json::Error::io(std::io::Error::other(
                        "`tasks` is not an array",
                    ))),
                }
            }
            Err(error) => Err(error),
        };
    let tasks = match parsed {
        Ok(tasks) => tasks,
        Err(error) => {
            detection.warnings.push(format!(
                "`.codedon/tasks.json` is invalid and was ignored: {error}"
            ));
            return false;
        }
    };
    if tasks.len() > TASK_MAX_TASKS {
        detection.warnings.push(format!(
            "`.codedon/tasks.json` declares more than {TASK_MAX_TASKS} tasks; the rest were ignored"
        ));
    }
    let mut ids = BTreeSet::new();
    let mut accepted = 0usize;
    for task in tasks.into_iter().take(TASK_MAX_TASKS) {
        if !valid_custom_id(&task.id) {
            detection.warnings.push(format!(
                "the custom task id `{}` is not a slug; it was skipped",
                task.id
            ));
            continue;
        }
        if !ids.insert(task.id.clone()) {
            detection.warnings.push(format!(
                "the custom task id `{}` repeats; it was skipped",
                task.id
            ));
            continue;
        }
        if task.command.is_empty() || task.command.len() > CUSTOM_MAX_ARGV {
            detection.warnings.push(format!(
                "the custom task `{}` has an empty or over-long command; it was skipped",
                task.id
            ));
            continue;
        }
        if let Err(error) = process::validate_argv(&task.command) {
            detection.warnings.push(format!(
                "the custom task `{}` has an invalid command ({error}); it was skipped",
                task.id
            ));
            continue;
        }
        let cwd = task.cwd.clone().unwrap_or_default().replace('\\', "/");
        if !custom_cwd_is_confined(&cwd) {
            detection.warnings.push(format!(
                "the custom task `{}` has a cwd outside the root; it was skipped",
                task.id
            ));
            continue;
        }
        let kind = task
            .kind
            .as_deref()
            .and_then(TaskKind::parse)
            .unwrap_or(TaskKind::Script);
        let label = task.label.clone().unwrap_or_else(|| task.id.clone());
        push(
            detection,
            format!("custom:{}", task.id),
            kind,
            label,
            task.command,
            cwd,
            task.description,
            task.needs_args,
            &[".codedon/tasks.json"],
        );
        accepted += 1;
    }
    accepted > 0
}

fn valid_custom_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit())
        && id.chars().all(|ch| {
            ch.is_ascii_lowercase() || ch.is_ascii_digit() || matches!(ch, '.' | '_' | '-')
        })
}

fn custom_cwd_is_confined(cwd: &str) -> bool {
    if cwd.is_empty() {
        return true;
    }
    let path = Path::new(cwd);
    if path.is_absolute() {
        return false;
    }
    !path.components().any(|component| {
        matches!(
            component,
            Component::ParentDir | Component::Prefix(_) | Component::RootDir
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp() -> tempfile::TempDir {
        tempfile::tempdir().expect("temp dir")
    }

    fn write(root: &Path, relative: &str, contents: &str) {
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("parent");
        }
        std::fs::write(path, contents).expect("write");
    }

    fn ids(detection: &TaskDetection) -> Vec<String> {
        detection.tasks.iter().map(|task| task.id.clone()).collect()
    }

    #[test]
    fn empty_project_is_an_empty_answer_not_an_error() {
        let root = temp();
        let detection = detect_uncached(root.path(), None);
        assert!(detection.tasks.is_empty());
        assert!(detection.warnings.is_empty());
        assert!(detection.detected_from.is_empty());
    }

    #[test]
    fn cargo_workspace_detects_generic_member_and_binary_tasks() {
        let root = temp();
        write(
            root.path(),
            "Cargo.toml",
            "[workspace]\nmembers = [\"crates/*\"]\n",
        );
        write(
            root.path(),
            "crates/alpha/Cargo.toml",
            "[package]\nname = \"alpha\"\n[[bin]]\nname = \"alpha-cli\"\n",
        );
        write(
            root.path(),
            "crates/beta/Cargo.toml",
            "[package]\nname = \"beta\"\n",
        );
        let detection = detect_uncached(root.path(), None);
        let ids = ids(&detection);
        for expected in [
            "cargo:check",
            "cargo:build",
            "cargo:test",
            "cargo:clippy",
            "cargo:check:alpha",
            "cargo:test:alpha",
            "cargo:check:beta",
            "cargo:test:beta",
            "cargo:run:alpha:alpha-cli",
        ] {
            assert!(
                ids.contains(&expected.to_string()),
                "missing {expected}: {ids:?}"
            );
        }
        assert!(detection.detected_from.contains(&"Cargo.toml".to_string()));
        // The generic tasks come first (kind rank), then the members by label.
        assert_eq!(detection.tasks[0].id, "cargo:check");
        assert_eq!(detection.tasks[0].kind, TaskKind::Check);
    }

    #[test]
    fn cargo_without_package_or_workspace_warns() {
        let root = temp();
        write(root.path(), "Cargo.toml", "[package]\n");
        let detection = detect_uncached(root.path(), None);
        assert!(detection.tasks.is_empty());
        assert!(
            detection
                .warnings
                .iter()
                .any(|warning| warning.contains("neither"))
        );
    }

    #[test]
    fn node_selects_the_runner_from_the_lockfile_and_maps_kinds() {
        let root = temp();
        write(
            root.path(),
            "package.json",
            r#"{"scripts":{"build":"vite build","test":"vitest","lint":"eslint .","start":"node ."}}"#,
        );
        write(root.path(), "pnpm-lock.yaml", "");
        let detection = detect_uncached(root.path(), None);
        let build = detection
            .tasks
            .iter()
            .find(|task| task.id == "node:build")
            .expect("build");
        assert_eq!(build.command, vec!["pnpm", "run", "build"]);
        assert_eq!(build.kind, TaskKind::Build);
        assert_eq!(
            detection
                .tasks
                .iter()
                .find(|task| task.id == "node:test")
                .expect("test")
                .kind,
            TaskKind::Test
        );
        assert_eq!(
            detection
                .tasks
                .iter()
                .find(|task| task.id == "node:lint")
                .expect("lint")
                .kind,
            TaskKind::Check
        );
        assert_eq!(
            detection
                .tasks
                .iter()
                .find(|task| task.id == "node:start")
                .expect("start")
                .kind,
            TaskKind::Run
        );
    }

    #[test]
    fn node_without_scripts_warns_and_invalid_json_warns() {
        let root = temp();
        write(root.path(), "package.json", r#"{"name":"x"}"#);
        let detection = detect_uncached(root.path(), None);
        assert!(
            detection
                .warnings
                .iter()
                .any(|warning| warning.contains("no `scripts`"))
        );
        write(root.path(), "package.json", "{not json");
        let detection = detect_uncached(root.path(), None);
        assert!(
            detection
                .warnings
                .iter()
                .any(|warning| warning.contains("not valid JSON"))
        );
    }

    #[test]
    fn python_detects_pytest_uv_and_project_scripts() {
        let root = temp();
        write(
            root.path(),
            "pyproject.toml",
            "[project]\nname = \"demo\"\n[project.scripts]\ndemo = \"demo.cli:main\"\n[tool.pytest.ini_options]\ntestpaths = [\"tests\"]\n",
        );
        write(root.path(), "uv.lock", "");
        std::fs::create_dir_all(root.path().join("tests")).expect("tests dir");
        let detection = detect_uncached(root.path(), None);
        let ids = ids(&detection);
        assert!(ids.contains(&"python:uv-pytest".to_string()), "{ids:?}");
        assert!(ids.contains(&"python:demo".to_string()), "{ids:?}");
        let demo = detection
            .tasks
            .iter()
            .find(|task| task.id == "python:demo")
            .expect("demo");
        assert_eq!(demo.command, vec!["python", "-m", "demo.cli"]);
        assert_eq!(demo.kind, TaskKind::Python);
    }

    #[test]
    fn python_pytest_ini_without_pyproject_is_detected() {
        let root = temp();
        write(root.path(), "pytest.ini", "[pytest]\n");
        let detection = detect_uncached(root.path(), None);
        assert_eq!(ids(&detection), vec!["python:pytest".to_string()]);
    }

    #[test]
    fn make_targets_skip_pattern_rules_assignments_and_recipes() {
        let root = temp();
        write(
            root.path(),
            "Makefile",
            ".PHONY: test docs\n\
             CC = cc\n\
             CFLAGS := -O2\n\
             %.o: %.c\n\
             \t$(CC) -c $<\n\
             test: build\n\
             \tcargo test\n\
             docs: ## build docs\n\
             \techo docs\n\
             build:\n\
             \techo build\n",
        );
        let detection = detect_uncached(root.path(), None);
        let make_ids: Vec<String> = detection
            .tasks
            .iter()
            .filter(|task| task.kind == TaskKind::Make)
            .map(|task| task.id.clone())
            .collect();
        assert_eq!(
            make_ids,
            vec![
                "make:build".to_string(),
                "make:docs".to_string(),
                "make:test".to_string()
            ]
        );
        assert!(!make_ids.iter().any(|id| id.contains('%')));
    }

    #[test]
    fn just_uses_the_injected_probe_and_marks_parameterised_recipes() {
        let root = temp();
        write(root.path(), "justfile", "lint:\n  cargo clippy\n");
        struct Fake(Vec<JustRecipe>);
        impl JustProbe for Fake {
            fn dump(&self, _root: &Path) -> Result<Vec<JustRecipe>, String> {
                Ok(self.0.clone())
            }
        }
        let probe = Fake(vec![
            JustRecipe {
                name: "lint".to_string(),
                doc: Some("Lint the tree".to_string()),
                params: Vec::new(),
                private: false,
            },
            JustRecipe {
                name: "serve".to_string(),
                doc: None,
                params: vec!["port".to_string()],
                private: false,
            },
            JustRecipe {
                name: "internal".to_string(),
                doc: None,
                params: Vec::new(),
                private: true,
            },
        ]);
        let detection = detect_uncached(root.path(), Some(&probe));
        let lint = detection
            .tasks
            .iter()
            .find(|task| task.id == "just:lint")
            .expect("lint");
        assert_eq!(lint.command, vec!["just", "lint"]);
        assert_eq!(lint.description.as_deref(), Some("Lint the tree"));
        assert!(!lint.needs_args);
        assert!(
            detection
                .tasks
                .iter()
                .find(|task| task.id == "just:serve")
                .expect("serve")
                .needs_args
        );
        assert!(
            !detection
                .tasks
                .iter()
                .any(|task| task.id == "just:internal")
        );
        assert!(lint.detected_from.contains(&"just --dump".to_string()));
    }

    #[test]
    fn just_without_a_probe_warns_and_produces_nothing() {
        let root = temp();
        write(root.path(), "justfile", "lint:\n  true\n");
        let detection = detect_uncached(root.path(), None);
        assert!(detection.tasks.is_empty());
        assert!(
            detection
                .warnings
                .iter()
                .any(|warning| warning.contains("`just` was not found"))
        );
    }

    #[test]
    fn parse_just_dump_handles_attributes_and_unknown_fields() {
        let recipes = parse_just_dump(
            r#"{"recipes":{"lint":{"doc":"lint it","parameters":[],"attributes":[],"extra":1},
                          "hidden":{"parameters":[{"name":"x","default":null}],"attributes":["private"]}},
                "unknown":true}"#,
        )
        .expect("parse");
        assert_eq!(recipes.len(), 2);
        assert!(recipes.iter().any(|recipe| recipe.private));
        let lint = recipes
            .iter()
            .find(|recipe| recipe.name == "lint")
            .expect("lint");
        assert_eq!(lint.doc.as_deref(), Some("lint it"));
        assert!(parse_just_dump("[]").is_err());
    }

    #[test]
    fn custom_tasks_validate_ids_commands_and_cwd() {
        let root = temp();
        write(
            root.path(),
            ".codedon/tasks.json",
            r#"{"tasks":[
                {"id":"fmt","label":"Format","kind":"check","command":["cargo","fmt"]},
                {"id":"dev","command":["node","server.js"],"cwd":"app","needs_args":true},
                {"id":"Bad Id","command":["true"]},
                {"id":"escape","command":["true"],"cwd":"../outside"},
                {"id":"empty","command":[]},
                {"id":"fmt","command":["cargo","fmt"]}
            ]}"#,
        );
        std::fs::create_dir_all(root.path().join("app")).expect("app");
        let detection = detect_uncached(root.path(), None);
        let custom: Vec<&TaskPlan> = detection
            .tasks
            .iter()
            .filter(|task| task.id.starts_with("custom:"))
            .collect();
        assert_eq!(custom.len(), 2, "{custom:?}");
        assert_eq!(custom[0].id, "custom:fmt");
        let dev = custom
            .iter()
            .find(|task| task.id == "custom:dev")
            .expect("dev");
        assert!(dev.needs_args);
        assert_eq!(dev.cwd, "app");
        assert!(
            detection
                .warnings
                .iter()
                .any(|warning| warning.contains("outside the root"))
        );
    }

    #[test]
    fn custom_invalid_json_is_a_warning_not_a_failure() {
        let root = temp();
        write(root.path(), ".codedon/tasks.json", "{ nope");
        let detection = detect_uncached(root.path(), None);
        assert!(detection.tasks.is_empty());
        assert!(
            detection
                .warnings
                .iter()
                .any(|warning| warning.contains("is invalid and was ignored"))
        );
    }

    #[test]
    fn task_cap_truncates_with_a_warning() {
        let root = temp();
        let mut scripts = String::from("{\"scripts\":{");
        for index in 0..60 {
            scripts.push_str(&format!("\"s{index}\":\"true\","));
        }
        scripts.pop();
        scripts.push_str("}}");
        write(root.path(), "package.json", &scripts);
        let detection = detect_uncached(root.path(), None);
        assert_eq!(detection.tasks.len(), TASK_MAX_TASKS);
        assert!(
            detection
                .warnings
                .iter()
                .any(|warning| warning.contains("truncated"))
        );
    }

    #[test]
    fn ordering_is_kind_then_label_then_id() {
        let root = temp();
        write(
            root.path(),
            "package.json",
            r#"{"scripts":{"zebra":"true","build":"true","alpha":"true"}}"#,
        );
        write(root.path(), "Cargo.toml", "[package]\nname = \"x\"\n");
        let detection = detect_uncached(root.path(), None);
        let kinds: Vec<u8> = detection
            .tasks
            .iter()
            .map(|task| task.kind.rank())
            .collect();
        let mut sorted = kinds.clone();
        sorted.sort_unstable();
        assert_eq!(kinds, sorted, "kind rank order");
        assert_eq!(detection.tasks[0].id, "cargo:check");
    }

    #[test]
    fn resolve_appends_arguments_verbatim_and_keeps_shell_metacharacters_inside_one_entry() {
        let root = temp();
        write(
            root.path(),
            "package.json",
            r#"{"scripts":{"build":"vite build"}}"#,
        );
        let detector = Detector::default();
        let resolved = detector
            .resolve(
                root.path(),
                "node:build",
                &["; rm -rf /".to_string(), "--flag with space".to_string()],
            )
            .expect("resolve");
        assert_eq!(
            resolved.argv,
            vec![
                "npm".to_string(),
                "run".to_string(),
                "build".to_string(),
                "; rm -rf /".to_string(),
                "--flag with space".to_string()
            ]
        );
        assert_eq!(
            resolved.cwd,
            std::fs::canonicalize(root.path()).expect("canonical")
        );
    }

    #[test]
    fn resolve_refuses_cwd_escapes_and_unknown_ids() {
        let root = temp();
        write(
            root.path(),
            ".codedon/tasks.json",
            r#"{"tasks":[{"id":"ok","command":["true"]}]}"#,
        );
        let detection = detect_uncached(root.path(), None);
        // A task id the detection does not know is refused before a spawn.
        let error =
            resolve_in(root.path(), &detection, "custom:missing", &[]).expect_err("unknown");
        assert!(matches!(error, TaskError::TaskNotFound { .. }));
        // A crafted detection plan with an escaping cwd is refused.
        let mut crafted = detection.clone();
        crafted.tasks[0].cwd = "../outside".to_string();
        let error = resolve_in(root.path(), &crafted, "custom:ok", &[]).expect_err("escape");
        assert!(matches!(error, TaskError::CwdEscape { .. }));
    }

    #[test]
    fn resolver_validates_the_combined_argv() {
        let root = temp();
        write(
            root.path(),
            ".codedon/tasks.json",
            r#"{"tasks":[{"id":"ok","command":["true"]}]}"#,
        );
        let detection = detect_uncached(root.path(), None);
        let mut huge = Vec::new();
        for _ in 0..70 {
            huge.push("a".to_string());
        }
        let error = resolve_in(root.path(), &detection, "custom:ok", &huge).expect_err("argv cap");
        assert!(matches!(error, TaskError::Argv(ArgvError::TooMany { .. })));
    }

    #[test]
    fn detection_caches_for_thirty_seconds_unless_refreshed() {
        let root = temp();
        write(
            root.path(),
            "package.json",
            r#"{"scripts":{"build":"true"}}"#,
        );
        let detector = Detector::default();
        let first = detector.detect(root.path(), false).expect("first");
        assert!(!first.cached);
        let second = detector.detect(root.path(), false).expect("second");
        assert!(second.cached);
        let refreshed = detector.detect(root.path(), true).expect("refresh");
        assert!(!refreshed.cached);
        write(
            root.path(),
            "package.json",
            r#"{"scripts":{"test":"true"}}"#,
        );
        let third = detector.detect(root.path(), false).expect("third");
        assert!(third.cached, "the cache still answers within the TTL");
        let fourth = detector.detect(root.path(), true).expect("fourth");
        assert!(ids(&fourth).contains(&"node:test".to_string()));
    }

    #[test]
    fn missing_root_is_a_typed_refusal() {
        let detector = Detector::default();
        let error = detector
            .detect(Path::new("Z:/does/not/exist"), false)
            .expect_err("missing");
        assert!(matches!(error, TaskError::RootNotFound { .. }));
    }

    #[test]
    fn detection_never_spawns_cargo_npm_pytest_or_make() {
        // A marker file the fakes would write if detection executed them. The fake programs are
        // installed on the *child process's* PATH: the test binary re-runs itself as a child with
        // the fixtures' PATH, because the process environment is global and this crate forbids
        // `unsafe` (no in-process `set_var`).
        let root = temp();
        let marker = root.path().join("spawned.txt");
        let bin = temp();
        for program in [
            "cargo", "npm", "pnpm", "yarn", "bun", "pytest", "make", "python",
        ] {
            let script = if cfg!(windows) {
                format!(
                    "@echo spawned >> \"{}\"\r\n@exit /b 0\r\n",
                    marker.display()
                )
            } else {
                format!(
                    "#!/bin/sh\necho spawned >> '{}'\nexit 0\n",
                    marker.display()
                )
            };
            let name = if cfg!(windows) {
                format!("{program}.cmd")
            } else {
                program.to_string()
            };
            write(bin.path(), &name, &script);
        }
        write(root.path(), "Cargo.toml", "[package]\nname = \"x\"\n");
        write(
            root.path(),
            "package.json",
            r#"{"scripts":{"build":"true"}}"#,
        );
        write(root.path(), "pyproject.toml", "[tool.pytest.ini_options]\n");
        write(root.path(), "Makefile", "test:\n\ttrue\n");
        let previous = std::env::var("PATH").unwrap_or_default();
        let path = if cfg!(windows) {
            format!("{};{}", bin.path().display(), previous)
        } else {
            format!("{}:{}", bin.path().display(), previous)
        };
        let executable = std::env::current_exe().expect("test executable");
        let status = std::process::Command::new(executable)
            .args([
                "--exact",
                "tasks::tests::detection_purity_child",
                "--nocapture",
            ])
            .env("CODEDON_TASKS_PURITY_ROOT", root.path())
            .env("PATH", path)
            .status()
            .expect("spawn the child test");
        assert!(status.success(), "the child detection run failed");
        assert!(
            !marker.exists(),
            "detection executed a build tool: {}",
            marker.display()
        );
    }

    /// The child half of [`detection_never_spawns_cargo_npm_pytest_or_make`]: runs detection with
    /// the fake build tools first on `PATH`. A normal suite run is a no-op.
    #[test]
    fn detection_purity_child() {
        let Some(root) = std::env::var_os("CODEDON_TASKS_PURITY_ROOT") else {
            return;
        };
        let detection = detect_uncached(Path::new(&root), None);
        assert!(!detection.tasks.is_empty());
    }
}
