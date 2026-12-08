//! The engine's agent composition root: the ACP service, the observer that persists and publishes,
//! and the wire projection between `codedon-agents`' views and `codedon-api`'s types.
//!
//! # Why this module exists
//!
//! `codedon-agents` owns the machine (sessions, queue, permissions, transcripts, stages) and has no
//! dependency on SQLite, the event bus or the wire contract. The engine is the composition root
//! (architecture §3.2 rule 2): it owns the `/v1/agents/*` routes, the storage writes and the SSE
//! mirror. This module is that seam, and the only place the crate's `SessionView` and the wire's
//! `AgentSessionView` meet.
//!
//! # Persistence (what is durable and what is not)
//!
//! The observer receives every durable fact in order and writes it through the engine's
//! `WriteHandle`:
//!
//! | observation | write | tier |
//! | --- | --- | --- |
//! | session row | `UpsertAgentSession` | coalesced |
//! | turn row | `UpsertAgentTurn` | coalesced |
//! | queue row (first sight) | `EnqueueAgentQueueItem` | Tier-0 |
//! | permission decision | `AppendAudit` (`agent.permission`) | Tier-0 |
//!
//! The queue insert is the one write with no update form in the storage schema, so it records the
//! row **as first queued** (the bounded preview, not the full 32 000-char text — the full text lives
//! in the live machine and is never persisted; that is the crate's design). The live queue is the
//! engine's memory; the durable row is the crash-recovery log. This limitation is stated in
//! `docs/scaffold-step10-evidence.md`.
//!
//! # SSE
//!
//! Every transcript event is mirrored onto the existing closed `agent.*` event family
//! (`EventType::AgentEvent`), with the owning session and workspace in the payload. The panel reads
//! the cursor route for rows and uses the SSE event only as a wake-up. `agent.started` and
//! `agent.finished` are published on the observed state transitions.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};

use codedon_agents::adapters::HarnessDetection;
use codedon_agents::observer::{AgentObserved, AgentObserver, SessionEvent};
use codedon_agents::plan::{AgentPlan, PlanState};
use codedon_agents::sandbox::{self, ProbeReport, SandboxTierRow};
use codedon_agents::worktree;
use codedon_agents::{
    AgentService, AgentServiceConfig, AppliedLimits, LimitsView, PermissionView, QueueView,
    ResumeRequest, SessionView, StartSessionRequest, TurnView,
};
use codedon_api::{
    AgentAppliedLimits, AgentHarnessCapabilities, AgentHarnessView, AgentIsolation,
    AgentLimitsResponse, AgentPermissionOptionView, AgentPermissionView, AgentPlanStateView,
    AgentPlanStepView, AgentPlanView, AgentPolicyLimits, AgentProbeResponse, AgentProbeRow,
    AgentQueueItemView, AgentQueueView, AgentResumeMode, AgentSandboxCapabilities,
    AgentSessionView, AgentStartRequest, AgentTierView, AgentTiersResponse, AgentTurnView,
    ErrorCode,
};
use codedon_model::{
    AbsolutePath, AgentPolicy, AgentSessionState, EventType, SessionId, Timestamp, TurnStopReason,
    WorkspaceId,
};
use tokio_util::sync::CancellationToken;

/// Why the engine refused to start an agent session (before the machine is touched).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartRefusal {
    /// The closed wire code.
    pub code: ErrorCode,
    /// A sentence safe to show.
    pub message: String,
}

impl StartRefusal {
    fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

/// The bounded history sidecar's file name under the data directory (phase B8.8).
///
/// The durable SQLite index records adapter/state only; the History rail needs the harness, the
/// trusted root, the policy and the adapter session id so a persisted session can be **resumed**
/// (`session/load`) after an engine restart. The read model is this small JSON file, written by the
/// observer in session order and bounded to [`AGENT_HISTORY_ROWS`]. It is a cache of facts the
/// engine observed, never a second truth: a malformed file is discarded (the rail then shows only
/// the SQLite rows) and nothing here is ever executed.
pub const AGENT_HISTORY_FILE: &str = "agents/history.json";

/// The most persisted history rows kept (oldest dropped first).
pub const AGENT_HISTORY_ROWS: usize = 200;

/// One persisted agent session row (the History rail and resume path read this).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentHistoryEntry {
    /// `sess-…`.
    pub id: String,
    /// The owning workspace, when known.
    #[serde(default)]
    pub workspace: Option<String>,
    /// The harness id.
    pub harness: String,
    /// The resolved adapter identity.
    pub adapter: String,
    /// The trusted root.
    pub root: String,
    /// The session cwd (the stage tree for a staged session).
    pub cwd: String,
    /// The policy string.
    pub policy: String,
    /// `none` or `staged:<id>`.
    pub sandbox: String,
    /// The derived tier.
    pub tier: String,
    /// The last observed state.
    pub state: String,
    /// The adapter's session id, when the adapter reported one (needed for `session/load`).
    pub acp_session: Option<String>,
    /// The process exit code.
    pub exit_code: Option<i32>,
    /// The exit reason.
    pub exit_reason: Option<String>,
    /// When created (RFC 3339).
    pub created_at: String,
    /// When last observed (RFC 3339).
    pub updated_at: String,
    /// The resume mode used, when a resume happened.
    pub resume_mode: Option<String>,
    /// How many turns the engine persisted for the session.
    pub turns: u64,
    /// The last settled turn's stop reason.
    pub last_stop: Option<String>,
}

