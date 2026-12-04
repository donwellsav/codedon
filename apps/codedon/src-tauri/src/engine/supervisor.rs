//! The engine supervisor: spawn/attach, health probes, restart with backoff, and the idle gate.
//!
//! Architecture §2.4 is the specification:
//!
//! - health probes + SSE liveness drive a four-state machine
//!   (`connecting | ready | restarting | failed`) — the step-6 gate's observable;
//! - restarts back off **1 s, 2 s, 4 s, 8 s, 16 s, 30 s cap**;
//! - **five failures in 60 s** stops retrying and shows one diagnostics dialog (log path, last 20
//!   stderr lines); never a silent loop;
//! - a restart is **deferred while work is active** (the idle gate), and the status says why;
//! - a contract mismatch is fatal immediately: the shell must not drive a different engine major.
//!
//! The module is split so the interesting half is testable without a process:
//!
//! | part | testability |
//! | --- | --- |
//! | [`CoreState`] — pure state machine, failure window, backoff | unit tests with a fake clock |
//! | [`LocalEngine`] — spawn/attach/probe/stop against a real child | integration tests (`tests/supervisor.rs`) spawning the test double |
//! | [`run`] — the loop wiring the two | integration tests |
//!
//! Restart *intent* never signals a pid: there is no `kill(pid)` path. On Windows, `Child::kill` is
//! the OS handle for the process the shell spawned itself (which is the only process it may kill);
//! an attached engine is stopped with `POST /v1/shutdown` instead (architecture §2.5).

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use codedon_api::HealthResponse;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{Notify, mpsc, watch};

use crate::error::ShellError;
use crate::error::codes;

use super::binary::{self, EngineProgram};
use super::client::EngineClient;
use super::record;
use super::status::{
    ConnectionState, EngineDiagnostics, EngineHealthSnapshot, EngineSource, EngineStatus,
    StatusError,
};
use super::{EngineError, EngineToken};

/// The default backoff ladder from architecture §2.4 (1, 2, 4, 8, 16, 30 s cap).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackoffPolicy {
    steps: Vec<Duration>,
}

impl BackoffPolicy {
    /// Build a policy from an explicit ladder.
    #[must_use]
    pub fn new(steps: Vec<Duration>) -> Self {
        assert!(
            !steps.is_empty(),
            "a backoff ladder needs at least one step"
        );
        Self { steps }
    }

    /// The documented default ladder.
    #[must_use]
    pub fn default_ladder() -> Self {
        Self::new(vec![
            Duration::from_secs(1),
            Duration::from_secs(2),
            Duration::from_secs(4),
            Duration::from_secs(8),
            Duration::from_secs(16),
            Duration::from_secs(30),
        ])
    }

    /// The delay before attempt `attempt` (1-based); capped at the last step.
    #[must_use]
    pub fn delay(&self, attempt: u32) -> Duration {
        let index = usize::try_from(attempt.saturating_sub(1)).unwrap_or(usize::MAX);
        self.steps
            .get(index)
            .copied()
            .unwrap_or_else(|| *self.steps.last().expect("non-empty ladder"))
    }
}

impl Default for BackoffPolicy {
    fn default() -> Self {
        Self::default_ladder()
    }
}

/// How the supervisor is configured. Every timing is injectable so the tests can run in seconds
/// rather than minutes without changing the production defaults.
#[derive(Debug, Clone)]
pub struct SupervisorConfig {
    /// The data directory the engine is pointed at.
    pub data_dir: PathBuf,
    /// An explicit engine binary (`--engine-bin`); `None` means discover it.
    pub program: Option<PathBuf>,
    /// Extra environment variables for the spawned engine (the test double uses this).
    pub engine_env: Vec<(String, String)>,
    /// The restart ladder.
    pub backoff: BackoffPolicy,
    /// The failure window (5 failures in 60 s by default).
    pub failure_window: Duration,
    /// The failure threshold inside the window.
    pub failure_threshold: usize,
    /// How long to wait for a spawned engine to answer after it is started.
    pub start_timeout: Duration,
    /// How often to probe `/v1/health` once ready.
    pub probe_interval: Duration,
}

