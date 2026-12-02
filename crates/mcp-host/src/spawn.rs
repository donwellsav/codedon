//! Spawning a long-lived MCP child through the jobs guard (the only spawn path in the product).
//!
//! The sidecar is a job-shaped subprocess: argv-only, scrubbed environment (the `codedon-jobs`
//! allowlist), a working directory the engine chose, stdin/stdout as the protocol pipes, and a
//! process-tree guard that kills the tree when the engine shuts down. There is no shell anywhere.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use codedon_jobs::process::{self, SpawnedJob};

use crate::{HostError, MAX_REQUEST_BYTES};

/// Everything needed to start one MCP child.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChildSpec {
    /// The argv (program + arguments), argv-only.
    pub argv: Vec<String>,
    /// The working directory (the tool's own directory or the data dir, never the user's project
    /// for a tool that writes).
    pub cwd: PathBuf,
    /// Extra allowlisted environment values (e.g. `FLOORPLAN_UNATTENDED=1` for a CLI tool).
    pub env: BTreeMap<String, String>,
    /// How many bytes of stderr to keep for diagnostics (never parsed).
    pub stderr_tail: usize,
}

impl ChildSpec {
    /// A child spec with no extra environment.
    #[must_use]
    pub fn new(argv: Vec<String>, cwd: PathBuf) -> Self {
        Self {
            argv,
            cwd,
            env: BTreeMap::new(),
            stderr_tail: 8 * 1024,
        }
    }

    /// Add one allowlisted environment value.
    #[must_use]
    pub fn with_env(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.insert(name.into(), value.into());
        self
    }
}

impl ChildSpec {
    fn plan(&self) -> Result<process::SpawnPlan, HostError> {
        process::plan(&self.argv, &self.env, &self.cwd).map_err(|error| {
            HostError::Spawn(format!("the argv was refused before a spawn: {error}"))
        })
    }
}

/// A running MCP child plus its guard and its protocol pipes.
pub struct Child {
    spec: ChildSpec,
    job: SpawnedJob,
    stderr: Option<tokio::process::ChildStderr>,
}

impl std::fmt::Debug for Child {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Child")
            .field("argv", &self.spec.argv)
            .field("pid", &self.job.id())
            .finish_non_exhaustive()
    }
}

impl Child {
    /// Spawn the child through the jobs guard and take its stdin/stdout pipes.
    pub fn spawn(spec: ChildSpec) -> Result<Self, HostError> {
        let plan = spec.plan()?;
        let mut job = process::spawn_piped(&plan)
            .map_err(|error| HostError::Spawn(format!("{}: {error}", plan.program.display())))?;
        let stderr = job.child.stderr.take();
        Ok(Self {
            spec,
            job,
            stderr: None,
        })
        .map(|mut child| {
            child.stderr = stderr;
            child
        })
    }

    /// Take the stdin/stdout pair exactly once (the transport consumes it).
    pub fn take_pipes(
        &mut self,
    ) -> Result<
        (
            tokio::process::ChildStdout,
            tokio::process::ChildStdin,
            Option<tokio::process::ChildStderr>,
        ),
        HostError,
    > {
        let stdout = self
            .job
            .child
            .stdout
            .take()
            .ok_or_else(|| HostError::Spawn("the child has no stdout pipe".to_string()))?;
        let stdin = self
            .job
            .child
            .stdin
            .take()
            .ok_or_else(|| HostError::Spawn("the child has no stdin pipe".to_string()))?;
        Ok((stdout, stdin, self.stderr.take()))
    }

    /// The process id, when the OS assigned one (recorded in the tool run).
    #[must_use]
    pub fn id(&self) -> Option<u32> {
        self.job.id()
    }

    /// The spec this child was started with (a respawn reuses it).
    #[must_use]
    pub fn spec(&self) -> &ChildSpec {
        &self.spec
    }

    /// True when the child is still running.
    pub fn is_running(&mut self) -> bool {
        matches!(self.job.child.try_wait(), Ok(None))
    }

    /// Read at most `limit` bytes of stderr so far (diagnostics only; never parsed).
    pub fn stderr_tail(&self) -> String {
        String::new()
    }

    /// Kill the whole tree (shutdown, a crash, or a failed handshake).
    pub fn kill(&mut self) {
        self.job.kill_tree();
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        // A dropped child is a dead child: the guard kills the tree (kill-on-close on Windows, the
        // process group on Unix). This is what makes an engine shutdown leave no sidecar behind.
        self.job.kill_tree();
    }
}

/// The maximum request body the loopback transport sends (a MCP tool call with a large document).
pub const MAX_BODY: usize = MAX_REQUEST_BYTES;

/// Read at most `limit` bytes of a child's stderr into a string (best effort, non-blocking).
pub async fn drain_stderr(stderr: tokio::process::ChildStderr, limit: usize) -> String {
    use tokio::io::AsyncReadExt as _;
    let mut stderr = stderr;
    let mut buffer = vec![0u8; limit];
    let mut used = 0usize;
    loop {
        match stderr.read(&mut buffer[used..]).await {
            Ok(0) => break,
            Ok(read) => {
                used += read;
                if used >= limit {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    String::from_utf8_lossy(&buffer[..used]).to_string()
}

/// Resolve a program name against `PATH` (the engine reports the resolved path in the tool card).
#[must_use]
pub fn resolve_program(program: &str) -> Option<PathBuf> {
    let path = Path::new(program);
    if path.components().count() > 1 {
        return path.is_file().then(|| path.to_path_buf());
    }
    let paths = std::env::var_os("PATH")?;
    for directory in std::env::split_paths(&paths) {
        let candidate = directory.join(program);
        if candidate.is_file() {
            return Some(candidate);
        }
        #[cfg(windows)]
        {
            for extension in ["exe", "cmd", "bat", "com"] {
                let candidate = directory.join(format!("{program}.{extension}"));
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}
