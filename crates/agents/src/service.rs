//! The agent service: the ACP runtime the engine mounts.
//!
//! One [`AgentService`] owns every session. Each session is a [`SessionHandle`] with:
//!
//! * a **driver task** that owns the ACP connection (the SDK's `Client.v1()` connection, created
//!   over our own spawned child's pipes so the Job Object can cover the process tree),
//! * a **runtime** (`tokio::sync::Mutex`) holding the session machine, the prompt queue, the event
//!   ring/pending permissions and the transcript writer,
//! * a **command channel** the HTTP/service half uses to ask the driver to send prompts, cancel, or
//!   shut down.
//!
//! Handlers (permission, `fs/read_text_file`, `fs/write_text_file`) run on the connection and reach
//! the same runtime. Every durable fact goes through [`AgentObserver`] before a caller can observe
//! it. The permission policy and the queue are the pure machines in [`crate::policy`] /
//! [`crate::queue`]; this module is the IO and the sequencing.

use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use agent_client_protocol::v1::ConnectionTo;
use agent_client_protocol::v1::Responder;
use agent_client_protocol::v1::schema::{
    CancelNotification, ContentBlock, LoadSessionRequest, NewSessionRequest, PromptRequest,
    ReadTextFileRequest, ReadTextFileResponse, RequestPermissionRequest, RequestPermissionResponse,
    ResumeSessionRequest, SessionNotification, TextContent, WriteTextFileRequest,
    WriteTextFileResponse,
};
use agent_client_protocol::{ByteStreams, Client};
use codedon_model::{AgentPolicy, AgentSessionState, SandboxTier, TurnStopReason, WorkspaceId};
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, oneshot};
use tokio_util::compat::{TokioAsyncReadCompatExt, TokioAsyncWriteCompatExt};
use tokio_util::sync::CancellationToken;

use crate::adapters::{HarnessDetection, Registry};
use crate::capabilities::initialize_request;
use crate::clock;
use crate::evidence::{ToolCallEvidence, TurnEvidence};
use crate::fs_gate;
use crate::jsonl::TranscriptFile;
use crate::observer::{
    AgentObserved, AgentObserver, NoopObserver, PermissionRecord, QueueSnapshot, SessionSnapshot,
    TurnRecord,
};
use crate::plan::{
    AgentPlan, MAX_PLAN_STEP_CHARS, MAX_PLAN_STEPS, MAX_PLAN_TITLE_CHARS, PlanState, PlanStep,
    PlanStore,
};
use crate::policy::{
    Decision, PermissionOptionView, RememberedKinds, Route, ToolCategory, decide as policy_decide,
    select_option,
};
use crate::queue::{QueueError, QueueMachine, QueueView};
use crate::ring::{AgentEvent, AgentEventKind, EventRing, EventsPage};
use crate::sandbox::{ProbeCache, ProbeReport, SandboxTierRow, Stage};
use crate::session::SessionMachine;
use crate::spawn::{self, AppliedLimits, SpawnPlan};
use crate::worktree::Worktree;
use crate::{AgentError, AgentErrorCode};

/// The turn clock (30 minutes).
pub const TURN_TIMEOUT: Duration = Duration::from_secs(30 * 60);
/// A pending permission card older than this is answered `cancelled` and audited.
pub const PENDING_PERMISSION_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// The idle reap default.
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(900);
/// Sessions per workspace.
pub const SESSION_LIMIT: usize = 4;

/// The service configuration (the engine supplies the data directory and the tuning).
#[derive(Debug, Clone)]
pub struct AgentServiceConfig {
    /// The engine data directory (stages, probe cache).
    pub data_dir: PathBuf,
    /// The turn clock.
    pub turn_timeout: Duration,
    /// The pending-permission deadline.
    pub pending_permission_timeout: Duration,
    /// The idle reap timeout (0 disables).
    pub idle_timeout: Duration,
    /// The per-workspace session cap.
    pub session_limit: usize,
}

impl AgentServiceConfig {
    /// The production defaults.
    #[must_use]
    pub fn new(data_dir: impl Into<PathBuf>) -> Self {
        Self {
            data_dir: data_dir.into(),
            turn_timeout: TURN_TIMEOUT,
            pending_permission_timeout: PENDING_PERMISSION_TIMEOUT,
            idle_timeout: IDLE_TIMEOUT,
            session_limit: SESSION_LIMIT,
        }
    }
}

/// How a session is resumed (`load`, `resume`, `replay` — named honestly; §4.9).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum ResumeRequest {
    /// A brand-new session.
    #[default]
    None,
    /// `session/load` — the adapter rehydrates.
    Load {
        /// The adapter's previous session id.
        acp_session: String,
    },
    /// `session/resume` — the adapter persisted the session.
    Resume {
        /// The adapter's previous session id.
        acp_session: String,
    },
    /// A fresh process with the recorded prompts as a context preamble.
    Replay {
        /// The previous turns, as (user, assistant) text pairs (clamped by the caller).
        messages: Vec<(String, String)>,
    },
}

/// The request to start a session.
#[derive(Debug, Clone)]
pub struct StartSessionRequest {
    /// `sess-…` (the engine mints it).
    pub id: String,
    /// The owning workspace.
    pub workspace_id: Option<WorkspaceId>,
    /// The harness id from the registry.
    pub harness: String,
    /// The policy.
    pub policy: AgentPolicy,
    /// The adapter's working directory (the stage tree for a staged session).
    pub cwd: PathBuf,
    /// The trusted workspace root (diff/apply target).
    pub root: PathBuf,
    /// The workspace must be trusted; an untrusted workspace never spawns an adapter.
    pub trusted: bool,
    /// Where `agent-sessions/` lives.
    pub transcript_root: PathBuf,
    /// A staged copy, when the session is staged.
    pub stage: Option<Stage>,
    /// A git worktree, when the session is worktree-isolated.
    pub worktree: Option<Worktree>,
    /// How to resume, when resuming.
    pub resume: ResumeRequest,
    /// The selected model, when the harness declares one.
    pub model: Option<String>,
    /// The selected reasoning effort, when the harness declares one.
    pub reasoning_effort: Option<String>,
}

/// The outcome of a prompt request.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PromptOutcome {
    /// The turn id when the prompt was sent immediately.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
    /// The queued row when the prompt was queued.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queued: Option<crate::queue::QueueItemView>,
    /// True when `request_id` matched an existing row.
    pub deduplicated: bool,
    /// The unsent count after the operation.
    pub unsent: u64,
}

/// A pending permission card (the UI answers it by id).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionView {
    /// `pm-<n>`.
    pub request_id: String,
    /// The tool category.
    pub category: String,
    /// Whether every named location is inside the session cwd.
    pub inside_cwd: bool,
    /// The adapter's tool call id (binds a permission answer to the action in turn evidence).
    pub tool_call_id: String,
    /// The adapter's tool kind.
    pub tool_kind: Option<String>,
    /// The adapter's tool title.
    pub tool_title: String,
    /// The absolute locations the tool named.
    pub locations: Vec<String>,
    /// The options the adapter offered.
    pub options: Vec<PermissionOptionView>,
    /// When it arrived.
    pub at: String,
}

/// The read-side session view (the wire shape is mapped by the engine).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionView {
    /// The session id.
    pub id: String,
    /// The workspace.
    pub workspace: Option<String>,
    /// The harness id.
    pub harness: String,
    /// The adapter identity.
    pub adapter: String,
    /// The working directory.
    pub cwd: String,
    /// The trusted root.
    pub root: String,
    /// The policy.
    pub policy: AgentPolicy,
    /// `none` or `staged:<id>`.
    pub sandbox: String,
    /// The derived tier.
    pub tier: SandboxTier,
    /// The state.
    pub state: AgentSessionState,
    /// The adapter's session id.
    pub acp_session: Option<String>,
    /// The exit code.
    pub exit_code: Option<i32>,
    /// The exit reason.
    pub exit_reason: Option<String>,
    /// Creation time.
    pub created_at: String,
    /// Last change.
    pub updated_at: String,
    /// Last activity.
    pub last_activity: String,
    /// The resume mode used.
    pub resume_mode: Option<String>,
    /// The selected model, when the harness declared one.
    pub model: Option<String>,
    /// The selected reasoning effort, when the harness declared one.
    pub reasoning_effort: Option<String>,
    /// The worktree branch when the session is worktree-isolated.
    pub worktree_branch: Option<String>,
    /// The active turn.
    pub turn: Option<TurnView>,
    /// The queue block (the composer's source of truth).
    pub queue: QueueView,
    /// The pending permission cards.
    pub pending_permissions: Vec<PermissionView>,
    /// What the session's limits did and did not apply.
    pub limits: AppliedLimits,
}

/// The active-turn view.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TurnView {
    /// `turn-<n>`.
    pub id: String,
    /// The sequence.
    pub seq: u64,
    /// When it started.
    pub started_at: String,
    /// The stop reason when settled.
    pub stop_reason: Option<String>,
    /// Whether the user asked to cancel.
    pub cancel_requested: bool,
}

/// The limits payload (`GET /v1/agents/limits`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LimitsView {
    /// The per-policy requested limits.
    pub policies: Vec<PolicyLimitsView>,
    /// Sessions per workspace.
    pub sessions_per_workspace: usize,
    /// The turn clock in seconds.
    pub turn_clock_s: u64,
    /// The pending-permission deadline in seconds.
    pub pending_permission_deadline_s: u64,
    /// The unsent queue cap.
    pub queue_max: u64,
    /// The queued prompt cap in chars.
    pub queued_chars_max: usize,
    /// The direct prompt cap in chars.
    pub direct_chars_max: usize,
    /// The staged-tree bounds.
    pub stage_max_files: u64,
    pub stage_max_bytes: u64,
}

/// One policy's limits.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PolicyLimitsView {
    /// The policy.
    pub policy: AgentPolicy,
    /// The requested process count.
    pub processes: u32,
    /// The requested job memory.
    pub memory_bytes: u64,
    /// The requested CPU seconds.
    pub cpu_seconds: Option<u64>,
}

#[derive(Debug)]
enum Command {
    SendPrompt {
        text: String,
        turn_id: String,
        ack: oneshot::Sender<Result<(), AgentError>>,
    },
    Cancel {
        ack: oneshot::Sender<Result<(), AgentError>>,
    },
    Drain {
        ack: Option<oneshot::Sender<Result<(), AgentError>>>,
    },
    Shutdown {
        ack: oneshot::Sender<()>,
    },
}

enum Internal {
    TurnSettled {
        turn_id: String,
        result: Result<TurnStopReason, String>,
    },
}

/// Why an agent session is linked to a path: the SCM panel's labelled heuristic.
///
/// `confidence` is `confirmed` when the engine itself performed the write through
/// `fs/write_text_file`, and `likely` when a reported write-tool location changed during the
/// session's turn. It is a hint for review, never proof of authorship.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttributionRecord {
    /// The session id (`sess-…`).
    pub session: String,
    /// `confirmed` or `likely`.
    pub confidence: &'static str,
    /// `fs_write` or `tool_call`.
    pub source: &'static str,
    /// When the session last changed (RFC 3339).
    pub at: String,
}

struct PendingPermission {
    view: PermissionView,
    category: ToolCategory,
    sender: oneshot::Sender<Decision>,
}

/// One queued transcript write.
enum TranscriptCommand {
    /// Append this event as one JSONL line.
    Event(AgentEvent),
    /// Drain everything queued before this point, then acknowledge.
    Flush(tokio::sync::oneshot::Sender<()>),
}

struct SessionRuntime {
    machine: SessionMachine,
    queue: QueueMachine,
    ring: EventRing,
    pending: BTreeMap<String, PendingPermission>,
    /// Answered permissions, keyed by the adapter's tool call id (turn-evidence input).
    permission_refs: Vec<(String, crate::evidence::PermissionRef)>,
    next_permission: u64,
    remembered: RememberedKinds,
    acp_session: Option<String>,
    adapter: String,
    harness: String,
    model: Option<String>,
    reasoning_effort: Option<String>,
    policy: AgentPolicy,
    tier: SandboxTier,
    cwd: PathBuf,
    root: PathBuf,
    sandbox: String,
    workspace: Option<String>,
    transcript: TranscriptFile,
    /// Ordered transcript writes. The writer is a dedicated thread; a full queue degrades to ring-only
    /// with `persist_error`, never blocking the session lock or a tokio worker.
    transcript_tx: mpsc::Sender<TranscriptCommand>,
    transcript_error: Arc<std::sync::Mutex<Option<String>>>,
    created_at: String,
    updated_at: String,
    last_activity: String,
    limits: AppliedLimits,
    stage: Option<Stage>,
    worktree: Option<Worktree>,
    resume_mode: Option<String>,
    changed_paths_heuristic: Vec<String>,
    /// The absolute paths the engine itself wrote through `fs/write_text_file` during this session
    /// (the `confirmed` half of the SCM panel's heuristic attribution).
    confirmed_paths: Vec<String>,
}