impl SupervisorConfig {
    /// The production configuration for a data directory.
    #[must_use]
    pub fn new(data_dir: impl Into<PathBuf>) -> Self {
        Self {
            data_dir: data_dir.into(),
            program: None,
            engine_env: Vec::new(),
            backoff: BackoffPolicy::default_ladder(),
            failure_window: Duration::from_secs(60),
            failure_threshold: 5,
            start_timeout: Duration::from_secs(20),
            probe_interval: Duration::from_secs(2),
        }
    }
}

/// The idle gate: restarts are deferred while any activity lease is held.
///
/// Step 6 has no agent turns or jobs yet, so the leases are taken by the pieces that *will* hold
/// them (an SSE subscription, a file write in flight) and by the tests; the gate itself is the
/// product rule, not scaffolding. A deferred restart is visible in [`EngineStatus`]
/// (`restart_deferred_reason`) rather than silently ignored.
#[derive(Debug, Clone, Default)]
pub struct ActivityGate {
    active: Arc<AtomicUsize>,
    idle: Arc<Notify>,
}

impl ActivityGate {
    /// Create a gate with no active work.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Take a lease: while it is alive, restarts are deferred.
    #[must_use]
    pub fn lease(&self) -> ActivityLease {
        self.active.fetch_add(1, Ordering::SeqCst);
        ActivityLease { gate: self.clone() }
    }

    /// True when no lease is held.
    #[must_use]
    pub fn is_idle(&self) -> bool {
        self.active.load(Ordering::SeqCst) == 0
    }

    /// The number of live leases.
    #[must_use]
    pub fn active(&self) -> usize {
        self.active.load(Ordering::SeqCst)
    }

    /// Wait until no lease is held (used by the supervisor loop).
    async fn wait_idle(&self) {
        loop {
            let notified = self.idle.notified();
            if self.is_idle() {
                return;
            }
            notified.await;
        }
    }
}

/// A held activity lease. Dropping it reopens the idle gate.
#[derive(Debug)]
pub struct ActivityLease {
    gate: ActivityGate,
}

impl Drop for ActivityLease {
    fn drop(&mut self) {
        if self.gate.active.fetch_sub(1, Ordering::SeqCst) == 1 {
            self.gate.idle.notify_waiters();
        }
    }
}

/// A command the UI can send to the supervisor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SupervisorCommand {
    /// Stop the engine (if we own it) and reconnect.
    Restart,
    /// Stop the engine and the supervisor.
    Shutdown,
}

/// A handle to the running supervisor: status, restart and shutdown.
#[derive(Debug)]
pub struct SupervisorHandle {
    status: watch::Receiver<EngineStatus>,
    commands: mpsc::Sender<SupervisorCommand>,
    activity: ActivityGate,
    data_dir: Arc<PathBuf>,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

impl SupervisorHandle {
    /// Start the supervisor (it begins connecting immediately).
    pub fn start(config: SupervisorConfig) -> Result<Self, EngineError> {
        Self::start_with(config, ActivityGate::new())
    }

    /// Start with an injected activity gate (so a caller can hold leases before the first connect).
    pub fn start_with(
        config: SupervisorConfig,
        activity: ActivityGate,
    ) -> Result<Self, EngineError> {
        std::fs::create_dir_all(&config.data_dir).map_err(|error| EngineError::Spawn {
            message: format!(
                "cannot create the data directory {}: {error}",
                config.data_dir.display()
            ),
        })?;
        let data_dir = Arc::new(config.data_dir.clone());
        let initial = EngineStatus::connecting(&config.data_dir);
        let (status_tx, status_rx) = watch::channel(initial);
        let (commands_tx, commands_rx) = mpsc::channel(8);
        let runner_config = config;
        let runner_activity = activity.clone();
        let task = tokio::spawn(async move {
            run(runner_config, runner_activity, status_tx, commands_rx).await;
        });
        Ok(Self {
            status: status_rx,
            commands: commands_tx,
            activity,
            data_dir,
            task: Mutex::new(Some(task)),
        })
    }

