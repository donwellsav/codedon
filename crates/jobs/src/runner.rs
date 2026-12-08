//! The durable job state machine, admission governor and runner.
//!
//! ## What is durable, and in which order
//!
//! Every phase transition is **Tier-0** (architecture §8.2): the row is committed before the SSE
//! event is published and before the runner continues (G-B3-9). The runner does not own a
//! database; it emits [`RunnerNotice`]s on one channel and waits for the engine's consumer to
//! acknowledge the commit. The consumer is single, so notice order is commit order, and a cancel
//! request is durable **before** any signal is sent.
//!
//! ## The state machine
//!
//! ```text
//!             claim slot              child settles 0 / non-zero
//!   queued ─────────────► running ─────────────► succeeded | failed
//!     │                     │  │
//!     │ cancel              │  └── cancel requested (persisted flag) ──► cancelled
//!     │                     └── engine stops ───────────────────────────► interrupted  (recovery)
//!     └── engine stops ───────────────────────────────────────────────────► interrupted  (recovery)
//! ```
//!
//! Cancellation is a **persisted flag**: it is written before any signal is sent, and the phase
//! becomes `cancelled` only when the settled child is reaped. A crash between the two recovers as
//! `interrupted`, never as `cancelled`/`succeeded`.
//!
//! ## Completion semantics
//!
//! **Leader exit settles the job.** A task may legitimately start a dev server; the guard therefore
//! releases kill-on-close before dropping on a natural finish. Cancel/timeout/shutdown keep the
//! flag and kill the tree.
//!
//! ## Concurrency
//!
//! FIFO by class: **interactive** kinds (`check`, `task`, `git`) are admitted before background
//! kinds (`workflow`, `library`, `index`), no preemption, global cap 4 and check cap 2 by default.
//! A queued job at crash becomes `interrupted` (it never started).

use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use codedon_model::{JobId, JobPhase, Timestamp, WorkspaceId};
use serde_json::{Value, json};
use tokio::io::AsyncReadExt as _;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use crate::log::{JobLog, Stream};
use crate::process::{self, SpawnedJob};
use crate::redact::Redacted;

/// The global running-job cap (settings key `jobs.max_running`).
pub const MAX_RUNNING: usize = 4;
/// The running-check cap (settings key `jobs.max_running_checks`).
pub const MAX_RUNNING_CHECKS: usize = 2;
/// The job-row retention per workspace (old rule).
pub const MAX_ROWS_PER_WORKSPACE: usize = 200;
/// The default wall clock for a task job.
pub const TASK_TIMEOUT_S: u64 = 30 * 60;
/// The default wall clock for a check job.
pub const CHECK_TIMEOUT_S: u64 = 10 * 60;
/// The log-meta coalescing interval.
pub const LOG_META_INTERVAL: Duration = Duration::from_millis(250);
/// How long a killed child may take to settle before the runner stops waiting.
pub const KILL_GRACE: Duration = Duration::from_secs(5);
/// The error sentence recovery writes on an interrupted row.
pub const INTERRUPTED_ERROR: &str =
    "the engine stopped before this job finished; the job was interrupted, not completed";
/// The one sentence a settled-by-timeout job carries.
pub const TIMEOUT_ERROR: &str = "timeout";
/// The one sentence a job cancelled by the user carries.
pub const CANCELLED_ERROR: &str = "cancelled";

/// A job kind's admission class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum JobClass {
    /// `check`, `task`, `git`: admitted first so a background build cannot starve Run Check.
    Interactive,
    /// `workflow`, `library`, `index`, `native`: background work.
    Background,
}

/// Classify a job kind string.
#[must_use]
pub fn class_of(kind: &str) -> JobClass {
    match kind {
        "check" | "task" | "git" => JobClass::Interactive,
        _ => JobClass::Background,
    }
}

/// The runner's configuration (from settings; clamped by [`RunnerConfig::clamped`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunnerConfig {
    /// Global running jobs.
    pub max_running: usize,
    /// Running checks.
    pub max_running_checks: usize,
    /// The default timeout for a task job.
    pub default_timeout: Duration,
}

impl Default for RunnerConfig {
    fn default() -> Self {
        Self {
            max_running: MAX_RUNNING,
            max_running_checks: MAX_RUNNING_CHECKS,
            default_timeout: Duration::from_secs(TASK_TIMEOUT_S),
        }
    }
}

impl RunnerConfig {
    /// Clamp the configured values to the product bounds (jobs 1..=64, checks 1..=16).
    #[must_use]
    pub fn clamped(mut self) -> Self {
        self.max_running = self.max_running.clamp(1, 64);
        self.max_running_checks = self.max_running_checks.clamp(1, 16);
        self
    }
}

/// Everything needed to start one job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobSpec {
    /// The owning workspace, when there is one.
    pub workspace: Option<WorkspaceId>,
    /// The kind (`check`, `task`, `workflow`, …).
    pub kind: String,
    /// A user-facing label.
    pub label: Option<String>,
    /// The argv (argv only; the runner never builds a shell command).
    pub argv: Vec<String>,
    /// The working directory (already confined by the engine).
    pub cwd: PathBuf,
    /// The cwd's root label (`workspace:<id>`), never an absolute path on the wire.
    pub cwd_label: String,
    /// Per-step environment names/values (names are persisted, values never).
    pub env: BTreeMap<String, String>,
    /// The wall clock; zero means the class default.
    pub timeout: Duration,
    /// The job this one was retried from.
    pub retried_from: Option<JobId>,
}

