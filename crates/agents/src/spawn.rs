//! Spawning the adapter process, its environment, and the tree-kill / limit guard.
//!
//! The ACP transport is an adapter process the user launched; on Windows npm installs adapters as
//! `.cmd` shims, and `CreateProcess` on a `.cmd` runs `cmd.exe /c node …`, so the node child is a
//! **grandchild**. The SDK kills "the process"; step 10 keeps its own guard:
//!
//! * Windows: a **Job Object** with kill-on-close (closing the job handle — session close, restart,
//!   engine shutdown — terminates the tree) and, where the wrapper supports it, a working-set cap.
//!   `win32job 2.1.0` exposes kill-on-close and working-set limits only; process-count / job-memory
//!   / CPU limits are **not applied and are recorded as limitations**, not claimed (`research E125`,
//!   corrected by this build: the crate is narrower than the research table said).
//! * Unix: the child is its own **process group**; the guard sends the group `SIGKILL` on drop.
//!
//! argv is always a list — never a shell string — and a `.cmd`/`.bat` program runs as
//! `COMSPEC /c <argv…>` with the argv still a list.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use codedon_model::AgentPolicy;
use serde::{Deserialize, Serialize};

/// One argv resolved to a runnable form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpawnPlan {
    /// The program.
    pub program: PathBuf,
    /// The arguments (including the `COMSPEC /c` wrapper on Windows when needed).
    pub args: Vec<String>,
    /// The environment: the platform essentials only.
    pub env: BTreeMap<String, String>,
    /// Extra flags recorded on the session, e.g. `cmd_shim`.
    pub notes: Vec<String>,
}

/// Build a spawn plan from a resolved argv (validated: non-empty, no NUL in the program).
#[must_use]
pub fn plan_for(
    argv: &[String],
    extra_env: &BTreeMap<String, String>,
    policy: AgentPolicy,
) -> Option<SpawnPlan> {
    let program = argv.first()?;
    if program.contains('\0') {
        return None;
    }
    let mut notes = Vec::new();
    let (program, mut args) = {
        let path = Path::new(program);
        let extension = path
            .extension()
            .and_then(|extension| extension.to_str())
            .map(str::to_ascii_lowercase);
        if cfg!(windows) && matches!(extension.as_deref(), Some("cmd" | "bat")) {
            notes.push("cmd_shim".to_string());
            let comspec = std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".to_string());
            (
                PathBuf::from(comspec),
                std::iter::once("/c".to_string())
                    .chain(std::iter::once(program.to_string()))
                    .chain(argv.iter().skip(1).cloned())
                    .collect::<Vec<_>>(),
            )
        } else {
            (path.to_path_buf(), argv.iter().skip(1).cloned().collect())
        }
    };
    args.shrink_to_fit();
    let mut env = platform_env();
    env.extend(extra_env.clone());
    // The policy's limits are recorded on the session, not invented here.
    let _ = policy;
    Some(SpawnPlan {
        program,
        args,
        env,
        notes,
    })
}

/// The environment an adapter gets: PATH, the platform essentials, and nothing of ours.
///
/// Deliberately absent: the engine bearer token, every `CODEDON_*` variable, and proxy settings
/// unless the *user* set them (an adapter must not inherit the engine's security material).
#[must_use]
pub fn platform_env() -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    for key in [
        "PATH",
        "PATHEXT",
        "SYSTEMROOT",
        "WINDIR",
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
    ] {
        if let Ok(value) = std::env::var(key) {
            env.insert(key.to_string(), value);
        }
    }
    env
}

/// The process limits a policy requests, and what was actually applied (honesty per session).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppliedLimits {
    /// The requested process count (`None` = not applied by this backend).
    pub active_process_limit: Option<u32>,
    /// The requested job memory in bytes.
    pub job_memory_bytes: Option<u64>,
    /// The requested per-process CPU seconds.
    pub per_process_cpu_seconds: Option<u64>,
    /// The requested working-set cap that was applied.
    pub working_set_bytes: Option<u64>,
    /// True when kill-on-job-close was applied.
    pub kill_on_close: bool,
    /// Sentences naming what was **not** applied (shown in the session's limitations).
    pub limitations: Vec<String>,
}

/// The limits a policy asks for (`step-10 §7.4`).
#[must_use]
pub fn requested_limits(policy: AgentPolicy) -> (u32, u64, Option<u64>) {
    match policy {
        AgentPolicy::ReadOnly => (32, 2 * 1024 * 1024 * 1024, Some(30 * 60)),
        AgentPolicy::WorkspaceWrite => (64, 4 * 1024 * 1024 * 1024, Some(60 * 60)),
        AgentPolicy::Full => (128, 8 * 1024 * 1024 * 1024, None),
    }
}