    /// The data directory this supervisor drives.
    #[must_use]
    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    /// A receiver for status changes.
    #[must_use]
    pub fn subscribe(&self) -> watch::Receiver<EngineStatus> {
        self.status.clone()
    }

    /// The current status.
    #[must_use]
    pub fn status(&self) -> EngineStatus {
        self.status.borrow().clone()
    }

    /// The activity gate (commands take leases; the tests hold them).
    #[must_use]
    pub fn activity(&self) -> ActivityGate {
        self.activity.clone()
    }

    /// Take an activity lease: restarts are deferred while it is held.
    #[must_use]
    pub fn lease(&self) -> ActivityLease {
        self.activity.lease()
    }

    /// Request a restart. Refused (not silently dropped) while the idle gate is closed.
    pub async fn restart(&self) -> Result<EngineStatus, ShellError> {
        if !self.activity.is_idle() {
            return Err(ShellError::new(
                codes::RESTART_DEFERRED,
                "the engine restart is deferred while work is active",
            )
            .retryable()
            .with_details(serde_json::json!({ "active_leases": self.activity.active() })));
        }
        self.commands
            .send(SupervisorCommand::Restart)
            .await
            .map_err(|_| {
                ShellError::new(
                    codes::ENGINE_NOT_SUPERVISED,
                    "the supervisor task has stopped",
                )
            })?;
        Ok(self.status())
    }

    /// Stop the engine (if the shell owns it) and the supervisor.
    pub async fn shutdown(&self) {
        let _ = self.commands.send(SupervisorCommand::Shutdown).await;
        let handle = self.task.lock().expect("task mutex").take();
        if let Some(handle) = handle {
            let _ = handle.await;
        }
    }
}

/// The pure state machine: no IO, no clock, no child process.
#[derive(Debug)]
struct CoreState {
    status: EngineStatus,
    failure_times: VecDeque<Instant>,
    failure_threshold: usize,
    failure_window: Duration,
    backoff: BackoffPolicy,
    engine_binary: Option<String>,
    log_path: String,
    record_path: String,
    stderr_tail: Arc<Mutex<VecDeque<String>>>,
    /// True once an engine has answered; from then on every attempt is a restart.
    ever_ready: bool,
}

/// What to do after a failed attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RetryDecision {
    /// How long to wait before the next attempt.
    delay: Option<Duration>,
    /// True when the failure budget is exhausted and the supervisor must stop retrying.
    exhausted: bool,
}

impl CoreState {
    fn new(config: &SupervisorConfig, stderr_tail: Arc<Mutex<VecDeque<String>>>) -> Self {
        Self {
            status: EngineStatus::connecting(&config.data_dir),
            failure_times: VecDeque::new(),
            failure_threshold: config.failure_threshold.max(1),
            failure_window: config.failure_window,
            backoff: config.backoff.clone(),
            engine_binary: None,
            log_path: config
                .data_dir
                .join("engine.log")
                .to_string_lossy()
                .to_string(),
            record_path: record::EngineRecord::path(&config.data_dir)
                .to_string_lossy()
                .to_string(),
            stderr_tail,
            ever_ready: false,
        }
    }

    fn state(&self) -> ConnectionState {
        self.status.state
    }

    fn begin_attempt(&mut self) -> u32 {
        // `connecting` only describes the *first* attempt of a shell that has never had a working
        // engine. Once the engine has been ready, every later attempt is a restart — the UI must not
        // report "connecting" for an engine that was working and went away (architecture §2.4).
        self.status.state = if self.ever_ready || self.status.attempt > 0 {
            ConnectionState::Restarting
        } else {
            ConnectionState::Connecting
        };
        self.status.attempt = self.status.attempt.saturating_add(1);
        self.status.next_retry_in_ms = None;
        self.status.attempt
    }

    fn on_ready(&mut self, health: &HealthResponse, source: EngineSource, db_user_version: u32) {
        self.ever_ready = true;
        self.status.state = ConnectionState::Ready;
        self.status.source = Some(source);
        self.status.attempt = 0;
        self.status.next_retry_in_ms = None;
        self.status.last_error = None;
        self.status.health = Some(EngineHealthSnapshot::from_health(health, db_user_version));
        self.status.restart_deferred_reason = None;
        self.failure_times.clear();
        self.refresh_diagnostics(0);
    }