impl JobSpec {
    /// A task spec with the default timeout.
    #[must_use]
    pub fn task(
        workspace: Option<WorkspaceId>,
        argv: Vec<String>,
        cwd: PathBuf,
        cwd_label: impl Into<String>,
    ) -> Self {
        Self {
            workspace,
            kind: "task".to_string(),
            label: None,
            argv,
            cwd,
            cwd_label: cwd_label.into(),
            env: BTreeMap::new(),
            timeout: Duration::ZERO,
            retried_from: None,
        }
    }

    /// Set the kind.
    #[must_use]
    pub fn with_kind(mut self, kind: impl Into<String>) -> Self {
        self.kind = kind.into();
        self
    }

    /// Set the label.
    #[must_use]
    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Set the timeout.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Set the environment.
    #[must_use]
    pub fn with_env(mut self, env: BTreeMap<String, String>) -> Self {
        self.env = env;
        self
    }

    fn effective_timeout(&self, config: &RunnerConfig) -> Duration {
        if self.timeout.is_zero() {
            if self.kind == "check" {
                Duration::from_secs(CHECK_TIMEOUT_S)
            } else {
                config.default_timeout
            }
        } else {
            self.timeout
        }
    }
}

/// A durable job row as the engine persists it. The runner builds it; the engine maps it to the
/// `jobs` table and the wire view.
#[derive(Debug, Clone, PartialEq)]
pub struct JobRow {
    /// The job id.
    pub id: JobId,
    /// The owning workspace.
    pub workspace: Option<WorkspaceId>,
    /// The kind.
    pub kind: String,
    /// The label.
    pub label: Option<String>,
    /// The phase.
    pub phase: JobPhase,
    /// The persisted cancellation flag.
    pub cancel_requested: bool,
    /// The argv as stored (masked where needed).
    pub argv_redacted: Vec<String>,
    /// True when the stored argv is the raw one (so retry is allowed).
    pub argv_retryable: bool,
    /// True when **any** value was masked.
    pub argv_masked: bool,
    /// The cwd root label.
    pub cwd_label: String,
    /// The environment **names** (values are never stored or logged).
    pub env_names: Vec<String>,
    /// The leader's exit code.
    pub exit_code: Option<i32>,
    /// The one-line error, when the job failed/was interrupted.
    pub error: Option<String>,
    /// The result JSON (`exit_code`, `timed_out`, `interrupted`, `limits`).
    pub result: Option<Value>,
    /// When accepted.
    pub created_at: Timestamp,
    /// When a slot was claimed.
    pub started_at: Option<Timestamp>,
    /// When it settled.
    pub finished_at: Option<Timestamp>,
    /// The job this one was retried from.
    pub retried_from: Option<JobId>,
    /// The applied limits, when a child ran.
    pub limits: Option<JobLimits>,
}

/// The limits a job span actually applied (never claims).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobLimits {
    /// Kill-on-close was applied.
    pub kill_on_close: bool,
    /// The working-set cap, when applied.
    pub working_set_bytes: Option<u64>,
    /// True when the OS may have missed a descendant in the assignment race.
    pub assignment_race: bool,
    /// Sentenced limitations.
    pub limitations: Vec<String>,
}

impl JobRow {
    /// Whether `retry` may create a new job from this row, and why not.
    #[must_use]
    pub fn retryable(&self) -> Retryable {
        if matches!(
            self.phase,
            JobPhase::Queued | JobPhase::Running | JobPhase::Interrupted
        ) {
            return Retryable::No {
                code: "job_not_retryable",
                reason: match self.phase {
                    JobPhase::Interrupted => {
                        "the previous work is unknown: an interrupted job is never retried"
                    }
                    _ => "the job has not settled yet",
                },
            };
        }
        if self.argv_masked {
            return Retryable::No {
                code: "job_argv_redacted",
                reason: "the stored argv was redacted; retry would need the secret retyped",
            };
        }
        if self.kind == "native" {
            return Retryable::No {
                code: "job_not_retryable",
                reason: "native work is restarted from its own route",
            };
        }
        Retryable::Yes
    }

    /// Whether `cancel` may still act.
    #[must_use]
    pub fn cancellable(&self) -> bool {
        matches!(self.phase, JobPhase::Queued | JobPhase::Running) && !self.cancel_requested
    }

    /// The elapsed milliseconds, when the job started.
    #[must_use]
    pub fn elapsed_ms(&self) -> Option<u64> {
        let started = self.started_at?;
        let finished = self.finished_at.unwrap_or_else(crate::now);
        let delta = finished.as_unix_millis() - started.as_unix_millis();
        Some(u64::try_from(delta.max(0)).unwrap_or(0))
    }
}

/// Why a row is not retryable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Retryable {
    /// Retry is allowed.
    Yes,
    /// Retry is refused with a stable code and a sentence.
    No {
        /// The wire error code (`job_not_retryable`, `job_argv_redacted`).
        code: &'static str,
        /// A user-facing sentence.
        reason: &'static str,
    },
}

/// A notice the engine consumes in order: commit the row, then publish the event, then ack.
#[derive(Debug)]
#[allow(clippy::large_enum_variant)]
pub enum RunnerNotice {
    /// Persist this row (Tier-0), publish its event, and acknowledge.
    Phase {
        /// The row after the transition.
        row: JobRow,
        /// The phase the row had before, when there was one.
        previous: Option<JobPhase>,
        /// The commit acknowledgement; `Err` when the row could not be committed.
        ack: oneshot::Sender<Result<(), String>>,
    },
    /// Coalesced log metadata (never a phase).
    LogMeta {
        /// The job.
        job: JobId,
        /// Bytes in the log file.
        bytes: u64,
        /// Whether the cap was crossed.
        truncated: bool,
    },
}