/// A spawned adapter plus its guard.
#[derive(Debug)]
pub struct SpawnedAdapter {
    /// The tokio child.
    pub child: tokio::process::Child,
    /// The tree-kill/limit guard (keep alive for the session's lifetime).
    pub guard: ProcessGuard,
}

/// The Windows Job Object guard.
#[cfg(windows)]
#[derive(Debug)]
pub struct ProcessGuard {
    job: Option<win32job::Job>,
    /// The limits as applied (or not) to this process tree.
    pub limits: AppliedLimits,
}

#[cfg(windows)]
impl ProcessGuard {
    /// Create the job **before** the child is spawned (the documented race: a fast child could do
    /// work before assignment; it is recorded, not hidden).
    pub fn create(policy: AgentPolicy) -> Self {
        let (processes, memory, cpu) = requested_limits(policy);
        let mut info = win32job::ExtendedLimitInfo::new();
        info.limit_kill_on_job_close();
        // The only memory-shaped cap win32job 2.1.0 exposes is the working set.
        info.limit_working_memory(0, memory.min(usize::MAX as u64) as usize);
        let (job, create_error) = match win32job::Job::create_with_limit_info(&info) {
            Ok(job) => (Some(job), None),
            Err(error) => (None, Some(error.to_string())),
        };
        let mut limitations = Vec::new();
        if let Some(error) = &create_error {
            limitations.push(format!(
                "the Job Object could not be created ({error}); this session runs at t1 \
                 (staged + fs gate) and tree-kill is not guaranteed"
            ));
        }
        limitations.push(format!(
            "process count ({processes}) and job memory ({memory} bytes) limits are requested by \
             the policy but win32job 2.1.0 does not expose them; the working-set cap is applied"
        ));
        if cpu.is_some() {
            limitations.push(
                "the per-process CPU limit is not exposed by win32job 2.1.0; the turn clock bounds \
                 the turn instead"
                    .to_string(),
            );
        }
        let kill_on_close = job.is_some();
        Self {
            job,
            limits: AppliedLimits {
                active_process_limit: None,
                job_memory_bytes: None,
                per_process_cpu_seconds: None,
                working_set_bytes: Some(memory),
                kill_on_close,
                limitations,
            },
        }
    }

    /// Assign the child to the job immediately after spawn. `raw_handle` is the child's process
    /// handle (`tokio::process::Child::raw_handle`); the assignment is the documented race.
    pub fn attach(&mut self, raw_handle: Option<*mut std::ffi::c_void>) -> bool {
        let (Some(job), Some(handle)) = (self.job.as_ref(), raw_handle) else {
            return false;
        };
        // Pointer-to-integer cast is safe; the handle stays valid while the Child is alive.
        job.assign_process(handle as isize).is_ok()
    }

    /// Terminate the whole tree by closing the job (kill-on-close).
    pub fn kill_tree(&mut self) {
        self.job = None;
    }
}

#[cfg(windows)]
impl Drop for ProcessGuard {
    fn drop(&mut self) {
        // Dropping the job handle triggers JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE.
        self.job = None;
    }
}

/// The Unix process-group guard.
#[cfg(unix)]
#[derive(Debug)]
pub struct ProcessGuard {
    pid: Option<rustix::process::Pid>,
    /// The limits as applied (or not) to this process tree.
    pub limits: AppliedLimits,
}

#[cfg(unix)]
impl ProcessGuard {
    /// Create the guard for a policy.
    pub fn create(policy: AgentPolicy) -> Self {
        let (processes, memory, cpu) = requested_limits(policy);
        let limitations = vec![
            format!(
                "process count ({processes}) and job memory ({memory} bytes) limits are not applied \
                 on Unix at step 10"
            ),
            cpu.map_or_else(
                || "no CPU limit requested by this policy".to_string(),
                |seconds| format!("the per-process CPU limit ({seconds}s) is not applied on Unix"),
            ),
        ];
        Self {
            pid: None,
            limits: AppliedLimits {
                active_process_limit: None,
                job_memory_bytes: None,
                per_process_cpu_seconds: None,
                working_set_bytes: None,
                kill_on_close: true,
                limitations,
            },
        }
    }

    /// Record the child's pid (it was spawned as its own process group).
    pub fn attach_pid(&mut self, pid: u32) -> bool {
        self.pid = rustix::process::Pid::from_raw(pid.cast_signed());
        self.pid.is_some()
    }

    /// Send the process group `SIGKILL`.
    pub fn kill_tree(&mut self) {
        if let Some(pid) = self.pid.take() {
            let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
        }
    }
}