    fn on_probe(&mut self, health: &HealthResponse, db_user_version: u32) {
        if self.status.state == ConnectionState::Ready {
            self.status.health = Some(EngineHealthSnapshot::from_health(health, db_user_version));
        }
    }

    fn defer(&mut self, reason: impl Into<String>) {
        self.status.restart_deferred_reason = Some(reason.into());
    }

    fn clear_deferral(&mut self) {
        self.status.restart_deferred_reason = None;
    }

    /// Register a failure and decide the next step.
    fn on_failure(&mut self, error: &EngineError, now: Instant) -> RetryDecision {
        let fatal = matches!(error, EngineError::ContractMismatch { .. });
        self.status.state = ConnectionState::Restarting;
        self.status.health = None;
        self.status.last_error = Some(StatusError {
            code: error.code().to_string(),
            message: error.to_string(),
            retryable: error.is_retryable(),
        });
        self.failure_times.push_back(now);
        while let Some(front) = self.failure_times.front() {
            if now.duration_since(*front) > self.failure_window {
                self.failure_times.pop_front();
            } else {
                break;
            }
        }
        let failures = self.failure_times.len();
        self.refresh_diagnostics(failures as u32);
        if fatal || failures >= self.failure_threshold {
            self.status.state = ConnectionState::Failed;
            self.status.next_retry_in_ms = None;
            return RetryDecision {
                delay: None,
                exhausted: true,
            };
        }
        let delay = self.backoff.delay(self.status.attempt.max(1));
        self.status.next_retry_in_ms = Some(u64::try_from(delay.as_millis()).unwrap_or(u64::MAX));
        RetryDecision {
            delay: Some(delay),
            exhausted: false,
        }
    }

    /// A manual restart clears the failure budget and starts again at attempt 0.
    fn request_restart(&mut self) {
        self.status.state = ConnectionState::Restarting;
        self.status.attempt = 0;
        self.status.health = None;
        self.status.source = None;
        self.status.next_retry_in_ms = None;
        self.status.restart_deferred_reason = None;
        self.failure_times.clear();
        self.status.diagnostics = None;
    }

    fn refresh_diagnostics(&mut self, failures: u32) {
        let tail = self
            .stderr_tail
            .lock()
            .map(|tail| tail.iter().cloned().collect::<Vec<_>>())
            .unwrap_or_default();
        self.status.diagnostics = Some(EngineDiagnostics {
            data_dir: self
                .status
                .diagnostics
                .as_ref()
                .map_or_else(String::new, |diagnostics| diagnostics.data_dir.clone()),
            record_path: self.record_path.clone(),
            log_path: Some(self.log_path.clone()),
            stderr_tail: tail,
            engine_binary: self.engine_binary.clone(),
            failures,
        });
    }

    fn set_binary(&mut self, path: &Path) {
        self.engine_binary = Some(path.to_string_lossy().to_string());
    }
}

fn publish(tx: &watch::Sender<EngineStatus>, status: &EngineStatus) {
    let _ = tx.send(status.clone());
}

/// The IO half: one engine child/attachment at a time.
struct LocalEngine {
    config: SupervisorConfig,
    program: Option<EngineProgram>,
    child: Option<Child>,
    client: Option<EngineClient>,
    record: Option<super::record::EngineRecord>,
    stderr_tail: Arc<Mutex<VecDeque<String>>>,
    owns_process: bool,
}

impl LocalEngine {
    fn new(config: &SupervisorConfig, stderr_tail: Arc<Mutex<VecDeque<String>>>) -> Self {
        Self {
            config: config.clone(),
            program: None,
            child: None,
            client: None,
            record: None,
            stderr_tail,
            owns_process: false,
        }
    }

    fn tail_snapshot(&self) -> String {
        self.stderr_tail
            .lock()
            .map(|tail| tail.iter().cloned().collect::<Vec<_>>().join("\n"))
            .unwrap_or_default()
    }