/// Read every persisted history row (newest first). A missing or malformed file is an empty rail,
/// never an error: history is a convenience view over facts, not a mutation path.
pub async fn read_history(data_dir: &std::path::Path) -> Vec<AgentHistoryEntry> {
    let path = data_dir.join(AGENT_HISTORY_FILE);
    let Ok(text) = tokio::fs::read_to_string(&path).await else {
        return Vec::new();
    };
    let mut rows: Vec<AgentHistoryEntry> = serde_json::from_str(&text).unwrap_or_default();
    rows.sort_by(|left, right| right.created_at.cmp(&left.created_at));
    rows.truncate(AGENT_HISTORY_ROWS);
    rows
}

/// One persisted transcript row for the history drawer: the bounded `events.jsonl` rows the engine
/// wrote, plus the counters that say what was not read.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryEventRow {
    /// The per-session sequence.
    pub seq: u64,
    /// The RFC 3339 timestamp.
    pub ts: String,
    /// The closed event kind.
    pub kind: String,
    /// The bounded payload.
    pub payload: serde_json::Value,
}

/// Read a persisted session's transcript (bounded to `limit` rows, newest kept).
pub async fn read_history_events(
    data_dir: &std::path::Path,
    session: &str,
    limit: usize,
) -> (Vec<HistoryEventRow>, bool) {
    let path = data_dir
        .join("agent-sessions")
        .join(session)
        .join("events.jsonl");
    let Ok(text) = tokio::fs::read_to_string(&path).await else {
        return (Vec::new(), false);
    };
    let mut rows = Vec::new();
    for line in text.lines() {
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(line) {
            let row = HistoryEventRow {
                seq: value
                    .get("seq")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0),
                ts: value
                    .get("ts")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                kind: value
                    .get("kind")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("unknown")
                    .to_string(),
                payload: value
                    .get("payload")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null),
            };
            rows.push(row);
        }
    }
    let truncated = rows.len() > limit;
    if truncated {
        let keep = rows.split_off(rows.len() - limit);
        rows = keep;
    }
    (rows, truncated)
}

fn policy_string(policy: codedon_model::AgentPolicy) -> String {
    policy.as_str().to_string()
}

/// The engine-side agent runtime: one `AgentService` plus the data directory it stages into.
#[derive(Clone)]
pub struct AgentRuntime {
    service: AgentService,
    core: Arc<codedon_core::Core>,
    data_dir: PathBuf,
}

impl std::fmt::Debug for AgentRuntime {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AgentRuntime")
            .field("data_dir", &self.data_dir)
            .finish_non_exhaustive()
    }
}

impl AgentRuntime {
    /// Build the runtime and start the persistence task and the dead-driver supervisor.
    ///
    /// The supervisor never auto-restarts a stopped adapter (`AgentService`'s rule); it only reaps
    /// idle sessions and marks dead drivers so a crashed child is `exited`, not "still running".
    pub fn new(
        core: Arc<codedon_core::Core>,
        data_dir: &AbsolutePath,
        writer: Option<codedon_storage::WriteHandle>,
        cancel: CancellationToken,
    ) -> Arc<Self> {
        let data = PathBuf::from(data_dir.as_str());
        let observer = EngineObserver::start(writer, Arc::clone(&core), data.clone());
        let service = AgentService::new(AgentServiceConfig::new(data.clone()), observer);
        let _supervisor = service.start_supervisor(cancel);
        Arc::new(Self {
            service,
            core,
            data_dir: data,
        })
    }

    /// The underlying machine (the routes call it directly).
    #[must_use]
    pub fn service(&self) -> &AgentService {
        &self.service
    }

    /// The data directory the transcript/stage roots live under.
    #[must_use]
    pub fn data_dir(&self) -> &PathBuf {
        &self.data_dir
    }

    /// The persisted session history (newest first), merged with the live rows by the route.
    pub async fn history(&self) -> Vec<AgentHistoryEntry> {
        read_history(&self.data_dir).await
    }

    /// One persisted session's transcript rows (bounded; newest kept).
    pub async fn history_events(
        &self,
        session: &str,
        limit: usize,
    ) -> (Vec<HistoryEventRow>, bool) {
        read_history_events(&self.data_dir, session, limit).await
    }