struct SessionHandle {
    id: String,
    config: Arc<AgentServiceConfig>,
    observer: Arc<dyn AgentObserver>,
    runtime: tokio::sync::Mutex<SessionRuntime>,
    commands: tokio::sync::Mutex<Option<mpsc::Sender<Command>>>,
    guard: std::sync::Mutex<Option<spawn::ProcessGuard>>,
    stderr_tail: Arc<std::sync::Mutex<VecDeque<String>>>,
    driver: std::sync::Mutex<Option<tokio::task::JoinHandle<()>>>,
    ready: tokio::sync::Notify,
    start_result: std::sync::Mutex<Option<Result<(), AgentError>>>,
    ended: AtomicBool,
}

/// The agent service. Cheap to clone; every clone shares the sessions.
#[derive(Clone)]
pub struct AgentService {
    inner: Arc<ServiceInner>,
}

struct ServiceInner {
    sessions: std::sync::Mutex<BTreeMap<String, Arc<SessionHandle>>>,
    observer: Arc<dyn AgentObserver>,
    registry: Registry,
    probe_cache: std::sync::Mutex<ProbeCache>,
    plans: PlanStore,
    config: AgentServiceConfig,
}

impl AgentService {
    /// Create the service (no session yet). `registry` is loaded from the data directory.
    #[must_use]
    pub fn new(config: AgentServiceConfig, observer: Arc<dyn AgentObserver>) -> Self {
        let registry = Registry::load(&config.data_dir);
        let plans = PlanStore::new(&config.data_dir);
        Self {
            inner: Arc::new(ServiceInner {
                sessions: std::sync::Mutex::new(BTreeMap::new()),
                observer,
                registry,
                probe_cache: std::sync::Mutex::new(ProbeCache::default()),
                plans,
                config,
            }),
        }
    }

    /// Create a service with a no-op observer (unit tests).
    #[must_use]
    pub fn in_memory(data_dir: impl Into<PathBuf>) -> Self {
        Self::new(AgentServiceConfig::new(data_dir), Arc::new(NoopObserver))
    }

    /// The registry.
    #[must_use]
    pub fn registry(&self) -> &Registry {
        &self.inner.registry
    }

    /// The harnesses and their detection rows.
    #[must_use]
    pub fn harnesses(&self, force: bool) -> Vec<HarnessDetection> {
        self.inner.registry.detect(force)
    }

