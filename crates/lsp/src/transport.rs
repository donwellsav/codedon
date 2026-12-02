//! Process transport and supervision: argv-only spawn, scrubbed environment, tree-kill.
//!
//! # The supervision decisions (research §4.3, E83)
//!
//! - **argv only.** No shell string ever reaches the spawn; the registry's argv is an array.
//! - **Scrubbed environment.** A language server gets an allow-listed environment plus its own
//!   configured variables — never the engine's token, never `CODEDON_*` secrets, never the agent
//!   gate's state. A server runs project code (`rust-analyzer` runs `cargo check`), so this is a
//!   security boundary, not tidiness.
//! - **`kill_on_drop(true)` is not enough**: a language server spawns the real work in
//!   grandchildren (`rust-analyzer` → `cargo` → `rustc`), and dropping the direct child leaves them
//!   alive. On Windows the child is assigned to a **Job Object** with kill-on-close; on Unix it is
//!   put in its **own process group** and killed by group id. Both are safe APIs: not one `unsafe`
//!   block in this crate.
//! - **stderr is captured** (bounded, 8 KiB tail) because a server's stderr is diagnostic gold and
//!   is what `lsp.server_changed` reports when the server dies.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use tokio::io::{AsyncReadExt, BufReader};
use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command};

use crate::error::LspError;

/// The most stderr bytes kept for a failure report.
pub const STDERR_TAIL_BYTES: usize = 8 * 1024;

/// Environment variables a server may inherit (the allow-list of research §4.3/E90).
pub const ENV_ALLOWLIST: &[&str] = &[
    "PATH",
    "Path",
    "PATHEXT",
    "HOME",
    "USERPROFILE",
    "SYSTEMROOT",
    "SystemRoot",
    "WINDIR",
    "TEMP",
    "TMP",
    "APPDATA",
    "LOCALAPPDATA",
    "PROGRAMDATA",
    "PROGRAMFILES",
    "XDG_CONFIG_HOME",
    "XDG_CACHE_HOME",
    "LANG",
    "LC_ALL",
    "TERM",
    "USER",
    "USERNAME",
    "COMPUTERNAME",
    "NUMBER_OF_PROCESSORS",
    "RUSTUP_HOME",
    "CARGO_HOME",
    "GOPATH",
    "GOROOT",
    "JAVA_HOME",
];

/// A running language server process plus its I/O pipes.
///
/// The reader/writer halves are handed to the client tasks; this struct keeps the supervision
/// state (child handle, job object, stderr tail) so a kill is always possible.
pub struct ServerProcess {
    child: Mutex<Option<Child>>,
    pid: u32,
    stderr_tail: Arc<Mutex<String>>,
    closed: Arc<AtomicBool>,
    #[cfg(windows)]
    job: Mutex<Option<win32job::Job>>,
}

impl std::fmt::Debug for ServerProcess {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ServerProcess")
            .field("pid", &self.pid)
            .field("closed", &self.closed.load(Ordering::Relaxed))
            .finish()
    }
}