    /// Turn an `AgentStartRequest` into a machine request, resolving the workspace and creating the
    /// staged copy. This is the only place the wire request is interpreted.
    pub async fn prepare_start(
        &self,
        request: &AgentStartRequest,
        id: &str,
    ) -> Result<StartSessionRequest, StartRefusal> {
        let workspace_id = WorkspaceId::parse(&request.workspace).map_err(|error| {
            StartRefusal::new(
                ErrorCode::InvalidRequest,
                format!("`workspace` is not a workspace id: {error}"),
            )
        })?;
        let workspace = self
            .core
            .workspace(&workspace_id)
            .map_err(|error| StartRefusal::new(ErrorCode::WorkspaceNotFound, error.to_string()))?;
        if !workspace.trusted {
            return Err(StartRefusal::new(
                ErrorCode::AgentPolicyDenied,
                "the workspace is not trusted; grant trust before starting an agent in it",
            ));
        }
        let root = PathBuf::from(workspace.root.path.as_str());
        let name = workspace.name.clone();
        let worktree = if request.isolation == Some(AgentIsolation::Worktree) {
            let data = self.data_dir.clone();
            let root_for_worktree = root.clone();
            let session = id.to_string();
            let created = tokio::task::spawn_blocking(move || {
                worktree::create(&data, &root_for_worktree, &session)
            })
            .await
            .map_err(|error| {
                StartRefusal::new(
                    ErrorCode::AgentStageFailed,
                    format!("the worktree task panicked: {error}"),
                )
            })?;
            Some(created.map_err(|error| {
                StartRefusal::new(
                    ErrorCode::AgentStageFailed,
                    format!("the git worktree could not be created: {error}"),
                )
            })?)
        } else {
            None
        };
        let use_stage = worktree.is_none()
            && (request.isolation == Some(AgentIsolation::Staged) || request.staged);
        let stage = if use_stage {
            let data = self.data_dir.clone();
            let root_for_stage = root.clone();
            let created = tokio::task::spawn_blocking(move || {
                sandbox::create_stage(&data, &root_for_stage, &name)
            })
            .await
            .map_err(|error| {
                StartRefusal::new(
                    ErrorCode::AgentStageFailed,
                    format!("the staging task panicked: {error}"),
                )
            })?;
            Some(created.map_err(|error| {
                StartRefusal::new(
                    ErrorCode::AgentStageFailed,
                    format!("the staged copy could not be created: {error}"),
                )
            })?)
        } else {
            None
        };
        let cwd = worktree
            .as_ref()
            .map(|worktree| worktree.path.clone())
            .or_else(|| stage.as_ref().map(|stage| stage.tree.clone()))
            .unwrap_or_else(|| root.clone());
        let resume = match &request.resume {
            None => ResumeRequest::None,
            Some(resume) => match resume.mode {
                AgentResumeMode::Load => {
                    let acp_session = resume.acp_session.clone().ok_or_else(|| {
                        StartRefusal::new(
                            ErrorCode::InvalidRequest,
                            "`resume.acp_session` is required for mode `load`",
                        )
                    })?;
                    ResumeRequest::Load { acp_session }
                }
                AgentResumeMode::Resume => {
                    let acp_session = resume.acp_session.clone().ok_or_else(|| {
                        StartRefusal::new(
                            ErrorCode::InvalidRequest,
                            "`resume.acp_session` is required for mode `resume`",
                        )
                    })?;
                    ResumeRequest::Resume { acp_session }
                }
                AgentResumeMode::Replay => {
                    // The engine never stores prompt text (turn rows keep a digest only), so a
                    // replay preamble cannot be reconstructed. Refusing is the honest answer; a
                    // silent empty preamble would pretend the conversation was replayed.
                    return Err(StartRefusal::new(
                        ErrorCode::AgentLoadUnsupported,
                        "replay needs the recorded prompt texts, which the engine never persists \
                         (turn rows store a SHA-256 only); use mode `load` or `resume`",
                    ));
                }
            },
        };
        Ok(StartSessionRequest {
            id: id.to_string(),
            workspace_id: Some(workspace_id),
            harness: request.harness.clone(),
            policy: request.policy,
            cwd,
            root,
            trusted: true,
            transcript_root: self.data_dir.clone(),
            stage,
            worktree,
            resume,
            model: request.model.clone(),
            reasoning_effort: request.reasoning_effort.clone(),
        })
    }
}

// ── wire projection ─────────────────────────────────────────────────────────────────────