    /// Attach to a running engine if one answers, otherwise spawn one.
    async fn attach_or_start(
        &mut self,
    ) -> Result<(HealthResponse, EngineSource, u32), EngineError> {
        if record::exists(&self.config.data_dir) {
            if let Ok((health, db_user_version)) = self.attach().await {
                return Ok((health, EngineSource::Attached, db_user_version));
            }
            // Stale record (crash, or a shutdown that could not remove it): fall through to spawn.
            self.client = None;
        }
        let (health, db_user_version) = self.spawn().await?;
        Ok((health, EngineSource::Spawned, db_user_version))
    }

    async fn attach(&mut self) -> Result<(HealthResponse, u32), EngineError> {
        let record = record::read(&self.config.data_dir)?;
        let token = EngineToken::load(&record.token_path())?;
        let client = EngineClient::from_record(&record, token)?;
        let health = client.health().await?;
        check_contract(&health)?;
        let db_user_version = record.schema.db_user_version;
        self.client = Some(client);
        self.record = Some(record);
        self.owns_process = false;
        Ok((health, db_user_version))
    }

    async fn spawn(&mut self) -> Result<(HealthResponse, u32), EngineError> {
        self.stop().await;
        let program = self.engine_program()?;
        let mut command = Command::new(&program.program);
        command.args(program.serve_args(&self.config.data_dir));
        command.envs(self.config.engine_env.iter().cloned());
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            // If the shell dies, the OS closes the pipe; the engine is NOT killed by this
            // (kill_on_drop only fires when the Child handle is dropped, and the supervisor
            // deliberately does not drop it while it owns the process).
            .kill_on_drop(true);
        crate::no_window::hide_console_tokio(&mut command);
        let mut child = command.spawn().map_err(|error| EngineError::Spawn {
            message: format!(
                "cannot start {}: {error}; stderr so far: {}",
                program.program.display(),
                self.tail_snapshot()
            ),
        })?;
        if let Some(stderr) = child.stderr.take() {
            spawn_stderr_reader(stderr, self.stderr_tail.clone());
        }
        self.child = Some(child);
        self.owns_process = true;
        self.program = Some(program);

        let deadline = Instant::now() + self.config.start_timeout;
        let mut last_message = "the engine has not written engine.json yet".to_string();
        loop {
            if let Some(child) = self.child.as_mut()
                && let Ok(Some(status)) = child.try_wait()
            {
                return Err(EngineError::Spawn {
                    message: format!(
                        "the engine exited during startup with {status}; stderr: {}",
                        self.tail_snapshot()
                    ),
                });
            }
            if record::exists(&self.config.data_dir) {
                match record::read(&self.config.data_dir) {
                    Ok(record) => match EngineToken::load(&record.token_path()) {
                        Ok(token) => match EngineClient::from_record(&record, token) {
                            Ok(client) => match client.health().await {
                                Ok(health) => {
                                    check_contract(&health)?;
                                    let db_user_version = record.schema.db_user_version;
                                    self.client = Some(client);
                                    self.record = Some(record);
                                    return Ok((health, db_user_version));
                                }
                                Err(error) => last_message = error.to_string(),
                            },
                            Err(error) => last_message = error.to_string(),
                        },
                        Err(error) => last_message = error.to_string(),
                    },
                    Err(error) => last_message = error.to_string(),
                }
            }
            if Instant::now() >= deadline {
                let _ = self.stop().await;
                return Err(EngineError::StartTimeout {
                    timeout_ms: u64::try_from(self.config.start_timeout.as_millis())
                        .unwrap_or(u64::MAX),
                    message: format!("{last_message}; stderr: {}", self.tail_snapshot()),
                });
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    fn engine_program(&mut self) -> Result<EngineProgram, EngineError> {
        if let Some(program) = &self.program {
            return Ok(program.clone());
        }
        let program = binary::discover(self.config.program.clone())?;
        self.program = Some(program.clone());
        Ok(program)
    }

    async fn probe(&mut self) -> Result<(HealthResponse, u32), EngineError> {
        let client = self
            .client
            .as_ref()
            .ok_or_else(|| EngineError::NotRunning {
                path: record::EngineRecord::path(&self.config.data_dir)
                    .to_string_lossy()
                    .to_string(),
            })?;
        let health = client.health().await?;
        check_contract(&health)?;
        let db_user_version = self
            .record
            .as_ref()
            .map(|record| record.schema.db_user_version)
            .unwrap_or(0);
        Ok((health, db_user_version))
    }

    /// Stop: kill the child the shell spawned, or ask an attached engine to shut down.
    async fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill().await;
            let _ = child.wait().await;
        } else if !self.owns_process
            && let Some(client) = self.client.take()
        {
            let _ = client.shutdown().await;
        }
        self.client = None;
        self.owns_process = false;
    }
}

fn spawn_stderr_reader(stderr: tokio::process::ChildStderr, tail: Arc<Mutex<VecDeque<String>>>) {
    tokio::spawn(async move {
        let mut lines = BufReader::new(stderr).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if let Ok(mut tail) = tail.lock() {
                if tail.len() >= 20 {
                    tail.pop_front();
                }
                tail.push_back(line);
            }
        }
    });
}