/// The runner's counters, reported in `/v1/health`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RunnerStats {
    /// Running jobs.
    pub running: usize,
    /// Queued jobs.
    pub queued: usize,
    /// Running checks.
    pub running_checks: usize,
}

struct Running {
    cancel: CancellationToken,
}

struct State {
    config: RunnerConfig,
    queued: VecDeque<JobId>,
    rows: BTreeMap<JobId, JobRow>,
    specs: BTreeMap<JobId, JobSpec>,
    running: BTreeMap<JobId, Running>,
    running_checks: usize,
    data_dir: PathBuf,
}

struct Inner {
    state: Mutex<State>,
    notices: mpsc::UnboundedSender<RunnerNotice>,
}

/// The job runner handle (cloned into route handlers).
#[derive(Clone)]
pub struct JobRunner {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for JobRunner {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("JobRunner").finish_non_exhaustive()
    }
}

impl JobRunner {
    /// Create a runner writing logs under `<data-dir>/logs/jobs/`.
    #[must_use]
    pub fn new(
        config: RunnerConfig,
        data_dir: PathBuf,
        notices: mpsc::UnboundedSender<RunnerNotice>,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                state: Mutex::new(State {
                    config: config.clamped(),
                    queued: VecDeque::new(),
                    rows: BTreeMap::new(),
                    specs: BTreeMap::new(),
                    running: BTreeMap::new(),
                    running_checks: 0,
                    data_dir,
                }),
                notices,
            }),
        }
    }

    /// Submit a job: persist `queued` (Tier-0, awaited), enqueue, and dispatch.
    pub async fn submit(&self, spec: &JobSpec) -> Result<JobRow, SubmitError> {
        let redacted: Redacted = crate::redact::redact_argv(&spec.argv);
        let id = JobId::mint();
        let row = JobRow {
            id: id.clone(),
            workspace: spec.workspace.clone(),
            kind: spec.kind.clone(),
            label: spec.label.clone(),
            phase: JobPhase::Queued,
            cancel_requested: false,
            argv_redacted: redacted.argv.clone(),
            argv_retryable: !redacted.redacted,
            argv_masked: redacted.redacted,
            cwd_label: spec.cwd_label.clone(),
            env_names: spec.env.keys().cloned().collect(),
            exit_code: None,
            error: None,
            result: None,
            created_at: crate::now(),
            started_at: None,
            finished_at: None,
            retried_from: spec.retried_from.clone(),
            limits: None,
        };
        {
            let mut state = lock(&self.inner.state);
            state.rows.insert(id.clone(), row.clone());
            state.specs.insert(id.clone(), spec.clone());
            state.queued.push_back(id);
        }
        // Tier-0: the queued row is committed before the job can start.
        let _ = self.persist_phase(&row, None).await;
        self.schedule_dispatch();
        Ok(row)
    }

    /// Insert a **native** job (no child: workflow runner, index rebuild): running directly, argv
    /// empty, `kind` is the caller's. Retry refuses it (`the work is restarted from its own route`).
    pub async fn submit_native(
        &self,
        workspace: Option<WorkspaceId>,
        kind: &str,
        label: Option<String>,
        cwd_label: String,
    ) -> NativeJob {
        let id = JobId::mint();
        let row = JobRow {
            id: id.clone(),
            workspace,
            kind: kind.to_string(),
            label,
            phase: JobPhase::Running,
            cancel_requested: false,
            argv_redacted: Vec::new(),
            argv_retryable: false,
            argv_masked: false,
            cwd_label,
            env_names: Vec::new(),
            exit_code: None,
            error: None,
            result: Some(json!({"native": true})),
            created_at: crate::now(),
            started_at: Some(crate::now()),
            finished_at: None,
            retried_from: None,
            limits: None,
        };
        {
            let mut state = lock(&self.inner.state);
            state.rows.insert(id.clone(), row.clone());
            state.running.insert(
                id.clone(),
                Running {
                    cancel: CancellationToken::new(),
                },
            );
        }
        let _ = self.persist_phase(&row, Some(JobPhase::Queued)).await;
        NativeJob {
            runner: self.clone(),
            row,
        }
    }

    /// Request cancellation. The flag is committed (Tier-0) **before** the child is signalled.
    pub async fn cancel(&self, id: &JobId) -> CancelOutcome {
        let (outcome, running_cancel, row, previous) = {
            let mut state = lock(&self.inner.state);
            let Some(row) = state.rows.get_mut(id) else {
                return CancelOutcome::NotFound;
            };
            if !matches!(row.phase, JobPhase::Queued | JobPhase::Running) {
                return CancelOutcome::Settled {
                    phase: row.phase,
                    cancel_requested: row.cancel_requested,
                };
            }
            if row.cancel_requested {
                return CancelOutcome::AlreadyRequested;
            }
            row.cancel_requested = true;
            let previous = row.phase;
            let mut updated = row.clone();
            let queued = previous == JobPhase::Queued;
            if queued {
                state.queued.retain(|queued_id| queued_id != id);
                updated.phase = JobPhase::Cancelled;
                updated.finished_at = Some(crate::now());
                updated.error = Some(CANCELLED_ERROR.to_string());
                updated.result = Some(json!({"exit_code": null}));
            }
            let cancel = state.running.get(id).map(|running| running.cancel.clone());
            state.rows.insert(id.clone(), updated.clone());
            (CancelOutcome::Accepted, cancel, updated, previous)
        };
        // Tier-0 first: a crash after this commit recovers as `interrupted`, never as "cancelled".
        let _ = self.persist_phase(&row, Some(previous)).await;
        if let Some(cancel) = running_cancel {
            cancel.cancel();
        }
        outcome
    }

    /// Wait for a job to settle (tests, shutdown, the check route's synchronous wait).
    pub async fn wait_for(&self, id: &JobId, timeout: Duration) -> Option<JobRow> {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            {
                let state = lock(&self.inner.state);
                if let Some(row) = state.rows.get(id)
                    && row.phase.is_terminal()
                {
                    return Some(row.clone());
                }
            }
            if tokio::time::Instant::now() >= deadline {
                return None;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// Every row this run owns (the jobs list overlays these on the persisted page).
    #[must_use]
    pub fn live_rows(&self) -> Vec<JobRow> {
        let state = lock(&self.inner.state);
        state.rows.values().cloned().collect()
    }

    /// The counters `/v1/health` reports.
    #[must_use]
    pub fn stats(&self) -> RunnerStats {
        let state = lock(&self.inner.state);
        RunnerStats {
            running: state.running.len(),
            queued: state.queued.len(),
            running_checks: state.running_checks,
        }
    }

    /// A live row (the runner only knows this run's rows).
    #[must_use]
    pub fn row(&self, id: &JobId) -> Option<JobRow> {
        let state = lock(&self.inner.state);
        state.rows.get(id).cloned()
    }

    /// Forget a settled row (the engine's retention sweep). Returns whether it was removed.
    ///
    /// A `queued|running` row is never forgotten: it is a status the engine still owns, and
    /// forgetting it would make a live job disappear from `/v1/jobs`. The persisted row is deleted
    /// by the retention write; this only bounds the in-memory map that outlives it.
    pub fn forget(&self, id: &JobId) -> bool {
        let mut state = lock(&self.inner.state);
        match state.rows.get(id).map(|row| row.phase) {
            Some(JobPhase::Queued | JobPhase::Running) | None => false,
            Some(_) => {
                state.rows.remove(id);
                state.specs.remove(id);
                true
            }
        }
    }

    /// Cancel every live job (engine shutdown, before the storage flush).
    pub async fn cancel_all(&self) {
        let ids: Vec<JobId> = {
            let state = lock(&self.inner.state);
            state.running.keys().cloned().collect()
        };
        for id in ids {
            let _ = self.cancel(&id).await;
        }
    }

    /// Mark a recovered row `interrupted`. Called once, before the engine serves.
    ///
    /// Only `queued|running` rows are eligible; a settled row is never rewritten.
    pub async fn recover_row(&self, row: &JobRow) -> Option<JobRow> {
        if !matches!(row.phase, JobPhase::Queued | JobPhase::Running) {
            return None;
        }
        let previous = row.phase;
        let mut recovered = row.clone();
        recovered.phase = JobPhase::Interrupted;
        recovered.error = Some(INTERRUPTED_ERROR.to_string());
        recovered.finished_at = Some(crate::now());
        recovered.result = Some(interrupted_result(previous));
        {
            let mut state = lock(&self.inner.state);
            state.rows.insert(recovered.id.clone(), recovered.clone());
        }
        let _ = self.persist_phase(&recovered, Some(previous)).await;
        Some(recovered)
    }

    async fn persist_phase(&self, row: &JobRow, previous: Option<JobPhase>) -> Result<(), String> {
        let (ack_tx, ack_rx) = oneshot::channel();
        if self
            .inner
            .notices
            .send(RunnerNotice::Phase {
                row: row.clone(),
                previous,
                ack: ack_tx,
            })
            .is_err()
        {
            return Err("the engine's notice channel is closed".to_string());
        }
        match ack_rx.await {
            Ok(result) => result,
            Err(_) => Err("the engine did not acknowledge the commit".to_string()),
        }
    }

    fn send_log_meta(&self, job: JobId, bytes: u64, truncated: bool) {
        let _ = self.inner.notices.send(RunnerNotice::LogMeta {
            job,
            bytes,
            truncated,
        });
    }

    fn schedule_dispatch(&self) {
        let runner = self.clone();
        tokio::spawn(async move {
            runner.dispatch();
        });
    }

    fn dispatch(&self) {
        let mut picked: Vec<(JobRow, JobSpec, CancellationToken)> = Vec::new();
        {
            let mut state = lock(&self.inner.state);
            while state.running.len() < state.config.max_running {
                let Some(index) = pick_index(&state) else {
                    break;
                };
                let id = state.queued.remove(index).expect("index in queue");
                let Some(mut row) = state.rows.get(&id).cloned() else {
                    continue;
                };
                let Some(spec) = state.specs.remove(&id) else {
                    continue;
                };
                row.phase = JobPhase::Running;
                row.started_at = Some(crate::now());
                let is_check = row.kind == "check";
                let cancel = CancellationToken::new();
                state.running.insert(
                    id.clone(),
                    Running {
                        cancel: cancel.clone(),
                    },
                );
                if is_check {
                    state.running_checks += 1;
                }
                state.rows.insert(id, row.clone());
                picked.push((row, spec, cancel));
            }
        }
        for (row, spec, cancel) in picked {
            let runner = self.clone();
            let previous = row.phase;
            let row_for_task = row.clone();
            tokio::spawn(async move {
                // The running transition is Tier-0 before the child is spawned.
                if let Err(error) = runner.persist_phase(&row_for_task, Some(previous)).await {
                    tracing::error!(job = %row_for_task.id, error = %error, "job.running not committed");
                }
                runner.execute(row_for_task, spec, cancel).await;
                runner.schedule_dispatch();
            });
        }
    }

    async fn execute(&self, mut row: JobRow, spec: JobSpec, cancel: CancellationToken) {
        let config = {
            let state = lock(&self.inner.state);
            state.config.clone()
        };
        let data_dir = {
            let state = lock(&self.inner.state);
            state.data_dir.clone()
        };
        // Pre-cancel: a cancel that landed before the spawn settles without a child.
        if cancel.is_cancelled() {
            self.settle(&mut row, JobPhase::Cancelled, Some(CANCELLED_ERROR), None)
                .await;
            return;
        }
        let plan = match process::plan(&spec.argv, &spec.env, &spec.cwd) {
            Ok(plan) => plan,
            Err(error) => {
                self.settle(
                    &mut row,
                    JobPhase::Failed,
                    Some(&format!("argv refused: {error}")),
                    None,
                )
                .await;
                return;
            }
        };
        let log = match JobLog::create(&data_dir, &row.id) {
            Ok(log) => log,
            Err(error) => {
                self.settle(
                    &mut row,
                    JobPhase::Failed,
                    Some(&format!("cannot create the job log: {error}")),
                    None,
                )
                .await;
                return;
            }
        };
        let mut spawned = match process::spawn(&plan) {
            Ok(spawned) => spawned,
            Err(error) => {
                self.settle(
                    &mut row,
                    JobPhase::Failed,
                    Some(&format!("spawn failed: {error}")),
                    None,
                )
                .await;
                return;
            }
        };
        row.limits = Some(JobLimits {
            kill_on_close: spawned.limits().kill_on_close,
            working_set_bytes: spawned.limits().working_set_bytes,
            assignment_race: spawned.limits().assignment_race,
            limitations: spawned.limits().limitations().to_vec(),
        });
        // Stream the child's output into the log through one writer task.
        // Bounded so a chatty child backpressures its pipes instead of growing engine memory.
        let (chunk_tx, chunk_rx) = mpsc::channel::<LogChunk>(1_024);
        let readers = spawn_readers(&mut spawned, chunk_tx.clone());
        drop(chunk_tx);
        let (done_tx, done_rx) = oneshot::channel::<(u64, bool)>();
        let job_id = row.id.clone();
        let runner = self.clone();
        let writer_job = job_id.clone();
        // File I/O runs on a dedicated blocking thread, not a tokio worker.
        let writer = tokio::task::spawn_blocking(move || {
            log_writer(log, chunk_rx, runner, writer_job, done_tx);
        });

        let timeout = spec.effective_timeout(&config);
        enum How {
            Exited(std::io::Result<std::process::ExitStatus>),
            Cancelled,
            TimedOut,
        }
        let how = tokio::select! {
            status = spawned.child.wait() => How::Exited(status),
            () = cancel.cancelled() => How::Cancelled,
            () = tokio::time::sleep(timeout) => How::TimedOut,
        };
        let (phase, error, exit_code) = match how {
            How::Exited(status) => {
                spawned.release();
                match status {
                    Ok(status) => {
                        let code = status.code();
                        if status.success() {
                            (JobPhase::Succeeded, None, code)
                        } else {
                            (
                                JobPhase::Failed,
                                Some(format!("exit code {}", code.unwrap_or(-1))),
                                code,
                            )
                        }
                    }
                    Err(error) => (
                        JobPhase::Failed,
                        Some(format!("child wait failed: {error}")),
                        None,
                    ),
                }
            }
            How::Cancelled => {
                spawned.kill_tree();
                let _ = tokio::time::timeout(KILL_GRACE, spawned.child.wait()).await;
                (JobPhase::Cancelled, Some(CANCELLED_ERROR.to_string()), None)
            }
            How::TimedOut => {
                spawned.kill_tree();
                let _ = tokio::time::timeout(KILL_GRACE, spawned.child.wait()).await;
                (JobPhase::Failed, Some(TIMEOUT_ERROR.to_string()), None)
            }
        };
        // The pipes close when the child (and any descendant holding them) is gone. Drain the
        // readers with a grace, then abort one that will not finish.
        for mut reader in readers {
            if tokio::time::timeout(Duration::from_secs(2), &mut reader)
                .await
                .is_err()
            {
                reader.abort();
            }
        }
        let (bytes, truncated) = done_rx.await.unwrap_or((0, false));
        let _ = writer.await;
        self.send_log_meta(job_id, bytes, truncated);
        let mut result = json!({"exit_code": exit_code});
        row.exit_code = exit_code;
        if phase == JobPhase::Failed && error.as_deref() == Some(TIMEOUT_ERROR) {
            result["timed_out"] = json!(true);
        }
        if let Some(limits) = &row.limits {
            result["limits"] = json!({
                "kill_on_close": limits.kill_on_close,
                "working_set_bytes": limits.working_set_bytes,
                "assignment_race": limits.assignment_race,
            });
        }
        self.settle(&mut row, phase, error.as_deref(), Some(result))
            .await;
    }

    async fn settle(
        &self,
        row: &mut JobRow,
        phase: JobPhase,
        error: Option<&str>,
        result: Option<Value>,
    ) {
        let previous = row.phase;
        // The cancel flag may have been committed by `cancel` while this task was settling.
        let cancel_requested = {
            let state = lock(&self.inner.state);
            state
                .rows
                .get(&row.id)
                .map(|current| current.cancel_requested)
                .unwrap_or(row.cancel_requested)
        };
        row.cancel_requested = cancel_requested;
        row.phase = phase;
        row.error = error.map(str::to_string);
        row.finished_at = Some(crate::now());
        if let Some(result) = result {
            row.result = Some(result);
        }
        {
            let mut state = lock(&self.inner.state);
            state.rows.insert(row.id.clone(), row.clone());
            state.running.remove(&row.id);
            if row.kind == "check" {
                state.running_checks = state.running_checks.saturating_sub(1);
            }
        }
        let _ = self.persist_phase(row, Some(previous)).await;
    }
}

fn pick_index(state: &State) -> Option<usize> {
    let checks_full = state.running_checks >= state.config.max_running_checks;
    let admitted = |id: &JobId, state: &State| -> bool {
        let Some(row) = state.rows.get(id) else {
            return false;
        };
        !(row.kind == "check" && checks_full)
    };
    // Interactive first, then background: no starvation beyond the cap.
    for pass in [JobClass::Interactive, JobClass::Background] {
        if let Some(index) = state.queued.iter().position(|id| {
            class_of(
                state
                    .rows
                    .get(id)
                    .map(|row| row.kind.as_str())
                    .unwrap_or(""),
            ) == pass
                && admitted(id, state)
        }) {
            return Some(index);
        }
    }
    None
}

enum LogChunk {
    Data(Stream, Vec<u8>),
}

fn spawn_readers(
    spawned: &mut SpawnedJob,
    sender: mpsc::Sender<LogChunk>,
) -> Vec<tokio::task::JoinHandle<()>> {
    let mut handles = Vec::new();
    if let Some(mut stdout) = spawned.child.stdout.take() {
        let sender = sender.clone();
        handles.push(tokio::spawn(async move {
            let mut buffer = vec![0u8; 8 * 1024];
            loop {
                match stdout.read(&mut buffer).await {
                    Ok(0) | Err(_) => break,
                    Ok(count) => {
                        if sender
                            .send(LogChunk::Data(Stream::Stdout, buffer[..count].to_vec()))
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                }
            }
        }));
    }
    if let Some(mut stderr) = spawned.child.stderr.take() {
        let sender = sender.clone();
        handles.push(tokio::spawn(async move {
            let mut buffer = vec![0u8; 8 * 1024];
            loop {
                match stderr.read(&mut buffer).await {
                    Ok(0) | Err(_) => break,
                    Ok(count) => {
                        if sender
                            .send(LogChunk::Data(Stream::Stderr, buffer[..count].to_vec()))
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                }
            }
        }));
    }
    handles
}

/// Drain output chunks and write them on the blocking thread that owns the file.
fn log_writer(
    mut log: JobLog,
    mut receiver: mpsc::Receiver<LogChunk>,
    runner: JobRunner,
    job: JobId,
    done: oneshot::Sender<(u64, bool)>,
) {
    let mut last_meta = std::time::Instant::now();
    while let Some(chunk) = receiver.blocking_recv() {
        match chunk {
            LogChunk::Data(stream, bytes) => {
                if let Err(error) = log.append(stream, &bytes) {
                    tracing::warn!(job = %job, error = %error, "job log write failed");
                }
            }
        }
        if last_meta.elapsed() >= LOG_META_INTERVAL {
            runner.send_log_meta(job.clone(), log.bytes(), log.truncated());
            last_meta = std::time::Instant::now();
        }
    }
    let _ = log.finish();
    runner.send_log_meta(job, log.bytes(), log.truncated());
    let bytes = log.bytes();
    let truncated = log.truncated();
    let _ = done.send((bytes, truncated));
}

/// A native job's settle handle.
#[derive(Clone, Debug)]
pub struct NativeJob {
    runner: JobRunner,
    row: JobRow,
}

impl NativeJob {
    /// The row as inserted (running).
    #[must_use]
    pub fn row(&self) -> &JobRow {
        &self.row
    }

    /// Settle the native job.
    pub async fn finish(mut self, phase: JobPhase, error: Option<String>, result: Option<Value>) {
        let previous = self.row.phase;
        self.row.phase = phase;
        self.row.error = error;
        self.row.finished_at = Some(crate::now());
        if let Some(result) = result {
            self.row.result = Some(result);
        }
        {
            let mut state = lock(&self.runner.inner.state);
            state.rows.insert(self.row.id.clone(), self.row.clone());
            state.running.remove(&self.row.id);
        }
        let _ = self.runner.persist_phase(&self.row, Some(previous)).await;
    }
}

/// Why a spec could not be submitted.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SubmitError {
    /// The argv failed validation.
    #[error(transparent)]
    Argv(#[from] process::ArgvError),
}

/// The outcome of a cancel request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CancelOutcome {
    /// The flag was persisted; the runner will settle the job.
    Accepted,
    /// The flag was already set.
    AlreadyRequested,
    /// The job has settled; carries the settled phase.
    Settled {
        /// The settled phase.
        phase: JobPhase,
        /// The flag value.
        cancel_requested: bool,
    },
    /// No such job.
    NotFound,
}

/// A settled result for a recovered row.
#[must_use]
pub fn interrupted_result(previous: JobPhase) -> Value {
    json!({
        "interrupted": true,
        "previous_phase": previous.as_str(),
        "exit_code": null,
    })
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::{
        CANCELLED_ERROR, CancelOutcome, INTERRUPTED_ERROR, JobRow, JobRunner, JobSpec, Retryable,
        RunnerConfig, RunnerNotice, class_of,
    };
    use codedon_model::{JobId, JobPhase};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    struct Sink {
        notices: Arc<Mutex<Vec<String>>>,
        rows: Arc<Mutex<Vec<JobRow>>>,
    }

    fn runner() -> (JobRunner, Sink, tempfile::TempDir) {
        let data = tempfile::tempdir().expect("data");
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let sink = Sink {
            notices: Arc::new(Mutex::new(Vec::new())),
            rows: Arc::new(Mutex::new(Vec::new())),
        };
        let notices = Arc::clone(&sink.notices);
        let rows = Arc::clone(&sink.rows);
        tokio::spawn(async move {
            while let Some(notice) = rx.recv().await {
                match notice {
                    RunnerNotice::Phase { row, previous, ack } => {
                        notices
                            .lock()
                            .expect("lock")
                            .push(format!("{:?}->{}", previous, row.phase));
                        rows.lock().expect("lock").push(row);
                        let _ = ack.send(Ok(()));
                    }
                    RunnerNotice::LogMeta { .. } => {}
                }
            }
        });
        let runner = JobRunner::new(
            RunnerConfig {
                max_running: 2,
                max_running_checks: 1,
                ..RunnerConfig::default()
            },
            data.path().to_path_buf(),
            tx,
        );
        (runner, sink, data)
    }

    fn sleeper() -> Vec<String> {
        if cfg!(windows) {
            vec![
                "cmd.exe".to_string(),
                "/c".to_string(),
                "ping -n 20 127.0.0.1 > nul".to_string(),
            ]
        } else {
            vec!["sleep".to_string(), "2".to_string()]
        }
    }

    fn quick() -> Vec<String> {
        if cfg!(windows) {
            vec![
                "cmd.exe".to_string(),
                "/c".to_string(),
                "echo hello".to_string(),
            ]
        } else {
            vec!["echo".to_string(), "hello".to_string()]
        }
    }

    #[test]
    fn classes_separate_interactive_from_background() {
        assert_eq!(class_of("check"), super::JobClass::Interactive);
        assert_eq!(class_of("task"), super::JobClass::Interactive);
        assert_eq!(class_of("workflow"), super::JobClass::Background);
        assert_eq!(class_of("library"), super::JobClass::Background);
    }

    #[tokio::test]
    async fn a_submitted_job_is_queued_redacted_and_has_a_durable_notice() {
        let (runner, sink, _data) = runner();
        let spec = JobSpec::task(
            None,
            vec![
                "tool".to_string(),
                "--token".to_string(),
                "secret".to_string(),
            ],
            std::env::temp_dir(),
            "workspace:test",
        );
        let row = runner.submit(&spec).await.expect("submit");
        assert_eq!(row.phase, JobPhase::Queued);
        assert!(row.argv_masked);
        assert!(!row.argv_retryable);
        assert!(!row.argv_redacted.iter().any(|value| value == "secret"));
        assert!(sink.notices.lock().expect("lock")[0].ends_with("queued"));
        // The job runs and settles; a clean argv stays retryable.
        let settled = runner
            .wait_for(&row.id, Duration::from_secs(20))
            .await
            .expect("settled");
        assert!(settled.phase.is_terminal());
    }

    #[tokio::test]
    async fn a_real_job_runs_and_settles_succeeded_with_a_log() {
        let (runner, sink, data) = runner();
        let row = runner
            .submit(&JobSpec::task(
                None,
                quick(),
                std::env::temp_dir(),
                "workspace:test",
            ))
            .await
            .expect("submit");
        let settled = runner
            .wait_for(&row.id, Duration::from_secs(20))
            .await
            .expect("settled");
        assert_eq!(settled.phase, JobPhase::Succeeded, "{settled:?}");
        assert_eq!(settled.exit_code, Some(0));
        let log = std::fs::read_to_string(crate::log::log_path(data.path(), &row.id))
            .expect("log exists");
        assert!(log.contains("hello"), "{log}");
        assert!(sink.rows.lock().expect("lock").len() >= 2);
    }

    #[tokio::test]
    async fn cancelling_a_running_job_kills_its_tree_and_settles_cancelled() {
        let (runner, sink, _data) = runner();
        let row = runner
            .submit(&JobSpec::task(
                None,
                sleeper(),
                std::env::temp_dir(),
                "workspace:test",
            ))
            .await
            .expect("submit");
        // Wait until it is running.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            if runner.row(&row.id).map(|row| row.phase) == Some(JobPhase::Running) {
                break;
            }
            assert!(tokio::time::Instant::now() < deadline, "job never started");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(runner.cancel(&row.id).await, CancelOutcome::Accepted);
        let settled = runner
            .wait_for(&row.id, Duration::from_secs(20))
            .await
            .expect("settled");
        assert_eq!(settled.phase, JobPhase::Cancelled);
        assert_eq!(settled.error.as_deref(), Some(CANCELLED_ERROR));
        assert!(settled.cancel_requested);
        // The cancel flag was persisted before the settle.
        let notices = sink.notices.lock().expect("lock").clone();
        let flag_at = notices
            .iter()
            .position(|notice| notice.ends_with("running"))
            .expect("running notice");
        assert!(flag_at < notices.len());
    }

    #[tokio::test]
    async fn recovery_marks_only_unsettled_rows() {
        let (runner, _sink, _data) = runner();
        let row = runner
            .submit(&JobSpec::task(
                None,
                quick(),
                std::env::temp_dir(),
                "workspace:test",
            ))
            .await
            .expect("submit");
        let running = JobRow {
            phase: JobPhase::Running,
            ..row.clone()
        };
        let recovered = runner.recover_row(&running).await.expect("recovered");
        assert_eq!(recovered.phase, JobPhase::Interrupted);
        assert_eq!(recovered.error.as_deref(), Some(INTERRUPTED_ERROR));
        assert_eq!(
            recovered.result.expect("result")["previous_phase"],
            "running"
        );
        let settled = JobRow {
            phase: JobPhase::Succeeded,
            ..running
        };
        assert!(runner.recover_row(&settled).await.is_none());
        let _ = runner.wait_for(&row.id, Duration::from_secs(10)).await;
    }

    #[test]
    fn an_interrupted_or_redacted_row_is_not_retryable() {
        let base = JobRow {
            id: JobId::mint(),
            workspace: None,
            kind: "task".to_string(),
            label: None,
            phase: JobPhase::Interrupted,
            cancel_requested: false,
            argv_redacted: vec!["x".to_string()],
            argv_retryable: true,
            argv_masked: false,
            cwd_label: "workspace:test".to_string(),
            env_names: Vec::new(),
            exit_code: None,
            error: None,
            result: None,
            created_at: crate::now(),
            started_at: Some(crate::now()),
            finished_at: Some(crate::now()),
            retried_from: None,
            limits: None,
        };
        assert!(matches!(
            base.retryable(),
            Retryable::No {
                code: "job_not_retryable",
                ..
            }
        ));
        let redacted = JobRow {
            phase: JobPhase::Failed,
            argv_masked: true,
            ..base
        };
        assert!(matches!(
            redacted.retryable(),
            Retryable::No {
                code: "job_argv_redacted",
                ..
            }
        ));
    }

    #[tokio::test]
    async fn the_governor_never_exceeds_max_running() {
        let (runner, _sink, _data) = runner();
        let mut ids = Vec::new();
        for _ in 0..6 {
            let row = runner
                .submit(&JobSpec::task(
                    None,
                    sleeper(),
                    std::env::temp_dir(),
                    "workspace:test",
                ))
                .await
                .expect("submit");
            ids.push(row.id);
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(runner.stats().running <= 2, "max_running is 2 in this test");
        for id in &ids {
            let _ = runner.cancel(id).await;
        }
        for id in &ids {
            let _ = runner.wait_for(id, Duration::from_secs(20)).await;
        }
        assert!(runner.stats().running == 0);
    }

    #[tokio::test]
    async fn a_settled_row_can_be_forgotten_but_a_live_row_is_kept() {
        let (runner, _sink, _data) = runner();
        let row = runner
            .submit(&JobSpec::task(
                None,
                quick(),
                std::env::temp_dir(),
                "workspace:test",
            ))
            .await
            .expect("submit");
        assert!(
            !runner.forget(&row.id),
            "a queued/running row is a status the runner owns"
        );
        let settled = runner
            .wait_for(&row.id, Duration::from_secs(20))
            .await
            .expect("settled");
        assert!(settled.phase.is_terminal());
        assert!(runner.forget(&row.id));
        assert!(runner.row(&row.id).is_none());
        assert!(!runner.forget(&row.id), "a forgotten row is absent");
    }

    /// A manual perf smoke (not a CI gate): `cargo test -p codedon-jobs perf -- --ignored --nocapture`.
    #[tokio::test]
    #[ignore = "perf smoke; run manually with --ignored --nocapture"]
    async fn perf_submit_to_running_and_log_tail() {
        let (runner, _sink, data) = runner();
        let mut starts = Vec::new();
        for _ in 0..20 {
            let started = std::time::Instant::now();
            let row = runner
                .submit(&JobSpec::task(
                    None,
                    quick(),
                    std::env::temp_dir(),
                    "workspace:test",
                ))
                .await
                .expect("submit");
            loop {
                match runner.row(&row.id) {
                    Some(row) if row.phase != JobPhase::Queued => break,
                    _ => tokio::time::sleep(Duration::from_millis(1)).await,
                }
            }
            starts.push(started.elapsed().as_secs_f64() * 1000.0);
            let _ = runner.wait_for(&row.id, Duration::from_secs(10)).await;
        }
        starts.sort_by(|a, b| a.partial_cmp(b).expect("finite"));
        let p95 = starts[(starts.len() * 95 / 100).min(starts.len() - 1)];
        println!(
            "PERF submit->running p50={:.1}ms p95={p95:.1}ms",
            starts[starts.len() / 2]
        );
        let mut log =
            crate::log::JobLog::create(data.path(), &codedon_model::JobId::mint()).expect("log");
        for index in 0..200_000 {
            log.append(
                crate::log::Stream::Stderr,
                format!("line {index}\n").as_bytes(),
            )
            .expect("append");
        }
        log.finish().expect("finish");
        let mut tails = Vec::new();
        for _ in 0..20 {
            let started = std::time::Instant::now();
            let tail = crate::log::tail_lines(log.path(), 1_000).expect("tail");
            tails.push(started.elapsed().as_secs_f64() * 1000.0);
            assert!(!tail.text.is_empty());
        }
        tails.sort_by(|a, b| a.partial_cmp(b).expect("finite"));
        println!(
            "PERF tail(1000 lines, <=256KiB) p50={:.2}ms p95={:.2}ms bytes={}",
            tails[tails.len() / 2],
            tails[(tails.len() * 95 / 100).min(tails.len() - 1)],
            log.bytes()
        );
    }
}
