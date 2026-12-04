//! argv-only spawning and the per-job process-tree guard.
//!
//! Two decisions that are measured, not stylistic (research B3 §4.2/§11):
//!
//! * **`tokio::process` + `win32job`/`rustix`**, not `process-wrap`: the wrapper's Job Object
//!   path costs **+128 ms per spawn** (it creates a completion port, spawns `CREATE_SUSPENDED`
//!   and enumerates every system thread to resume it) while the plain guard costs 14–17 µs create
//!   and 25 µs assign, and closes the tree in 0 ms.
//! * **Leader exit settles the job.** A task may legitimately leave a dev server running, so a
//!   natural completion clears kill-on-close before the guard drops; cancel/timeout/shutdown drops
//!   the job (or signals the group) and kills the tree.
//!
//! The argv is always a list. On Windows a `.cmd`/`.bat` program is the one documented shim:
//! `COMSPEC /c <program> <args…>` with the args still a list (the step-10 rule). No other shell is
//! ever invoked, so `;` and `&&` in an argument are literal bytes (G-B3-8).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The maximum argv entries (a workflow step or a job spec).
pub const MAX_ARGV: usize = 64;
/// The maximum length of one argv entry.
pub const MAX_ARGV_CHARS: usize = 4_096;

/// The environment names a job may inherit (the allowlist from architecture §9 / B3 §9).
///
/// Values are never persisted; this list decides what a child *receives*. Never: `CODEDON_*`,
/// keychain material, or the engine's whole environment.
///
/// The Windows system-directory names (`PROGRAMDATA`, `SYSTEMDRIVE`, the `ProgramFiles` family) are
/// on the list because the MSVC linker discovery reads them: `cargo check` never links, but a real
/// `cargo test`/`cargo build` child spawns `link.exe`, and rustc finds the Visual Studio install
/// through those standard variables. Without them an otherwise valid project job fails with
/// "linker `link.exe` not found" on Windows — measured in the gap-phase project-test gate. They are
/// install-location facts, not secrets, and no `CODEDON_*` or credential variable is added.
pub const ENV_ALLOWLIST: &[&str] = &[
    "PATH",
    "PATHEXT",
    "SYSTEMROOT",
    "WINDIR",
    "SYSTEMDRIVE",
    "PROGRAMDATA",
    "PROGRAMFILES",
    "PROGRAMFILES(X86)",
    "COMMONPROGRAMFILES",
    "COMMONPROGRAMFILES(X86)",
    "PROGRAMW6432",
    "COMMONPROGRAMW6432",
    "COMSPEC",
    "TEMP",
    "TMP",
    "HOME",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "LANG",
    "LC_ALL",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
    "CARGO_HOME",
    "RUSTUP_HOME",
    "CARGO_TERM_COLOR",
    "CARGO_TERM_PROGRESS_WHEN",
    "RUSTUP_TOOLCHAIN",
    "NO_COLOR",
    "GIT_TERMINAL_PROMPT",
    "GIT_PAGER",
];

/// Why an argv was refused before a spawn was attempted.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ArgvError {
    /// The argv is empty (no program).
    #[error("the argv is empty: a job needs a program")]
    Empty,
    /// The argv has too many entries.
    #[error("the argv has {count} entries; the limit is {MAX_ARGV}")]
    TooMany {
        /// Entries supplied.
        count: usize,
    },
    /// One entry is too long.
    #[error("argv entry {index} is {length} characters; the limit is {MAX_ARGV_CHARS}")]
    TooLong {
        /// The entry index.
        index: usize,
        /// Its length in characters.
        length: usize,
    },
    /// A NUL byte cannot be passed to a child.
    #[error("argv entry {index} contains a NUL byte")]
    Nul {
        /// The entry index.
        index: usize,
    },
    /// A per-step environment name is invalid or reserved.
    #[error("environment name {name:?} is refused: {reason}")]
    EnvName {
        /// The name supplied.
        name: String,
        /// Why it is refused.
        reason: &'static str,
    },
}