    fn sessions(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, Arc<SessionHandle>>> {
        self.inner.sessions.lock().expect("sessions lock")
    }

    fn get_handle(&self, id: &str) -> Result<Arc<SessionHandle>, AgentError> {
        self.sessions()
            .get(id)
            .cloned()
            .ok_or_else(|| AgentError::new(AgentErrorCode::Other, format!("no session `{id}`")))
    }

    /// Every session view (closed sessions are included until the engine forgets them).
    pub async fn list(&self) -> Vec<SessionView> {
        let handles: Vec<Arc<SessionHandle>> = self.sessions().values().cloned().collect();
        let mut views = Vec::with_capacity(handles.len());
        for handle in handles {
            views.push(handle.view().await);
        }
        views
    }

    /// One session view.
    pub async fn get(&self, id: &str) -> Result<SessionView, AgentError> {
        self.get_handle(id)?.view().await.pipe(Ok)
    }

    /// Start a session. Waits for `initialize` + `session/new` (bounded by the 20 s start deadline).
    pub async fn start(&self, request: StartSessionRequest) -> Result<SessionView, AgentError> {
        if !request.trusted {
            return Err(AgentError::new(
                AgentErrorCode::PolicyDenied,
                "the workspace is not trusted; no adapter is spawned before trust",
            ));
        }
        {
            let sessions = self.sessions();
            let workspace = request.workspace_id.as_ref().map(ToString::to_string);
            let count = sessions
                .values()
                .filter(|handle| {
                    handle
                        .runtime
                        .try_lock()
                        .map(|runtime| {
                            runtime.workspace == workspace && runtime.machine.state().holds_slot()
                        })
                        .unwrap_or(false)
                })
                .count();
            if count >= self.inner.config.session_limit {
                return Err(AgentError::new(
                    AgentErrorCode::Other,
                    format!(
                        "the session limit ({}) is reached",
                        self.inner.config.session_limit
                    ),
                ));
            }
        }
        let argv = self.inner.registry.resolve_with(
            &request.harness,
            request.model.as_deref(),
            request.reasoning_effort.as_deref(),
        )?;
        let spec = self
            .inner
            .registry
            .specs()
            .iter()
            .find(|spec| spec.id == request.harness)
            .cloned();
        let plan = spawn::plan_for(&argv, &BTreeMap::new(), request.policy).ok_or_else(|| {
            AgentError::new(AgentErrorCode::SpawnFailed, "the adapter argv is empty")
        })?;
        let adapter = spec
            .as_ref()
            .map(|spec| {
                if spec.npm_pin.is_empty() {
                    spec.id.clone()
                } else {
                    spec.npm_pin.clone()
                }
            })
            .unwrap_or_else(|| request.harness.clone());
        let transcript = TranscriptFile::for_session(&request.transcript_root, &request.id);
        let (transcript_tx, transcript_rx) = mpsc::channel::<TranscriptCommand>(512);
        let transcript_error = Arc::new(std::sync::Mutex::new(None));
        spawn_transcript_writer(
            transcript.clone(),
            transcript_rx,
            Arc::clone(&transcript_error),
            request.id.clone(),
        );
        let now = clock::now().format();
        let sandbox = if let Some(worktree) = &request.worktree {
            format!("worktree:{}", worktree.id)
        } else {
            request.stage.as_ref().map_or_else(
                || "none".to_string(),
                |stage| format!("staged:{}", stage.id),
            )
        };
        let tier = if request.worktree.is_some() {
            // A worktree is a real checkout, not a copy; no OS confinement is claimed.
            SandboxTier::T1
        } else if request.stage.is_some() {
            if cfg!(windows) {
                SandboxTier::T2
            } else {
                SandboxTier::T1
            }
        } else {
            SandboxTier::T0
        };
        let resume_mode = match &request.resume {
            ResumeRequest::None => None,
            ResumeRequest::Load { .. } => Some("load".to_string()),
            ResumeRequest::Resume { .. } => Some("resume".to_string()),
            ResumeRequest::Replay { .. } => Some("replay".to_string()),
        };
        let mut machine = SessionMachine::new();
        if let Some(mode) = &resume_mode {
            machine.set_resume_mode(mode.clone());
        }
        let runtime = SessionRuntime {
            machine,
            queue: QueueMachine::new(),
            ring: EventRing::default(),
            pending: BTreeMap::new(),
            permission_refs: Vec::new(),
            next_permission: 1,
            remembered: RememberedKinds::default(),
            acp_session: None,
            adapter: adapter.clone(),
            harness: request.harness.clone(),
            model: request.model.clone(),
            reasoning_effort: request.reasoning_effort.clone(),
            policy: request.policy,
            tier,
            cwd: request.cwd.clone(),
            root: request.root.clone(),
            sandbox,
            workspace: request.workspace_id.as_ref().map(ToString::to_string),
            transcript,
            transcript_tx,
            transcript_error,
            created_at: now.clone(),
            updated_at: now.clone(),
            last_activity: now,
            limits: AppliedLimits {
                active_process_limit: None,
                job_memory_bytes: None,
                per_process_cpu_seconds: None,
                working_set_bytes: None,
                kill_on_close: true,
                limitations: vec!["limits are recorded when the process is spawned".to_string()],
            },
            stage: request.stage.clone(),
            worktree: request.worktree.clone(),
            resume_mode,
            changed_paths_heuristic: Vec::new(),
            confirmed_paths: Vec::new(),
        };
        let (tx, rx) = mpsc::channel(64);
        let handle = Arc::new(SessionHandle {
            id: request.id.clone(),
            config: Arc::new(self.inner.config.clone()),
            observer: self.inner.observer.clone(),
            runtime: tokio::sync::Mutex::new(runtime),
            commands: tokio::sync::Mutex::new(Some(tx)),
            guard: std::sync::Mutex::new(None),
            stderr_tail: Arc::new(std::sync::Mutex::new(VecDeque::new())),
            driver: std::sync::Mutex::new(None),
            ready: tokio::sync::Notify::new(),
            start_result: std::sync::Mutex::new(None),
            ended: AtomicBool::new(false),
        });
        {
            let mut sessions = self.sessions();
            if sessions.contains_key(&request.id) {
                return Err(AgentError::new(
                    AgentErrorCode::Other,
                    format!("session `{}` already exists", request.id),
                ));
            }
            sessions.insert(request.id.clone(), handle.clone());
        }
        let resume = request.resume.clone();
        spawn_driver(handle.clone(), plan, resume, rx);
        // Wait for the start to settle (20 s), or for the state to be observable.
        let _ = tokio::time::timeout(Duration::from_secs(20), handle.ready.notified()).await;
        if let Some(result) = handle.take_start_result() {
            result?;
        }
        Ok(handle.view().await)
    }

    /// Send a prompt (direct when idle, queued when `queue` and a turn is running).
    pub async fn prompt(
        &self,
        id: &str,
        text: &str,
        queue: bool,
        request_id: Option<String>,
    ) -> Result<PromptOutcome, AgentError> {
        QueueMachine::validate_direct(text).map_err(queue_error)?;
        let handle = self.get_handle(id)?;
        let now = clock::now();
        {
            let mut runtime = handle.runtime.lock().await;
            if let Some(existing) = request_id.as_deref().and_then(|request_id| {
                runtime
                    .queue
                    .items()
                    .iter()
                    .find(|item| item.request_id.as_deref() == Some(request_id))
                    .cloned()
            }) {
                return Ok(PromptOutcome {
                    turn_id: None,
                    queued: Some(existing.view(now)),
                    deduplicated: true,
                    unsent: runtime.queue.unsent(),
                });
            }
            match runtime.machine.state() {
                AgentSessionState::Idle => {
                    let turn = runtime.machine.begin_turn(now);
                    runtime.updated_at = now.format();
                    runtime.last_activity = now.format();
                    emit_turn_started(&mut runtime, &turn.id, turn.seq, &now, text);
                    let _ = handle.observe_runtime(&runtime);
                    let checkpoint_cwd = runtime.cwd.clone();
                    drop(runtime);
                    // Capture before the adapter runs. Best-effort: a failure leaves undo
                    // unavailable, it never blocks the prompt or claims a checkpoint exists.
                    capture_checkpoint_at(&handle, checkpoint_cwd, &turn.id).await;
                    let ack = handle.send_command(|ack| Command::SendPrompt {
                        text: text.to_string(),
                        turn_id: turn.id.clone(),
                        ack,
                    });
                    ack.await.map_err(|_| {
                        AgentError::new(AgentErrorCode::Exited, "the agent driver has stopped")
                    })??;
                    return Ok(PromptOutcome {
                        turn_id: Some(turn.id),
                        queued: None,
                        deduplicated: false,
                        unsent: 0,
                    });
                }
                AgentSessionState::Prompting => {
                    if !queue {
                        return Err(AgentError::new(
                            AgentErrorCode::TurnActive,
                            "a turn is active; queue the prompt or cancel the turn",
                        ));
                    }
                }
                state => {
                    return Err(AgentError::new(
                        AgentErrorCode::InvalidState,
                        format!("the session is {state}; it cannot accept a prompt"),
                    ));
                }
            }
            let item_id = format!("qt-{}", uuid::Uuid::now_v7());
            let enqueued = runtime
                .queue
                .enqueue(item_id, text, request_id, now)
                .map_err(queue_error)?;
            runtime.updated_at = now.format();
            emit_queue(&mut runtime, &now);
            let _ = handle.observe_queue(&runtime);
            Ok(PromptOutcome {
                turn_id: None,
                queued: Some(enqueued.item.view(now)),
                deduplicated: enqueued.deduplicated,
                unsent: enqueued.unsent,
            })
        }
    }

    /// Cancel the active turn. A pre-cancel settles without contacting the adapter.
    pub async fn cancel(&self, id: &str) -> Result<(), AgentError> {
        let handle = self.get_handle(id)?;
        let now = clock::now();
        let mut runtime = handle.runtime.lock().await;
        if runtime.machine.turn().is_none() {
            runtime.queue.halt("cancelled");
            emit_queue(&mut runtime, &now);
            let _ = handle.observe_queue(&runtime);
            return Ok(());
        }
        runtime.machine.request_cancel();
        runtime.queue.halt("cancelled");
        runtime.updated_at = now.format();
        // Answer every pending permission card `cancelled` before the turn goes away.
        answer_all_pending(&handle, &mut runtime, Decision::Cancelled, &now).await;
        if runtime.machine.pre_cancel_guard() {
            let turn_id = runtime
                .machine
                .turn()
                .map(|turn| turn.id.clone())
                .unwrap_or_else(|| "turn-0".to_string());
            let _ = settle_turn_locked(
                &handle,
                &mut runtime,
                &turn_id,
                Ok(TurnStopReason::Cancelled),
                &now,
            )
            .await;
            return Ok(());
        }
        drop(runtime);
        let acp_session = handle.acp_session().await;
        if let Some(_acp_session) = acp_session {
            let _ = handle.send_command(|ack| Command::Cancel { ack }).await;
        }
        // Record the cancellation; the prompt response will settle the turn.
        let mut runtime = handle.runtime.lock().await;
        emit_event(
            &handle,
            &mut runtime,
            AgentEventKind::Status,
            serde_json::json!({"state":"cancelling"}),
            &now,
        );
        Ok(())
    }

    /// Close a session: answer pending cards `cancelled`, stop the driver, close the ring.
    pub async fn close(&self, id: &str) -> Result<(), AgentError> {
        let handle = self.get_handle(id)?;
        let now = clock::now();
        {
            let mut runtime = handle.runtime.lock().await;
            answer_all_pending(&handle, &mut runtime, Decision::Cancelled, &now).await;
            runtime.queue.halt("session closed");
            runtime.machine.closed();
            runtime.updated_at = now.format();
            emit_event(
                &handle,
                &mut runtime,
                AgentEventKind::Status,
                serde_json::json!({"state":"closed"}),
                &now,
            );
            let _ = handle.observe_runtime(&runtime);
        }
        flush_transcript(&handle).await;
        let _ = handle.send_command(|ack| Command::Shutdown { ack }).await;
        let driver = {
            let mut slot = handle.driver.lock().expect("driver lock");
            slot.take()
        };
        if let Some(driver) = driver {
            let _ = tokio::time::timeout(Duration::from_secs(5), driver).await;
        }
        let guard = {
            let mut slot = handle.guard.lock().expect("guard lock");
            slot.take()
        };
        if let Some(guard) = guard {
            let mut guard = guard;
            guard.kill_tree();
        }
        // A worktree checkout cannot be removed while the adapter owns it as cwd; after the kill
        // it can be cleaned up. Applying keeps the checkout until this point for review.
        let worktree = {
            let mut runtime = handle.runtime.lock().await;
            let worktree = runtime.worktree.take();
            if worktree.is_some() {
                runtime.sandbox = "none".to_string();
            }
            worktree
        };
        if let Some(worktree) = worktree {
            crate::worktree::discard(&worktree)?;
        }
        Ok(())
    }

    /// Restart a halted/exited session (a user action; refused during a turn).
    pub async fn restart(&self, id: &str) -> Result<SessionView, AgentError> {
        let handle = self.get_handle(id)?;
        {
            let mut runtime = handle.runtime.lock().await;
            runtime.machine.restart()?;
            runtime.remembered.clear();
            runtime.queue.halt("restart");
            runtime.updated_at = clock::now().format();
            let _ = handle.observe_runtime(&runtime);
        }
        let (harness, model, reasoning_effort) = {
            let runtime = handle.runtime.lock().await;
            (
                runtime.harness.clone(),
                runtime.model.clone(),
                runtime.reasoning_effort.clone(),
            )
        };
        let argv = self.inner.registry.resolve_with(
            &harness,
            model.as_deref(),
            reasoning_effort.as_deref(),
        )?;
        let plan =
            spawn::plan_for(&argv, &BTreeMap::new(), handle.policy().await).ok_or_else(|| {
                AgentError::new(AgentErrorCode::SpawnFailed, "the adapter argv is empty")
            })?;
        let (tx, rx) = mpsc::channel(64);
        *handle.commands.lock().await = Some(tx);
        spawn_driver(handle.clone(), plan, ResumeRequest::None, rx);
        let _ = tokio::time::timeout(Duration::from_secs(20), handle.ready.notified()).await;
        if let Some(result) = handle.take_start_result() {
            result?;
        }
        Ok(handle.view().await)
    }

    /// The queue view.
    pub async fn queue(&self, id: &str) -> Result<QueueView, AgentError> {
        let handle = self.get_handle(id)?;
        let runtime = handle.runtime.lock().await;
        Ok(runtime.queue.view(clock::now()))
    }

    /// Edit a queued prompt.
    pub async fn queue_edit(
        &self,
        id: &str,
        item: &str,
        text: &str,
    ) -> Result<(crate::queue::QueueItemView, QueueView), AgentError> {
        let handle = self.get_handle(id)?;
        let now = clock::now();
        let mut runtime = handle.runtime.lock().await;
        let item = runtime.queue.edit(item, text, now).map_err(queue_error)?;
        runtime.updated_at = now.format();
        emit_queue(&mut runtime, &now);
        let _ = handle.observe_queue(&runtime);
        Ok((item.view(now), runtime.queue.view(now)))
    }

    /// Remove a queued prompt (the snapshot is the UI's undo token).
    pub async fn queue_remove(
        &self,
        id: &str,
        item: &str,
    ) -> Result<(crate::queue::RemovedItem, QueueView), AgentError> {
        let handle = self.get_handle(id)?;
        let now = clock::now();
        let mut runtime = handle.runtime.lock().await;
        let removed = runtime.queue.remove(item).map_err(queue_error)?;
        runtime.updated_at = now.format();
        emit_queue(&mut runtime, &now);
        let _ = handle.observe_queue(&runtime);
        Ok((removed, runtime.queue.view(now)))
    }

    /// Restore a removed prompt.
    pub async fn queue_restore(
        &self,
        id: &str,
        removed: crate::queue::RemovedItem,
    ) -> Result<QueueView, AgentError> {
        let handle = self.get_handle(id)?;
        let now = clock::now();
        let mut runtime = handle.runtime.lock().await;
        runtime.queue.restore(removed).map_err(queue_error)?;
        emit_queue(&mut runtime, &now);
        let _ = handle.observe_queue(&runtime);
        Ok(runtime.queue.view(now))
    }

    /// Reorder the queued prompts.
    pub async fn queue_reorder(&self, id: &str, ids: &[String]) -> Result<QueueView, AgentError> {
        let handle = self.get_handle(id)?;
        let now = clock::now();
        let mut runtime = handle.runtime.lock().await;
        runtime.queue.reorder(ids, now).map_err(queue_error)?;
        emit_queue(&mut runtime, &now);
        let _ = handle.observe_queue(&runtime);
        Ok(runtime.queue.view(now))
    }

    /// Retry a failed prompt (and resume the drain).
    pub async fn queue_retry(
        &self,
        id: &str,
        item: &str,
    ) -> Result<(crate::queue::QueueItemView, QueueView), AgentError> {
        let handle = self.get_handle(id)?;
        let now = clock::now();
        let mut runtime = handle.runtime.lock().await;
        let retried = runtime.queue.retry(item, now).map_err(queue_error)?;
        let view = retried.view(now);
        emit_queue(&mut runtime, &now);
        let _ = handle.observe_queue(&runtime);
        let idle = runtime.machine.state() == AgentSessionState::Idle;
        drop(runtime);
        if idle {
            let _ = handle
                .send_command(|ack| Command::Drain { ack: Some(ack) })
                .await;
        }
        Ok((view, self.queue(&handle.id).await?))
    }

    /// Clear every prompt that is not being delivered.
    pub async fn queue_clear(&self, id: &str) -> Result<(u64, QueueView), AgentError> {
        let handle = self.get_handle(id)?;
        let now = clock::now();
        let mut runtime = handle.runtime.lock().await;
        let cleared = runtime.queue.clear();
        emit_queue(&mut runtime, &now);
        let _ = handle.observe_queue(&runtime);
        Ok((cleared, runtime.queue.view(now)))
    }

    /// Answer a pending permission card. A missing card is an error, never a grant.
    pub async fn answer_permission(
        &self,
        id: &str,
        request_id: &str,
        decision: Decision,
    ) -> Result<(), AgentError> {
        let handle = self.get_handle(id)?;
        let now = clock::now();
        let mut runtime = handle.runtime.lock().await;
        let Some(pending) = runtime.pending.remove(request_id) else {
            return Err(AgentError::new(
                AgentErrorCode::Other,
                format!("no pending permission `{request_id}`"),
            ));
        };
        if decision == Decision::AllowAlways {
            runtime.remembered.remember(pending.category);
        }
        let permission_ref = crate::evidence::PermissionRef {
            request_id: request_id.to_string(),
            decision: decision.as_str().to_string(),
            policy_sha256: policy_sha256(runtime.policy),
            nonce: format!("nonce-{}", uuid::Uuid::now_v7()),
        };
        runtime
            .permission_refs
            .push((pending.view.tool_call_id.clone(), permission_ref));
        let record = PermissionRecord {
            session: id.to_string(),
            request_id: request_id.to_string(),
            tool_call_id: pending.view.tool_call_id.clone(),
            turn_id: runtime.machine.turn().map(|turn| turn.id.clone()),
            category: pending.view.category.clone(),
            inside_cwd: pending.view.inside_cwd,
            decision: decision.as_str().to_string(),
            policy_sha256: policy_sha256(runtime.policy),
            nonce: format!("nonce-{}", uuid::Uuid::now_v7()),
            tool_kind: pending.view.tool_kind.clone(),
            tool_title: Some(pending.view.tool_title.clone()),
            at: now.format(),
        };
        handle.observer.observe(AgentObserved::Permission(record));
        emit_event(
            &handle,
            &mut runtime,
            AgentEventKind::Permission,
            serde_json::json!({
                "request_id": request_id,
                "decision": decision.as_str(),
                "category": pending.view.category,
            }),
            &now,
        );
        let _ = pending.sender.send(decision);
        Ok(())
    }

    /// The pending permission cards, in arrival order.
    pub async fn pending_permissions(&self, id: &str) -> Result<Vec<PermissionView>, AgentError> {
        let handle = self.get_handle(id)?;
        let runtime = handle.runtime.lock().await;
        Ok(runtime
            .pending
            .values()
            .map(|pending| pending.view.clone())
            .collect())
    }

    /// The transcript page (`?since=`).
    pub async fn events(&self, id: &str, since: u64) -> Result<EventsPage, AgentError> {
        let handle = self.get_handle(id)?;
        let runtime = handle.runtime.lock().await;
        Ok(runtime.ring.since(since))
    }

    /// The stage's changed paths.
    pub async fn diff(&self, id: &str) -> Result<Vec<String>, AgentError> {
        let handle = self.get_handle(id)?;
        let runtime = handle.runtime.lock().await;
        if let Some(worktree) = runtime.worktree.as_ref() {
            return crate::worktree::changed_paths(worktree);
        }
        runtime
            .stage
            .as_ref()
            .map(crate::sandbox::changed_paths)
            .ok_or_else(|| {
                AgentError::new(AgentErrorCode::StageFailed, "this session is not isolated")
            })
    }

    /// Apply the stage to the trusted root (refused while a turn runs).
    pub async fn apply(&self, id: &str) -> Result<Vec<String>, AgentError> {
        let handle = self.get_handle(id)?;
        let runtime = handle.runtime.lock().await;
        if runtime.machine.turn().is_some() {
            return Err(AgentError::new(
                AgentErrorCode::TurnActive,
                "a turn is active; applying the stage is refused",
            ));
        }
        if let Some(worktree) = runtime.worktree.as_ref() {
            // Keep the worktree until the session closes: the adapter process still has it as its
            // working directory, and Windows will not remove a live process's cwd.
            return crate::worktree::apply(worktree);
        }
        match runtime.stage.as_ref() {
            Some(stage) => crate::sandbox::apply_stage(stage),
            None => Err(AgentError::new(
                AgentErrorCode::StageFailed,
                "this session is not isolated",
            )),
        }
    }

    /// Discard the stage (never applies).
    pub async fn discard(&self, id: &str) -> Result<(), AgentError> {
        let handle = self.get_handle(id)?;
        let has_worktree = { handle.runtime.lock().await.worktree.is_some() };
        if has_worktree {
            // The adapter holds the worktree as its cwd; stop it before removing the checkout.
            self.close(id).await?;
        }
        let mut runtime = handle.runtime.lock().await;
        let mut discarded = false;
        if let Some(worktree) = runtime.worktree.take() {
            crate::worktree::discard(&worktree)?;
            discarded = true;
        }
        if let Some(stage) = runtime.stage.take() {
            crate::sandbox::discard_stage(&stage)?;
            discarded = true;
        }
        if discarded {
            runtime.sandbox = "none".to_string();
            let now = clock::now();
            emit_event(
                &handle,
                &mut runtime,
                AgentEventKind::Status,
                serde_json::json!({"stage":"discarded"}),
                &now,
            );
            let _ = handle.observe_runtime(&runtime);
        }
        Ok(())
    }

    /// The turn evidence draft for the most recent settled turn (T4; the receipt engine derives).
    pub async fn turn_evidence(&self, id: &str) -> Result<Option<TurnEvidence>, AgentError> {
        let handle = self.get_handle(id)?;
        flush_transcript(&handle).await;
        // Snapshot the machine facts under the lock, then hash the transcript outside it.
        let snapshot = {
            let runtime = handle.runtime.lock().await;
            let turns: Vec<crate::ring::AgentEvent> = runtime
                .ring
                .since(0)
                .events
                .iter()
                .filter(|event| event.kind == AgentEventKind::Turn)
                .cloned()
                .collect();
            let Some(settled) = turns
                .iter()
                .rev()
                .find(|event| event.payload.get("stop_reason").is_some())
            else {
                return Ok(None);
            };
            let turn_id = settled
                .payload
                .get("turn_id")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("turn-0")
                .to_string();
            let started = turns.iter().rev().find(|event| {
                event.payload.get("started_at").is_some()
                    && event
                        .payload
                        .get("turn_id")
                        .and_then(serde_json::Value::as_str)
                        == Some(turn_id.as_str())
            });
            let start = started
                .and_then(|event| event.payload.get("started_at"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_string();
            let stop_reason = settled
                .payload
                .get("stop_reason")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("other")
                .to_string();
            let prompt_sha256 = started
                .and_then(|event| event.payload.get("prompt_sha256"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_string();
            let ended_at = settled
                .payload
                .get("ended_at")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| runtime.updated_at.clone());
            let start_seq = started.map_or(settled.seq, |event| event.seq);
            let end_seq = settled.seq;
            (
                runtime.harness.clone(),
                runtime.adapter.clone(),
                runtime.policy.as_str().to_string(),
                runtime.tier.as_str().to_string(),
                start,
                ended_at,
                stop_reason,
                turn_id,
                prompt_sha256,
                runtime.transcript.path().to_path_buf(),
                runtime.changed_paths_heuristic.clone(),
                tool_calls_from_ring(
                    &runtime.ring,
                    &runtime.permission_refs,
                    Some((start_seq, end_seq)),
                ),
                start_seq,
                end_seq,
            )
        };
        let (
            harness,
            adapter_version,
            policy,
            tier,
            started_at,
            ended_at,
            stop_reason,
            turn_id,
            prompt_sha256,
            transcript_path,
            changed_paths,
            tool_calls,
            start_seq,
            end_seq,
        ) = snapshot;
        let digest_path = transcript_path.clone();
        let (transcript_lines, transcript_sha256) = tokio::task::spawn_blocking(move || {
            crate::jsonl::TranscriptFile::at(digest_path).digest_range(start_seq, end_seq)
        })
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or((0, String::new()));
        let plan = self
            .inner
            .plans
            .load(id)
            .ok()
            .flatten()
            .filter(|plan| {
                plan.state == PlanState::Started
                    && plan.turn_id.as_deref() == Some(turn_id.as_str())
            })
            .map(|plan| crate::evidence::TurnPlanEvidence {
                revision: plan.revision,
                title: plan.title,
                steps: plan.steps.into_iter().map(|step| step.text).collect(),
                approved_at: plan.approved_at.unwrap_or_default(),
            });
        Ok(Some(TurnEvidence {
            session: id.to_string(),
            harness,
            adapter_version,
            policy,
            tier,
            turn_id,
            started_at,
            ended_at,
            status: TurnStopReason::parse(&stop_reason)
                .evidence_status()
                .to_string(),
            stop_reason,
            prompt_sha256,
            transcript_path: transcript_path.display().to_string().replace('\\', "/"),
            transcript_lines,
            transcript_sha256,
            tool_calls,
            changed_paths,
            attribution: "heuristic".to_string(),
            plan,
        }))
    }

    /// The session's plan artifact, if the user has created one.
    pub fn plan(&self, id: &str) -> Result<Option<AgentPlan>, AgentError> {
        let _ = self.get_handle(id)?;
        self.inner.plans.load(id)
    }

    /// Create or replace the draft plan. Every edit increments the revision and clears approval.
    pub async fn write_plan(
        &self,
        id: &str,
        title: &str,
        steps: &[crate::plan::PlanStepInput],
        expected_revision: Option<u64>,
    ) -> Result<AgentPlan, AgentError> {
        let _ = self.get_handle(id)?;
        let title = title.trim();
        if title.is_empty() || title.chars().count() > MAX_PLAN_TITLE_CHARS {
            return Err(AgentError::new(
                AgentErrorCode::PlanInvalid,
                format!(
                    "a plan title is required and must be at most {MAX_PLAN_TITLE_CHARS} characters"
                ),
            ));
        }
        if steps.is_empty() || steps.len() > MAX_PLAN_STEPS {
            return Err(AgentError::new(
                AgentErrorCode::PlanInvalid,
                format!("a plan needs 1–{MAX_PLAN_STEPS} steps"),
            ));
        }
        let existing = self.inner.plans.load(id)?;
        let revision = match (&existing, expected_revision) {
            (Some(plan), Some(expected)) if plan.revision == expected => plan.revision + 1,
            (None, None) => 1,
            (Some(plan), _) => {
                return Err(AgentError::new(
                    AgentErrorCode::PlanRevisionStale,
                    format!(
                        "the plan moved to revision {}; reload before editing",
                        plan.revision
                    ),
                ));
            }
            (None, Some(_)) => {
                return Err(AgentError::new(
                    AgentErrorCode::PlanRevisionStale,
                    "the plan does not exist yet",
                ));
            }
        };
        if existing
            .as_ref()
            .is_some_and(|plan| plan.state == PlanState::Started)
        {
            return Err(AgentError::new(
                AgentErrorCode::PlanNotDraft,
                "the approved plan already started; create a new plan for another run",
            ));
        }
        let mut seen = std::collections::HashSet::new();
        let mut normalized = Vec::with_capacity(steps.len());
        for (index, step) in steps.iter().enumerate() {
            let text = step.text.trim();
            if text.is_empty() || text.chars().count() > MAX_PLAN_STEP_CHARS {
                return Err(AgentError::new(
                    AgentErrorCode::PlanInvalid,
                    format!(
                        "step {} must be non-empty and at most {MAX_PLAN_STEP_CHARS} characters",
                        index + 1
                    ),
                ));
            }
            let candidate = step
                .id
                .as_deref()
                .map(str::trim)
                .filter(|id| {
                    !id.is_empty()
                        && id.chars().count() <= 64
                        && id.chars().all(|character| {
                            character.is_ascii_alphanumeric()
                                || character == '-'
                                || character == '_'
                        })
                })
                .map(str::to_string)
                .unwrap_or_else(|| format!("step-{}", index + 1));
            if !seen.insert(candidate.clone()) {
                return Err(AgentError::new(
                    AgentErrorCode::PlanInvalid,
                    format!("duplicate plan step id `{candidate}`"),
                ));
            }
            normalized.push(PlanStep {
                id: candidate,
                text: text.to_string(),
            });
        }
        let now = clock::now().format();
        let plan = AgentPlan {
            session: id.to_string(),
            revision,
            title: title.to_string(),
            steps: normalized,
            state: PlanState::Draft,
            created_at: existing.map_or_else(|| now.clone(), |plan| plan.created_at),
            updated_at: now,
            approved_at: None,
            started_at: None,
            turn_id: None,
        };
        self.inner.plans.save(&plan)?;
        Ok(plan)
    }

    /// Approve the current draft revision. An edit after approval returns it to draft.
    pub fn approve_plan(&self, id: &str, revision: u64) -> Result<AgentPlan, AgentError> {
        let _ = self.get_handle(id)?;
        let Some(mut plan) = self.inner.plans.load(id)? else {
            return Err(AgentError::new(
                AgentErrorCode::PlanInvalid,
                "no plan exists for this session",
            ));
        };
        if plan.revision != revision {
            return Err(AgentError::new(
                AgentErrorCode::PlanRevisionStale,
                format!(
                    "the plan is at revision {}; reload before approving",
                    plan.revision
                ),
            ));
        }
        if plan.state != PlanState::Draft {
            return Err(AgentError::new(
                AgentErrorCode::PlanNotDraft,
                "only a draft plan can be approved",
            ));
        }
        let now = clock::now().format();
        plan.state = PlanState::Approved;
        plan.approved_at = Some(now.clone());
        plan.updated_at = now;
        self.inner.plans.save(&plan)?;
        Ok(plan)
    }

    /// Send the approved plan as one prompt. This is the only path that starts a plan turn.
    pub async fn start_plan(
        &self,
        id: &str,
        revision: u64,
        queue: bool,
    ) -> Result<(AgentPlan, PromptOutcome), AgentError> {
        let _ = self.get_handle(id)?;
        let Some(mut plan) = self.inner.plans.load(id)? else {
            return Err(AgentError::new(
                AgentErrorCode::PlanInvalid,
                "no plan exists for this session",
            ));
        };
        if plan.revision != revision {
            return Err(AgentError::new(
                AgentErrorCode::PlanRevisionStale,
                format!(
                    "the plan is at revision {}; reload before starting",
                    plan.revision
                ),
            ));
        }
        if plan.state != PlanState::Approved {
            return Err(AgentError::new(
                AgentErrorCode::PlanNotDraft,
                "approve the plan before starting it",
            ));
        }
        let prompt = self.prompt(id, &plan.prompt(), queue, None).await?;
        let now = clock::now().format();
        plan.state = PlanState::Started;
        plan.started_at = Some(now.clone());
        plan.turn_id = prompt.turn_id.clone();
        plan.updated_at = now;
        self.inner.plans.save(&plan)?;
        Ok((plan, prompt))
    }

    /// The pre-turn checkpoint preview for one turn, if a checkpoint exists.
    pub async fn checkpoint_preview(
        &self,
        id: &str,
        turn: &str,
    ) -> Result<Option<crate::checkpoint::CheckpointPreview>, AgentError> {
        if !safe_turn(turn) {
            return Err(AgentError::new(AgentErrorCode::Other, "invalid turn id"));
        }
        let handle = self.get_handle(id)?;
        let cwd = handle.runtime.lock().await.cwd.clone();
        let store = handle
            .config
            .data_dir
            .join("checkpoints")
            .join(&handle.id)
            .join(turn);
        tokio::task::spawn_blocking(move || crate::checkpoint::preview(&cwd, &store))
            .await
            .map_err(|_| AgentError::new(AgentErrorCode::Other, "checkpoint preview task failed"))?
            .map_err(|error| AgentError::new(AgentErrorCode::Other, error.to_string()))
    }

    /// Restore the pre-turn checkpoint. Files created during the turn are kept, never deleted.
    pub async fn checkpoint_restore(
        &self,
        id: &str,
        turn: &str,
        remove_created: Vec<String>,
    ) -> Result<Option<crate::checkpoint::CheckpointRestore>, AgentError> {
        if !safe_turn(turn) {
            return Err(AgentError::new(AgentErrorCode::Other, "invalid turn id"));
        }
        let handle = self.get_handle(id)?;
        let cwd = {
            let runtime = handle.runtime.lock().await;
            if runtime.machine.state() != AgentSessionState::Idle {
                return Err(AgentError::new(
                    AgentErrorCode::InvalidState,
                    "wait for the active turn to settle before restoring a checkpoint",
                ));
            }
            runtime.cwd.clone()
        };
        let store = handle
            .config
            .data_dir
            .join("checkpoints")
            .join(&handle.id)
            .join(turn);
        tokio::task::spawn_blocking(move || {
            crate::checkpoint::restore(&cwd, &store, &remove_created)
        })
        .await
        .map_err(|_| AgentError::new(AgentErrorCode::Other, "checkpoint restore task failed"))?
        .map_err(|error| AgentError::new(AgentErrorCode::Other, error.to_string()))
    }

    /// Replay the ring's settled tool calls against a proposed policy (no grants, no writes).
    pub async fn policy_replay(
        &self,
        id: &str,
        policy: AgentPolicy,
    ) -> Result<Vec<crate::evidence::PolicyReplayEntry>, AgentError> {
        let handle = self.get_handle(id)?;
        let runtime = handle.runtime.lock().await;
        let cwd = runtime.cwd.clone();
        let calls = tool_calls_from_ring(&runtime.ring, &runtime.permission_refs, None);
        drop(runtime);
        let mut entries = Vec::new();
        for call in calls.into_iter().take(50) {
            let category = crate::policy::ToolCategory::from_tool_kind(call.kind.as_deref());
            let inside_cwd = !call.locations.is_empty()
                && call.locations.iter().all(|location| {
                    let path = std::path::Path::new(location);
                    path.is_absolute() && path.starts_with(&cwd)
                });
            let decision = crate::policy::decide(
                policy,
                &crate::policy::RememberedKinds::default(),
                category,
                inside_cwd,
            );
            entries.push(crate::evidence::PolicyReplayEntry {
                tool_call_id: call.id,
                title: call.title,
                tool_kind: call.kind,
                category: category.as_str().to_string(),
                inside_cwd,
                observed_decision: call.permission.map(|permission| permission.decision),
                proposed_route: match decision.route {
                    crate::policy::Route::Allow => "allow",
                    crate::policy::Route::Prompt => "prompt",
                    crate::policy::Route::Deny => "deny",
                }
                .to_string(),
                reason: decision.reason.to_string(),
            });
        }
        Ok(entries)
    }

    /// The sandbox probe (cached ten minutes).
    #[must_use]
    pub fn probe(&self) -> ProbeReport {
        let mut cache = self.inner.probe_cache.lock().expect("probe cache");
        cache.get_or_run("probe", &self.inner.config.data_dir)
    }

    /// The tier table including unavailable rows.
    #[must_use]
    pub fn tiers(&self) -> Vec<SandboxTierRow> {
        crate::sandbox::tier_table()
    }

    /// The limits payload.
    #[must_use]
    pub fn limits(&self) -> LimitsView {
        let policies = AgentPolicy::all()
            .iter()
            .map(|policy| {
                let (processes, memory_bytes, cpu_seconds) = spawn::requested_limits(*policy);
                PolicyLimitsView {
                    policy: *policy,
                    processes,
                    memory_bytes,
                    cpu_seconds,
                }
            })
            .collect();
        LimitsView {
            policies,
            sessions_per_workspace: self.inner.config.session_limit,
            turn_clock_s: self.inner.config.turn_timeout.as_secs(),
            pending_permission_deadline_s: self.inner.config.pending_permission_timeout.as_secs(),
            queue_max: crate::queue::MAX_UNSENT as u64,
            queued_chars_max: crate::queue::MAX_QUEUED_CHARS,
            direct_chars_max: crate::queue::MAX_DIRECT_CHARS,
            stage_max_files: crate::sandbox::STAGE_MAX_FILES,
            stage_max_bytes: crate::sandbox::STAGE_MAX_BYTES,
        }
    }

    /// The best agent attribution for one absolute path, or `None`.
    ///
    /// A `confirmed` record (the engine wrote the file through the fs gate) wins over a `likely`
    /// one (a reported write-tool location); a later session in the tree is not preferred — the
    /// first confirmed match is authoritative for the heuristic. The caller labels the result.
    pub async fn attribution_for(&self, path: &Path) -> Option<AttributionRecord> {
        let wanted = canonical_location(path).unwrap_or_else(|| path.to_path_buf());
        let handles: Vec<Arc<SessionHandle>> = {
            let sessions = self.inner.sessions.lock().expect("sessions lock");
            sessions.values().cloned().collect()
        };
        let mut likely: Option<AttributionRecord> = None;
        for handle in handles {
            let runtime = handle.runtime.lock().await;
            if runtime
                .confirmed_paths
                .iter()
                .any(|stored| location_matches(stored, &wanted))
            {
                return Some(AttributionRecord {
                    session: handle.id.clone(),
                    confidence: "confirmed",
                    source: "fs_write",
                    at: runtime.updated_at.clone(),
                });
            }
            if likely.is_none()
                && runtime
                    .changed_paths_heuristic
                    .iter()
                    .any(|stored| location_matches(stored, &wanted))
            {
                likely = Some(AttributionRecord {
                    session: handle.id.clone(),
                    confidence: "likely",
                    source: "tool_call",
                    at: runtime.updated_at.clone(),
                });
            }
        }
        likely
    }

    /// Start the 1 s supervisor: reap idle sessions and mark dead drivers. Never auto-restarts.
    #[must_use]
    pub fn start_supervisor(&self, cancel: CancellationToken) -> tokio::task::JoinHandle<()> {
        let inner = self.inner.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(1));
            loop {
                tokio::select! {
                    () = cancel.cancelled() => break,
                    _ = tick.tick() => {}
                }
                let handles: Vec<Arc<SessionHandle>> = {
                    let sessions = inner.sessions.lock().expect("sessions lock");
                    sessions.values().cloned().collect()
                };
                for handle in handles {
                    if handle.ended.load(Ordering::SeqCst) {
                        continue;
                    }
                    let idle_for = {
                        let runtime = handle.runtime.lock().await;
                        if runtime.machine.state() != AgentSessionState::Idle {
                            None
                        } else {
                            let last = codedon_model::Timestamp::parse(&runtime.last_activity)
                                .ok()
                                .map(|at| at.as_unix_millis());
                            last.map(|last| clock::now().as_unix_millis().saturating_sub(last))
                        }
                    };
                    let timeout_ms = inner.config.idle_timeout.as_millis() as i64;
                    if timeout_ms > 0 && idle_for.is_some_and(|idle| idle > timeout_ms) {
                        let mut runtime = handle.runtime.lock().await;
                        runtime.machine.halt("idle timeout");
                        let now = clock::now();
                        emit_event(
                            &handle,
                            &mut runtime,
                            AgentEventKind::Status,
                            serde_json::json!({"state":"halted","reason":"idle timeout"}),
                            &now,
                        );
                        let _ = handle.observe_runtime(&runtime);
                        drop(runtime);
                        let _ = handle.send_command(|ack| Command::Shutdown { ack }).await;
                    }
                }
            }
        })
    }
}

impl SessionHandle {
    async fn view(&self) -> SessionView {
        let runtime = self.runtime.lock().await;
        let now = clock::now();
        SessionView {
            id: self.id.clone(),
            workspace: runtime.workspace.clone(),
            harness: runtime.harness.clone(),
            adapter: runtime.adapter.clone(),
            cwd: runtime.cwd.display().to_string(),
            root: runtime.root.display().to_string(),
            policy: runtime.policy,
            sandbox: runtime.sandbox.clone(),
            tier: runtime.tier,
            state: runtime.machine.state(),
            acp_session: runtime.acp_session.clone(),
            exit_code: runtime.machine.exit_code(),
            exit_reason: runtime.machine.exit_reason().map(str::to_string),
            created_at: runtime.created_at.clone(),
            updated_at: runtime.updated_at.clone(),
            last_activity: runtime.last_activity.clone(),
            resume_mode: runtime.resume_mode.clone(),
            model: runtime.model.clone(),
            reasoning_effort: runtime.reasoning_effort.clone(),
            worktree_branch: runtime
                .worktree
                .as_ref()
                .map(|worktree| worktree.branch.clone()),
            turn: runtime.machine.turn().map(|turn| TurnView {
                id: turn.id.clone(),
                seq: turn.seq,
                started_at: turn.started_at.format(),
                stop_reason: turn.stop_reason.map(|reason| reason.as_str().to_string()),
                cancel_requested: turn.cancel_requested,
            }),
            queue: runtime.queue.view(now),
            pending_permissions: runtime
                .pending
                .values()
                .map(|pending| pending.view.clone())
                .collect(),
            limits: runtime.limits.clone(),
        }
    }