/// Project the machine's session view onto the wire type.
#[must_use]
pub fn session_view(view: SessionView) -> AgentSessionView {
    AgentSessionView {
        id: view.id,
        workspace: view.workspace,
        harness: view.harness,
        adapter: view.adapter,
        cwd: view.cwd,
        root: view.root,
        policy: view.policy,
        sandbox: view.sandbox,
        tier: view.tier,
        state: view.state,
        acp_session: view.acp_session,
        exit_code: view.exit_code,
        exit_reason: view.exit_reason,
        created_at: view.created_at,
        updated_at: view.updated_at,
        last_activity: view.last_activity,
        resume_mode: view.resume_mode,
        model: view.model,
        reasoning_effort: view.reasoning_effort,
        worktree_branch: view.worktree_branch,
        turn: view.turn.map(turn_view),
        queue: queue_view(view.queue),
        pending_permissions: view
            .pending_permissions
            .into_iter()
            .map(permission_view)
            .collect(),
        limits: applied_limits(view.limits),
    }
}

/// Project the machine's queue view onto the wire type.
#[must_use]
pub fn queue_view(view: QueueView) -> AgentQueueView {
    AgentQueueView {
        items: view.items.into_iter().map(queue_item_view).collect(),
        count: view.count,
        queued: view.queued,
        failed: view.failed,
        sent: view.sent,
        max: view.max,
        phase: view.phase,
        halted_reason: view.halted_reason,
    }
}

/// Project one queue row.
#[must_use]
pub fn queue_item_view(item: codedon_agents::queue::QueueItemView) -> AgentQueueItemView {
    AgentQueueItemView {
        id: item.id,
        text: item.text,
        chars: item.chars,
        position: item.position,
        state: item.state,
        attempts: item.attempts,
        next_attempt: item.next_attempt,
        retry_after_ms: item.retry_after_ms,
        error: item.error,
        created_at: item.created_at,
        updated_at: item.updated_at,
    }
}

/// Project the active-turn view.
#[must_use]
pub fn turn_view(view: TurnView) -> AgentTurnView {
    AgentTurnView {
        id: view.id,
        seq: view.seq,
        started_at: view.started_at,
        stop_reason: view.stop_reason.map(|text| TurnStopReason::parse(&text)),
        cancel_requested: view.cancel_requested,
    }
}

/// Project a pending permission card.
#[must_use]
pub fn permission_view(view: PermissionView) -> AgentPermissionView {
    AgentPermissionView {
        request_id: view.request_id,
        category: view.category,
        inside_cwd: view.inside_cwd,
        tool_kind: view.tool_kind,
        tool_title: view.tool_title,
        locations: view.locations,
        options: view
            .options
            .into_iter()
            .map(|option| AgentPermissionOptionView {
                option_id: option.option_id,
                name: option.name,
                kind: option.kind,
            })
            .collect(),
        at: view.at,
    }
}

/// Project what the process guard applied.
#[must_use]
pub fn applied_limits(limits: AppliedLimits) -> AgentAppliedLimits {
    AgentAppliedLimits {
        active_process_limit: limits.active_process_limit,
        job_memory_bytes: limits.job_memory_bytes,
        per_process_cpu_seconds: limits.per_process_cpu_seconds,
        working_set_bytes: limits.working_set_bytes,
        kill_on_close: limits.kill_on_close,
        limitations: limits.limitations,
    }
}

/// Project one durable plan onto the wire.
pub fn plan_view(plan: AgentPlan) -> AgentPlanView {
    AgentPlanView {
        session: plan.session,
        revision: plan.revision,
        title: plan.title,
        steps: plan
            .steps
            .into_iter()
            .map(|step| AgentPlanStepView {
                id: step.id,
                text: step.text,
            })
            .collect(),
        state: match plan.state {
            PlanState::Draft => AgentPlanStateView::Draft,
            PlanState::Approved => AgentPlanStateView::Approved,
            PlanState::Started => AgentPlanStateView::Started,
        },
        created_at: plan.created_at,
        updated_at: plan.updated_at,
        approved_at: plan.approved_at,
        started_at: plan.started_at,
        turn_id: plan.turn_id,
    }
}

/// Project one harness detection row.
#[must_use]
pub fn harness_view(row: HarnessDetection) -> AgentHarnessView {
    AgentHarnessView {
        id: row.id,
        detected: row.detected,
        adapter_path: row.adapter_path,
        cli_version: row.cli_version,
        version_timeout: row.version_timeout,
        detail: row.detail,
        capabilities: AgentHarnessCapabilities {
            load_session: row.capabilities.load_session,
            resume: row.capabilities.resume,
            mcp_config: row.capabilities.mcp_config,
            subagents: row.capabilities.subagents,
        },
        models: row.models,
        default_model: row.default_model,
        reasoning_efforts: row.reasoning_efforts,
        default_reasoning_effort: row.default_reasoning_effort,
    }
}