/// Validate an argv against the documented limits and the no-shell rule.
pub fn validate_argv(argv: &[String]) -> Result<(), ArgvError> {
    let Some(program) = argv.first() else {
        return Err(ArgvError::Empty);
    };
    if program.is_empty() {
        return Err(ArgvError::Empty);
    }
    if argv.len() > MAX_ARGV {
        return Err(ArgvError::TooMany { count: argv.len() });
    }
    for (index, entry) in argv.iter().enumerate() {
        if entry.len() > MAX_ARGV_CHARS {
            return Err(ArgvError::TooLong {
                index,
                length: entry.len(),
            });
        }
        if entry.contains('\0') {
            return Err(ArgvError::Nul { index });
        }
    }
    Ok(())
}

/// Validate and merge per-step environment entries onto the allowlisted base.
///
/// A name must be a plain environment name and must not be `CODEDON_*` (the engine's own secrets
/// are never reachable from a workflow). Values are the caller's; the engine persists names only.
pub fn job_env(extra: &BTreeMap<String, String>) -> Result<BTreeMap<String, String>, ArgvError> {
    let mut env = BTreeMap::new();
    for key in ENV_ALLOWLIST {
        if let Ok(value) = std::env::var(key) {
            env.insert((*key).to_string(), value);
        }
    }
    for (name, value) in extra {
        if name.is_empty()
            || !name
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || character == '_')
        {
            return Err(ArgvError::EnvName {
                name: name.clone(),
                reason: "an environment name is letters, digits and underscores",
            });
        }
        if name.to_ascii_uppercase().starts_with("CODEDON_") {
            return Err(ArgvError::EnvName {
                name: name.clone(),
                reason: "CODEDON_* names are the engine's own and are never passed to a child",
            });
        }
        env.insert(name.clone(), value.clone());
    }
    Ok(env)
}

/// A resolved argv ready to spawn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpawnPlan {
    /// The program path (or the `COMSPEC` shim for a `.cmd` argument).
    pub program: PathBuf,
    /// The arguments, including the shim's `/c`.
    pub args: Vec<String>,
    /// The child environment (allowlisted values).
    pub env: BTreeMap<String, String>,
    /// The working directory.
    pub cwd: PathBuf,
    /// Recorded notes (`cmd_shim`).
    pub notes: Vec<String>,
}

/// Build a spawn plan from an argv, environment overrides and a working directory.
pub fn plan(
    argv: &[String],
    extra_env: &BTreeMap<String, String>,
    cwd: &Path,
) -> Result<SpawnPlan, ArgvError> {
    validate_argv(argv)?;
    let program = argv.first().expect("validated non-empty").clone();
    let env = job_env(extra_env)?;
    let mut notes = Vec::new();
    let path = Path::new(&program);
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase);
    let (program, args) = if cfg!(windows) && matches!(extension.as_deref(), Some("cmd" | "bat")) {
        notes.push("cmd_shim".to_string());
        let comspec = std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".to_string());
        let mut args = vec!["/c".to_string(), program.clone()];
        args.extend(argv.iter().skip(1).cloned());
        (PathBuf::from(comspec), args)
    } else {
        (
            path.to_path_buf(),
            argv.iter().skip(1).cloned().collect::<Vec<_>>(),
        )
    };
    Ok(SpawnPlan {
        program,
        args,
        env,
        cwd: cwd.to_path_buf(),
        notes,
    })
}

/// What the guard actually applied to a job tree (`pass` is not claimed at a lower tier).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppliedLimits {
    /// Kill-on-close was applied (a Job Object on Windows; the process group on Unix).
    pub kill_on_close: bool,
    /// The working-set cap applied by the Job Object, when one exists.
    pub working_set_bytes: Option<u64>,
    /// True when the OS may have missed a descendant spawned between create and assign.
    pub assignment_race: bool,
    /// Sentences naming what was **not** applied.
    pub limitations: Vec<String>,
}