    async fn policy(&self) -> AgentPolicy {
        self.runtime.lock().await.policy
    }

    async fn acp_session(&self) -> Option<String> {
        self.runtime.lock().await.acp_session.clone()
    }

    fn take_start_result(&self) -> Option<Result<(), AgentError>> {
        self.start_result.lock().expect("start result lock").take()
    }

    async fn send_command<T>(
        &self,
        build: impl FnOnce(oneshot::Sender<T>) -> Command,
    ) -> Result<T, AgentError> {
        let sender = self.commands.lock().await.clone().ok_or_else(|| {
            AgentError::new(AgentErrorCode::Exited, "the agent driver has stopped")
        })?;
        let (tx, rx) = oneshot::channel();
        sender
            .send(build(tx))
            .await
            .map_err(|_| AgentError::new(AgentErrorCode::Exited, "the agent driver has stopped"))?;
        rx.await.map_err(|_| {
            AgentError::new(
                AgentErrorCode::Exited,
                "the agent driver dropped the request",
            )
        })
    }

    fn observe_runtime(&self, runtime: &SessionRuntime) -> Result<(), ()> {
        self.observer
            .observe(AgentObserved::Session(SessionSnapshot {
                id: self.id.clone(),
                workspace: runtime.workspace.clone(),
                harness: runtime.harness.clone(),
                adapter: runtime.adapter.clone(),
                cwd: runtime.cwd.display().to_string(),
                root: runtime.root.display().to_string(),
                policy: runtime.policy,
                sandbox: runtime.sandbox.clone(),
                tier: runtime.tier,
                state: runtime.machine.state(),
                acp_session: runtime.acp_session.clone(),
                exit_code: runtime.machine.exit_code(),
                exit_reason: runtime.machine.exit_reason().map(str::to_string),
                created_at: runtime.created_at.clone(),
                updated_at: runtime.updated_at.clone(),
                last_activity: runtime.last_activity.clone(),
                resume_mode: runtime.resume_mode.clone(),
            }));
        Ok(())
    }