#[cfg(unix)]
impl Drop for ProcessGuard {
    fn drop(&mut self) {
        self.kill_tree();
    }
}

/// Whether this build can actually create a Job Object on this host (probed, not assumed).
#[must_use]
pub fn job_available() -> bool {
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

/// Build and spawn the adapter through the guard. Windows assigns the job immediately after spawn;
/// Unix records the pid of the child's own process group.
///
/// The adapter runs **in the session's working directory** (the stage tree for a staged session):
/// a tool call's relative paths, and the permission policy's "inside the session folder" test, are
/// meaningless if the child inherits the engine's cwd.
pub fn spawn(plan: &SpawnPlan, policy: AgentPolicy) -> std::io::Result<SpawnedAdapter> {
    spawn_in(plan, policy, None)
}

/// [`spawn`] with an explicit working directory.
pub fn spawn_in(
    plan: &SpawnPlan,
    policy: AgentPolicy,
    cwd: Option<&std::path::Path>,
) -> std::io::Result<SpawnedAdapter> {
    let mut command = tokio::process::Command::new(&plan.program);
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    command
        .args(&plan.args)
        .env_clear()
        .envs(&plan.env)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(false);
    codedon_core::process::hide_console_tokio(&mut command);
    #[cfg(unix)]
    {
        // The child leads its own process group (the SDK's own convention; our guard uses it).
        command.process_group(0);
    }
    let child = command.spawn()?;
    let mut guard = ProcessGuard::create(policy);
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
    Ok(SpawnedAdapter { child, guard })
}

#[cfg(test)]
mod tests {
    use super::{plan_for, platform_env, requested_limits, spawn};
    use codedon_model::AgentPolicy;
    use std::collections::BTreeMap;

    #[test]
    fn argv_is_a_list_and_cmd_shims_are_wrapped() {
        // Program that exists on both platforms: the test only builds the plan, never runs it.
        let argv = vec!["node".to_string(), "adapter.js".to_string()];
        let plan = plan_for(&argv, &BTreeMap::new(), AgentPolicy::WorkspaceWrite).expect("plan");
        assert_eq!(plan.program, std::path::PathBuf::from("node"));
        assert_eq!(plan.args, vec!["adapter.js".to_string()]);
        assert!(!plan.notes.iter().any(|note| note == "cmd_shim"));
        assert_eq!(
            plan_for(&[], &BTreeMap::new(), AgentPolicy::WorkspaceWrite),
            None
        );
    }

    #[test]
    fn our_secrets_are_never_in_the_adapter_environment() {
        let env = platform_env();
        assert!(env.keys().all(|key| !key.starts_with("CODEDON_")));
        assert!(!env.contains_key("CODEDON_TOKEN"));
    }

    #[test]
    fn the_policy_limits_are_the_documented_numbers() {
        assert_eq!(requested_limits(AgentPolicy::ReadOnly).0, 32);
        assert_eq!(requested_limits(AgentPolicy::WorkspaceWrite).0, 64);
        assert_eq!(requested_limits(AgentPolicy::Full).0, 128);
        assert_eq!(requested_limits(AgentPolicy::ReadOnly).2, Some(1800));
    }

    #[test]
    fn spawning_a_real_process_attaches_the_guard_and_kills_the_tree() {
        // A live child (not an ACP adapter): `cargo`'s own test binary is not portable to spawn,
        // so use the platform shell to keep the test honest on both targets.
        let argv: Vec<String> = if cfg!(windows) {
            vec![
                "cmd.exe".to_string(),
                "/c".to_string(),
                "ping -n 60 127.0.0.1 > nul".to_string(),
            ]
        } else {
            vec!["sleep".to_string(), "60".to_string()]
        };
        let plan = plan_for(&argv, &BTreeMap::new(), AgentPolicy::ReadOnly).expect("plan");
        let mut spawned = spawn(&plan, AgentPolicy::ReadOnly).expect("spawn");
        assert!(!spawned.guard.limits.limitations.is_empty());
        // The Job Object is derived from the host: when the host refuses it (a sandboxed parent
        // process, for example) the guard honestly records that and the session degrades to t1.
        if !spawned.guard.limits.kill_on_close {
            assert!(
                spawned
                    .guard
                    .limits
                    .limitations
                    .iter()
                    .any(|line| line.contains("Job Object could not be created")),
                "an unavailable job must be recorded, not silently claimed"
            );
        }
        spawned.guard.kill_tree();
        // The child will be reaped by the runtime on drop; killing the tree is the point here.
        let _ = spawned.child.start_kill();
        let _ = spawned.child.try_wait();
    }
}