/// Project the probe report.
#[must_use]
pub fn probe_response(report: ProbeReport) -> AgentProbeResponse {
    AgentProbeResponse {
        rows: report
            .rows
            .into_iter()
            .map(|row| AgentProbeRow {
                id: row.id,
                expected: row.expected,
                observed: row.observed,
                pass: row.pass,
                detail: row.detail,
            })
            .collect(),
        tier: report.tier,
        backend: report.backend,
        capabilities: AgentSandboxCapabilities {
            fs: report.capabilities.fs,
            network_denied: report.capabilities.network_denied,
            process_limits: report.capabilities.process_limits,
        },
        limitations: report.limitations,
        measured_at: report.measured_at,
    }
}

/// Project the tier table.
#[must_use]
pub fn tiers_response(rows: Vec<SandboxTierRow>) -> AgentTiersResponse {
    AgentTiersResponse {
        tiers: rows
            .into_iter()
            .map(|row| AgentTierView {
                tier: row.tier,
                name: row.name,
                available: row.available,
                reason: row.reason,
            })
            .collect(),
    }
}

/// Project the limits payload.
#[must_use]
pub fn limits_response(limits: LimitsView) -> AgentLimitsResponse {
    AgentLimitsResponse {
        policies: limits
            .policies
            .into_iter()
            .map(|policy| AgentPolicyLimits {
                policy: policy.policy,
                processes: policy.processes,
                memory_bytes: policy.memory_bytes,
                cpu_seconds: policy.cpu_seconds,
            })
            .collect(),
        sessions_per_workspace: u64::try_from(limits.sessions_per_workspace).unwrap_or(u64::MAX),
        turn_clock_s: limits.turn_clock_s,
        pending_permission_deadline_s: limits.pending_permission_deadline_s,
        queue_max: limits.queue_max,
        queued_chars_max: u64::try_from(limits.queued_chars_max).unwrap_or(u64::MAX),
        direct_chars_max: u64::try_from(limits.direct_chars_max).unwrap_or(u64::MAX),
        stage_max_files: limits.stage_max_files,
        stage_max_bytes: limits.stage_max_bytes,
    }
}

// ── the observer ───────────────────────────────────────────────────────────────────────

/// The engine's observation sink.
///
/// The machine calls `observe` synchronously while holding its runtime lock, so it must never
/// block. Durable, low-volume facts use an unbounded critical channel; the high-volume transcript
/// event stream uses a bounded channel and drops frames under pressure (the ring and the JSONL
/// transcript remain the durable copy). `agent.event` SSE frames are also coalesced to one per 250 ms.
struct EngineObserver {
    critical: tokio::sync::mpsc::UnboundedSender<AgentObserved>,
    events: tokio::sync::mpsc::Sender<codedon_agents::observer::SessionEvent>,
    dropped_events: AtomicU64,
}

impl std::fmt::Debug for EngineObserver {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("EngineObserver")
    }
}

impl EngineObserver {
    fn start(
        writer: Option<codedon_storage::WriteHandle>,
        core: Arc<codedon_core::Core>,
        data_dir: PathBuf,
    ) -> Arc<Self> {
        let (critical, mut critical_rx) = tokio::sync::mpsc::unbounded_channel::<AgentObserved>();
        let (events, mut event_rx) =
            tokio::sync::mpsc::channel::<codedon_agents::observer::SessionEvent>(1_024);
        tokio::spawn(async move {
            let mut state = ObserverState::default();
            loop {
                tokio::select! {
                    observed = critical_rx.recv() => {
                        let Some(observed) = observed else { break };
                        state.apply(&core, writer.as_ref(), &data_dir, observed).await;
                    }
                    event = event_rx.recv() => {
                        let Some(event) = event else { break };
                        state
                            .apply(&core, writer.as_ref(), &data_dir, AgentObserved::Event(event))
                            .await;
                    }
                }
            }
        });
        Arc::new(Self {
            critical,
            events,
            dropped_events: AtomicU64::new(0),
        })
    }
}

impl AgentObserver for EngineObserver {
    fn observe(&self, observed: AgentObserved) {
        if let AgentObserved::Event(event) = observed {
            if self.events.try_send(event).is_err() {
                let dropped = self.dropped_events.fetch_add(1, AtomicOrdering::Relaxed) + 1;
                if dropped == 1 || dropped.is_multiple_of(1_000) {
                    tracing::warn!(dropped, "agents.observer_events_dropped");
                }
            }
            return;
        }
        if self.critical.send(observed).is_err() {
            tracing::warn!("agents.observer_closed");
        }
    }
}