impl ServerProcess {
    /// Spawn a server: argv-only, scrubbed environment, kill-on-close tree.
    pub fn spawn(
        argv: &[String],
        cwd: Option<&Path>,
        extra_env: &BTreeMap<String, String>,
    ) -> Result<(Arc<Self>, ChildStdin, BufReader<ChildStdout>), LspError> {
        let (program, args) = argv.split_first().ok_or_else(|| LspError::Spawn {
            reason: "empty argv".to_string(),
        })?;
        let mut command = Command::new(program);
        command
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .env_clear();
        for key in ENV_ALLOWLIST {
            if let Ok(value) = std::env::var(key) {
                command.env(key, value);
            }
        }
        for (key, value) in extra_env {
            command.env(key, value);
        }
        if let Some(cwd) = cwd {
            command.current_dir(cwd);
        }
        #[cfg(windows)]
        {
            // CREATE_NO_WINDOW: a GUI-launched engine must never flash a console window.
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        #[cfg(unix)]
        {
            // Own process group so the whole tree can be signalled by group id.
            command.process_group(0);
        }
        let mut child = command.spawn().map_err(|error| LspError::Spawn {
            reason: format!("spawn {program}: {error}"),
        })?;
        let pid = child.id().unwrap_or(0);
        let stdin = child.stdin.take().ok_or_else(|| LspError::Spawn {
            reason: "the server has no stdin pipe".to_string(),
        })?;
        let stdout = child.stdout.take().ok_or_else(|| LspError::Spawn {
            reason: "the server has no stdout pipe".to_string(),
        })?;
        let stderr = child.stderr.take();
        #[cfg(windows)]
        let job = assign_job(&child);
        let stderr_tail = Arc::new(Mutex::new(String::new()));
        if let Some(stderr) = stderr {
            spawn_stderr_pump(stderr, Arc::clone(&stderr_tail));
        }
        let process = Arc::new(Self {
            child: Mutex::new(Some(child)),
            pid,
            stderr_tail,
            closed: Arc::new(AtomicBool::new(false)),
            #[cfg(windows)]
            job: Mutex::new(job),
        });
        Ok((process, stdin, BufReader::new(stdout)))
    }

    /// The OS process id (0 when the platform did not report one).
    #[must_use]
    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// The captured stderr tail (bounded).
    #[must_use]
    pub fn stderr_tail(&self) -> String {
        self.stderr_tail
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// True once the process has been reaped or killed.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    /// Mark the process closed (the reader task saw EOF).
    pub fn mark_closed(&self) {
        self.closed.store(true, Ordering::SeqCst);
    }

    /// Kill the whole process tree and wait for the direct child.
    ///
    /// Windows: terminating the Job Object kills every process in it, including grandchildren.
    /// Unix: `SIGKILL` to the process group. In both cases the direct child is also killed/reaped
    /// so the pid cannot be reused under us.
    pub async fn kill_tree(&self) {
        self.closed.store(true, Ordering::SeqCst);
        #[cfg(windows)]
        {
            let job = self
                .job
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take();
            if let Some(job) = job {
                // Dropping the job with kill-on-close terminates the tree. win32job 2.1 has no
                // explicit terminate call, and it does not need one: closing the last handle is
                // the kernel's documented kill-on-job-close contract.
                drop(job);
            }
        }
        #[cfg(unix)]
        {
            if self.pid > 0
                && let Ok(pid) = i32::try_from(self.pid)
                && let Some(pid) = rustix::process::Pid::from_raw(pid)
            {
                let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
            }
        }
        let child = self
            .child
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(mut child) = child {
            let _ = child.kill().await;
            let _ = child.wait().await;
        }
    }

    /// Wait for the direct child to exit and return its code.
    pub async fn wait_exit(&self) -> Option<i32> {
        // Take the child out of the mutex for the await: a std `MutexGuard` must not be held across
        // an await point (the process may be concurrent with a kill).
        let child = self
            .child
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        let mut child = child?;
        let code = match child.wait().await {
            Ok(status) => status.code(),
            Err(_) => None,
        };
        *self
            .child
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(child);
        code
    }
}

/// Assign the child to a kill-on-close Job Object (Windows).
///
/// The Job is created **after** spawn, which leaves a microsecond window in which a grandchild
/// could escape before `assign_process`; the server has not been spoken to yet at that point, so it
/// has not been told to start any work (research §13 item 8 records the limitation and the stress
/// test that covers it).
#[cfg(windows)]
fn assign_job(child: &Child) -> Option<win32job::Job> {
    use std::os::windows::io::RawHandle;
    let handle: RawHandle = child.raw_handle()?;
    let mut info = win32job::ExtendedLimitInfo::new();
    info.limit_kill_on_job_close();
    let job = win32job::Job::create_with_limit_info(&info).ok()?;
    job.assign_process(handle as isize).ok()?;
    Some(job)
}

fn spawn_stderr_pump(mut stderr: ChildStderr, tail: Arc<Mutex<String>>) {
    tokio::spawn(async move {
        let mut buffer = [0_u8; 4096];
        loop {
            match stderr.read(&mut buffer).await {
                Ok(0) | Err(_) => break,
                Ok(read) => {
                    let mut guard = tail
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    guard.push_str(&String::from_utf8_lossy(&buffer[..read]));
                    if guard.len() > STDERR_TAIL_BYTES {
                        let excess = guard.len() - STDERR_TAIL_BYTES;
                        guard.drain(..excess);
                    }
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_missing_program_is_a_typed_spawn_error() {
        let argv = vec!["definitely-not-a-real-program-xyz".to_string()];
        let error = ServerProcess::spawn(&argv, None, &BTreeMap::new());
        match error {
            Err(LspError::Spawn { reason }) => assert!(reason.contains("definitely-not")),
            other => panic!("unexpected: {:?}", other.map(|_| ())),
        }
    }

    #[test]
    fn the_environment_allowlist_never_contains_engine_secrets() {
        for forbidden in ["CODEDON_TOKEN", "CODEDON_DATA_DIR", "CODEDON_TEST_HOOKS"] {
            assert!(!ENV_ALLOWLIST.contains(&forbidden));
        }
    }
}