/// The engine must speak this shell's contract version; anything else is fatal.
fn check_contract(health: &HealthResponse) -> Result<(), EngineError> {
    if health.contract.version != codedon_api::CONTRACT_VERSION {
        return Err(EngineError::ContractMismatch {
            engine: health.contract.version.clone(),
            shell: codedon_api::CONTRACT_VERSION.to_string(),
        });
    }
    Ok(())
}

/// The supervisor loop.
async fn run(
    config: SupervisorConfig,
    activity: ActivityGate,
    status_tx: watch::Sender<EngineStatus>,
    mut commands: mpsc::Receiver<SupervisorCommand>,
) {
    let stderr_tail = Arc::new(Mutex::new(VecDeque::new()));
    let mut core = CoreState::new(&config, stderr_tail.clone());
    let mut engine = LocalEngine::new(&config, stderr_tail);
    publish(&status_tx, &core.status);

    loop {
        match core.state() {
            ConnectionState::Connecting | ConnectionState::Restarting => {
                // The idle gate: never restart while work is in flight.
                if !activity.is_idle() {
                    if core.status.restart_deferred_reason.is_none() {
                        core.defer("engine restart deferred while work is active");
                        publish(&status_tx, &core.status);
                    }
                    tokio::select! {
                        () = activity.wait_idle() => {}
                        command = commands.recv() => match command {
                            Some(SupervisorCommand::Shutdown) | None => {
                                engine.stop().await;
                                return;
                            }
                            Some(SupervisorCommand::Restart) => core.request_restart(),
                        },
                    }
                    continue;
                }
                core.clear_deferral();
                core.begin_attempt();
                publish(&status_tx, &core.status);
                match engine.attach_or_start().await {
                    Ok((health, source, db_user_version)) => {
                        if let Some(program) = engine.program.as_ref() {
                            core.set_binary(&program.program);
                        }
                        core.on_ready(&health, source, db_user_version);
                        publish(&status_tx, &core.status);
                    }
                    Err(error) => {
                        if let Some(program) = engine.program.as_ref() {
                            core.set_binary(&program.program);
                        }
                        let decision = core.on_failure(&error, Instant::now());
                        publish(&status_tx, &core.status);
                        if let Some(delay) = decision.delay {
                            tokio::select! {
                                () = tokio::time::sleep(delay) => {}
                                command = commands.recv() => match command {
                                    Some(SupervisorCommand::Shutdown) | None => {
                                        engine.stop().await;
                                        return;
                                    }
                                    Some(SupervisorCommand::Restart) => core.request_restart(),
                                },
                            }
                        }
                    }
                }
            }
            ConnectionState::Ready => {
                tokio::select! {
                    () = tokio::time::sleep(config.probe_interval) => {
                        match engine.probe().await {
                            Ok((health, db_user_version)) => core.on_probe(&health, db_user_version),
                            Err(error) => {
                                let _decision = core.on_failure(&error, Instant::now());
                                publish(&status_tx, &core.status);
                            }
                        }
                        publish(&status_tx, &core.status);
                    }
                    command = commands.recv() => match command {
                        Some(SupervisorCommand::Shutdown) | None => {
                            engine.stop().await;
                            return;
                        }
                        Some(SupervisorCommand::Restart) => {
                            engine.stop().await;
                            core.request_restart();
                            publish(&status_tx, &core.status);
                        }
                    },
                }
            }
            ConnectionState::Failed => {
                tokio::select! {
                    command = commands.recv() => match command {
                        Some(SupervisorCommand::Shutdown) | None => {
                            engine.stop().await;
                            return;
                        }
                        Some(SupervisorCommand::Restart) => {
                            engine.stop().await;
                            core.request_restart();
                            publish(&status_tx, &core.status);
                        }
                    },
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use super::{ActivityGate, BackoffPolicy, CoreState, SupervisorConfig};
    use crate::engine::EngineError;
    use crate::engine::status::ConnectionState;

    fn core() -> CoreState {
        let config = SupervisorConfig {
            data_dir: std::path::PathBuf::from("/data"),
            backoff: BackoffPolicy::new(vec![
                Duration::from_secs(1),
                Duration::from_secs(2),
                Duration::from_secs(4),
            ]),
            failure_window: Duration::from_secs(60),
            failure_threshold: 3,
            ..SupervisorConfig::new("/data")
        };
        CoreState::new(&config, Arc::new(Mutex::new(Default::default())))
    }

    #[test]
    fn the_backoff_ladder_is_the_documented_one() {
        let policy = BackoffPolicy::default_ladder();
        let delays: Vec<u64> = (1..=8)
            .map(|attempt| policy.delay(attempt).as_secs())
            .collect();
        assert_eq!(delays, vec![1, 2, 4, 8, 16, 30, 30, 30]);
        assert_eq!(policy.delay(99).as_secs(), 30);
    }

    #[test]
    fn the_initial_state_is_connecting() {
        let core = core();
        assert_eq!(core.state(), ConnectionState::Connecting);
    }

    #[test]
    fn three_failures_inside_the_window_exhaust_the_budget() {
        let mut core = core();
        let now = Instant::now();
        let error = EngineError::NotRunning {
            path: "/data/engine.json".to_string(),
        };
        for attempt in 1..=2 {
            core.begin_attempt();
            let decision = core.on_failure(&error, now);
            assert!(!decision.exhausted, "failure {attempt} must retry");
            assert!(decision.delay.is_some());
        }
        core.begin_attempt();
        let decision = core.on_failure(&error, now);
        assert!(
            decision.exhausted,
            "the third failure must exhaust the budget"
        );
        assert_eq!(core.state(), ConnectionState::Failed);
        assert!(core.status.next_retry_in_ms.is_none());
        assert_eq!(
            core.status
                .diagnostics
                .as_ref()
                .expect("diagnostics")
                .failures,
            3
        );
    }

    #[test]
    fn a_contract_mismatch_is_fatal_on_the_first_failure() {
        let mut core = core();
        core.begin_attempt();
        let decision = core.on_failure(
            &EngineError::ContractMismatch {
                engine: "v2".to_string(),
                shell: "v1".to_string(),
            },
            Instant::now(),
        );
        assert!(decision.exhausted);
        assert_eq!(core.state(), ConnectionState::Failed);
        assert_eq!(
            core.status.last_error.as_ref().expect("last error").code,
            "engine_contract_mismatch"
        );
    }

    #[test]
    fn a_manual_restart_clears_the_failure_budget() {
        let mut core = core();
        for _ in 0..3 {
            core.begin_attempt();
            core.on_failure(
                &EngineError::NotRunning {
                    path: "/data/engine.json".to_string(),
                },
                Instant::now(),
            );
        }
        assert_eq!(core.state(), ConnectionState::Failed);
        core.request_restart();
        assert_eq!(core.state(), ConnectionState::Restarting);
        assert!(core.failure_times.is_empty());
        assert_eq!(core.status.attempt, 0);
    }

    #[test]
    fn a_restart_is_deferred_while_a_lease_is_held() {
        let gate = ActivityGate::new();
        assert!(gate.is_idle());
        let lease = gate.lease();
        assert!(!gate.is_idle());
        assert_eq!(gate.active(), 1);
        drop(lease);
        assert!(gate.is_idle());
    }
}