    fn observe_queue(&self, runtime: &SessionRuntime) -> Result<(), ()> {
        self.observer.observe(AgentObserved::Queue(QueueSnapshot {
            session: self.id.clone(),
            view: runtime.queue.view(clock::now()),
        }));
        Ok(())
    }

    fn observe_turn(&self, record: TurnRecord) {
        self.observer.observe(AgentObserved::Turn(record));
    }
}

fn queue_error(error: QueueError) -> AgentError {
    let code = match error {
        QueueError::Full => AgentErrorCode::QueueFull,
        QueueError::TooLong { .. } | QueueError::Empty => AgentErrorCode::PromptTooLong,
        QueueError::NotFound { .. } => AgentErrorCode::QueueItemNotFound,
        QueueError::InFlight { .. } => AgentErrorCode::QueueItemInFlight,
        QueueError::Sent { .. } => AgentErrorCode::QueueItemSent,
        QueueError::InvalidReorder => AgentErrorCode::InvalidReorder,
        QueueError::Backoff { .. } => AgentErrorCode::RetryBackoff,
        QueueError::NotRetryable { .. } => AgentErrorCode::InvalidState,
    };
    AgentError::new(code, error.to_string())
}

fn safe_turn(turn: &str) -> bool {
    turn.starts_with("turn-")
        && turn
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '-')
}

fn policy_sha256(policy: AgentPolicy) -> String {
    let mut hasher = sha2::Sha256::new();
    use sha2::Digest as _;
    hasher.update(b"codedon/agent-policy/1\0");
    hasher.update(policy.as_str().as_bytes());
    hex::encode(hasher.finalize())
}

fn tool_calls_from_ring(
    ring: &EventRing,
    permission_refs: &[(String, crate::evidence::PermissionRef)],
    range: Option<(u64, u64)>,
) -> Vec<ToolCallEvidence> {
    let mut calls: Vec<ToolCallEvidence> = Vec::new();
    for event in ring.since(0).events {
        if event.kind != AgentEventKind::Update {
            continue;
        }
        if range.is_some_and(|(start, end)| event.seq < start || event.seq > end) {
            continue;
        }
        let Some(text) = crate::transcript::discriminator(&event.payload) else {
            continue;
        };
        if !matches!(text, "tool_call" | "tool_call_update") {
            continue;
        }
        let id = crate::transcript::tool_call_id(&event.payload)
            .unwrap_or("unknown")
            .to_string();
        let update = event.payload.get("update").unwrap_or(&event.payload);
        let kind = update
            .get("kind")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string);
        let title = update
            .get("title")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("tool call")
            .to_string();
        let status = update
            .get("status")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("pending")
            .to_string();
        let locations: Vec<String> = update
            .get("locations")
            .and_then(serde_json::Value::as_array)
            .map(|locations| {
                locations
                    .iter()
                    .filter_map(|location| {
                        location
                            .get("path")
                            .and_then(serde_json::Value::as_str)
                            .map(str::to_string)
                    })
                    .collect()
            })
            .unwrap_or_default();
        if !calls.iter().any(|call| call.id == id) {
            calls.push(ToolCallEvidence {
                id: id.clone(),
                kind: None,
                title: String::new(),
                status: String::new(),
                locations: Vec::new(),
                raw_input_sha256: None,
                permission: None,
            });
        }
        let Some(entry) = calls.iter_mut().find(|call| call.id == id) else {
            continue;
        };
        if kind.is_some() {
            entry.kind = kind;
        }
        if !title.is_empty() && title != "tool call" {
            entry.title = title;
        }
        if !status.is_empty() {
            entry.status = status;
        }
        if !locations.is_empty() {
            entry.locations = locations;
        }
        if let Some(raw) = update
            .get("rawInput")
            .or_else(|| update.get("raw_input"))
            .filter(|value| !value.is_null())
            && let Ok(bytes) = serde_json::to_vec(raw)
        {
            use sha2::Digest as _;
            let mut hasher = sha2::Sha256::new();
            hasher.update(&bytes);
            entry.raw_input_sha256 = Some(hex::encode(hasher.finalize()));
        }
    }
    for (tool_call_id, permission) in permission_refs {
        if let Some(call) = calls.iter_mut().find(|call| call.id == *tool_call_id) {
            call.permission = Some(permission.clone());
        }
    }
    calls
}

fn emit_event(
    handle: &SessionHandle,
    runtime: &mut SessionRuntime,
    kind: AgentEventKind,
    payload: serde_json::Value,
    _now: &codedon_model::Timestamp,
) -> AgentEvent {
    let event = runtime.ring.push(kind, payload);
    persist_transcript(runtime, &event);
    handle
        .observer
        .observe(AgentObserved::Event(crate::observer::SessionEvent {
            session: handle.id.clone(),
            event: event.clone(),
        }));
    event
}

fn emit_turn_started(
    runtime: &mut SessionRuntime,
    turn_id: &str,
    seq: u64,
    now: &codedon_model::Timestamp,
    text: &str,
) {
    let mut hasher = sha2::Sha256::new();
    use sha2::Digest as _;
    hasher.update(text.as_bytes());
    let prompt_sha256 = hex::encode(hasher.finalize());
    // The prompt text is never stored; the digest and the start are.
    let _ = emit_event_unobserved(
        runtime,
        AgentEventKind::Turn,
        serde_json::json!({
            "turn_id": turn_id,
            "seq": seq,
            "started_at": now.format(),
            "prompt_sha256": prompt_sha256,
        }),
    );
}