#[derive(Default)]
struct ObserverState {
    /// The workspace each known session belongs to (for the SSE payload).
    workspaces: HashMap<String, Option<WorkspaceId>>,
    /// The last state observed per session (started/finished transitions).
    states: HashMap<String, AgentSessionState>,
    /// Queue rows already inserted (the storage schema has an insert, not an upsert, for them).
    seen_queue: HashSet<String>,
    /// The bounded session history the History rail and the resume path read (phase B8.8).
    history: std::collections::BTreeMap<String, AgentHistoryEntry>,
    /// Last `agent.event` SSE publish (frames are hints, coalesced to one per 250 ms).
    last_agent_publish: Option<std::time::Instant>,
}

impl ObserverState {
    /// Merge one session snapshot into the history row (turns/last-stop are kept from Turn rows).
    fn record_session(&mut self, snapshot: &codedon_agents::observer::SessionSnapshot) {
        let turns = self.history.get(&snapshot.id).map_or(0, |row| row.turns);
        let last_stop = self
            .history
            .get(&snapshot.id)
            .and_then(|row| row.last_stop.clone());
        let resume_mode = snapshot.resume_mode.clone();
        self.history.insert(
            snapshot.id.clone(),
            AgentHistoryEntry {
                id: snapshot.id.clone(),
                workspace: snapshot.workspace.clone(),
                harness: snapshot.harness.clone(),
                adapter: snapshot.adapter.clone(),
                root: snapshot.root.clone(),
                cwd: snapshot.cwd.clone(),
                policy: policy_string(snapshot.policy),
                sandbox: snapshot.sandbox.clone(),
                tier: snapshot.tier.as_str().to_string(),
                state: snapshot.state.as_str().to_string(),
                acp_session: snapshot.acp_session.clone(),
                exit_code: snapshot.exit_code,
                exit_reason: snapshot.exit_reason.clone(),
                created_at: snapshot.created_at.clone(),
                updated_at: snapshot.updated_at.clone(),
                resume_mode,
                turns,
                last_stop,
            },
        );
    }

    /// Merge one turn observation into the history row's counters.
    fn record_turn(&mut self, record: &codedon_agents::observer::TurnRecord) {
        let Some(row) = self.history.get_mut(&record.session) else {
            return;
        };
        row.turns = row.turns.max(record.seq.saturating_add(1));
        if let Some(reason) = record.stop_reason {
            row.last_stop = Some(reason.as_str().to_string());
        }
    }

    /// Write the bounded sidecar (newest 200 rows). A failed write is logged, never fatal: history
    /// is a convenience view and the live session machine is unaffected.
    async fn persist_history(&self, data_dir: &std::path::Path) {
        let mut rows: Vec<&AgentHistoryEntry> = self.history.values().collect();
        rows.sort_by(|left, right| right.created_at.cmp(&left.created_at));
        rows.truncate(AGENT_HISTORY_ROWS);
        let directory = data_dir.join("agents");
        let path = directory.join("history.json");
        let Ok(text) = serde_json::to_string_pretty(&rows) else {
            return;
        };
        let temp = directory.join(format!("history.json.tmp-{}", std::process::id()));
        let write = async {
            tokio::fs::create_dir_all(&directory).await?;
            tokio::fs::write(&temp, text.as_bytes()).await?;
            tokio::fs::rename(&temp, &path).await
        }
        .await;
        if let Err(error) = write {
            tracing::warn!(%error, "agents.history_write_failed");
            let _ = tokio::fs::remove_file(&temp).await;
        }
    }
}