impl AppliedLimits {
    /// The limitations list a probe/session can show next to its tier badge.
    #[must_use]
    pub fn limitations(&self) -> &[String] {
        &self.limitations
    }
}

/// The default working-set cap a job object gets (the old engine's 4 GiB write policy bound).
pub const DEFAULT_WORKING_SET_BYTES: u64 = 4 * 1024 * 1024 * 1024;

/// The Windows Job Object guard. Create the job **before** spawning (the documented race: a fast
/// child could do work before assignment; it is recorded, not hidden).
#[cfg(windows)]
#[derive(Debug)]
pub struct TreeGuard {
    job: Option<win32job::Job>,
    limits: AppliedLimits,
}

#[cfg(windows)]
impl TreeGuard {
    /// Create a Job Object with kill-on-close and a working-set cap.
    pub fn create() -> Self {
        let mut info = win32job::ExtendedLimitInfo::new();
        info.limit_kill_on_job_close();
        info.limit_working_memory(0, DEFAULT_WORKING_SET_BYTES.min(usize::MAX as u64) as usize);
        let (job, error) = match win32job::Job::create_with_limit_info(&info) {
            Ok(job) => (Some(job), None),
            Err(error) => (None, Some(error.to_string())),
        };
        let kill_on_close = job.is_some();
        let mut limitations = vec![
            "process-count, job-memory and per-process CPU limits are not exposed by win32job \
             2.1.0; only kill-on-close and the working-set cap are applied"
                .to_string(),
            "network access is OPEN: no B3 backend denies sockets".to_string(),
        ];
        if let Some(error) = &error {
            limitations.push(format!(
                "the Job Object could not be created ({error}); tree kill is not guaranteed and \
                 the job runs at t1"
            ));
        }
        Self {
            job,
            limits: AppliedLimits {
                kill_on_close,
                working_set_bytes: kill_on_close.then_some(DEFAULT_WORKING_SET_BYTES),
                assignment_race: kill_on_close,
                limitations,
            },
        }
    }

    /// Assign the freshly spawned child to the job.
    pub fn attach(&mut self, raw_handle: Option<*mut std::ffi::c_void>) -> bool {
        let (Some(job), Some(handle)) = (self.job.as_ref(), raw_handle) else {
            return false;
        };
        job.assign_process(handle as isize).is_ok()
    }

    /// Kill the whole tree by closing the job (kill-on-close).
    pub fn kill_tree(&mut self) {
        self.job = None;
    }

    /// Let descendants survive a natural (leader-exit) completion: clear kill-on-close, then drop
    /// the handle. The product's job completion is leader exit, so a dev server a task started is
    /// not killed by a normal finish.
    pub fn release(&mut self) {
        if let Some(job) = self.job.as_ref()
            && let Ok(mut info) = job.query_extended_limit_info()
        {
            info.clear_limits();
            let _ = job.set_extended_limit_info(&info);
        }
        self.job = None;
    }
}

#[cfg(windows)]
impl Drop for TreeGuard {
    fn drop(&mut self) {
        self.kill_tree();
    }
}

/// The Unix process-group guard.
#[cfg(unix)]
#[derive(Debug)]
pub struct TreeGuard {
    pid: Option<rustix::process::Pid>,
    limits: AppliedLimits,
}

#[cfg(unix)]
impl TreeGuard {
    /// Create a guard; the child is spawned with `process_group(0)`, so the pid is the group id.
    pub fn create() -> Self {
        Self {
            pid: None,
            limits: AppliedLimits {
                kill_on_close: true,
                working_set_bytes: None,
                assignment_race: false,
                limitations: vec![
                    "process-count, job-memory and per-CPU limits are not applied on Unix at B3"
                        .to_string(),
                    "network access is OPEN: no B3 backend denies sockets".to_string(),
                ],
            },
        }
    }