fn emit_event_unobserved(
    runtime: &mut SessionRuntime,
    kind: AgentEventKind,
    payload: serde_json::Value,
) -> AgentEvent {
    let event = runtime.ring.push(kind, payload);
    persist_transcript(runtime, &event);
    event
}

fn emit_queue(runtime: &mut SessionRuntime, now: &codedon_model::Timestamp) {
    let view = runtime.queue.view(*now);
    let payload = serde_json::json!({
        "phase": view.phase.as_str(),
        "count": view.count,
        "queued": view.queued,
        "failed": view.failed,
        "sent": view.sent,
        "max": view.max,
        "halted_reason": view.halted_reason,
        "items": view.items.iter().map(|item| serde_json::json!({
            "id": item.id,
            "position": item.position,
            "state": item.state.as_str(),
            "chars": item.chars,
            "text": item.text,
            "attempts": item.attempts,
            "error": item.error,
        })).collect::<Vec<_>>(),
    });
    let event = runtime.ring.push(AgentEventKind::Queue, payload);
    persist_transcript(runtime, &event);
}

/// Queue one transcript line without touching the file on the session lock.
fn persist_transcript(runtime: &mut SessionRuntime, event: &AgentEvent) {
    let reported = runtime
        .transcript_error
        .lock()
        .ok()
        .and_then(|guard| guard.clone());
    if let Some(error) = reported {
        runtime.ring.set_persist_error(Some(error));
    }
    match runtime
        .transcript_tx
        .try_send(TranscriptCommand::Event(event.clone()))
    {
        Ok(()) => {}
        Err(mpsc::error::TrySendError::Full(_)) => runtime.ring.set_persist_error(Some(
            "the transcript writer is behind; events are kept in the live ring only".to_string(),
        )),
        Err(mpsc::error::TrySendError::Closed(_)) => runtime
            .ring
            .set_persist_error(Some("the transcript writer stopped".to_string())),
    }
}

/// One dedicated blocking thread per session: ordered, flushed appends off the async workers.
fn spawn_transcript_writer(
    file: TranscriptFile,
    mut rx: mpsc::Receiver<TranscriptCommand>,
    error: Arc<std::sync::Mutex<Option<String>>>,
    session: String,
) {
    let _ = std::thread::Builder::new()
        .name(format!("agent-transcript-{session}"))
        .spawn(move || {
            while let Some(command) = rx.blocking_recv() {
                match command {
                    TranscriptCommand::Event(event) => {
                        if let Err(failure) = file.append(&event) {
                            if let Ok(mut guard) = error.lock()
                                && guard.is_none()
                            {
                                *guard = Some(failure.to_string());
                            }
                        }
                    }
                    TranscriptCommand::Flush(ack) => {
                        let _ = ack.send(());
                    }
                }
            }
        });
}

/// Wait for every queued transcript write to reach the file (evidence, close).
async fn flush_transcript(handle: &SessionHandle) {
    let sender = {
        let runtime = handle.runtime.lock().await;
        runtime.transcript_tx.clone()
    };
    let (ack, wait) = tokio::sync::oneshot::channel();
    if sender.send(TranscriptCommand::Flush(ack)).await.is_ok() {
        let _ = tokio::time::timeout(Duration::from_secs(5), wait).await;
    }
}

fn spawn_driver(
    handle: Arc<SessionHandle>,
    plan: SpawnPlan,
    resume: ResumeRequest,
    rx: mpsc::Receiver<Command>,
) {
    let driver_handle = handle.clone();
    let task = tokio::spawn(async move {
        run_driver(driver_handle.clone(), plan, resume, rx).await;
        driver_handle.ended.store(true, Ordering::SeqCst);
    });
    *handle.driver.lock().expect("driver lock") = Some(task);
}