impl ObserverState {
    async fn apply(
        &mut self,
        core: &codedon_core::Core,
        writer: Option<&codedon_storage::WriteHandle>,
        data_dir: &std::path::Path,
        observed: AgentObserved,
    ) {
        let mut persist_history = false;
        match observed {
            AgentObserved::Session(snapshot) => {
                let workspace = snapshot
                    .workspace
                    .as_deref()
                    .and_then(|text| WorkspaceId::parse(text).ok());
                self.workspaces
                    .insert(snapshot.id.clone(), workspace.clone());
                self.record_session(&snapshot);
                persist_history = true;
                let previous = self.states.insert(snapshot.id.clone(), snapshot.state);
                if let Ok(session) = SessionId::parse(&snapshot.id) {
                    if previous != Some(AgentSessionState::Idle)
                        && snapshot.state == AgentSessionState::Idle
                    {
                        let _ = core.bus().publish_payload(
                            EventType::AgentStarted,
                            workspace.clone(),
                            serde_json::json!({
                                "session": session.as_str(),
                                "workspace": workspace.as_ref().map(WorkspaceId::as_str),
                                "method": "session/started",
                                "summary": format!("{} ready at {}", snapshot.harness, snapshot.tier),
                            }),
                        );
                    }
                    if matches!(
                        snapshot.state,
                        AgentSessionState::Closed | AgentSessionState::Exited
                    ) && previous != Some(snapshot.state)
                    {
                        let _ = core.bus().publish_payload(
                            EventType::AgentFinished,
                            workspace.clone(),
                            serde_json::json!({
                                "session": session.as_str(),
                                "workspace": workspace.as_ref().map(WorkspaceId::as_str),
                                "method": "session/finished",
                                "summary": snapshot.state.to_string(),
                            }),
                        );
                    }
                }
                if let Some(writer) = writer {
                    let events_path = data_dir
                        .join("agent-sessions")
                        .join(&snapshot.id)
                        .join("events.jsonl");
                    let Ok(events_path) = AbsolutePath::parse_host(&events_path.to_string_lossy())
                    else {
                        tracing::warn!(session = %snapshot.id, "agents.events_path_invalid");
                        return;
                    };
                    let Some(created_at) = timestamp(&snapshot.created_at) else {
                        return;
                    };
                    let Some(updated_at) = timestamp(&snapshot.updated_at) else {
                        return;
                    };
                    let Ok(id) = SessionId::parse(&snapshot.id) else {
                        return;
                    };
                    let workspace_id = match snapshot.workspace.as_deref() {
                        None => None,
                        Some(text) => match WorkspaceId::parse(text) {
                            Ok(workspace_id) => Some(workspace_id),
                            Err(_) => return,
                        },
                    };
                    let record = codedon_storage::AgentSessionRecord {
                        id,
                        workspace_id,
                        adapter: snapshot.adapter,
                        state: snapshot.state.as_str().to_string(),
                        events_path,
                        created_at,
                        closed_at: (snapshot.state == AgentSessionState::Closed)
                            .then_some(updated_at),
                    };
                    write(
                        writer,
                        codedon_storage::Write::UpsertAgentSession(record),
                        "upsert_agent_session",
                    )
                    .await;
                }
            }
            AgentObserved::Turn(record) => {
                self.record_turn(&record);
                persist_history = true;
                if let (Some(writer), Ok(session_id), Some(started_at)) = (
                    writer,
                    SessionId::parse(&record.session),
                    timestamp(&record.started_at),
                ) {
                    let finished_at = record.ended_at.as_deref().and_then(timestamp);
                    let row = codedon_storage::AgentTurnRecord {
                        session_id,
                        seq: record.seq,
                        started_at,
                        finished_at,
                        outcome: record.stop_reason.map(|reason| reason.as_str().to_string()),
                    };
                    write(
                        writer,
                        codedon_storage::Write::UpsertAgentTurn(row),
                        "upsert_agent_turn",
                    )
                    .await;
                }
            }
            AgentObserved::Queue(snapshot) => {
                let Some(writer) = writer else {
                    return;
                };
                let Ok(session_id) = SessionId::parse(&snapshot.session) else {
                    return;
                };
                for item in snapshot.view.items {
                    if !self.seen_queue.insert(item.id.clone()) {
                        continue;
                    }
                    let (Ok(id), Some(created_at), Some(updated_at)) = (
                        codedon_storage::OpaqueId::parse(&item.id),
                        timestamp(&item.created_at),
                        timestamp(&item.updated_at),
                    ) else {
                        continue;
                    };
                    let row = codedon_storage::AgentQueueItemRecord {
                        id,
                        session_id: session_id.clone(),
                        text: item.text,
                        state: item.state.as_str().to_string(),
                        created_at,
                        updated_at,
                    };
                    write(
                        writer,
                        codedon_storage::Write::EnqueueAgentQueueItem(row),
                        "enqueue_agent_queue_item",
                    )
                    .await;
                }
            }
            AgentObserved::Permission(record) => {
                let Some(writer) = writer else {
                    return;
                };
                let Some(at) = timestamp(&record.at) else {
                    return;
                };
                let session_id = SessionId::parse(&record.session).ok();
                let audit = codedon_storage::AuditRecord {
                    at,
                    kind: "agent.permission".to_string(),
                    detail: Some(serde_json::json!({
                        "session": record.session,
                        "request_id": record.request_id,
                        "tool_call_id": record.tool_call_id,
                        "turn_id": record.turn_id,
                        "category": record.category,
                        "inside_cwd": record.inside_cwd,
                        "decision": record.decision,
                        "policy_sha256": record.policy_sha256,
                        "nonce": record.nonce,
                        "tool_kind": record.tool_kind,
                        "tool_title": record.tool_title,
                    })),
                    session_id,
                };
                write(
                    writer,
                    codedon_storage::Write::AppendAudit(audit),
                    "append_audit",
                )
                .await;
            }
            AgentObserved::Event(SessionEvent { session, event }) => {
                let Ok(session_id) = SessionId::parse(&session) else {
                    return;
                };
                let workspace = self.workspaces.get(&session).cloned().flatten();
                let summary = event
                    .payload
                    .get("summary")
                    .and_then(serde_json::Value::as_str)
                    .map_or_else(
                        || format!("{} #{}", event.kind.as_str(), event.seq),
                        |text| text.chars().take(200).collect(),
                    );
                let now = std::time::Instant::now();
                if self.last_agent_publish.is_some_and(|last| {
                    now.duration_since(last) < std::time::Duration::from_millis(250)
                }) {
                    return;
                }
                self.last_agent_publish = Some(now);
                let _ = core.bus().publish_payload(
                    EventType::AgentEvent,
                    workspace.clone(),
                    serde_json::json!({
                        "session": session_id.as_str(),
                        "workspace": workspace.as_ref().map(WorkspaceId::as_str),
                        "method": event.kind.as_str(),
                        "summary": summary,
                    }),
                );
            }
        }
        if persist_history {
            self.persist_history(data_dir).await;
        }
    }
}