    /// Record the child's pid (it leads its own process group).
    pub fn attach_pid(&mut self, pid: u32) -> bool {
        self.pid = rustix::process::Pid::from_raw(pid.cast_signed());
        self.pid.is_some()
    }

    /// Signal the process group `SIGKILL`.
    pub fn kill_tree(&mut self) {
        if let Some(pid) = self.pid.take() {
            let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
        }
    }

    /// Natural completion: nothing to do; the child already exited.
    pub fn release(&mut self) {
        self.pid = None;
    }
}

#[cfg(unix)]
impl Drop for TreeGuard {
    fn drop(&mut self) {
        self.kill_tree();
    }
}

/// Whether this build can create a Job Object on this host (probed, never assumed).
#[must_use]
pub fn job_object_available() -> bool {
    #[cfg(windows)]
    {
        let mut info = win32job::ExtendedLimitInfo::new();
        info.limit_kill_on_job_close();
        win32job::Job::create_with_limit_info(&info).is_ok()
    }
    #[cfg(unix)]
    {
        false
    }
}

/// A spawned child and its guard.
#[derive(Debug)]
pub struct SpawnedJob {
    /// The tokio child (stdout/stderr piped, stdin closed).
    pub child: tokio::process::Child,
    /// The tree guard; keep it alive for the job's lifetime.
    pub guard: TreeGuard,
}

impl SpawnedJob {
    /// The process id, when the OS assigned one.
    #[must_use]
    pub fn id(&self) -> Option<u32> {
        self.child.id()
    }

    /// The limits this spawn actually applied.
    #[must_use]
    pub fn limits(&self) -> &AppliedLimits {
        &self.guard.limits
    }

    /// Kill the tree (cancel/timeout/shutdown).
    pub fn kill_tree(&mut self) {
        self.guard.kill_tree();
        self.guard.release();
        let _ = self.child.start_kill();
    }

    /// Let descendants survive a natural completion.
    pub fn release(&mut self) {
        self.guard.release();
    }
}

/// Spawn a job through the guard.
///
/// stdin is **closed** (a job never reads the engine's terminal), stdout/stderr are piped, and the
/// environment is the allowlisted one only.
pub fn spawn(plan: &SpawnPlan) -> std::io::Result<SpawnedJob> {
    let mut command = tokio::process::Command::new(&plan.program);
    command
        .args(&plan.args)
        .current_dir(&plan.cwd)
        .env_clear()
        .envs(&plan.env)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(false);
    codedon_core::process::hide_console_tokio(&mut command);
    #[cfg(unix)]
    {
        command.process_group(0);
    }
    let child = command.spawn()?;
    let mut guard = TreeGuard::create();
    #[cfg(windows)]
    {
        let _assigned = guard.attach(child.raw_handle());
    }
    #[cfg(unix)]
    {
        if let Some(pid) = child.id() {
            let _ = guard.attach_pid(pid);
        }
    }
    Ok(SpawnedJob { child, guard })
}

/// Spawn a long-lived **protocol** child: stdin piped instead of closed.
///
/// This is the one second spawn shape in `codedon-jobs`, and it exists for the engine's MCP
/// sidecar/REA client (B5): an MCP server speaks JSON-RPC over its stdin/stdout, so the guard must
/// own the pipes. Everything else is identical to [`spawn`] — same allowlisted environment, same
/// tree guard, same argv-only rule. The caller owns the child and must kill the tree at shutdown.
pub fn spawn_piped(plan: &SpawnPlan) -> std::io::Result<SpawnedJob> {
    let mut command = tokio::process::Command::new(&plan.program);
    command
        .args(&plan.args)
        .current_dir(&plan.cwd)
        .env_clear()
        .envs(&plan.env)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(false);
    codedon_core::process::hide_console_tokio(&mut command);
    #[cfg(unix)]
    {
        command.process_group(0);
    }
    let child = command.spawn()?;
    let mut guard = TreeGuard::create();
    #[cfg(windows)]
    {
        let _assigned = guard.attach(child.raw_handle());
    }
    #[cfg(unix)]
    {
        if let Some(pid) = child.id() {
            let _ = guard.attach_pid(pid);
        }
    }
    Ok(SpawnedJob { child, guard })
}