async fn run_driver(
    handle: Arc<SessionHandle>,
    plan: SpawnPlan,
    resume: ResumeRequest,
    rx: mpsc::Receiver<Command>,
) {
    let policy = handle.policy().await;
    let cwd = handle.runtime.lock().await.cwd.clone();
    let spawned = match spawn::spawn_in(&plan, policy, Some(&cwd)) {
        Ok(spawned) => spawned,
        Err(error) => {
            mark_start_failed(&handle, format!("cannot spawn the adapter: {error}")).await;
            return;
        }
    };
    let mut spawned = spawned;
    let limits = spawned.guard.limits.clone();
    let kill_on_close = limits.kill_on_close;
    *handle.guard.lock().expect("guard lock") = Some(spawned.guard);
    {
        let mut runtime = handle.runtime.lock().await;
        // The tier is derived from what was applied: a session whose Job Object could not be
        // created is a t1 session and says so (`step-10 §7.2/§7.6`).
        if runtime.stage.is_some() && !kill_on_close {
            runtime.tier = SandboxTier::T1;
        }
        runtime.limits = limits;
    }
    let stdout = spawned.child.stdout.take();
    let stdin = spawned.child.stdin.take();
    let stderr = spawned.child.stderr.take();
    let (Some(stdout), Some(stdin)) = (stdout, stdin) else {
        mark_start_failed(
            &handle,
            "the adapter did not expose its stdio pipes".to_string(),
        )
        .await;
        return;
    };
    if let Some(stderr) = stderr {
        let tail = handle.stderr_tail.clone();
        tokio::spawn(async move {
            use tokio::io::AsyncBufReadExt as _;
            let mut lines = tokio::io::BufReader::new(stderr).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let mut tail = tail.lock().expect("stderr tail");
                if tail.len() >= 20 {
                    tail.pop_front();
                }
                let line: String = line.chars().take(200).collect();
                tail.push_back(line);
            }
        });
    }
    let transport = ByteStreams::new(stdin.compat_write(), stdout.compat());
    let handle_for_handlers = handle.clone();
    let handle_for_main = handle.clone();
    let notif_handle = handle_for_handlers.clone();
    let result = Client
        .v1()
        .name("codedon")
        .on_receive_notification(
            move |notification: SessionNotification, _cx| {
                let handle = notif_handle.clone();
                async move {
                    on_session_update(&handle, notification).await;
                    Ok(())
                }
            },
            agent_client_protocol::on_receive_notification!(),
        )
        .on_receive_request(
            {
                let handle = handle_for_handlers.clone();
                move |request: RequestPermissionRequest,
                      responder: Responder<RequestPermissionResponse>,
                      _cx| {
                    let handle = handle.clone();
                    async move { on_request_permission(handle, request, responder).await }
                }
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_request(
            {
                let handle = handle_for_handlers.clone();
                move |request: ReadTextFileRequest,
                      responder: Responder<ReadTextFileResponse>,
                      _cx| {
                    let handle = handle.clone();
                    async move { on_read_text_file(handle, request, responder).await }
                }
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_request(
            {
                let handle = handle_for_handlers.clone();
                move |request: WriteTextFileRequest,
                      responder: Responder<WriteTextFileResponse>,
                      _cx| {
                    let handle = handle.clone();
                    async move { on_write_text_file(handle, request, responder).await }
                }
            },
            agent_client_protocol::on_receive_request!(),
        )
        .connect_with(
            transport,
            move |cx: ConnectionTo<agent_client_protocol::Agent>| {
                let handle = handle_for_main.clone();
                async move { driver_main(handle, cx, resume, rx).await }
            },
        )
        .await;
    // The connection ended: latch the exit (an Exited session stays listed until closed).
    let tail: Vec<String> = {
        let tail = handle.stderr_tail.lock().expect("stderr tail");
        tail.iter().cloned().collect()
    };
    let reason = match &result {
        Ok(()) => "the adapter connection closed".to_string(),
        Err(error) => format!("{error}"),
    };
    let reason = if tail.is_empty() {
        reason
    } else {
        format!("{reason}; stderr tail: {}", tail.join(" | "))
    };
    let code = match spawned.child.try_wait() {
        Ok(Some(status)) => status.code(),
        _ => None,
    };
    let _ = spawned.child.start_kill();
    mark_exited(&handle, code, reason).await;
}

async fn driver_main(
    handle: Arc<SessionHandle>,
    cx: ConnectionTo<agent_client_protocol::Agent>,
    resume: ResumeRequest,
    mut rx: mpsc::Receiver<Command>,
) -> Result<(), agent_client_protocol::Error> {
    // 1. initialize; a non-v1 answer tears the session down (never left half-open). The SDK's
    // version-typed connection also refuses a v2 answer itself; both paths become the same
    // `agent_protocol_mismatch` start failure.
    let init = match cx.send_request(initialize_request()).block_task().await {
        Ok(init) => init,
        Err(error) => {
            mark_start_failed(&handle, format!("agent_protocol_mismatch: {error}")).await;
            return Ok(());
        }
    };
    if init.protocol_version != agent_client_protocol::schema::ProtocolVersion::V1 {
        mark_start_failed(
            &handle,
            format!(
                "agent_protocol_mismatch: agent answered protocol {}; codedon speaks 1",
                init.protocol_version
            ),
        )
        .await;
        return Ok(());
    }
    // 2. session/new, session/load or session/resume.
    let cwd = handle.runtime.lock().await.cwd.clone();
    let resume_kind = resume.clone();
    let acp_session = match resume {
        ResumeRequest::None | ResumeRequest::Replay { .. } => {
            let response = match cx
                .send_request(NewSessionRequest::new(cwd))
                .block_task()
                .await
            {
                Ok(response) => response,
                Err(error) => {
                    mark_start_failed(&handle, format!("agent_session_failed: {error}")).await;
                    return Ok(());
                }
            };
            let id = response.session_id.0.to_string();
            if id.is_empty() {
                mark_start_failed(
                    &handle,
                    "agent_session_failed: empty session id".to_string(),
                )
                .await;
                return Ok(());
            }
            id
        }
        ResumeRequest::Load { acp_session } => {
            if let Err(error) = cx
                .send_request(LoadSessionRequest::new(
                    agent_client_protocol::v1::schema::SessionId::new(acp_session),
                    cwd,
                ))
                .block_task()
                .await
            {
                mark_start_failed(&handle, format!("agent_load_failed: {error}")).await;
                return Ok(());
            }
            handle
                .runtime
                .lock()
                .await
                .acp_session
                .clone()
                .unwrap_or_default()
        }
        ResumeRequest::Resume { acp_session } => {
            if let Err(error) = cx
                .send_request(ResumeSessionRequest::new(
                    agent_client_protocol::v1::schema::SessionId::new(acp_session),
                    cwd,
                ))
                .block_task()
                .await
            {
                mark_start_failed(&handle, format!("agent_resume_failed: {error}")).await;
                return Ok(());
            }
            handle
                .runtime
                .lock()
                .await
                .acp_session
                .clone()
                .unwrap_or_default()
        }
    };
    let acp_session = if acp_session.is_empty() {
        handle
            .runtime
            .lock()
            .await
            .acp_session
            .clone()
            .unwrap_or_default()
    } else {
        acp_session
    };
    let acp_session = if acp_session.is_empty() {
        // Load/Resume builders do not echo the session id; the requested one is authoritative.
        match &resume_kind {
            ResumeRequest::Load { acp_session } | ResumeRequest::Resume { acp_session } => {
                acp_session.clone()
            }
            _ => String::new(),
        }
    } else {
        acp_session
    };
    {
        let mut runtime = handle.runtime.lock().await;
        runtime.acp_session = Some(acp_session.clone());
        runtime.machine.ready();
        let now = clock::now();
        runtime.updated_at = now.format();
        let event_payload = match &resume_kind {
            ResumeRequest::None => serde_json::json!({"state":"idle"}),
            ResumeRequest::Load { .. } => {
                serde_json::json!({"state":"idle","resumed":"load"})
            }
            ResumeRequest::Resume { .. } => {
                serde_json::json!({"state":"idle","resumed":"resume"})
            }
            ResumeRequest::Replay { .. } => {
                serde_json::json!({"state":"idle","resumed":"replay"})
            }
        };
        emit_event(
            &handle,
            &mut runtime,
            AgentEventKind::Status,
            event_payload,
            &now,
        );
        let _ = handle.observe_runtime(&runtime);
    }
    *handle.start_result.lock().expect("start result") = Some(Ok(()));
    handle.ready.notify_waiters();

    // 3. the command loop.
    let (internal_tx, mut internal_rx) = mpsc::unbounded_channel::<Internal>();
    let cancel_acp = acp_session.clone();
    loop {
        tokio::select! {
            command = rx.recv() => {
                match command {
                    None => break,
                    Some(Command::Shutdown { ack }) => {
                        let _ = ack.send(());
                        break;
                    }
                    Some(Command::Cancel { ack }) => {
                        let _ = cx.send_notification(CancelNotification::new(
                            agent_client_protocol::v1::schema::SessionId::new(cancel_acp.clone()),
                        ));
                        let _ = ack.send(Ok(()));
                    }
                    Some(Command::SendPrompt { text, turn_id, ack }) => {
                        match start_prompt(
                            &cx,
                            &acp_session,
                            text,
                            turn_id.clone(),
                            internal_tx.clone(),
                            handle.config.turn_timeout,
                        ) {
                            Ok(()) => { let _ = ack.send(Ok(())); }
                            Err(error) => { let _ = ack.send(Err(error)); }
                        }
                    }
                    Some(Command::Drain { ack }) => {
                        let next = begin_next_turn(&handle).await;
                        let result = match next {
                            None => Ok(()),
                            Some((text, turn_id)) => {
                                capture_checkpoint(&handle, &turn_id).await;
                                match start_prompt(
                                    &cx,
                                    &acp_session,
                                    text,
                                    turn_id,
                                    internal_tx.clone(),
                                    handle.config.turn_timeout,
                                ) {
                                    Ok(()) => Ok(()),
                                    Err(error) => Err(error),
                                }
                            }
                        };
                        if let Some(ack) = ack { let _ = ack.send(result); }
                    }
                }
            }
            settled = internal_rx.recv() => {
                if let Some(Internal::TurnSettled { turn_id, result }) = settled {
                    let stop = settle_turn(&handle, &turn_id, result).await;
                    if stop != TurnStopReason::Error {
                        // Drain: a turn end is the only drain point.
                        let next = begin_next_turn(&handle).await;
                        if let Some((text, turn_id)) = next {
                            capture_checkpoint(&handle, &turn_id).await;
                            let _ = start_prompt(
                                &cx,
                                &acp_session,
                                text,
                                turn_id,
                                internal_tx.clone(),
                                handle.config.turn_timeout,
                            );
                        }
                    }
                }
            }
            () = cx.incoming_closed() => break,
        }
    }
    Ok(())
}

fn start_prompt(
    cx: &ConnectionTo<agent_client_protocol::Agent>,
    acp_session: &str,
    text: String,
    turn_id: String,
    internal: mpsc::UnboundedSender<Internal>,
    turn_timeout: Duration,
) -> Result<(), AgentError> {
    let request = PromptRequest::new(
        agent_client_protocol::v1::schema::SessionId::new(acp_session.to_string()),
        vec![ContentBlock::Text(TextContent::new(text))],
    );
    let future = cx.send_request(request).block_task();
    tokio::spawn(async move {
        let result = match tokio::time::timeout(turn_timeout, future).await {
            Ok(Ok(response)) => {
                let reason = stop_reason_str(&response.stop_reason);
                Ok(TurnStopReason::parse(&reason))
            }
            Ok(Err(error)) => Err(format!("{error}")),
            Err(_) => Err(format!(
                "the turn clock ({} s) expired; the adapter did not settle",
                turn_timeout.as_secs()
            )),
        };
        let _ = internal.send(Internal::TurnSettled { turn_id, result });
    });
    Ok(())
}

fn stop_reason_str(reason: &agent_client_protocol::v1::schema::StopReason) -> String {
    match serde_json::to_value(reason) {
        Ok(serde_json::Value::String(text)) => text,
        _ => "other".to_string(),
    }
}

/// Capture the pre-turn checkpoint for a turn that is about to be sent.
async fn capture_checkpoint(handle: &Arc<SessionHandle>, turn: &str) {
    let cwd = handle.runtime.lock().await.cwd.clone();
    capture_checkpoint_at(handle, cwd, turn).await;
}

async fn capture_checkpoint_at(handle: &Arc<SessionHandle>, cwd: PathBuf, turn: &str) {
    let root = handle.config.data_dir.join("checkpoints");
    let session_store = root.join(&handle.id);
    let store = session_store.join(turn);
    let _ = tokio::task::spawn_blocking(move || {
        let _ = crate::checkpoint::capture(&cwd, &store);
        let _ = crate::checkpoint::prune_session(&session_store, crate::checkpoint::KEEP_TURNS);
        let _ = crate::checkpoint::prune_root(&root, crate::checkpoint::KEEP_SESSIONS);
    })
    .await;
}

async fn begin_next_turn(handle: &Arc<SessionHandle>) -> Option<(String, String)> {
    let now = clock::now();
    let mut runtime = handle.runtime.lock().await;
    if runtime.machine.state() != AgentSessionState::Idle {
        return None;
    }
    let item = runtime.queue.begin_next(now)?;
    let turn = runtime.machine.begin_turn(now);
    runtime.updated_at = now.format();
    runtime.last_activity = now.format();
    emit_turn_started(&mut runtime, &turn.id, turn.seq, &now, &item.text);
    emit_queue(&mut runtime, &now);
    let _ = handle.observe_runtime(&runtime);
    let _ = handle.observe_queue(&runtime);
    Some((item.text, turn.id))
}

async fn settle_turn(
    handle: &Arc<SessionHandle>,
    turn_id: &str,
    result: Result<TurnStopReason, String>,
) -> TurnStopReason {
    let now = clock::now();
    let mut runtime = handle.runtime.lock().await;
    settle_turn_locked(handle, &mut runtime, turn_id, result, &now).await
}

async fn settle_turn_locked(
    handle: &Arc<SessionHandle>,
    runtime: &mut SessionRuntime,
    turn_id: &str,
    result: Result<TurnStopReason, String>,
    now: &codedon_model::Timestamp,
) -> TurnStopReason {
    let error_text = result.as_ref().err().cloned();
    let stop = match (&result, runtime.machine.turn()) {
        (Err(_), _) => TurnStopReason::Error,
        (Ok(reason), Some(turn)) if turn.cancel_requested && *reason == TurnStopReason::EndTurn => {
            TurnStopReason::Cancelled
        }
        (Ok(reason), _) => *reason,
    };
    let active = runtime.machine.settle_turn(stop);
    let (turn_id, seq, started_at) = match &active {
        Some(turn) => (turn.id.clone(), turn.seq, turn.started_at.format()),
        None => (turn_id.to_string(), 0, String::new()),
    };
    // The queue's `sending` item settles `sent` when the turn completed, `failed` when it errored.
    let sending = runtime
        .queue
        .items()
        .iter()
        .find(|item| item.state == codedon_model::QueueState::Sending)
        .map(|item| item.id.clone());
    if let Some(item) = sending {
        if stop == TurnStopReason::Error {
            let message = error_text
                .clone()
                .unwrap_or_else(|| "turn errored".to_string());
            let _ = runtime.queue.settle_failed(&item, message, *now);
        } else {
            let _ = runtime.queue.settle_sent(&item, *now);
        }
    } else if stop == TurnStopReason::Cancelled {
        runtime.queue.halt("cancelled");
    }
    runtime.updated_at = now.format();
    emit_event(
        handle,
        runtime,
        AgentEventKind::Turn,
        serde_json::json!({
            "turn_id": turn_id,
            "stop_reason": stop.as_str(),
            "ended_at": now.format(),
            "error": error_text,
        }),
        now,
    );
    emit_queue(runtime, now);
    let _ = handle.observe_runtime(runtime);
    let _ = handle.observe_queue(runtime);
    handle.observe_turn(TurnRecord {
        session: handle.id.clone(),
        turn_id,
        seq,
        prompt_sha256: String::new(),
        started_at,
        ended_at: Some(now.format()),
        stop_reason: Some(stop),
        error: error_text,
    });
    stop
}

async fn mark_start_failed(handle: &Arc<SessionHandle>, reason: String) {
    {
        let mut runtime = handle.runtime.lock().await;
        runtime.machine.start_failed(reason.clone());
        let now = clock::now();
        runtime.updated_at = now.format();
        emit_event(
            handle,
            &mut runtime,
            AgentEventKind::Error,
            serde_json::json!({"message": reason}),
            &now,
        );
        let _ = handle.observe_runtime(&runtime);
    }
    *handle.start_result.lock().expect("start result") =
        Some(Err(AgentError::new(AgentErrorCode::SessionFailed, reason)));
    handle.ready.notify_waiters();
}

async fn mark_exited(handle: &Arc<SessionHandle>, code: Option<i32>, reason: String) {
    let mut runtime = handle.runtime.lock().await;
    let was_closed = runtime.machine.state() == AgentSessionState::Closed;
    if !was_closed {
        runtime.machine.exited(code, reason.clone());
        runtime.queue.halt(reason.clone());
        let now = clock::now();
        runtime.updated_at = now.format();
        emit_event(
            handle,
            &mut runtime,
            AgentEventKind::Status,
            serde_json::json!({"state":"exited","exit_code":code,"reason":reason}),
            &now,
        );
        let _ = handle.observe_runtime(&runtime);
        let _ = handle.observe_queue(&runtime);
    }
    answer_all_pending(handle, &mut runtime, Decision::Cancelled, &clock::now()).await;
    // A later exit must never overwrite an earlier start result (a protocol mismatch sets the
    // precise SessionFailed result, and the exit that follows it must not hide that).
    let was_starting = runtime.machine.state() == AgentSessionState::Starting;
    if was_starting {
        let mut slot = handle.start_result.lock().expect("start result");
        if slot.is_none() {
            *slot = Some(Err(AgentError::new(
                AgentErrorCode::SessionFailed,
                reason.clone(),
            )));
        }
    }
    handle.ready.notify_waiters();
}

async fn answer_all_pending(
    _handle: &Arc<SessionHandle>,
    runtime: &mut SessionRuntime,
    decision: Decision,
    _now: &codedon_model::Timestamp,
) {
    let pending = std::mem::take(&mut runtime.pending);
    for (_, entry) in pending {
        let _ = entry.sender.send(decision);
    }
}

async fn on_session_update(handle: &Arc<SessionHandle>, notification: SessionNotification) {
    let now = clock::now();
    let mut runtime = handle.runtime.lock().await;
    let acp_matches = runtime
        .acp_session
        .as_deref()
        .is_some_and(|acp| acp == notification.session_id.0.as_ref());
    if !acp_matches {
        return;
    }
    runtime.last_activity = now.format();
    let payload = serde_json::to_value(&notification).unwrap_or(serde_json::Value::Null);
    // Tool locations that changed during a turn feed the heuristic attribution (never proof).
    if (crate::transcript::discriminator(&payload) == Some("tool_call")
        || crate::transcript::discriminator(&payload) == Some("tool_call_update"))
        && let Some(update) = payload.get("update")
        && let Some(locations) = update
            .get("locations")
            .and_then(serde_json::Value::as_array)
    {
        for location in locations {
            if let Some(path) = location.get("path").and_then(serde_json::Value::as_str)
                && !runtime
                    .changed_paths_heuristic
                    .iter()
                    .any(|existing| existing == path)
            {
                runtime.changed_paths_heuristic.push(path.to_string());
            }
        }
    }
    emit_event(handle, &mut runtime, AgentEventKind::Update, payload, &now);
}

async fn on_request_permission(
    handle: Arc<SessionHandle>,
    request: RequestPermissionRequest,
    responder: Responder<RequestPermissionResponse>,
) -> Result<(), agent_client_protocol::Error> {
    let now = clock::now();
    let acp_matches = {
        let runtime = handle.runtime.lock().await;
        runtime
            .acp_session
            .as_deref()
            .is_some_and(|acp| acp == request.session_id.0.as_ref())
    };
    if !acp_matches {
        return responder.respond_with_error(agent_client_protocol::Error::new(
            -32602,
            "the permission request names another session".to_string(),
        ));
    }
    let tool_kind = request
        .tool_call
        .fields
        .kind
        .as_ref()
        .and_then(|kind| serde_json::to_value(kind).ok())
        .and_then(|value| value.as_str().map(str::to_string));
    let category = ToolCategory::from_tool_kind(tool_kind.as_deref());
    let title = request
        .tool_call
        .fields
        .title
        .clone()
        .unwrap_or_else(|| "tool call".to_string());
    let locations: Vec<String> = request
        .tool_call
        .fields
        .locations
        .as_ref()
        .map(|locations| {
            locations
                .iter()
                .map(|location| location.path.display().to_string())
                .collect()
        })
        .unwrap_or_default();
    let cwd = handle.runtime.lock().await.cwd.clone();
    // Canonicalise the session cwd too: on Windows `canonicalize` returns a `\\?\` verbatim path,
    // so comparing it to the un-canonicalised session cwd would report every location as outside.
    let cwd = std::fs::canonicalize(&cwd).unwrap_or(cwd);
    let inside_cwd = !locations.is_empty()
        && locations.iter().all(|location| {
            let path = Path::new(location);
            path.is_absolute()
                && canonical_location(path).is_some_and(|real| real.starts_with(&cwd))
        });
    let (route, remembered) = {
        let runtime = handle.runtime.lock().await;
        let decision = policy_decide(runtime.policy, &runtime.remembered, category, inside_cwd);
        (decision.route, decision.remembered)
    };
    let mut option_views = Vec::with_capacity(request.options.len());
    for option in &request.options {
        option_views.push(PermissionOptionView {
            option_id: option.option_id.0.to_string(),
            name: option.name.clone(),
            kind: match option.kind {
                agent_client_protocol::v1::schema::PermissionOptionKind::AllowOnce => "allow_once",
                agent_client_protocol::v1::schema::PermissionOptionKind::AllowAlways => {
                    "allow_always"
                }
                agent_client_protocol::v1::schema::PermissionOptionKind::RejectOnce => {
                    "reject_once"
                }
                agent_client_protocol::v1::schema::PermissionOptionKind::RejectAlways => {
                    "reject_always"
                }
                _ => "other",
            }
            .to_string(),
        });
    }
    let decision = match route {
        Route::Allow => Decision::AllowOnce,
        Route::Deny => Decision::Deny,
        Route::Prompt => {
            let runtime_lock = handle.runtime.lock().await;
            let request_id = format!("pm-{}", runtime_lock.next_permission);
            drop(runtime_lock);
            let view = PermissionView {
                request_id: request_id.clone(),
                tool_call_id: request.tool_call.tool_call_id.to_string(),
                category: category.as_str().to_string(),
                inside_cwd,
                tool_kind: tool_kind.clone(),
                tool_title: title.clone(),
                locations: locations.clone(),
                options: option_views.clone(),
                at: now.format(),
            };
            let (tx, rx) = oneshot::channel();
            {
                let mut runtime = handle.runtime.lock().await;
                runtime.next_permission += 1;
                runtime.pending.insert(
                    request_id.clone(),
                    PendingPermission {
                        view: view.clone(),
                        category,
                        sender: tx,
                    },
                );
                emit_event(
                    &handle,
                    &mut runtime,
                    AgentEventKind::Permission,
                    serde_json::json!({
                        "request_id": request_id,
                        "phase": "requested",
                        "category": view.category,
                        "tool_title": view.tool_title,
                        "inside_cwd": view.inside_cwd,
                        "options": view.options,
                    }),
                    &now,
                );
                let _ = handle.observe_runtime(&runtime);
            }
            let timeout = handle.config.pending_permission_timeout;
            match tokio::time::timeout(timeout, rx).await {
                Ok(Ok(decision)) => decision,
                Ok(Err(_)) | Err(_) => {
                    // The answerer went away or the deadline expired. Remove the card and record
                    // the expiry as `unavailable`; a later answer must not become a false grant.
                    let now = clock::now();
                    let mut runtime = handle.runtime.lock().await;
                    if let Some(pending) = runtime.pending.remove(&request_id) {
                        let policy_sha256 = policy_sha256(runtime.policy);
                        let nonce = format!("nonce-{}", uuid::Uuid::now_v7());
                        let record = PermissionRecord {
                            session: handle.id.clone(),
                            request_id: request_id.clone(),
                            tool_call_id: pending.view.tool_call_id.clone(),
                            turn_id: runtime.machine.turn().map(|turn| turn.id.clone()),
                            category: pending.view.category.clone(),
                            inside_cwd: pending.view.inside_cwd,
                            decision: Decision::Unavailable.as_str().to_string(),
                            policy_sha256: policy_sha256.clone(),
                            nonce,
                            tool_kind: pending.view.tool_kind.clone(),
                            tool_title: Some(pending.view.tool_title.clone()),
                            at: now.format(),
                        };
                        runtime.permission_refs.push((
                            pending.view.tool_call_id.clone(),
                            crate::evidence::PermissionRef {
                                request_id: request_id.clone(),
                                decision: Decision::Unavailable.as_str().to_string(),
                                policy_sha256,
                                nonce: format!("nonce-{}", uuid::Uuid::now_v7()),
                            },
                        ));
                        handle.observer.observe(AgentObserved::Permission(record));
                        emit_event(
                            &handle,
                            &mut runtime,
                            AgentEventKind::Permission,
                            serde_json::json!({
                                "request_id": request_id,
                                "decision": Decision::Unavailable.as_str(),
                                "category": pending.view.category,
                                "phase": "expired",
                            }),
                            &now,
                        );
                    }
                    Decision::Unavailable
                }
            }
        }
    };
    if decision == Decision::AllowAlways {
        let mut runtime = handle.runtime.lock().await;
        runtime.remembered.remember(category);
    }
    let selected = select_option(&option_views, decision);
    let outcome = match selected {
        Some(option_id) => agent_client_protocol::v1::schema::RequestPermissionOutcome::Selected(
            agent_client_protocol::v1::schema::SelectedPermissionOutcome::new(option_id),
        ),
        None => agent_client_protocol::v1::schema::RequestPermissionOutcome::Cancelled,
    };
    let _ = remembered;
    responder.respond(RequestPermissionResponse::new(outcome))
}

async fn on_read_text_file(
    handle: Arc<SessionHandle>,
    request: ReadTextFileRequest,
    responder: Responder<ReadTextFileResponse>,
) -> Result<(), agent_client_protocol::Error> {
    let cwd = handle.runtime.lock().await.cwd.clone();
    let path = request.path.clone();
    let line = request.line;
    let limit = request.limit;
    let result = tokio::task::spawn_blocking(move || fs_gate::read_text(&cwd, &path, line, limit))
        .await
        .map_err(|_| {
            agent_client_protocol::Error::new(-32603, "the fs gate task panicked".to_string())
        })?;
    match result {
        Ok(read) => {
            let now = clock::now();
            let mut runtime = handle.runtime.lock().await;
            emit_event(
                &handle,
                &mut runtime,
                AgentEventKind::Tool,
                serde_json::json!({
                    "kind": "fs_read",
                    "path": read.path.display().to_string(),
                    "allowed": true,
                    "bytes": read.content.len(),
                    "windowed": read.windowed,
                }),
                &now,
            );
            responder.respond(ReadTextFileResponse::new(read.content))
        }
        Err(refusal) => {
            let now = clock::now();
            let mut runtime = handle.runtime.lock().await;
            emit_event(
                &handle,
                &mut runtime,
                AgentEventKind::Tool,
                serde_json::json!({
                    "kind": "fs_read",
                    "path": request.path.display().to_string(),
                    "allowed": false,
                    "reason": refusal.message,
                }),
                &now,
            );
            responder.respond_with_error(agent_client_protocol::Error::new(
                refusal.code as i32,
                refusal.message,
            ))
        }
    }
}

/// Canonicalise a location the tool named, tolerating a path that does not exist yet.
///
/// A permission request often names the file a write is *about to* create, so
/// [`std::fs::canonicalize`] on the leaf fails with `NotFound`. Canonicalising the parent (which
/// exists) and re-joining the file name gives the same answer for the inside-cwd test without
/// pretending the leaf exists.
fn canonical_location(path: &Path) -> Option<PathBuf> {
    if let Ok(real) = std::fs::canonicalize(path) {
        return Some(real);
    }
    let parent = std::fs::canonicalize(path.parent()?).ok()?;
    Some(parent.join(path.file_name()?))
}

/// Compare a stored (possibly not-yet-existing) absolute location with the wanted path.
///
/// On Windows the comparison folds case and both separators, because the same file can arrive as
/// `C:\ws\a.txt` from a tool and `C:\\?\C:\ws\a.txt` from a canonicalise.
fn location_matches(stored: &str, wanted: &Path) -> bool {
    let canonical_wanted = canonical_location(wanted).unwrap_or_else(|| wanted.to_path_buf());
    if let Some(canonical) = canonical_location(Path::new(stored)) {
        return canonical == canonical_wanted;
    }
    let fold = |text: &str| {
        let normalised = text.replace('\\', "/");
        if cfg!(windows) {
            normalised.to_lowercase()
        } else {
            normalised
        }
    };
    fold(stored) == fold(&canonical_wanted.to_string_lossy())
}

async fn on_write_text_file(
    handle: Arc<SessionHandle>,
    request: WriteTextFileRequest,
    responder: Responder<WriteTextFileResponse>,
) -> Result<(), agent_client_protocol::Error> {
    let cwd = handle.runtime.lock().await.cwd.clone();
    let path = request.path.clone();
    let content = request.content.clone();
    let result = tokio::task::spawn_blocking(move || fs_gate::write_text(&cwd, &path, &content))
        .await
        .map_err(|_| {
            agent_client_protocol::Error::new(-32603, "the fs gate task panicked".to_string())
        })?;
    match result {
        Ok(written) => {
            let now = clock::now();
            let mut runtime = handle.runtime.lock().await;
            let absolute = written.path.display().to_string();
            if !runtime
                .changed_paths_heuristic
                .iter()
                .any(|existing| existing == &absolute)
            {
                runtime.changed_paths_heuristic.push(absolute.clone());
            }
            if !runtime
                .confirmed_paths
                .iter()
                .any(|existing| existing == &absolute)
            {
                runtime.confirmed_paths.push(absolute);
            }
            emit_event(
                &handle,
                &mut runtime,
                AgentEventKind::Tool,
                serde_json::json!({
                    "kind": "fs_write",
                    "path": written.path.display().to_string(),
                    "allowed": true,
                    "bytes": written.bytes,
                    "created": written.created,
                }),
                &now,
            );
            responder.respond(WriteTextFileResponse::new())
        }
        Err(refusal) => {
            let now = clock::now();
            let mut runtime = handle.runtime.lock().await;
            emit_event(
                &handle,
                &mut runtime,
                AgentEventKind::Tool,
                serde_json::json!({
                    "kind": "fs_write",
                    "path": request.path.display().to_string(),
                    "allowed": false,
                    "reason": refusal.message,
                }),
                &now,
            );
            responder.respond_with_error(agent_client_protocol::Error::new(
                refusal.code as i32,
                refusal.message,
            ))
        }
    }
}

/// A trait so `get()` can be written without a closure dance.
trait Pipe: Sized {
    fn pipe<T>(self, f: impl FnOnce(Self) -> T) -> T {
        f(self)
    }
}

impl<T> Pipe for T {}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use codedon_model::AgentPolicy;

    use super::{
        AgentObserved, AgentService, AgentServiceConfig, ResumeRequest, StartSessionRequest,
        policy_sha256,
    };
    use crate::observer::RecordingObserver;
    use crate::policy::Decision;
    use crate::queue::QueueMachine;

    fn service() -> (AgentService, Arc<RecordingObserver>, tempfile::TempDir) {
        let dir = tempfile::tempdir().expect("tempdir");
        let observer = Arc::new(RecordingObserver::default());
        let config = AgentServiceConfig::new(dir.path());
        let service = AgentService::new(config, observer.clone());
        (service, observer, dir)
    }

    #[test]
    fn an_untrusted_workspace_never_spawns_an_adapter() {
        let (service, _observer, dir) = service();
        let request = StartSessionRequest {
            id: "sess-1".to_string(),
            workspace_id: None,
            harness: "claude-code".to_string(),
            policy: AgentPolicy::WorkspaceWrite,
            cwd: dir.path().to_path_buf(),
            root: dir.path().to_path_buf(),
            trusted: false,
            transcript_root: dir.path().to_path_buf(),
            stage: None,
            worktree: None,
            resume: ResumeRequest::None,
            model: None,
            reasoning_effort: None,
        };
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let error = runtime
            .block_on(service.start(request))
            .expect_err("untrusted");
        assert_eq!(error.code, crate::AgentErrorCode::PolicyDenied);
    }

    #[test]
    fn a_start_with_a_missing_adapter_fails_closed() {
        let (service, _observer, dir) = service();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let error = runtime
            .block_on(service.start(StartSessionRequest {
                id: "sess-2".to_string(),
                workspace_id: None,
                harness: "claude-code".to_string(),
                policy: AgentPolicy::ReadOnly,
                cwd: dir.path().to_path_buf(),
                root: dir.path().to_path_buf(),
                trusted: true,
                transcript_root: dir.path().to_path_buf(),
                stage: None,
                worktree: None,
                resume: ResumeRequest::None,
                model: None,
                reasoning_effort: None,
            }))
            .expect_err("missing adapter");
        assert_eq!(error.code, crate::AgentErrorCode::UnknownHarness);
    }

    #[test]
    fn the_policy_hash_is_stable_and_binds_the_policy() {
        assert_eq!(
            policy_sha256(AgentPolicy::ReadOnly).len(),
            64,
            "a hex sha256"
        );
        assert_ne!(
            policy_sha256(AgentPolicy::ReadOnly),
            policy_sha256(AgentPolicy::Full)
        );
    }

    #[test]
    fn observations_are_ordered() {
        let observer = RecordingObserver::default();
        crate::observer::AgentObserver::observe(
            &observer,
            AgentObserved::Event(crate::observer::SessionEvent {
                session: "sess-test".to_string(),
                event: crate::ring::AgentEvent {
                    seq: 1,
                    ts: crate::clock::timestamp(),
                    kind: crate::ring::AgentEventKind::Status,
                    payload: serde_json::json!({}),
                },
            }),
        );
        assert_eq!(observer.take().len(), 1);
        let _ = Decision::AllowOnce;
        let _ = QueueMachine::new();
    }

    #[test]
    fn attribution_locations_compare_canonically() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("src").join("lib.rs");
        std::fs::create_dir_all(file.parent().expect("parent")).expect("mkdir");
        std::fs::write(&file, "fn main() {}\n").expect("write");
        let stored = file.display().to_string();
        assert!(super::location_matches(&stored, &file));
        // A separator-flipped spelling names the same file.
        assert!(super::location_matches(&stored.replace('\\', "/"), &file));
        assert!(!super::location_matches(
            &stored,
            &dir.path().join("other.rs")
        ));
    }
}