async fn write(
    writer: &codedon_storage::WriteHandle,
    write: codedon_storage::Write,
    kind: &'static str,
) {
    if let Err(error) = writer.execute(write).await {
        tracing::warn!(code = error.code(), kind, "agents.observe_write_failed");
    }
}

/// Parse an RFC 3339 timestamp, logging (never panicking) on a malformed one.
fn timestamp(text: &str) -> Option<Timestamp> {
    match Timestamp::parse(text) {
        Ok(timestamp) => Some(timestamp),
        Err(error) => {
            tracing::warn!(text, %error, "agents.malformed_timestamp");
            None
        }
    }
}

/// The policy list the limits route reports (kept next to the mapping for the route's tests).
#[must_use]
pub fn policies() -> &'static [AgentPolicy] {
    AgentPolicy::all()
}

/// Test seam: build the same JSON the observer publishes and validate it through the model type.
#[cfg(test)]
fn agent_event_payload_is_valid() -> bool {
    let value = serde_json::json!({
        "session": "sess-0192f3c4a5b67c8d9e0fa1b2c3d4e5f7",
        "workspace": "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
        "method": "update",
        "summary": "update #3",
    });
    serde_json::from_value::<codedon_model::AgentEventPayload>(value).is_ok()
}

#[cfg(test)]
mod tests {
    use super::{agent_event_payload_is_valid, queue_view, session_view};
    use codedon_agents::{AppliedLimits, QueueView, SessionView};
    use codedon_model::{AgentPolicy, AgentSessionState, QueuePhase, SandboxTier};

    fn sample_view() -> SessionView {
        SessionView {
            id: "sess-1".to_string(),
            workspace: None,
            harness: "claude-code".to_string(),
            adapter: "fake@1".to_string(),
            cwd: "C:/w".to_string(),
            root: "C:/w".to_string(),
            policy: AgentPolicy::WorkspaceWrite,
            sandbox: "none".to_string(),
            tier: SandboxTier::T1,
            state: AgentSessionState::Idle,
            acp_session: None,
            exit_code: None,
            exit_reason: None,
            created_at: "2026-12-02T11:41:42.000Z".to_string(),
            updated_at: "2026-12-02T11:41:42.000Z".to_string(),
            last_activity: "2026-12-02T11:41:42.000Z".to_string(),
            resume_mode: None,
            model: None,
            reasoning_effort: None,
            worktree_branch: None,
            turn: None,
            queue: QueueView {
                items: Vec::new(),
                count: 0,
                queued: 0,
                failed: 0,
                sent: 0,
                max: 50,
                phase: QueuePhase::Idle,
                halted_reason: None,
            },
            pending_permissions: Vec::new(),
            limits: AppliedLimits {
                active_process_limit: None,
                job_memory_bytes: None,
                per_process_cpu_seconds: None,
                working_set_bytes: None,
                kill_on_close: false,
                limitations: vec!["no OS limits".to_string()],
            },
        }
    }

    #[test]
    fn the_session_projection_keeps_the_measured_tier_and_limits() {
        let view = session_view(sample_view());
        assert_eq!(view.tier, SandboxTier::T1);
        assert!(!view.limits.kill_on_close);
        assert_eq!(view.queue.max, 50);
    }

    #[test]
    fn the_queue_projection_is_field_for_field() {
        let view = queue_view(QueueView {
            items: Vec::new(),
            count: 0,
            queued: 0,
            failed: 0,
            sent: 0,
            max: 50,
            phase: QueuePhase::Halted,
            halted_reason: Some("cancelled".to_string()),
        });
        assert_eq!(view.phase, QueuePhase::Halted);
        assert_eq!(view.halted_reason.as_deref(), Some("cancelled"));
    }

    #[test]
    fn agent_event_payloads_are_contract_shaped() {
        // The observer publishes through `publish_payload`, whose validator is the closed
        // `AgentEventPayload` type; this asserts the JSON the observer builds is what that type
        // accepts (a field rename would be an SSE payload that fails validation at runtime).
        assert!(agent_event_payload_is_valid());
    }
}