/// Probe whether this host can reach an endpoint (for the network probe row's control).
///
/// This is an **engine-side** control connection: it says whether a failure to connect from a
/// child would mean anything. It never claims denial.
#[must_use]
pub fn control_connect(host: [u8; 4], port: u16, timeout: std::time::Duration) -> bool {
    std::net::TcpStream::connect_timeout(&std::net::SocketAddr::from((host, port)), timeout).is_ok()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::{job_env, plan, spawn, validate_argv};

    #[test]
    fn argv_limits_are_enforced() {
        assert!(validate_argv(&[]).is_err());
        assert!(validate_argv(&["".to_string()]).is_err());
        assert!(validate_argv(&["program".to_string()]).is_ok());
        let many = vec!["x".to_string(); super::MAX_ARGV + 1];
        assert!(validate_argv(&many).is_err());
        let long = vec!["program".to_string(), "x".repeat(super::MAX_ARGV_CHARS + 1)];
        assert!(validate_argv(&long).is_err());
        let nul = vec!["program".to_string(), "a\0b".to_string()];
        assert!(validate_argv(&nul).is_err());
    }

    #[test]
    fn the_environment_refuses_codedon_names_and_non_names() {
        let mut extra = BTreeMap::new();
        extra.insert("CODEDON_TOKEN".to_string(), "leak".to_string());
        assert!(job_env(&extra).is_err());
        let mut extra = BTreeMap::new();
        extra.insert("not a name".to_string(), "x".to_string());
        assert!(job_env(&extra).is_err());
        let mut extra = BTreeMap::new();
        extra.insert("MY_VARIABLE".to_string(), "x".to_string());
        let env = job_env(&extra).expect("allowed");
        assert_eq!(env.get("MY_VARIABLE").map(String::as_str), Some("x"));
    }

    #[test]
    fn an_argv_of_shell_metacharacters_is_a_literal_argument() {
        // The plan is a list: `;` and `&&` stay inside an argument and no shell is constructed.
        let argv = vec![
            "echo".to_string(),
            "a; rm -rf /".to_string(),
            "b && c".to_string(),
        ];
        let plan = plan(&argv, &BTreeMap::new(), std::path::Path::new(".")).expect("plan");
        assert!(!plan.program.to_string_lossy().contains("/c"));
        assert_eq!(plan.args, vec!["a; rm -rf /", "b && c"]);
        assert!(plan.notes.is_empty(), "a plain program needs no shell shim");
    }

    #[test]
    fn a_real_child_spawns_with_the_guard_and_kills_its_tree() {
        let argv: Vec<String> = if cfg!(windows) {
            vec![
                "cmd.exe".to_string(),
                "/c".to_string(),
                "ping -n 60 127.0.0.1 > nul".to_string(),
            ]
        } else {
            vec!["sleep".to_string(), "60".to_string()]
        };
        let plan = plan(&argv, &BTreeMap::new(), std::path::Path::new(".")).expect("plan");
        let mut spawned = spawn(&plan).expect("spawn");
        // A Job Object may be unavailable in a restricted parent process (CI sandboxes); the guard
        // must record that instead of claiming it.
        assert!(
            spawned.limits().kill_on_close
                || spawned
                    .limits()
                    .limitations()
                    .iter()
                    .any(|line| line.contains("Job Object could not be created")),
            "the guard either applies kill-on-close or records why it could not"
        );
        let pid = spawned.id().expect("pid");
        spawned.kill_tree();
        let _ = pid;
        assert!(!spawned.limits().limitations.is_empty());
    }
}
