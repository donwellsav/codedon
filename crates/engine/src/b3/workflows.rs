//! The engine's workflow composition root (phase B3): `/v1/workflows` over
//! `codedon-jobs::workflow`.
//!
//! The crate owns the `workflow/2` schema, the DAG validation, the run machine, the gate binding
//! and the receipt. This module is the **driver** the crate deliberately does not have: it walks
//! [`NextAction`]s, executes each step through the job runner (or the check runner for a `check`
//! step, the closed route registry for a `route` step and a real file write for `notify`), persists
//! every run/step/gate transition Tier-0 before publishing it, and writes
//! `workflow-receipt/1` into the run directory when the run settles.
//!
//! ## What is durable and what is not
//!
//! * run/step/gate rows are Tier-0 storage writes ([`codedon_storage::Write::UpsertWorkflowRun`],
//!   [`codedon_storage::Write::UpsertWorkflowStep`],
//!   [`codedon_storage::Write::UpsertWorkflowGate`]);
//! * the gate pause is durable engine state: a decision route resumes the in-memory machine, and
//!   the decision row (not a prose flag) is what the receipt and the UI show;
//! * a **run interrupted by a crash is not resumable blindly**: startup reconciliation marks it
//!   `interrupted` so the resume route can either continue (when every unfinished step is
//!   `resume:"safe"`) or refuse with the unsafe step list. The machine is never rebuilt from a
//!   half-written in-memory state.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use codedon_api::{
    ReceiptCheckRequest, ReceiptClaimRequest, ReceiptCollectRequest, ReceiptCreateRequest,
    ReceiptExportRequest, ReceiptSignRequest, WorkflowDefinitionErrorView, WorkflowDefinitionView,
    WorkflowDefinitionsResponse, WorkflowGateDecisionRequest, WorkflowGateView, WorkflowInputView,
    WorkflowOutputView, WorkflowResumeRequest, WorkflowRunRequest, WorkflowRunResponse,
    WorkflowRunView, WorkflowRunsQuery, WorkflowRunsResponse, WorkflowStepRunView,
    WorkflowStepView, WorkflowUnsafeStepView,
};
use codedon_jobs::check::{self, CheckKind};
use codedon_jobs::workflow::{
    self, GateStatus, NextAction, RunStatus, StepKind, StepOutcome, StepRun, StepStatus,
    ValidatedWorkflow, WorkflowMachine, WorkflowRun, WorkflowStep, build_receipt, load_definition,
    render_string, render_template, safe_run_relative, step_timeout,
};
use codedon_model::{EventType, JobId, JobPhase, ReceiptId, Timestamp, WorkspaceId};
use codedon_storage::{ReadOnly, Write, WriteHandle};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex as AsyncMutex;
use tracing::warn;

use crate::b3::checks::CheckService;
use crate::b3::jobs::JobService;
use crate::b3::now;
use crate::receipts::ReceiptStore;

/// The definitions directory under the data directory (files are the only source; no route
/// accepts an operator-supplied definition).
pub const DEFINITIONS_DIR: &str = "definitions";
/// The run directory's parent under the data directory.
pub const RUNS_DIR: &str = "workflows";
/// The receipt file name inside a run directory.
pub const RECEIPT_FILE: &str = "receipt.json";
/// The workflow run's owned B2-receipt context (written before the seal, finalised after it).
pub const RECEIPT_CONTEXT_FILE: &str = "receipt-context.json";
/// The signed DSSE envelope of the run's sealed receipt.
pub const RECEIPT_DSSE_FILE: &str = "receipt.dsse.json";
/// The schema string of [`ReceiptContext`].
pub const RECEIPT_CONTEXT_SCHEMA: &str = "workflow-receipt-context/1";
/// The largest notify document a step may write (one MiB, far below the response caps).
pub const NOTIFY_MAX_BYTES: usize = 1024 * 1024;
/// The largest `route` step result stored on a run (64 KiB; the problem list is capped below it).
pub const ROUTE_RESULT_MAX_BYTES: usize = 64 * 1024;
/// The most library-verify problems a route step result carries (the count is always exact).
#[cfg(feature = "library")]
pub const LIBRARY_VERIFY_MAX_PROBLEMS: usize = 20;
/// The longest one library-verify problem sentence a route step result carries.
#[cfg(feature = "library")]
pub const LIBRARY_PROBLEM_MAX_CHARS: usize = 320;

/// A workflow request refusal: a closed code plus the structured details the contract names.
#[derive(Debug, Clone)]
pub struct WorkflowRefusal {
    /// The wire code.
    pub code: codedon_api::ErrorCode,
    /// The sentence.
    pub message: String,
    /// Structured details (`errors`, `unsafe_steps`, `step`, …).
    pub details: serde_json::Map<String, serde_json::Value>,
}

impl WorkflowRefusal {
    fn new(code: codedon_api::ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            details: serde_json::Map::new(),
        }
    }

    fn with_details(mut self, key: &str, value: serde_json::Value) -> Self {
        self.details.insert(key.to_string(), value);
        self
    }
}

impl From<codedon_api::ErrorCode> for WorkflowRefusal {
    fn from(code: codedon_api::ErrorCode) -> Self {
        Self::new(code, code.as_str().to_string())
    }
}

/// One run the engine is driving (or paused at a gate).
struct ActiveRun {
    machine: WorkflowMachine,
    workflow: ValidatedWorkflow,
    workspace: WorkspaceId,
    root: PathBuf,
    run_dir: PathBuf,
    job: Option<codedon_jobs::runner::NativeJob>,
    commands: Vec<Vec<String>>,
}

/// The cooperative-cancel handle of one executing run.
///
/// The run is not held in [`WorkflowService::active`] while a step executes (the driver owns it),
/// so a cancel request marks this flag and cancels the step's child job; the driver settles the run
/// `cancelled` before it records the step. Every route step also checks the flag between its phases.
#[derive(Clone)]
struct RunCancel {
    /// Set by [`WorkflowService::cancel`]; the driver never records a step after it is set.
    cancelled: Arc<AtomicBool>,
    /// The child job of the step currently executing, so cancel can end the wait.
    job: Arc<AsyncMutex<Option<JobId>>>,
}

impl RunCancel {
    fn new() -> Self {
        Self {
            cancelled: Arc::new(AtomicBool::new(false)),
            job: Arc::new(AsyncMutex::new(None)),
        }
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
}

/// The signing fact of a sealed workflow receipt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReceiptSigningFact {
    /// The receipt's signature block is signed.
    signed: bool,
    /// The key id the store holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    key_id: Option<String>,
    /// The engine proved its own signature (never the verdict).
    signature_valid: bool,
    /// The key is trusted in the local TOFU store.
    trusted: bool,
}

/// The signed DSSE envelope fact of a sealed workflow receipt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReceiptDsseFact {
    /// The envelope carries at least one signature.
    signed: bool,
    /// SHA-256 of the exact envelope bytes on disk.
    digest: String,
    /// The run-relative/absolute path of the written envelope.
    path: String,
    /// The DSSE payload type.
    payload_type: String,
}

/// The B2-receipt context one workflow run owns (persisted in its run directory).
///
/// Written `sealing` **before** the receipt is created (so a crash/resume reuses the same receipt
/// id) and `sealed` after the signature and DSSE export, so a replayed `receipt.seal` step returns
/// the same facts without sealing twice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReceiptContext {
    /// Always [`RECEIPT_CONTEXT_SCHEMA`].
    schema: String,
    /// The owning run.
    run: String,
    /// The step that first sealed it.
    step: String,
    /// The receipt id (minted before the first store write).
    receipt_id: String,
    /// `sealing` | `sealed`.
    state: String,
    /// The receipt file path in the store.
    receipt_path: String,
    /// When the seal was recorded (`sealed`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sealed_at: Option<String>,
    /// SHA-256 of the stored receipt bytes after sealing/signing (`sealed`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sealed_digest: Option<String>,
    /// The derived verdict state (`sealed`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    verdict: Option<String>,
    /// The evidence records the seal covered (`sealed`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    evidence: Option<usize>,
    /// The bounded workflow step-evidence citations the seal recorded (`sealed`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    citations: Option<Vec<serde_json::Value>>,
    /// True when the store auto-detected the draft's check plan (the seal ran no planned checks, so
    /// an import-only collect drops that never-run plan and cites the run's own steps instead).
    #[serde(default)]
    auto_plan: bool,
    /// The signing fact (`sealed`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    signing: Option<ReceiptSigningFact>,
    /// The DSSE envelope fact (`sealed`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    dsse: Option<ReceiptDsseFact>,
}

/// The engine-side workflow service.
pub struct WorkflowService {
    core: Arc<codedon_core::Core>,
    data_dir: PathBuf,
    writer: Option<WriteHandle>,
    jobs: Arc<JobService>,
    checks: Arc<CheckService>,
    /// The phase-B2 receipt store the `receipt.seal` route step seals through.
    receipts: Arc<ReceiptStore>,
    /// The phase-B1 library runtime the `library.verify` route step verifies through.
    #[cfg(feature = "library")]
    library: Option<Arc<crate::library::LibraryRuntime>>,
    active: AsyncMutex<BTreeMap<String, ActiveRun>>,
    /// The executing runs' cooperative-cancel handles (not the gate-paused ones).
    running: AsyncMutex<BTreeMap<String, RunCancel>>,
}

impl std::fmt::Debug for WorkflowService {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("WorkflowService")
            .field("data_dir", &self.data_dir)
            .finish_non_exhaustive()
    }
}

impl WorkflowService {
    /// Build the service.
    #[must_use]
    pub fn new(
        core: Arc<codedon_core::Core>,
        writer: Option<WriteHandle>,
        jobs: Arc<JobService>,
        checks: Arc<CheckService>,
        receipts: Arc<ReceiptStore>,
        #[cfg(feature = "library")] library: Option<Arc<crate::library::LibraryRuntime>>,
    ) -> Arc<Self> {
        Arc::new(Self {
            data_dir: PathBuf::from(core.data_dir().as_str()),
            core,
            writer,
            jobs,
            checks,
            receipts,
            #[cfg(feature = "library")]
            library,
            active: AsyncMutex::new(BTreeMap::new()),
            running: AsyncMutex::new(BTreeMap::new()),
        })
    }

    /// The definitions directory.
    #[must_use]
    pub fn definitions_dir(&self) -> PathBuf {
        self.data_dir.join(RUNS_DIR).join(DEFINITIONS_DIR)
    }

    /// The run directory.
    #[must_use]
    pub fn run_dir(&self, run_id: &str) -> PathBuf {
        self.data_dir.join(RUNS_DIR).join(run_id)
    }

    /// `GET /v1/workflows`.
    pub fn definitions(&self) -> WorkflowDefinitionsResponse {
        let directory = self.definitions_dir();
        let mut definitions = Vec::new();
        let Ok(entries) = std::fs::read_dir(&directory) else {
            return WorkflowDefinitionsResponse { definitions };
        };
        let mut files: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "json")
            })
            .collect();
        files.sort();
        for file in files {
            let stem = file
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or("workflow")
                .to_string();
            let text = match std::fs::read_to_string(&file) {
                Ok(text) => text,
                Err(error) => {
                    definitions.push(invalid_view(
                        &stem,
                        vec![WorkflowDefinitionErrorView {
                            code: "unreadable".to_string(),
                            step: None,
                            message: format!("cannot read the definition file: {error}"),
                        }],
                    ));
                    continue;
                }
            };
            match load_definition(&text) {
                Ok(validated) => definitions.push(valid_view(&validated, "data-dir")),
                Err(errors) => definitions.push(invalid_view(
                    &stem,
                    errors
                        .into_iter()
                        .map(|error| WorkflowDefinitionErrorView {
                            code: error.code,
                            step: error.step,
                            message: error.message,
                        })
                        .collect(),
                )),
            }
        }
        WorkflowDefinitionsResponse { definitions }
    }

    /// `POST /v1/workflows/{id}/run`.
    pub async fn run(
        self: &Arc<Self>,
        workflow_id: &str,
        request: &WorkflowRunRequest,
    ) -> Result<WorkflowRunResponse, WorkflowRefusal> {
        let workspace = self.workspace(&request.root)?;
        if !workspace.trusted {
            return Err(WorkflowRefusal::from(
                codedon_api::ErrorCode::WorkspaceNotTrusted,
            ));
        }
        let validated = self.load(workflow_id)?;
        if validated.definition.confirm.is_some() && !request.confirmed {
            return Err(WorkflowRefusal::new(
                codedon_api::ErrorCode::WorkflowConfirmRequired,
                format!(
                    "workflow `{workflow_id}` asks for confirmation: {}",
                    validated.definition.confirm.clone().unwrap_or_default()
                ),
            ));
        }
        let root = PathBuf::from(workspace.root.path().as_str());
        let run_id = format!("run-{}", uuid::Uuid::now_v7());
        let run_dir = self.run_dir(&run_id);
        std::fs::create_dir_all(&run_dir).map_err(|_| {
            WorkflowRefusal::new(
                codedon_api::ErrorCode::Internal,
                "cannot create the workflow run directory",
            )
        })?;
        let inputs = resolve_inputs(&validated, &request.inputs, &workspace, &root)?;
        // The engine owns the run directory, so the machine is told the run id the engine
        // already used for that directory (a minted id inside the machine would name a second
        // directory and the receipt would land under a run nobody can fetch).
        let machine = WorkflowMachine::start_with_id(
            run_id.clone(),
            validated.clone(),
            inputs,
            run_dir.to_string_lossy().to_string(),
        )
        .map_err(|errors| {
            WorkflowRefusal::new(
                codedon_api::ErrorCode::WorkflowInvalid,
                "the run inputs are invalid",
            )
            .with_details(
                "errors",
                serde_json::Value::Array(
                    errors
                        .into_iter()
                        .map(|error| {
                            serde_json::json!({
                                "code": error.code,
                                "step": error.step,
                                "message": error.message,
                            })
                        })
                        .collect(),
                ),
            )
        })?;
        let native = self
            .jobs
            .runner()
            .submit_native(
                Some(workspace.id.clone()),
                "workflow",
                Some(validated.definition.name.clone()),
                format!("workspace:{}", workspace.id),
            )
            .await;
        let mut run = machine.run().clone();
        run.job_id = Some(native.row().id.as_str().to_string());
        self.persist_run(&run).await;
        self.publish_run(&run, None);
        self.audit(
            "workflow.run",
            serde_json::json!({
                "run": run.id,
                "workflow": run.workflow,
                "workspace": workspace.id.as_str(),
            }),
        )
        .await;
        let active = ActiveRun {
            machine,
            workflow: validated,
            workspace: workspace.id.clone(),
            root,
            run_dir,
            job: Some(native),
            commands: Vec::new(),
        };
        {
            let mut guard = self.active.lock().await;
            guard.insert(run.id.clone(), active);
        }
        {
            let mut running = self.running.lock().await;
            running.insert(run.id.clone(), RunCancel::new());
        }
        let service = Arc::clone(self);
        let run_id = run.id.clone();
        tokio::spawn(async move { service.drive(run_id).await });
        Ok(WorkflowRunResponse {
            run: self.view(&run).await,
        })
    }

    /// `GET /v1/workflows/runs`.
    pub fn runs(&self, query: &WorkflowRunsQuery) -> Result<WorkflowRunsResponse, WorkflowRefusal> {
        let limit = query
            .limit
            .map_or(100, |limit| limit as usize)
            .clamp(1, 100);
        let records = ReadOnly::open(self.core.data_dir())
            .map_err(|_| WorkflowRefusal::from(codedon_api::ErrorCode::Internal))?
            .workflow_runs(query.status.as_deref(), query.workflow.as_deref(), limit)
            .map_err(|_| WorkflowRefusal::from(codedon_api::ErrorCode::Internal))?;
        let mut runs = Vec::new();
        for record in records {
            runs.push(self.view_stored(&record)?);
        }
        Ok(WorkflowRunsResponse { runs })
    }

    /// `GET /v1/workflows/runs/{id}`.
    pub async fn run_view(&self, id: &str) -> Result<WorkflowRunView, WorkflowRefusal> {
        if let Some(run) = self.live_run(id).await {
            return Ok(self.view(&run).await);
        }
        let record = self
            .stored_run(id)?
            .ok_or_else(|| WorkflowRefusal::from(codedon_api::ErrorCode::WorkflowRunNotFound))?;
        self.view_stored(&record)
    }

    /// `POST /v1/workflows/runs/{id}/cancel`.
    ///
    /// A run paused at a gate is cancelled synchronously (the driver is not holding it). A run that
    /// is **executing** a step is cancelled cooperatively: the handle's flag is set and the step's
    /// child job (when there is one) is cancelled, then the route waits (bounded) for the driver to
    /// settle the run `cancelled`. The driver checks the flag before it records any step outcome, so
    /// a cancel can never be followed by a "succeeded" step.
    pub async fn cancel(self: &Arc<Self>, id: &str) -> Result<WorkflowRunView, WorkflowRefusal> {
        if let Some(mut active) = self.active.lock().await.remove(id) {
            active.machine.cancel();
            self.finalise(id, &mut active).await;
            let record = self.stored_run(id)?.ok_or_else(|| {
                WorkflowRefusal::from(codedon_api::ErrorCode::WorkflowRunNotFound)
            })?;
            return self.view_stored(&record);
        }
        let handle = {
            let running = self.running.lock().await;
            running.get(id).cloned()
        };
        if let Some(handle) = handle {
            handle.cancelled.store(true, Ordering::SeqCst);
            let job = { handle.job.lock().await.clone() };
            if let Some(job) = job {
                let _ = self.jobs.cancel(&job).await;
            }
            let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
            loop {
                if let Some(record) = self.stored_run(id)?
                    && parse_run_status(&record.status).is_some_and(RunStatus::is_terminal)
                {
                    return self.view_stored(&record);
                }
                if tokio::time::Instant::now() >= deadline {
                    // The request is recorded; the driver will settle it. Answer with the durable
                    // row rather than claiming a cancellation that has not settled yet.
                    break;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            if let Some(record) = self.stored_run(id)? {
                return self.view_stored(&record);
            }
            return Err(WorkflowRefusal::from(
                codedon_api::ErrorCode::WorkflowRunNotFound,
            ));
        }
        let record = self.stored_run(id)?;
        let Some(record) = record else {
            return Err(WorkflowRefusal::from(
                codedon_api::ErrorCode::WorkflowRunNotFound,
            ));
        };
        if parse_run_status(&record.status).is_some_and(RunStatus::is_terminal) {
            return Err(WorkflowRefusal::new(
                codedon_api::ErrorCode::InvalidRequest,
                "the run has already settled",
            ));
        }
        Err(WorkflowRefusal::new(
            codedon_api::ErrorCode::InvalidRequest,
            "the run is not active in this engine session; restart it",
        ))
    }

    /// `POST /v1/workflows/runs/{id}/gates/{gate}`.
    pub async fn decide_gate(
        self: &Arc<Self>,
        run_id: &str,
        gate_ref: &str,
        request: &WorkflowGateDecisionRequest,
    ) -> Result<WorkflowRunView, WorkflowRefusal> {
        let mut active = {
            let mut guard = self.active.lock().await;
            match guard.remove(run_id) {
                Some(active) => active,
                None => {
                    // The run is not paused in this session: answer with the durable row's state.
                    let gates = self.stored_gates(run_id).map_err(WorkflowRefusal::from)?;
                    if gates
                        .iter()
                        .any(|gate| gate.id == gate_ref || gate.step == gate_ref)
                    {
                        return Err(WorkflowRefusal::new(
                            codedon_api::ErrorCode::WorkflowGateDecided,
                            "the gate was already decided, expired, or its run is not active",
                        ));
                    }
                    return Err(WorkflowRefusal::from(
                        codedon_api::ErrorCode::WorkflowGateNotFound,
                    ));
                }
            }
        };
        let gate_id = active
            .machine
            .gates()
            .values()
            .find(|gate| gate.id == gate_ref || gate.step == gate_ref)
            .map(|gate| gate.id.clone())
            .ok_or_else(|| WorkflowRefusal::from(codedon_api::ErrorCode::WorkflowGateNotFound))?;
        // The TTL is enforced at the decision boundary: an expired gate is not decidable and the
        // run fails with the recorded reason (the row is the durable truth, not the in-memory map).
        let snapshot = active
            .machine
            .gates()
            .values()
            .find(|gate| gate.id == gate_id)
            .cloned();
        if let Some(snapshot) = snapshot
            && parse_timestamp(&snapshot.expires_at)
                .is_some_and(|expires| expires.as_unix_millis() < now().as_unix_millis())
            && snapshot.status == GateStatus::Pending
        {
            let mut expired = snapshot;
            expired.status = GateStatus::Expired;
            expired.decided_at = Some(now().format());
            let workflow_id = active.workflow.definition.id.clone();
            self.persist_gate_row(&expired).await;
            self.publish_gate(&workflow_id, &expired);
            let _ = active.machine.complete_step(
                &expired.step,
                StepOutcome::Failed {
                    note: "gate: the gate's TTL elapsed".to_string(),
                    exit_code: None,
                },
            );
            self.finalise(run_id, &mut active).await;
            let record = self.stored_run(run_id)?.ok_or_else(|| {
                WorkflowRefusal::from(codedon_api::ErrorCode::WorkflowRunNotFound)
            })?;
            return self.view_stored(&record);
        }
        let decided =
            match active
                .machine
                .decide_gate(&gate_id, request.approve, request.note.as_deref())
            {
                Ok(gate) => gate,
                Err(workflow::MachineError::DenyNoteRequired) => {
                    self.active.lock().await.insert(run_id.to_string(), active);
                    return Err(WorkflowRefusal::new(
                        codedon_api::ErrorCode::InvalidRequest,
                        "a deny needs a note",
                    )
                    .with_details("field", serde_json::json!("note")));
                }
                Err(workflow::MachineError::GateBinding { reason }) => {
                    self.active.lock().await.insert(run_id.to_string(), active);
                    return Err(WorkflowRefusal::new(
                        codedon_api::ErrorCode::WorkflowGateNotFound,
                        reason,
                    ));
                }
                Err(error) => {
                    self.active.lock().await.insert(run_id.to_string(), active);
                    return Err(WorkflowRefusal::new(
                        codedon_api::ErrorCode::WorkflowGateDecided,
                        error.to_string(),
                    ));
                }
            };
        self.persist_gate_row(&decided).await;
        self.publish_gate(&active.workflow.definition.id, &decided);
        let run = active.machine.run().clone();
        self.persist_run(&run).await;
        self.publish_run(&run, Some(decided.step.clone()));
        self.audit(
            "workflow.gate.decide",
            serde_json::json!({
                "run": run_id,
                "gate": decided.id,
                "step": decided.step,
                "status": decided.status.as_str(),
                "action_sha256": decided.action_sha256,
            }),
        )
        .await;
        if request.approve {
            self.active.lock().await.insert(run_id.to_string(), active);
            let service = Arc::clone(self);
            let id = run_id.to_string();
            tokio::spawn(async move { service.drive(id).await });
        } else {
            // A denied gate fails the step (and therefore the run) with the recorded note.
            let note = decided.note.clone().unwrap_or_default();
            let _ = active.machine.complete_step(
                &decided.step,
                StepOutcome::Failed {
                    note: format!("gate denied: {note}"),
                    exit_code: None,
                },
            );
            self.finalise(run_id, &mut active).await;
        }
        let record = self
            .stored_run(run_id)?
            .ok_or_else(|| WorkflowRefusal::from(codedon_api::ErrorCode::WorkflowRunNotFound))?;
        self.view_stored(&record)
    }

    /// `POST /v1/workflows/runs/{id}/resume`.
    pub async fn resume(
        self: &Arc<Self>,
        run_id: &str,
        request: &WorkflowResumeRequest,
    ) -> Result<WorkflowRunResponse, WorkflowRefusal> {
        let record = self
            .stored_run(run_id)?
            .ok_or_else(|| WorkflowRefusal::from(codedon_api::ErrorCode::WorkflowRunNotFound))?;
        if !request.restart && self.live_run(run_id).await.is_some() {
            return Err(WorkflowRefusal::new(
                codedon_api::ErrorCode::InvalidRequest,
                "the run is still active",
            ));
        }
        let validated = self.load(&record.workflow_id)?;
        if request.restart {
            let run_request = WorkflowRunRequest {
                root: record
                    .root_label
                    .strip_prefix("workspace:")
                    .unwrap_or_default()
                    .to_string(),
                inputs: record.inputs.as_object().cloned().unwrap_or_default(),
                confirmed: true,
            };
            let run = self.run(&record.workflow_id, &run_request).await?;
            return Ok(run);
        }
        let step_rows = ReadOnly::open(self.core.data_dir())
            .map_err(|_| WorkflowRefusal::from(codedon_api::ErrorCode::Internal))?
            .workflow_steps(run_id)
            .map_err(|_| WorkflowRefusal::from(codedon_api::ErrorCode::Internal))?;
        let stored_run = stored_run_to_crate(&record, step_rows)?;
        let gates = self.stored_gates(run_id)?;
        let machine = WorkflowMachine::resume_from(validated.clone(), stored_run, gates).map_err(
            |error| match error {
                workflow::MachineError::ResumeUnsafe { unsafe_steps } => WorkflowRefusal::new(
                    codedon_api::ErrorCode::WorkflowResumeUnsafe,
                    "resume would replay a side effect",
                )
                .with_details(
                    "unsafe_steps",
                    serde_json::to_value(
                        unsafe_steps
                            .into_iter()
                            .map(|step| WorkflowUnsafeStepView {
                                id: step.id,
                                reason: step.reason,
                            })
                            .collect::<Vec<_>>(),
                    )
                    .unwrap_or(serde_json::Value::Null),
                )
                .with_details("restart", serde_json::json!(true)),
                other => {
                    WorkflowRefusal::new(codedon_api::ErrorCode::WorkflowInvalid, other.to_string())
                }
            },
        )?;
        let workspace = self.workspace_id(&record.root_label)?;
        let root = self.root_of(&workspace)?;
        let run_dir = self.run_dir(run_id);
        std::fs::create_dir_all(&run_dir).map_err(|_| {
            WorkflowRefusal::new(
                codedon_api::ErrorCode::Internal,
                "cannot recreate the run directory",
            )
        })?;
        let native = self
            .jobs
            .runner()
            .submit_native(
                Some(workspace.clone()),
                "workflow",
                Some(validated.definition.name.clone()),
                record.root_label.clone(),
            )
            .await;
        let mut run = machine.run().clone();
        run.status = RunStatus::Running;
        run.finished_at = None;
        run.error = None;
        run.job_id = Some(native.row().id.as_str().to_string());
        run.resumed_from = Some(run_id.to_string());
        run.resume_mode = Some("resume".to_string());
        self.persist_run(&run).await;
        self.publish_run(&run, None);
        self.audit(
            "workflow.resume",
            serde_json::json!({ "run": run.id, "resumed_from": run_id }),
        )
        .await;
        {
            let mut guard = self.active.lock().await;
            guard.insert(
                run_id.to_string(),
                ActiveRun {
                    machine,
                    workflow: validated,
                    workspace,
                    root,
                    run_dir,
                    job: Some(native),
                    commands: Vec::new(),
                },
            );
        }
        {
            let mut running = self.running.lock().await;
            running.insert(run_id.to_string(), RunCancel::new());
        }
        let service = Arc::clone(self);
        let id = run_id.to_string();
        tokio::spawn(async move { service.drive(id).await });
        Ok(WorkflowRunResponse {
            run: self.view(&run).await,
        })
    }

    /// Startup reconciliation: an active run cannot survive the process, so every non-terminal
    /// row becomes `interrupted` and every pending gate `expired` before the engine serves.
    pub async fn reconcile(&self) {
        let runs = match ReadOnly::open(self.core.data_dir())
            .map_err(|_| ())
            .and_then(|reader| reader.workflow_runs(None, None, 100).map_err(|_| ()))
        {
            Ok(runs) => runs,
            Err(()) => return,
        };
        let mut recovered = 0usize;
        for record in runs {
            let Some(status) = parse_run_status(&record.status) else {
                continue;
            };
            if status.is_terminal() {
                continue;
            }
            let step_rows = match ReadOnly::open(self.core.data_dir())
                .map_err(|_| ())
                .and_then(|reader| reader.workflow_steps(&record.id).map_err(|_| ()))
            {
                Ok(rows) => rows,
                Err(()) => continue,
            };
            let mut run = match stored_run_to_crate(&record, step_rows) {
                Ok(run) => run,
                Err(_) => continue,
            };
            run.status = RunStatus::Interrupted;
            run.error = Some(
                "the engine restarted while the run was active; resume only if every unfinished \
                 step is resume:\"safe\""
                    .to_string(),
            );
            run.finished_at = Some(now().format());
            for step in &mut run.steps {
                if !step.status.is_terminal() {
                    step.status = StepStatus::Interrupted;
                }
            }
            // A pending gate **survives** the restart: the gate record is durable, its TTL is
            // enforced at the decision boundary, and resume re-enters the same nonce. Expiring it
            // here would let a resumed run settle around a dead gate (and the docs' re-entry
            // promise would be false).
            self.persist_run(&run).await;
            recovered += 1;
        }
        if recovered > 0 {
            warn!(count = recovered, "workflows.recovered_as_interrupted");
        }
    }

    // ── driver ─────────────────────────────────────────────────────────────────────────────

    /// Drive one active run until it pauses at a gate or settles.
    async fn drive(self: Arc<Self>, run_id: String) {
        let Some(mut active) = ({
            let mut guard = self.active.lock().await;
            guard.remove(&run_id)
        }) else {
            self.end_running(&run_id).await;
            return;
        };
        let cancel = self.cancel_handle(&run_id).await;
        loop {
            // A cancel request is honoured before any next step begins and before every step outcome
            // is recorded, so a cancelled run can never gain a `succeeded` step afterwards.
            if cancel.is_cancelled() {
                active.machine.cancel();
                self.finalise(&run_id, &mut active).await;
                return;
            }
            match active.machine.next() {
                NextAction::Execute { step, definition } => {
                    if active.machine.begin_step(&step).is_err() {
                        let _ = active.machine.finish();
                        self.finalise(&run_id, &mut active).await;
                        return;
                    }
                    let run = active.machine.run().clone();
                    self.persist_run(&run).await;
                    self.publish_run(&run, Some(step.clone()));
                    let outcome = self.execute_step(&mut active, &definition, &cancel).await;
                    if cancel.is_cancelled() {
                        active.machine.cancel();
                        self.finalise(&run_id, &mut active).await;
                        return;
                    }
                    if active.machine.complete_step(&step, outcome).is_err() {
                        let _ = active.machine.finish();
                        self.finalise(&run_id, &mut active).await;
                        return;
                    }
                    let run = active.machine.run().clone();
                    self.persist_run(&run).await;
                    self.publish_run(&run, Some(step));
                }
                NextAction::AwaitGate { step, gate } => {
                    let gate = active.machine.open_gate(gate);
                    let workflow_id = active.workflow.definition.id.clone();
                    self.persist_gate_row(&gate).await;
                    self.publish_gate(&workflow_id, &gate);
                    let run = active.machine.run().clone();
                    self.persist_run(&run).await;
                    self.publish_run(&run, Some(step));
                    self.active.lock().await.insert(run_id.clone(), active);
                    // The run is not executing a step while paused: no cancel handle is needed
                    // (the cancel route finalises a gate-paused run directly).
                    self.end_running(&run_id).await;
                    return;
                }
                NextAction::Done { status } => {
                    // A denied or expired gate must fail the run **even when recovery reset its
                    // step to `pending`**: a run must never settle `succeeded` around a dead gate
                    // (research R-B3-5's falsifier).
                    let dead_gates: Vec<(String, GateStatus, Option<String>)> = active
                        .workflow
                        .definition
                        .steps
                        .iter()
                        .filter(|step| step.kind == StepKind::Gate)
                        .filter_map(|step| {
                            let gate = active.machine.gates().get(&step.id)?;
                            matches!(gate.status, GateStatus::Denied | GateStatus::Expired)
                                .then(|| (step.id.clone(), gate.status, gate.note.clone()))
                        })
                        .collect();
                    for (step_id, gate_status, note) in dead_gates {
                        let settled = active
                            .machine
                            .run()
                            .step(&step_id)
                            .is_some_and(|row| row.status.is_terminal());
                        if settled {
                            continue;
                        }
                        let detail = note.unwrap_or_else(|| {
                            if gate_status == GateStatus::Expired {
                                "the gate's TTL elapsed".to_string()
                            } else {
                                "the gate was denied".to_string()
                            }
                        });
                        let _ = active.machine.complete_step(
                            &step_id,
                            StepOutcome::Failed {
                                note: format!("gate: {detail}"),
                                exit_code: None,
                            },
                        );
                    }
                    if status == RunStatus::Failed && !active.machine.run().status.is_terminal() {
                        active
                            .machine
                            .fail("the run cannot proceed: a gate was denied or expired");
                    }
                    self.finalise(&run_id, &mut active).await;
                    return;
                }
            }
        }
    }

    /// Execute one step and return its outcome.
    async fn execute_step(
        self: &Arc<Self>,
        active: &mut ActiveRun,
        step: &WorkflowStep,
        cancel: &RunCancel,
    ) -> StepOutcome {
        let context = active.machine.context(Some(step.id.as_str()));
        match step.kind {
            StepKind::Command | StepKind::Tool => {
                self.run_command_step(active, step, &context, cancel).await
            }
            StepKind::Check => self.run_check_step(active, step).await,
            StepKind::Route => {
                let outcome = self.run_route_step(active, step, &context, cancel).await;
                self.audit_route_step(active, step, &outcome).await;
                outcome
            }
            StepKind::Notify => self.run_notify_step(active, step, &context).await,
            StepKind::Gate => {
                // `next()` returns `Execute` for an approved gate: the approval IS the step's
                // success, recorded with the durable gate binding in its result.
                let gate = active
                    .machine
                    .gates()
                    .values()
                    .find(|gate| gate.step == step.id);
                StepOutcome::Succeeded {
                    result: serde_json::json!({
                        "gate": gate.map(|gate| gate.id.clone()),
                        "status": gate.map(|gate| gate.status.as_str()),
                        "action_sha256": gate.and_then(|gate| gate.action_sha256.clone()),
                    }),
                    produces: Vec::new(),
                    exit_code: None,
                }
            }
        }
    }

    async fn run_command_step(
        self: &Arc<Self>,
        active: &mut ActiveRun,
        step: &WorkflowStep,
        context: &workflow::TemplateContext,
        cancel: &RunCancel,
    ) -> StepOutcome {
        let Some(block) = step.command.as_ref() else {
            return StepOutcome::Failed {
                note: "the command block is missing".to_string(),
                exit_code: None,
            };
        };
        let mut argv = Vec::with_capacity(block.argv.len());
        for template in &block.argv {
            match render_string(template, context) {
                Ok(value) => argv.push(value),
                Err(error) => {
                    return StepOutcome::Failed {
                        note: format!("argv template failed: {error}"),
                        exit_code: None,
                    };
                }
            }
        }
        if argv.is_empty() || argv.len() > workflow::MAX_STEP_ARGV {
            return StepOutcome::Failed {
                note: "the argv is empty or exceeds 64 entries".to_string(),
                exit_code: None,
            };
        }
        // A `tool` step first runs its bounded detection probe.
        if step.kind == StepKind::Tool && !block.detect.is_empty() {
            let mut detect = Vec::with_capacity(block.detect.len());
            for template in &block.detect {
                match render_string(template, context) {
                    Ok(value) => detect.push(value),
                    Err(error) => {
                        return StepOutcome::Skipped {
                            note: format!("tool detect template failed: {error}"),
                        };
                    }
                }
            }
            let spec = codedon_jobs::runner::JobSpec::task(
                Some(active.workspace.clone()),
                detect,
                active.root.clone(),
                format!("workspace:{}", active.workspace),
            )
            .with_kind("task")
            .with_label(format!("detect: {}", step.id))
            .with_timeout(Duration::from_secs(15));
            match self.jobs.submit(&spec).await {
                Ok(job) => match self.jobs.wait_for(&job.id, Duration::from_secs(30)).await {
                    Some(row) if row.exit_code == Some(0) => {}
                    _ => {
                        return StepOutcome::Skipped {
                            note: format!("tool `{}` is not available", argv[0]),
                        };
                    }
                },
                Err(_) => {
                    return StepOutcome::Skipped {
                        note: "the tool detection job could not be admitted".to_string(),
                    };
                }
            }
        }
        let cwd = match resolve_cwd(block.cwd.as_deref(), context, &active.root, &active.run_dir) {
            Ok(cwd) => cwd,
            Err(error) => {
                return StepOutcome::Failed {
                    note: error,
                    exit_code: None,
                };
            }
        };
        let mut env = BTreeMap::new();
        for (name, template) in &step.env {
            if let Ok(value) = render_string(template, context) {
                env.insert(name.clone(), value);
            }
        }
        let timeout = step_timeout(step);
        let wait = timeout + Duration::from_secs(20);
        let spec = codedon_jobs::runner::JobSpec::task(
            Some(active.workspace.clone()),
            argv.clone(),
            cwd,
            format!("workspace:{}", active.workspace),
        )
        .with_kind("task")
        .with_label(format!(
            "{}: {}",
            step.id,
            step.label.clone().unwrap_or_default()
        ))
        .with_env(env)
        .with_timeout(timeout);
        active
            .commands
            .push(codedon_jobs::redact::redact_argv(&argv).argv);
        let job = match self.jobs.submit(&spec).await {
            Ok(job) => job,
            Err(_) => {
                return StepOutcome::Failed {
                    note: "the step job could not be admitted".to_string(),
                    exit_code: None,
                };
            }
        };
        // Publish the child job on the cancel handle so `POST .../cancel` can end the wait, and wait
        // in bounded slices so a cancel that raced the submit is still observed.
        *cancel.job.lock().await = Some(job.id.clone());
        let waited = self.wait_for_step_job(&job, cancel, wait).await;
        *cancel.job.lock().await = None;
        let Some(row) = waited else {
            let _ = self.jobs.cancel(&job.id).await;
            return StepOutcome::Failed {
                note: "the step exceeded its timeout".to_string(),
                exit_code: None,
            };
        };
        if matches!(row.phase, JobPhase::Succeeded) && row.exit_code == Some(0) {
            let (produces, _) = collect_artifacts(&active.run_dir, &active.root, step, context);
            StepOutcome::Succeeded {
                result: serde_json::json!({
                    "exit_code": row.exit_code,
                    "job": job.id.as_str(),
                    "argv": codedon_jobs::redact::redact_argv(&argv).argv,
                }),
                produces,
                exit_code: row.exit_code,
            }
        } else {
            StepOutcome::Failed {
                note: row
                    .error
                    .clone()
                    .unwrap_or_else(|| format!("the child exited with {:?}", row.exit_code)),
                exit_code: row.exit_code,
            }
        }
    }

    async fn run_check_step(
        self: &Arc<Self>,
        active: &mut ActiveRun,
        step: &WorkflowStep,
    ) -> StepOutcome {
        let Some(block) = step.check.as_ref() else {
            return StepOutcome::Failed {
                note: "the check block is missing".to_string(),
                exit_code: None,
            };
        };
        let kind = match CheckKind::parse(&block.kind) {
            Some(kind) => kind,
            None => {
                return StepOutcome::Failed {
                    note: format!("unknown check kind {:?}", block.kind),
                    exit_code: None,
                };
            }
        };
        let cwd = match check::check_cwd(&active.root) {
            Some(cwd) => cwd,
            None => {
                return StepOutcome::Failed {
                    note: "the workspace has no Cargo project".to_string(),
                    exit_code: None,
                };
            }
        };
        let plan = check::plan(kind, &cwd, block.package.as_deref(), block.deny_warnings);
        let timeout = step_timeout(step);
        match self
            .checks
            .run_inline(active.workspace.clone(), &plan, &active.root, timeout)
            .await
        {
            Ok(result) => {
                let failed = result.status != "pass";
                if failed {
                    StepOutcome::Failed {
                        note: format!(
                            "cargo {}: {} error(s), {} warning(s)",
                            kind.as_str(),
                            result.summary.errors,
                            result.summary.warnings
                        ),
                        exit_code: result.exit_code,
                    }
                } else {
                    StepOutcome::Succeeded {
                        result: serde_json::json!({
                            "check": result.id,
                            "kind": kind.as_str(),
                            "status": result.status,
                            "errors": result.summary.errors,
                            "warnings": result.summary.warnings,
                            // The B2 workflow-evidence source cites the check's own output digest and
                            // redacted argv; the engine records them on the step row so a later
                            // `receipt.seal` can build evidence from the durable row alone.
                            "exit_code": result.exit_code,
                            "duration_ms": result.duration_ms,
                            "output_sha256": result.output_sha256,
                            "truncated": result.truncated,
                            "cwd": result.cwd_root_relative,
                            "argv": result.command_args,
                        }),
                        produces: Vec::new(),
                        exit_code: result.exit_code,
                    }
                }
            }
            Err(error) => StepOutcome::Failed {
                note: format!("the check could not run: {}", error.as_str()),
                exit_code: None,
            },
        }
    }

    async fn run_route_step(
        self: &Arc<Self>,
        active: &mut ActiveRun,
        step: &WorkflowStep,
        context: &workflow::TemplateContext,
        cancel: &RunCancel,
    ) -> StepOutcome {
        let Some(block) = step.route.as_ref() else {
            return StepOutcome::Failed {
                note: "the route block is missing".to_string(),
                exit_code: None,
            };
        };
        match block.id.as_str() {
            "workspace.reindex" => {
                self.core.rescan_all();
                StepOutcome::Succeeded {
                    result: serde_json::json!({ "route": block.id, "reindexed": true }),
                    produces: Vec::new(),
                    exit_code: None,
                }
            }
            "git.status" => {
                let spec = codedon_jobs::runner::JobSpec::task(
                    Some(active.workspace.clone()),
                    vec![
                        "git".to_string(),
                        "status".to_string(),
                        "--porcelain".to_string(),
                    ],
                    active.root.clone(),
                    format!("workspace:{}", active.workspace),
                )
                .with_kind("task")
                .with_label(format!("route: {}", block.id))
                .with_timeout(Duration::from_secs(60));
                match self.jobs.submit(&spec).await {
                    Ok(job) => {
                        *cancel.job.lock().await = Some(job.id.clone());
                        let waited = self
                            .wait_for_step_job(&job, cancel, Duration::from_secs(90))
                            .await;
                        *cancel.job.lock().await = None;
                        match waited {
                            Some(row) if row.exit_code == Some(0) => StepOutcome::Succeeded {
                                result: serde_json::json!({
                                    "route": block.id,
                                    "exit_code": row.exit_code,
                                    "log": job.id.as_str(),
                                }),
                                produces: Vec::new(),
                                exit_code: row.exit_code,
                            },
                            _ => StepOutcome::Failed {
                                note: "git status failed".to_string(),
                                exit_code: None,
                            },
                        }
                    }
                    Err(_) => StepOutcome::Failed {
                        note: "the git status job could not be admitted".to_string(),
                        exit_code: None,
                    },
                }
            }
            "receipt.seal" => {
                self.run_receipt_seal_step(active, step, context, cancel)
                    .await
            }
            "library.verify" => {
                self.run_library_verify_step(active, step, context, cancel)
                    .await
            }
            other => {
                // Every allowlisted id has an executor; reaching this arm means the definition was
                // validated against a newer allowlist than this engine implements. That is a typed
                // refusal, never a "skipped" step that looks like success.
                StepOutcome::Refused {
                    code: "route_executor_missing".to_string(),
                    note: format!("route `{other}` is allowlisted but this engine has no executor"),
                }
            }
        }
    }

    // ── route step: receipt.seal ───────────────────────────────────────────────────────────

    /// Seal the workflow run's owned B2 receipt.
    ///
    /// * The run's receipt context is the engine-owned [`ReceiptContext`] in the run directory: it
    ///   is written `sealing` **before** the store creates the receipt (with a pre-minted id), so a
    ///   crash or a replayed `resume:"safe"` step continues the same receipt instead of minting a
    ///   second one.
    /// * A run with no `receipt_id` and no `claim` input is a typed refusal
    ///   (`receipt_inputs_missing`): there is nothing to state, and inventing a claim would make a
    ///   receipt that claims something nobody said.
    /// * Sealing goes through the B2 store: `create` (subject capture), `collect` when the step
    ///   supplies checks/imported evidence, otherwise `seal_draft`; then `sign` (minisign over the
    ///   receipt) and `export` (a signed DSSE envelope written beside the run). The SHA-256 of the
    ///   stored receipt bytes after signing is the sealed digest recorded in the step result and in
    ///   the run's [`workflow::WorkflowReceipt`] (as part of the step row) — and in the context file
    ///   a later resume re-checks.
    /// * Idempotent: a final context returns its recorded facts, and a second `receipt.seal` step in
    ///   one run gets the same receipt id/digest. A context whose receipt digest no longer matches
    ///   the store is a typed refusal, never a silent reseal.
    async fn run_receipt_seal_step(
        self: &Arc<Self>,
        active: &mut ActiveRun,
        step: &WorkflowStep,
        context: &workflow::TemplateContext,
        cancel: &RunCancel,
    ) -> StepOutcome {
        let Some(block) = step.route.as_ref() else {
            return StepOutcome::Failed {
                note: "the route block is missing".to_string(),
                exit_code: None,
            };
        };
        let mut rendered = BTreeMap::new();
        for (name, template) in &block.args {
            match render_template(template, context) {
                Ok(value) => {
                    rendered.insert(name.clone(), value);
                }
                Err(error) => {
                    return StepOutcome::Refused {
                        code: "receipt_argument_invalid".to_string(),
                        note: format!("route argument {name:?} failed to render: {error}"),
                    };
                }
            }
        }
        if cancel.is_cancelled() {
            return StepOutcome::Refused {
                code: "workflow_cancelled".to_string(),
                note: "the run was cancelled before the receipt was sealed".to_string(),
            };
        }

        let context_path = active.run_dir.join(RECEIPT_CONTEXT_FILE);
        let dsse_path = active.run_dir.join(RECEIPT_DSSE_FILE);
        let run_id = active.machine.run().id.clone();

        // A previous seal in this run: verify the recorded bytes still exist unchanged, then return
        // the same facts (a second step never seals a second receipt).
        if let Some(existing) = read_receipt_context(&context_path)
            && existing.state == "sealed"
        {
            if existing.run != run_id {
                return StepOutcome::Refused {
                    code: "receipt_context_invalid".to_string(),
                    note: "the receipt context belongs to another run".to_string(),
                };
            }
            let receipt_id = match ReceiptId::parse(&existing.receipt_id) {
                Ok(id) => id,
                Err(error) => {
                    return StepOutcome::Refused {
                        code: "receipt_context_invalid".to_string(),
                        note: format!("the context holds an invalid receipt id: {error}"),
                    };
                }
            };
            let current = match self.receipts.receipt_digest(&receipt_id).await {
                Ok(digest) => digest,
                Err(error) => {
                    return StepOutcome::Refused {
                        code: "receipt_context_stale".to_string(),
                        note: format!(
                            "the sealed receipt is no longer readable: {}",
                            error.message()
                        ),
                    };
                }
            };
            let Some(recorded) = existing.sealed_digest.clone() else {
                return StepOutcome::Refused {
                    code: "receipt_context_invalid".to_string(),
                    note: "the sealed context has no digest".to_string(),
                };
            };
            if current != recorded {
                return StepOutcome::Refused {
                    code: "receipt_context_mismatch".to_string(),
                    note: "the stored receipt bytes changed since the run sealed them".to_string(),
                };
            }
            return StepOutcome::Succeeded {
                result: receipt_seal_result(&block.id, &existing, true),
                produces: vec![
                    context_path.to_string_lossy().to_string(),
                    dsse_path.to_string_lossy().to_string(),
                ],
                exit_code: None,
            };
        }

        // Resolve the receipt inputs before any store write: a run that states neither a receipt id
        // nor a claim has nothing to seal, and inventing a claim would fabricate the product's one
        // claim-bearing object. The refusal names exactly that.
        let has_receipt_input = rendered.contains_key("receipt_id")
            || rendered.get("claim").is_some_and(|value| !value.is_null());
        if !has_receipt_input {
            return StepOutcome::Refused {
                code: "receipt_inputs_missing".to_string(),
                note: "the run has no receipt inputs: supply `receipt_id` or a `claim` (outcome, \
                       kind, truth_condition) as a run input or route argument"
                    .to_string(),
            };
        }

        // Resolve the signing key next: a seal that cannot be signed must not create a receipt.
        let key_id = match self.resolve_sealing_key(rendered.get("key_id")) {
            Ok(key_id) => key_id,
            Err((code, note)) => return StepOutcome::Refused { code, note },
        };
        let workspace = match self.workspace(active.workspace.as_str()) {
            Ok(workspace) => workspace,
            Err(refusal) => {
                return StepOutcome::Refused {
                    code: "receipt_workspace_unavailable".to_string(),
                    note: refusal.message,
                };
            }
        };

        // Convert the run's own executed steps into B2 evidence. A run can cite its own steps: one
        // bounded `workflow` import record per succeeded step (redacted argv or route, exit/status,
        // log digest, artifact digests). A skipped/failed step or a vanished artifact is a typed
        // refusal *before* any store write — the seal never silently drops a step from the cited set
        // and never cites a file that is gone.
        let workflow_evidence = match crate::b3::workflow_evidence::collect_workflow_evidence(
            active.machine.run(),
            &active.workflow,
            &self.data_dir,
            &active.run_dir,
            &active.root,
            &step.id,
        ) {
            Ok(evidence) => evidence,
            Err(refusal) => {
                return StepOutcome::Refused {
                    code: refusal.code.to_string(),
                    note: refusal.note,
                };
            }
        };
        // Explicit imported evidence still merges with the auto-collected step records (the step
        // records come first so the evidence ids in the citations are stable across a resume).
        let explicit_evidence: Vec<serde_json::Value> = match rendered.get("evidence") {
            Some(value) => match value.as_array() {
                Some(rows) => rows.clone(),
                None => {
                    return StepOutcome::Refused {
                        code: "receipt_evidence_invalid".to_string(),
                        note: "`evidence` must be an array of imported evidence records"
                            .to_string(),
                    };
                }
            },
            None => Vec::new(),
        };
        let import: Vec<serde_json::Value> = workflow_evidence
            .rows
            .iter()
            .chain(explicit_evidence.iter())
            .cloned()
            .collect();

        // Reuse a `sealing` context (a crash/resume), otherwise take the step's receipt id or create
        // a new receipt from the claim input.
        let mut context = read_receipt_context(&context_path).filter(|context| {
            context.run == run_id
                && context.state == "sealing"
                && context.schema == RECEIPT_CONTEXT_SCHEMA
        });
        if context.is_none() {
            let requested_id = match rendered.get("receipt_id") {
                Some(value) => match value.as_str() {
                    Some(text) => match ReceiptId::parse(text) {
                        Ok(id) => Some(id),
                        Err(error) => {
                            return StepOutcome::Refused {
                                code: "receipt_id_invalid".to_string(),
                                note: format!("receipt_id {text:?} is not a receipt id: {error}"),
                            };
                        }
                    },
                    None => {
                        return StepOutcome::Refused {
                            code: "receipt_id_invalid".to_string(),
                            note: "receipt_id must be a string".to_string(),
                        };
                    }
                },
                None => None,
            };
            let claim_value = rendered.get("claim");
            if requested_id.is_none() && claim_value.is_none_or(serde_json::Value::is_null) {
                return StepOutcome::Refused {
                    code: "receipt_inputs_missing".to_string(),
                    note:
                        "the run has no receipt inputs: supply `receipt_id` or a `claim` (outcome, \
                           kind, truth_condition) as a run input or route argument"
                            .to_string(),
                };
            }
            let creating_new = requested_id.is_none();
            let id = requested_id.unwrap_or_else(ReceiptId::mint);
            let receipt_path = self.receipts.path_for(&id);
            let minted = ReceiptContext {
                schema: RECEIPT_CONTEXT_SCHEMA.to_string(),
                run: run_id.clone(),
                step: step.id.clone(),
                receipt_id: id.as_str().to_string(),
                state: "sealing".to_string(),
                receipt_path: receipt_path.to_string_lossy().to_string(),
                sealed_at: None,
                sealed_digest: None,
                verdict: None,
                evidence: None,
                citations: None,
                auto_plan: creating_new && !rendered.contains_key("checks"),
                signing: None,
                dsse: None,
            };
            if let Err(error) = write_receipt_context(&context_path, &minted) {
                return StepOutcome::Refused {
                    code: "receipt_context_write_failed".to_string(),
                    note: format!("cannot write the run's receipt context: {error}"),
                };
            }
            context = Some(minted);
            if creating_new {
                // The receipt does not exist yet: create it from the claim (the engine fills the
                // subject digest; the caller's claim is copied verbatim, never invented).
                let Some(claim_value) = claim_value else {
                    return StepOutcome::Refused {
                        code: "receipt_inputs_missing".to_string(),
                        note: "a new receipt needs a `claim` object".to_string(),
                    };
                };
                let claim = match claim_from_value(claim_value) {
                    Ok(claim) => claim,
                    Err(note) => {
                        return StepOutcome::Refused {
                            code: "receipt_claim_invalid".to_string(),
                            note,
                        };
                    }
                };
                let checks = match rendered.get("checks") {
                    Some(value) => {
                        match serde_json::from_value::<Vec<ReceiptCheckRequest>>(value.clone()) {
                            Ok(checks) => checks,
                            Err(error) => {
                                return StepOutcome::Refused {
                                    code: "receipt_checks_invalid".to_string(),
                                    note: format!("`checks` is not a check-request array: {error}"),
                                };
                            }
                        }
                    }
                    None => Vec::new(),
                };
                let request = ReceiptCreateRequest {
                    workspace: workspace.id.as_str().to_string(),
                    session: None,
                    turn: None,
                    claim,
                    checks,
                    previous_receipt: None,
                    baseline: None,
                };
                if let Err(error) = self
                    .receipts
                    .create_with_id(id.clone(), &request, &workspace, None)
                    .await
                {
                    return StepOutcome::Refused {
                        code: "receipt_create_failed".to_string(),
                        note: format!("the receipt store refused the draft: {}", error.message()),
                    };
                }
            }
        }
        let Some(mut context) = context else {
            return StepOutcome::Refused {
                code: "receipt_context_invalid".to_string(),
                note: "the receipt context could not be established".to_string(),
            };
        };
        let receipt_id = match ReceiptId::parse(&context.receipt_id) {
            Ok(id) => id,
            Err(error) => {
                return StepOutcome::Refused {
                    code: "receipt_context_invalid".to_string(),
                    note: format!("the context holds an invalid receipt id: {error}"),
                };
            }
        };
        if cancel.is_cancelled() {
            return StepOutcome::Refused {
                code: "workflow_cancelled".to_string(),
                note: "the run was cancelled before the receipt was sealed".to_string(),
            };
        }

        // Seal: collect the supplied evidence/checks through B2, or record the seal directly on the
        // Collect the auto-built step evidence plus any explicit import/check request through the
        // real B2 store, or record the seal directly on the draft. Both are the store's real
        // lifecycle (a seal event in the index). An already-sealed receipt (a resumed `sealing`
        // context) takes the idempotent `seal_draft` path.
        let wants_collect = rendered.contains_key("checks") || !import.is_empty();
        let already_sealed = self.receipts.is_sealed(&receipt_id).await.unwrap_or(false);
        let sealed = if !already_sealed && wants_collect {
            let checks = match rendered.get("checks") {
                Some(value) => {
                    match serde_json::from_value::<Vec<ReceiptCheckRequest>>(value.clone()) {
                        Ok(checks) => checks,
                        Err(error) => {
                            return StepOutcome::Refused {
                                code: "receipt_checks_invalid".to_string(),
                                note: format!("`checks` is not a check-request array: {error}"),
                            };
                        }
                    }
                }
                None => Vec::new(),
            };
            let request = ReceiptCollectRequest {
                checks,
                import,
                only: Vec::new(),
            };
            // Only a rendered `checks` plan is executed; the run's own step evidence is imported
            // without re-running the project's checks (and a plan the store auto-detected to
            // satisfy the B2 draft rule is dropped so the cited steps are the coverage set).
            let collected = if request.checks.is_empty() {
                self.receipts
                    .collect_imports(&receipt_id, &workspace, &request, context.auto_plan)
                    .await
            } else {
                self.receipts
                    .collect(&receipt_id, &workspace, &request)
                    .await
            };
            if let Err(error) = collected {
                let code = match error {
                    crate::receipts::ReceiptStoreError::CollectTimeout(_) => {
                        "receipt_collect_timeout"
                    }
                    _ => "receipt_collect_failed",
                };
                return StepOutcome::Refused {
                    code: code.to_string(),
                    note: error.message(),
                };
            }
            match self.receipts.seal_draft(&receipt_id).await {
                Ok(sealed) => sealed,
                Err(error) => {
                    return StepOutcome::Refused {
                        code: "receipt_seal_failed".to_string(),
                        note: error.message(),
                    };
                }
            }
        } else {
            match self.receipts.seal_draft(&receipt_id).await {
                Ok(sealed) => sealed,
                Err(error) => {
                    return StepOutcome::Refused {
                        code: "receipt_seal_failed".to_string(),
                        note: error.message(),
                    };
                }
            }
        };
        if cancel.is_cancelled() {
            return StepOutcome::Refused {
                code: "workflow_cancelled".to_string(),
                note: "the run was cancelled while the receipt was sealed".to_string(),
            };
        }

        // Sign the receipt (the store's real minisign path) then export a signed DSSE envelope.
        let signing = match self
            .receipts
            .sign(
                &receipt_id,
                &ReceiptSignRequest {
                    key_id: key_id.clone(),
                },
            )
            .await
        {
            Ok(response) => ReceiptSigningFact {
                signed: true,
                key_id: Some(key_id.clone()),
                signature_valid: response.signature_valid,
                trusted: response.key_trusted,
            },
            Err(error) => {
                return StepOutcome::Refused {
                    code: "receipt_signing_failed".to_string(),
                    note: error.message(),
                };
            }
        };
        let export = match self
            .receipts
            .export(
                &receipt_id,
                &ReceiptExportRequest {
                    key_id: Some(key_id.clone()),
                    recheck: false,
                },
            )
            .await
        {
            Ok(export) => export,
            Err(error) => {
                return StepOutcome::Refused {
                    code: "receipt_dsse_export_failed".to_string(),
                    note: error.message(),
                };
            }
        };
        let envelope = serde_json::to_vec_pretty(&export.dsse).unwrap_or_default();
        if let Some(parent) = dsse_path.parent()
            && std::fs::create_dir_all(parent).is_err()
        {
            return StepOutcome::Refused {
                code: "receipt_dsse_write_failed".to_string(),
                note: "cannot create the run directory for the DSSE envelope".to_string(),
            };
        }
        if let Err(error) = std::fs::write(&dsse_path, &envelope) {
            return StepOutcome::Refused {
                code: "receipt_dsse_write_failed".to_string(),
                note: format!("cannot write the DSSE envelope: {error}"),
            };
        }
        let sealed_digest = match self.receipts.receipt_digest(&receipt_id).await {
            Ok(digest) => digest,
            Err(error) => {
                return StepOutcome::Refused {
                    code: "receipt_seal_failed".to_string(),
                    note: error.message(),
                };
            }
        };
        let dsse = ReceiptDsseFact {
            signed: export.signed,
            digest: sha256_bytes(&envelope),
            path: dsse_path.to_string_lossy().to_string(),
            payload_type: export.predicate_type.clone(),
        };
        context.state = "sealed".to_string();
        context.sealed_at = Some(sealed.sealed_at.clone());
        context.sealed_digest = Some(sealed_digest.clone());
        context.verdict = Some(sealed.verdict.clone());
        context.evidence = Some(sealed.evidence);
        context.citations = Some(workflow_evidence.citations);
        context.signing = Some(signing);
        context.dsse = Some(dsse);
        if let Err(error) = write_receipt_context(&context_path, &context) {
            return StepOutcome::Refused {
                code: "receipt_context_write_failed".to_string(),
                note: format!("cannot record the sealed receipt context: {error}"),
            };
        }
        StepOutcome::Succeeded {
            result: receipt_seal_result(&block.id, &context, false),
            produces: vec![
                context_path.to_string_lossy().to_string(),
                dsse_path.to_string_lossy().to_string(),
            ],
            exit_code: None,
        }
    }

    // ── route step: library.verify ─────────────────────────────────────────────────────────

    #[cfg(not(feature = "library"))]
    async fn run_library_verify_step(
        self: &Arc<Self>,
        active: &mut ActiveRun,
        step: &WorkflowStep,
        context: &workflow::TemplateContext,
        cancel: &RunCancel,
    ) -> StepOutcome {
        let _ = (self, active, step, context, cancel);
        StepOutcome::Refused {
            code: "library_not_in_build".to_string(),
            note: "this engine was built without the library feature (phase B1)".to_string(),
        }
    }

    /// Run the B1 library verification for the configured root (and an optional entry set).
    ///
    /// The step does not fake a pass: a report with problems fails the step (`library_verify_failed`
    /// with a bounded problem list), an unconfigured library is a typed refusal
    /// (`library_not_configured`), an unknown entry id is a typed refusal
    /// (`library_unknown_entry`) and a run where the verifier is already busy is
    /// `library_verify_in_progress`. The result carries the exact counts and at most
    /// [`LIBRARY_VERIFY_MAX_PROBLEMS`] problem sentences under [`ROUTE_RESULT_MAX_BYTES`].
    #[cfg(feature = "library")]
    async fn run_library_verify_step(
        self: &Arc<Self>,
        active: &mut ActiveRun,
        step: &WorkflowStep,
        context: &workflow::TemplateContext,
        cancel: &RunCancel,
    ) -> StepOutcome {
        let _ = active;
        let Some(block) = step.route.as_ref() else {
            return StepOutcome::Failed {
                note: "the route block is missing".to_string(),
                exit_code: None,
            };
        };
        let Some(runtime) = self.library.as_ref() else {
            return StepOutcome::Refused {
                code: "library_not_in_build".to_string(),
                note: "this engine has no library runtime".to_string(),
            };
        };
        let mut rendered = BTreeMap::new();
        for (name, template) in &block.args {
            match render_template(template, context) {
                Ok(value) => {
                    rendered.insert(name.clone(), value);
                }
                Err(error) => {
                    return StepOutcome::Refused {
                        code: "library_argument_invalid".to_string(),
                        note: format!("route argument {name:?} failed to render: {error}"),
                    };
                }
            }
        }
        let configured_root = runtime.root().map(str::to_string);
        if let Some(value) = rendered.get("root") {
            let requested = match value.as_str() {
                Some(text) => text,
                None => {
                    return StepOutcome::Refused {
                        code: "library_root_invalid".to_string(),
                        note: "`root` must be a string".to_string(),
                    };
                }
            };
            match &configured_root {
                None => {
                    return StepOutcome::Refused {
                        code: "library_not_configured".to_string(),
                        note: "no library root is configured (CODEDON_LIBRARY_ROOT)".to_string(),
                    };
                }
                Some(configured) => {
                    if !same_path(requested, configured) {
                        return StepOutcome::Refused {
                            code: "library_root_mismatch".to_string(),
                            note: format!(
                                "the step names library root {requested:?}, but this engine \
                                     opened {configured:?}"
                            ),
                        };
                    }
                }
            }
        }
        let entries = match rendered.get("entries") {
            None => Vec::new(),
            Some(value) => match parse_entry_set(value) {
                Ok(entries) => entries,
                Err(note) => {
                    return StepOutcome::Refused {
                        code: "library_entries_invalid".to_string(),
                        note,
                    };
                }
            },
        };
        if entries.len() > codedon_library::MAX_VERIFY_ENTRIES {
            return StepOutcome::Refused {
                code: "library_entry_set_too_large".to_string(),
                note: format!(
                    "{} entries named; the cap is {}",
                    entries.len(),
                    codedon_library::MAX_VERIFY_ENTRIES
                ),
            };
        }
        if cancel.is_cancelled() {
            return StepOutcome::Refused {
                code: "workflow_cancelled".to_string(),
                note: "the run was cancelled before the library verification started".to_string(),
            };
        }
        let runtime_for_task = Arc::clone(runtime);
        let ids = entries.clone();
        let handle = tokio::task::spawn_blocking(move || runtime_for_task.verify_entries(&ids));
        let report = match tokio::time::timeout(step_timeout(step), handle).await {
            Ok(Ok(Ok(report))) => report,
            Ok(Ok(Err(unavailable))) => {
                let code = match &unavailable {
                    crate::library::Unavailable::NotConfigured => "library_not_configured",
                    crate::library::Unavailable::Failed { code, .. }
                        if *code == "unknown_scrap" =>
                    {
                        "library_unknown_entry"
                    }
                    crate::library::Unavailable::Failed { code, .. } => code,
                };
                return StepOutcome::Refused {
                    code: code.to_string(),
                    note: unavailable.detail(),
                };
            }
            Ok(Err(error)) => {
                return StepOutcome::Refused {
                    code: "library_verify_failed".to_string(),
                    note: format!("the verification task failed: {error}"),
                };
            }
            Err(_) => {
                // The blocking verify cannot be interrupted; the runtime cache is still updated
                // when it finishes. The step is honest about the timeout and never reports a pass.
                return StepOutcome::Refused {
                    code: "library_verify_timeout".to_string(),
                    note: "the library verification exceeded the step timeout".to_string(),
                };
            }
        };
        if cancel.is_cancelled() {
            return StepOutcome::Refused {
                code: "workflow_cancelled".to_string(),
                note: "the run was cancelled while the library verification ran".to_string(),
            };
        }
        let exact_problems = report.problems.len();
        let mut problems: Vec<String> = report
            .problems
            .iter()
            .take(LIBRARY_VERIFY_MAX_PROBLEMS)
            .map(|problem| truncate_chars(problem, LIBRARY_PROBLEM_MAX_CHARS))
            .collect();
        let mut result = serde_json::json!({
            "route": block.id,
            "root": configured_root,
            "ok": report.ok,
            "at": report.at,
            "catalog_digest": report.catalog_digest,
            "entries": report.entries,
            "files": report.files,
            "bytes": report.bytes,
            "licence_files": report.licence_files,
            "payload_licence_files": report.payload_licence_files,
            "problems": problems,
            "problem_count": exact_problems,
            "problems_truncated": exact_problems.saturating_sub(problems.len()),
            "duration_ms": report.duration_ms,
        });
        // Keep the stored step result bounded even when a problem sentence is long.
        while result.to_string().len() > ROUTE_RESULT_MAX_BYTES && !problems.is_empty() {
            problems.pop();
            result["problems"] = serde_json::Value::Array(
                problems
                    .iter()
                    .cloned()
                    .map(serde_json::Value::String)
                    .collect(),
            );
            result["problems_truncated"] =
                serde_json::json!(exact_problems.saturating_sub(problems.len()));
        }
        if report.ok {
            StepOutcome::Succeeded {
                result,
                produces: Vec::new(),
                exit_code: None,
            }
        } else {
            let first = problems.first().cloned().unwrap_or_default();
            let note = format!(
                "library_verify_failed: {exact_problems} problem(s); first: {}",
                truncate_chars(&first, LIBRARY_PROBLEM_MAX_CHARS)
            );
            StepOutcome::Failed {
                note: truncate_chars(&note, 1_000),
                exit_code: None,
            }
        }
    }

    // ── cancel handle + route audit ───────────────────────────────────────────────────────

    /// The executing run's cancel handle (minted on demand; `run`/`resume` insert it before the
    /// driver is spawned, so in practice this always finds the inserted handle).
    async fn cancel_handle(&self, run_id: &str) -> RunCancel {
        let mut running = self.running.lock().await;
        running
            .entry(run_id.to_string())
            .or_insert_with(RunCancel::new)
            .clone()
    }

    /// Forget an executing run's cancel handle (the run settled or paused at a gate).
    async fn end_running(&self, run_id: &str) {
        self.running.lock().await.remove(run_id);
    }

    /// Wait for a step's child job, observing a cancel request between bounded slices. A cancel
    /// that races the submit is still honoured: the flag is re-checked every slice and the job is
    /// cancelled instead of waited out.
    async fn wait_for_step_job(
        &self,
        job: &codedon_jobs::runner::JobRow,
        cancel: &RunCancel,
        timeout: Duration,
    ) -> Option<codedon_jobs::runner::JobRow> {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            if cancel.is_cancelled() {
                let _ = self.jobs.cancel(&job.id).await;
            }
            if let Some(row) = self
                .jobs
                .wait_for(&job.id, Duration::from_millis(100))
                .await
            {
                return Some(row);
            }
            if tokio::time::Instant::now() >= deadline {
                return None;
            }
        }
    }

    /// Resolve the receipt signing key: an explicit trusted `key_id`, or the one trusted key in the
    /// local store. A missing/ambiguous/untrusted key is a typed refusal (a seal that is not signed
    /// is not this step's outcome).
    fn resolve_sealing_key(
        &self,
        requested: Option<&serde_json::Value>,
    ) -> Result<String, (String, String)> {
        let keys = self.receipts.list_keys().map_err(|error| {
            (
                "receipt_signing_key_unavailable".to_string(),
                error.message(),
            )
        })?;
        if let Some(value) = requested {
            let Some(key_id) = value.as_str() else {
                return Err((
                    "receipt_signing_key_invalid".to_string(),
                    "`key_id` must be a string".to_string(),
                ));
            };
            let Some(key) = keys.keys.iter().find(|key| key.key_id == key_id) else {
                return Err((
                    "receipt_signing_key_missing".to_string(),
                    format!("no receipt signing key `{key_id}` in the store"),
                ));
            };
            if !key.trusted {
                return Err((
                    "receipt_signing_key_untrusted".to_string(),
                    format!("the receipt signing key `{key_id}` is not trusted"),
                ));
            }
            return Ok(key_id.to_string());
        }
        let trusted: Vec<&codedon_api::ReceiptKeyView> =
            keys.keys.iter().filter(|key| key.trusted).collect();
        match trusted.as_slice() {
            [key] => Ok(key.key_id.clone()),
            [] => Err((
                "receipt_signing_key_missing".to_string(),
                "no trusted receipt signing key: generate and trust one first (POST \
                 /v1/receipts/keys then POST /v1/receipts/keys/{id}/trust), or name `key_id`"
                    .to_string(),
            )),
            _ => Err((
                "receipt_signing_key_ambiguous".to_string(),
                "more than one trusted receipt signing key: name the one to sign with (`key_id`)"
                    .to_string(),
            )),
        }
    }

    /// Append the `workflow.route` audit row for one executed route step (the run/step SSE frame is
    /// published by the driver after the outcome is recorded).
    async fn audit_route_step(
        &self,
        active: &ActiveRun,
        step: &WorkflowStep,
        outcome: &StepOutcome,
    ) {
        let route = step
            .route
            .as_ref()
            .map(|block| block.id.clone())
            .unwrap_or_default();
        let (status, code) = match outcome {
            StepOutcome::Succeeded { .. } => ("succeeded", None),
            StepOutcome::Failed { .. } => ("failed", None),
            StepOutcome::Skipped { .. } => ("skipped", None),
            StepOutcome::Refused { code, .. } => ("refused", Some(code.clone())),
        };
        let mut detail = serde_json::json!({
            "run": active.machine.run().id,
            "workflow": active.workflow.definition.id,
            "step": step.id,
            "route": route,
            "status": status,
        });
        if let Some(code) = code {
            detail["code"] = serde_json::Value::String(code);
        }
        if let StepOutcome::Succeeded { result, .. } = outcome {
            for key in [
                "receipt_id",
                "sealed_digest",
                "verdict",
                "ok",
                "problem_count",
            ] {
                if let Some(value) = result.get(key) {
                    detail[key] = value.clone();
                }
            }
        }
        self.audit("workflow.route", detail).await;
    }

    async fn run_notify_step(
        self: &Arc<Self>,
        active: &mut ActiveRun,
        step: &WorkflowStep,
        context: &workflow::TemplateContext,
    ) -> StepOutcome {
        let Some(block) = step.notify.as_ref() else {
            return StepOutcome::Failed {
                note: "the notify block is missing".to_string(),
                exit_code: None,
            };
        };
        if !workflow::NOTIFY_RENDERERS.contains(&block.render.as_str()) {
            return StepOutcome::Failed {
                note: format!("unknown notify renderer {:?}", block.render),
                exit_code: None,
            };
        }
        let path = match render_string(&block.path, context) {
            Ok(path) => path,
            Err(error) => {
                return StepOutcome::Failed {
                    note: format!("notify path template failed: {error}"),
                    exit_code: None,
                };
            }
        };
        if !safe_run_relative(&path) {
            return StepOutcome::Failed {
                note: format!("notify path {path:?} is not run-relative"),
                exit_code: None,
            };
        }
        let mut document = String::new();
        document.push_str(&format!("# {}\n\n", block.render));
        document.push_str(&format!(
            "workflow `{}` · run `{}` · step `{}`\n\n",
            active.workflow.definition.id,
            active.machine.run().id,
            step.id
        ));
        for (name, template) in &block.sources {
            let rendered = match render_template(template, context) {
                Ok(value) => value,
                Err(error) => {
                    return StepOutcome::Failed {
                        note: format!("notify source {name:?} failed: {error}"),
                        exit_code: None,
                    };
                }
            };
            document.push_str(&format!(
                "## {name}\n\n```json\n{}\n```\n\n",
                serde_json::to_string_pretty(&rendered).unwrap_or_default()
            ));
        }
        if document.len() > NOTIFY_MAX_BYTES {
            return StepOutcome::Failed {
                note: "the notify document exceeds its 1 MiB cap".to_string(),
                exit_code: None,
            };
        }
        let target = active
            .run_dir
            .join(path.replace('/', std::path::MAIN_SEPARATOR_STR));
        if let Some(parent) = target.parent()
            && std::fs::create_dir_all(parent).is_err()
        {
            return StepOutcome::Failed {
                note: "cannot create the notify directory".to_string(),
                exit_code: None,
            };
        }
        match std::fs::write(&target, document.as_bytes()) {
            Ok(()) => StepOutcome::Succeeded {
                result: serde_json::json!({
                    "renderer": block.render,
                    "path": path,
                    "bytes": document.len(),
                }),
                produces: vec![target.to_string_lossy().to_string()],
                exit_code: None,
            },
            Err(error) => StepOutcome::Failed {
                note: format!("cannot write the notify document: {error}"),
                exit_code: None,
            },
        }
    }

    /// Settle the run: receipt file, terminal row, native job, SSE, audit.
    async fn finalise(self: &Arc<Self>, run_id: &str, active: &mut ActiveRun) {
        let status = active.machine.finish();
        let run = active.machine.run().clone();
        let workflow = active.workflow.clone();
        let gates: BTreeMap<String, workflow::Gate> = active.machine.gates().clone();
        let (artifacts, _) = collect_all_artifacts(&run);
        let receipt = build_receipt(
            &workflow,
            &run,
            &gates,
            &format!("workspace:{}", active.workspace),
            "data-dir",
            artifacts,
            std::mem::take(&mut active.commands),
            crate::engine_version(),
        );
        let receipt_path = active.run_dir.join(RECEIPT_FILE);
        match serde_json::to_string_pretty(&receipt) {
            Ok(text) => {
                if let Err(error) = std::fs::write(&receipt_path, text) {
                    warn!(error = %error, "workflows.receipt_write_failed");
                }
            }
            Err(error) => warn!(error = %error, "workflows.receipt_serialize_failed"),
        }
        self.persist_run(&run).await;
        self.publish_run(&run, None);
        if let Some(job) = active.job.take() {
            let (phase, error) = match status {
                RunStatus::Succeeded => (JobPhase::Succeeded, None),
                RunStatus::Cancelled => (JobPhase::Cancelled, Some("cancelled".to_string())),
                other => (
                    JobPhase::Failed,
                    run.error
                        .clone()
                        .or_else(|| Some(format!("workflow run {other:?}"))),
                ),
            };
            job.finish(
                phase,
                error,
                Some(serde_json::json!({
                    "workflow": run.workflow,
                    "run": run.id,
                    "status": run.status.as_str(),
                    "receipt": receipt_path.to_string_lossy(),
                })),
            )
            .await;
        }
        self.audit(
            "workflow.finish",
            serde_json::json!({
                "run": run.id,
                "workflow": run.workflow,
                "status": run.status.as_str(),
            }),
        )
        .await;
        self.end_running(run_id).await;
    }

    // ── persistence + publication ─────────────────────────────────────────────────────────

    async fn persist_run(&self, run: &WorkflowRun) {
        let Some(writer) = &self.writer else {
            return;
        };
        let record = run_record(run);
        if let Err(error) = writer.execute(Write::UpsertWorkflowRun(record)).await {
            warn!(code = error.code(), error = %error, "workflows.run_write_failed");
            return;
        }
        for (seq, step) in run.steps.iter().enumerate() {
            let record = step_record(&run.id, seq, step);
            if let Err(error) = writer.execute(Write::UpsertWorkflowStep(record)).await {
                warn!(code = error.code(), error = %error, "workflows.step_write_failed");
            }
        }
    }

    async fn persist_gate_row(&self, gate: &workflow::Gate) {
        let Some(writer) = &self.writer else {
            return;
        };
        let Some(record) = gate_record(gate) else {
            warn!(gate = %gate.id, "workflows.gate_timestamp_invalid");
            return;
        };
        if let Err(error) = writer.execute(Write::UpsertWorkflowGate(record)).await {
            warn!(code = error.code(), error = %error, "workflows.gate_write_failed");
        }
    }

    fn publish_run(&self, run: &WorkflowRun, step: Option<String>) {
        let payload = codedon_model::WorkflowRunEventPayload {
            run: run.id.clone(),
            workflow: run.workflow.clone(),
            status: run.status.as_str().to_string(),
            previous: None,
            step,
            detail: run.error.clone(),
        };
        let workspace = run
            .inputs
            .get("workspace")
            .and_then(serde_json::Value::as_str)
            .and_then(|label| label.strip_prefix("workspace:"))
            .and_then(|id| WorkspaceId::parse(id).ok());
        let _ = self.core.bus().publish_event(
            EventType::WorkflowRun,
            workspace,
            codedon_model::EventPayload::WorkflowRun(payload),
        );
    }

    fn publish_gate(&self, workflow_id: &str, gate: &workflow::Gate) {
        let payload = codedon_model::WorkflowGateEventPayload {
            run: gate.run.clone(),
            workflow: workflow_id.to_string(),
            step: gate.step.clone(),
            gate: gate.id.clone(),
            status: gate.status.as_str().to_string(),
            note: gate.note.clone(),
        };
        let _ = self.core.bus().publish_event(
            EventType::WorkflowGate,
            None,
            codedon_model::EventPayload::WorkflowGate(payload),
        );
    }

    async fn audit(&self, kind: &str, detail: serde_json::Value) {
        if let Some(writer) = &self.writer {
            let record = codedon_storage::AuditRecord {
                at: now(),
                kind: kind.to_string(),
                session_id: None,
                detail: Some(detail),
            };
            let _ = writer.execute(Write::AppendAudit(record)).await;
        }
    }

    // ── reads ─────────────────────────────────────────────────────────────────────────────

    fn load(&self, workflow_id: &str) -> Result<ValidatedWorkflow, WorkflowRefusal> {
        let directory = self.definitions_dir();
        let entries = std::fs::read_dir(&directory).map_err(|_| {
            WorkflowRefusal::new(
                codedon_api::ErrorCode::WorkflowNotFound,
                format!("no workflow `{workflow_id}` is installed"),
            )
        })?;
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|extension| extension != "json") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            let Ok(validated) = load_definition(&text) else {
                continue;
            };
            if validated.definition.id == workflow_id {
                return Ok(validated);
            }
        }
        Err(WorkflowRefusal::new(
            codedon_api::ErrorCode::WorkflowNotFound,
            format!("no workflow `{workflow_id}` is installed"),
        ))
    }

    async fn live_run(&self, id: &str) -> Option<WorkflowRun> {
        let guard = self.active.lock().await;
        guard.get(id).map(|active| active.machine.run().clone())
    }

    fn stored_run(
        &self,
        id: &str,
    ) -> Result<Option<codedon_storage::WorkflowRunRecord>, WorkflowRefusal> {
        ReadOnly::open(self.core.data_dir())
            .map_err(|_| WorkflowRefusal::from(codedon_api::ErrorCode::Internal))?
            .workflow_run(id)
            .map_err(|_| WorkflowRefusal::from(codedon_api::ErrorCode::Internal))
    }

    fn stored_gates(&self, run_id: &str) -> Result<Vec<workflow::Gate>, codedon_api::ErrorCode> {
        let records = ReadOnly::open(self.core.data_dir())
            .map_err(|_| codedon_api::ErrorCode::Internal)?
            .workflow_gates(run_id)
            .map_err(|_| codedon_api::ErrorCode::Internal)?;
        Ok(records.into_iter().filter_map(gate_from_record).collect())
    }

    fn workspace(&self, root: &str) -> Result<codedon_model::Workspace, WorkflowRefusal> {
        let id = WorkspaceId::parse(root).map_err(|_| {
            WorkflowRefusal::new(
                codedon_api::ErrorCode::InvalidRequest,
                format!("`{root}` is not a registered root id"),
            )
        })?;
        self.core.workspace(&id).map_err(|_| {
            WorkflowRefusal::new(
                codedon_api::ErrorCode::WorkspaceNotFound,
                format!("no registered workspace `{root}`"),
            )
        })
    }

    fn workspace_id(&self, label: &str) -> Result<WorkspaceId, WorkflowRefusal> {
        let id = label.strip_prefix("workspace:").unwrap_or(label);
        WorkspaceId::parse(id).map_err(|_| {
            WorkflowRefusal::new(
                codedon_api::ErrorCode::InvalidRequest,
                "the run's root label is not a workspace id",
            )
        })
    }

    fn root_of(&self, workspace: &WorkspaceId) -> Result<PathBuf, WorkflowRefusal> {
        let resolved = self.core.workspace(workspace).map_err(|_| {
            WorkflowRefusal::new(
                codedon_api::ErrorCode::WorkspaceNotFound,
                "the run's workspace is no longer registered",
            )
        })?;
        Ok(PathBuf::from(resolved.root.path().as_str()))
    }

    async fn view(&self, run: &WorkflowRun) -> WorkflowRunView {
        let gates: Vec<workflow::Gate> = self
            .active
            .lock()
            .await
            .get(&run.id)
            .map(|active| active.machine.gates().values().cloned().collect())
            .unwrap_or_default();
        let receipt_path = self.run_dir(&run.id).join(RECEIPT_FILE);
        WorkflowRunView {
            id: run.id.clone(),
            workflow: run.workflow.clone(),
            definition_sha256: run.definition_sha256.clone(),
            status: run.status.as_str().to_string(),
            inputs: run.inputs.clone(),
            created_at: run.created_at.clone(),
            started_at: run.started_at.clone(),
            finished_at: run.finished_at.clone(),
            job_id: run.job_id.clone(),
            resumed_from: run.resumed_from.clone(),
            resume_mode: run.resume_mode.clone(),
            error: run.error.clone(),
            steps: run.steps.iter().map(step_view).collect(),
            gates: gates.iter().map(gate_view).collect(),
            receipt_path: receipt_path
                .exists()
                .then(|| receipt_path.to_string_lossy().to_string()),
        }
    }

    fn view_stored(
        &self,
        record: &codedon_storage::WorkflowRunRecord,
    ) -> Result<WorkflowRunView, WorkflowRefusal> {
        let reader = ReadOnly::open(self.core.data_dir())
            .map_err(|_| WorkflowRefusal::from(codedon_api::ErrorCode::Internal))?;
        let steps = reader
            .workflow_steps(&record.id)
            .map_err(|_| WorkflowRefusal::from(codedon_api::ErrorCode::Internal))?;
        let gates = reader
            .workflow_gates(&record.id)
            .map_err(|_| WorkflowRefusal::from(codedon_api::ErrorCode::Internal))?;
        let receipt_path = self.run_dir(&record.id).join(RECEIPT_FILE);
        Ok(WorkflowRunView {
            id: record.id.clone(),
            workflow: record.workflow_id.clone(),
            definition_sha256: record.definition_sha256.clone(),
            status: record.status.clone(),
            inputs: record.inputs.clone(),
            created_at: record.created_at.format(),
            started_at: record.started_at.map(Timestamp::format),
            finished_at: record.finished_at.map(Timestamp::format),
            job_id: record.job_id.clone(),
            resumed_from: record.resumed_from.clone(),
            resume_mode: record.resume_mode.clone(),
            error: record.error.clone(),
            steps: steps
                .into_iter()
                .map(|step| WorkflowStepRunView {
                    id: step.step_id,
                    status: step.status,
                    started_at: step.started_at.map(Timestamp::format),
                    finished_at: step.finished_at.map(Timestamp::format),
                    exit_code: step.exit_code,
                    note: step.note,
                    produces: step
                        .produces
                        .as_array()
                        .map(|rows| {
                            rows.iter()
                                .filter_map(serde_json::Value::as_str)
                                .map(str::to_string)
                                .collect()
                        })
                        .unwrap_or_default(),
                    result: step.result,
                })
                .collect(),
            gates: gates
                .into_iter()
                .map(|gate| WorkflowGateView {
                    id: gate.id,
                    step: gate.step_id,
                    status: gate.status,
                    prompt: gate.prompt,
                    definition_sha256: gate.definition_sha256,
                    inputs_sha256: gate.inputs_sha256,
                    nonce: gate.nonce,
                    expires_at: gate.expires_at.format(),
                    decided_at: gate.decided_at.map(Timestamp::format),
                    note: gate.note,
                    action_sha256: gate.action_sha256,
                })
                .collect(),
            receipt_path: receipt_path
                .exists()
                .then(|| receipt_path.to_string_lossy().to_string()),
        })
    }
}

// ── projections ─────────────────────────────────────────────────────────────────────────────

fn valid_view(validated: &ValidatedWorkflow, source: &str) -> WorkflowDefinitionView {
    let definition = &validated.definition;
    WorkflowDefinitionView {
        id: definition.id.clone(),
        name: definition.name.clone(),
        description: definition.description.clone(),
        source: source.to_string(),
        valid: true,
        errors: Vec::new(),
        definition_sha256: Some(validated.definition_sha256.clone()),
        inputs: definition
            .inputs
            .iter()
            .map(|input| WorkflowInputView {
                id: input.id.clone(),
                input_type: input_type_str(input.input_type).to_string(),
                required: input.required,
                choices: input.choices.clone(),
            })
            .collect(),
        steps: definition
            .steps
            .iter()
            .map(|step| WorkflowStepView {
                id: step.id.clone(),
                kind: step_kind_str(step.kind).to_string(),
                label: step.label.clone(),
                needs: step.needs.clone(),
                optional: step.optional,
                resume: resume_str(step.resume).to_string(),
                timeout_s: step.timeout_s,
            })
            .collect(),
        outputs: definition
            .outputs
            .iter()
            .map(|output| WorkflowOutputView {
                id: output.id.clone(),
                path: output.path.clone(),
                label: output.label.clone(),
            })
            .collect(),
        confirm: definition.confirm.clone(),
    }
}

fn invalid_view(id: &str, errors: Vec<WorkflowDefinitionErrorView>) -> WorkflowDefinitionView {
    WorkflowDefinitionView {
        id: id.to_string(),
        name: id.to_string(),
        description: None,
        source: "data-dir".to_string(),
        valid: false,
        errors,
        definition_sha256: None,
        inputs: Vec::new(),
        steps: Vec::new(),
        outputs: Vec::new(),
        confirm: None,
    }
}

fn step_view(step: &StepRun) -> WorkflowStepRunView {
    WorkflowStepRunView {
        id: step.id.clone(),
        status: step.status.as_str().to_string(),
        started_at: step.started_at.clone(),
        finished_at: step.finished_at.clone(),
        exit_code: step.exit_code,
        note: step.note.clone(),
        produces: step.produces.clone(),
        result: step.result.clone(),
    }
}

fn gate_view(gate: &workflow::Gate) -> WorkflowGateView {
    WorkflowGateView {
        id: gate.id.clone(),
        step: gate.step.clone(),
        status: gate.status.as_str().to_string(),
        prompt: gate.prompt.clone(),
        definition_sha256: gate.definition_sha256.clone(),
        inputs_sha256: gate.inputs_sha256.clone(),
        nonce: gate.nonce.clone(),
        expires_at: gate.expires_at.clone(),
        decided_at: gate.decided_at.clone(),
        note: gate.note.clone(),
        action_sha256: gate.action_sha256.clone(),
    }
}

fn input_type_str(input: workflow::InputType) -> &'static str {
    match input {
        workflow::InputType::Root => "root",
        workflow::InputType::String => "string",
        workflow::InputType::Bool => "bool",
        workflow::InputType::Choice => "choice",
        workflow::InputType::Number => "number",
    }
}

fn step_kind_str(kind: StepKind) -> &'static str {
    match kind {
        StepKind::Command => "command",
        StepKind::Tool => "tool",
        StepKind::Route => "route",
        StepKind::Notify => "notify",
        StepKind::Check => "check",
        StepKind::Gate => "gate",
    }
}

fn resume_str(mode: workflow::ResumeMode) -> &'static str {
    match mode {
        workflow::ResumeMode::Restart => "restart",
        workflow::ResumeMode::Safe => "safe",
    }
}

fn parse_run_status(text: &str) -> Option<RunStatus> {
    Some(match text {
        "queued" => RunStatus::Queued,
        "running" => RunStatus::Running,
        "awaiting_gate" => RunStatus::AwaitingGate,
        "succeeded" => RunStatus::Succeeded,
        "failed" => RunStatus::Failed,
        "cancelled" => RunStatus::Cancelled,
        "interrupted" => RunStatus::Interrupted,
        _ => return None,
    })
}

fn parse_step_status(text: &str) -> Option<StepStatus> {
    Some(match text {
        "pending" => StepStatus::Pending,
        "running" => StepStatus::Running,
        "awaiting_gate" => StepStatus::AwaitingGate,
        "succeeded" => StepStatus::Succeeded,
        "failed" => StepStatus::Failed,
        "skipped" => StepStatus::Skipped,
        "cancelled" => StepStatus::Cancelled,
        "interrupted" => StepStatus::Interrupted,
        _ => return None,
    })
}

fn parse_gate_status(text: &str) -> Option<GateStatus> {
    Some(match text {
        "pending" => GateStatus::Pending,
        "approved" => GateStatus::Approved,
        "denied" => GateStatus::Denied,
        "expired" => GateStatus::Expired,
        _ => return None,
    })
}

fn run_record(run: &WorkflowRun) -> codedon_storage::WorkflowRunRecord {
    codedon_storage::WorkflowRunRecord {
        id: run.id.clone(),
        workflow_id: run.workflow.clone(),
        definition_sha256: run.definition_sha256.clone(),
        status: run.status.as_str().to_string(),
        root_label: run
            .inputs
            .get("workspace")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("workspace:local")
            .to_string(),
        inputs: run.inputs.clone(),
        job_id: run.job_id.clone(),
        resumed_from: run.resumed_from.clone(),
        resume_mode: run.resume_mode.clone(),
        error: run.error.clone(),
        created_at: timestamp_of(&run.created_at),
        updated_at: now(),
        started_at: run.started_at.as_deref().and_then(parse_timestamp),
        finished_at: run.finished_at.as_deref().and_then(parse_timestamp),
    }
}

fn step_record(run_id: &str, seq: usize, step: &StepRun) -> codedon_storage::WorkflowStepRecord {
    codedon_storage::WorkflowStepRecord {
        run_id: run_id.to_string(),
        step_id: step.id.clone(),
        seq: u64::try_from(seq).unwrap_or(0),
        status: step.status.as_str().to_string(),
        attempt: u64::from(step.attempt),
        exit_code: step.exit_code,
        note: step.note.clone(),
        produces: serde_json::to_value(&step.produces).unwrap_or(serde_json::Value::Null),
        result: step.result.clone(),
        started_at: step.started_at.as_deref().and_then(parse_timestamp),
        finished_at: step.finished_at.as_deref().and_then(parse_timestamp),
    }
}

fn gate_record(gate: &workflow::Gate) -> Option<codedon_storage::WorkflowGateRecord> {
    Some(codedon_storage::WorkflowGateRecord {
        id: gate.id.clone(),
        run_id: gate.run.clone(),
        step_id: gate.step.clone(),
        definition_sha256: gate.definition_sha256.clone(),
        inputs_sha256: gate.inputs_sha256.clone(),
        nonce: gate.nonce.clone(),
        status: gate.status.as_str().to_string(),
        prompt: gate.prompt.clone(),
        note: gate.note.clone(),
        decided_by: gate.decided_by.clone(),
        action_sha256: gate.action_sha256.clone(),
        created_at: parse_timestamp(&gate.created_at)?,
        expires_at: parse_timestamp(&gate.expires_at)?,
        decided_at: gate.decided_at.as_deref().and_then(parse_timestamp),
    })
}

fn gate_from_record(record: codedon_storage::WorkflowGateRecord) -> Option<workflow::Gate> {
    Some(workflow::Gate {
        id: record.id,
        run: record.run_id,
        step: record.step_id,
        definition_sha256: record.definition_sha256,
        inputs_sha256: record.inputs_sha256,
        nonce: record.nonce,
        status: parse_gate_status(&record.status)?,
        prompt: record.prompt,
        created_at: record.created_at.format(),
        expires_at: record.expires_at.format(),
        decided_at: record.decided_at.map(Timestamp::format),
        decided_by: record.decided_by,
        note: record.note,
        action_sha256: record.action_sha256,
    })
}

fn stored_run_to_crate(
    record: &codedon_storage::WorkflowRunRecord,
    step_rows: Vec<codedon_storage::WorkflowStepRecord>,
) -> Result<WorkflowRun, WorkflowRefusal> {
    let status = parse_run_status(&record.status).ok_or_else(|| {
        WorkflowRefusal::new(
            codedon_api::ErrorCode::WorkflowInvalid,
            format!("the stored run has an unknown status {:?}", record.status),
        )
    })?;
    let mut steps = Vec::with_capacity(step_rows.len());
    for step in step_rows {
        let step_status = parse_step_status(&step.status).ok_or_else(|| {
            WorkflowRefusal::new(
                codedon_api::ErrorCode::WorkflowInvalid,
                format!(
                    "the stored run has an unknown step status {:?}",
                    step.status
                ),
            )
        })?;
        steps.push(StepRun {
            id: step.step_id,
            status: step_status,
            started_at: step.started_at.map(Timestamp::format),
            finished_at: step.finished_at.map(Timestamp::format),
            exit_code: step.exit_code,
            note: step.note,
            produces: step
                .produces
                .as_array()
                .map(|rows| {
                    rows.iter()
                        .filter_map(serde_json::Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default(),
            result: step.result,
            attempt: u32::try_from(step.attempt).unwrap_or(u32::MAX),
        });
    }
    Ok(WorkflowRun {
        id: record.id.clone(),
        workflow: record.workflow_id.clone(),
        definition_sha256: record.definition_sha256.clone(),
        status,
        inputs: record.inputs.clone(),
        created_at: record.created_at.format(),
        started_at: record.started_at.map(Timestamp::format),
        finished_at: record.finished_at.map(Timestamp::format),
        job_id: record.job_id.clone(),
        resumed_from: record.resumed_from.clone(),
        resume_mode: record.resume_mode.clone(),
        steps,
        error: record.error.clone(),
    })
}

fn timestamp_of(text: &str) -> Timestamp {
    parse_timestamp(text).unwrap_or_else(now)
}

fn parse_timestamp(text: &str) -> Option<Timestamp> {
    Timestamp::parse(text).ok()
}

// ── templates, paths, artifacts ────────────────────────────────────────────────────────────

fn resolve_inputs(
    validated: &ValidatedWorkflow,
    supplied: &serde_json::Map<String, serde_json::Value>,
    workspace: &codedon_model::Workspace,
    root: &Path,
) -> Result<serde_json::Value, WorkflowRefusal> {
    let mut inputs = supplied.clone();
    for input in &validated.definition.inputs {
        if input.input_type == workflow::InputType::Root {
            // The root input is the resolved absolute path, because templates build argv/cwd
            // values from it; the id stays the client's, the value is never a label.
            inputs.insert(
                input.id.clone(),
                serde_json::Value::String(root.to_string_lossy().to_string()),
            );
        }
        if !inputs.contains_key(&input.id)
            && let Some(default) = &input.default
        {
            inputs.insert(input.id.clone(), default.clone());
        }
    }
    inputs.insert(
        "workspace".to_string(),
        serde_json::Value::String(format!("workspace:{}", workspace.id)),
    );
    Ok(serde_json::Value::Object(inputs))
}

fn resolve_cwd(
    template: Option<&str>,
    context: &workflow::TemplateContext,
    root: &Path,
    run_dir: &Path,
) -> Result<PathBuf, String> {
    let rendered = match template {
        None => return Ok(root.to_path_buf()),
        Some(template) => render_string(template, context)?,
    };
    match rendered.as_str() {
        "" | "root" => Ok(root.to_path_buf()),
        "run" => Ok(run_dir.to_path_buf()),
        other => {
            let candidate = PathBuf::from(other);
            if candidate.is_absolute() {
                if path_inside(&candidate, root) || path_inside(&candidate, run_dir) {
                    Ok(candidate)
                } else {
                    Err(format!(
                        "cwd {other:?} is outside the workspace root and the run directory"
                    ))
                }
            } else {
                let relative = codedon_model::RootRelativePath::parse(other)
                    .map_err(|error| format!("cwd {other:?} is not root-relative: {error}"))?;
                codedon_core::confine::resolve_inside(root, &relative)
                    .map_err(|error| format!("cwd {other:?} was refused: {error}"))
            }
        }
    }
}

fn path_inside(candidate: &Path, base: &Path) -> bool {
    let normalized = normalize(candidate);
    let base = normalize(base);
    normalized == base || normalized.starts_with(&base)
}

fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn collect_artifacts(
    run_dir: &Path,
    root: &Path,
    step: &WorkflowStep,
    context: &workflow::TemplateContext,
) -> (Vec<String>, Vec<workflow::ReceiptArtifact>) {
    let mut paths = Vec::new();
    let mut artifacts = Vec::new();
    for produced in &step.produces {
        let Ok(rendered) = render_string(&produced.path, context) else {
            continue;
        };
        let candidate = if Path::new(&rendered).is_absolute() {
            PathBuf::from(&rendered)
        } else {
            run_dir.join(rendered.replace('/', std::path::MAIN_SEPARATOR_STR))
        };
        let confined = path_inside(&candidate, run_dir) || path_inside(&candidate, root);
        if !confined {
            continue;
        }
        let Ok(metadata) = std::fs::metadata(&candidate) else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        let digest = codedon_core::stage::sha256_file(&candidate).unwrap_or_default();
        let mode = if path_inside(&candidate, run_dir) {
            "run"
        } else {
            "workspace"
        };
        paths.push(candidate.to_string_lossy().to_string());
        artifacts.push(workflow::ReceiptArtifact {
            id: produced.id.clone(),
            path: candidate.to_string_lossy().to_string(),
            label: None,
            bytes: metadata.len(),
            sha256: digest,
            mode: mode.to_string(),
        });
    }
    (paths, artifacts)
}

fn collect_all_artifacts(run: &WorkflowRun) -> (Vec<workflow::ReceiptArtifact>, Vec<String>) {
    let mut artifacts = Vec::new();
    for step in &run.steps {
        for path in &step.produces {
            let Ok(metadata) = std::fs::metadata(path) else {
                continue;
            };
            let digest = codedon_core::stage::sha256_file(Path::new(path)).unwrap_or_default();
            artifacts.push(workflow::ReceiptArtifact {
                id: step.id.clone(),
                path: path.clone(),
                label: None,
                bytes: metadata.len(),
                sha256: digest,
                mode: "run".to_string(),
            });
        }
    }
    (artifacts, Vec::new())
}

// ── workflow route-step helpers (receipt.seal / library.verify) ─────────────────────────────

/// Read the run's receipt context, if it is valid.
fn read_receipt_context(path: &Path) -> Option<ReceiptContext> {
    let text = std::fs::read_to_string(path).ok()?;
    let context: ReceiptContext = serde_json::from_str(&text).ok()?;
    (context.schema == RECEIPT_CONTEXT_SCHEMA).then_some(context)
}

/// Atomically write the run's receipt context (temp file then rename).
fn write_receipt_context(path: &Path, context: &ReceiptContext) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(context).map_err(|error| error.to_string())?;
    if bytes.len() > 256 * 1024 {
        return Err("the receipt context exceeds its 256 KiB cap".to_string());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let temp = path.with_extension("json.tmp");
    std::fs::write(&temp, &bytes).map_err(|error| error.to_string())?;
    std::fs::rename(&temp, path).map_err(|error| error.to_string())
}

/// The `receipt.seal` step result: the receipt id, the sealed digest and the signing/DSSE facts.
/// Bounded by [`ROUTE_RESULT_MAX_BYTES`] (the core facts are always kept).
fn receipt_seal_result(
    route: &str,
    context: &ReceiptContext,
    idempotent: bool,
) -> serde_json::Value {
    let citations = context.citations.clone().unwrap_or_default();
    let evidence_count = citations.len();
    let result = serde_json::json!({
        "route": route,
        "receipt_id": context.receipt_id,
        "state": context.state,
        "receipt_path": context.receipt_path,
        "sealed_at": context.sealed_at,
        "sealed_digest": context.sealed_digest,
        "verdict": context.verdict,
        "evidence": context.evidence,
        "workflow_evidence": citations,
        "workflow_evidence_count": evidence_count,
        "idempotent": idempotent,
        "signing": context.signing.as_ref().map(|signing| serde_json::json!({
            "signed": signing.signed,
            "key_id": signing.key_id,
            "signature_valid": signing.signature_valid,
            "trusted": signing.trusted,
        })),
        "dsse": context.dsse.as_ref().map(|dsse| serde_json::json!({
            "signed": dsse.signed,
            "digest": dsse.digest,
            "path": dsse.path,
            "payload_type": dsse.payload_type,
        })),
    });
    if result.to_string().len() <= ROUTE_RESULT_MAX_BYTES {
        return result;
    }
    // Keep the facts a run timeline/receipt must carry even if the envelope metadata is huge.
    serde_json::json!({
        "route": route,
        "receipt_id": context.receipt_id,
        "sealed_at": context.sealed_at,
        "sealed_digest": context.sealed_digest,
        "verdict": context.verdict,
        "evidence": context.evidence,
        "workflow_evidence": context.citations.clone().unwrap_or_default(),
        "workflow_evidence_count": evidence_count,
        "idempotent": idempotent,
        "truncated": true,
    })
}

/// Build the B2 claim request from the `claim` route argument (the caller's words are copied
/// verbatim; the engine never invents an outcome, kind or truth condition).
///
/// A route argument is a string template, so a definition may carry the claim either as a JSON
/// object value (from a whole-string expression such as `{{inputs.claim}}`) or as JSON **text**
/// (the literal string form a definition file can carry); both name the same object.
fn claim_from_value(value: &serde_json::Value) -> Result<ReceiptClaimRequest, String> {
    let decoded;
    let value = match value {
        serde_json::Value::String(text) => {
            decoded = serde_json::from_str::<serde_json::Value>(text)
                .map_err(|error| format!("`claim` text is not JSON: {error}"))?;
            &decoded
        }
        other => other,
    };
    let Some(object) = value.as_object() else {
        return Err("`claim` must be a JSON object".to_string());
    };
    let string_field = |name: &str| -> Result<String, String> {
        match object.get(name).and_then(serde_json::Value::as_str) {
            Some(text) if !text.trim().is_empty() => Ok(text.to_string()),
            _ => Err(format!("`claim.{name}` must be a non-empty string")),
        }
    };
    let list_field = |name: &str| -> Result<Vec<String>, String> {
        match object.get(name) {
            None | Some(serde_json::Value::Null) => Ok(Vec::new()),
            Some(serde_json::Value::Array(rows)) => rows
                .iter()
                .map(|row| {
                    row.as_str()
                        .map(str::to_string)
                        .ok_or_else(|| format!("`claim.{name}` must contain strings"))
                })
                .collect(),
            Some(_) => Err(format!("`claim.{name}` must be an array of strings")),
        }
    };
    Ok(ReceiptClaimRequest {
        outcome: string_field("outcome")?,
        kind: string_field("kind")?,
        truth_condition: string_field("truth_condition")?,
        does: list_field("does")?,
        does_not: list_field("does_not")?,
        required_checks: list_field("required_checks")?,
    })
}

/// Parse the `entries` route argument: a comma-separated string or an array of scrap ids.
#[cfg(feature = "library")]
fn parse_entry_set(value: &serde_json::Value) -> Result<Vec<String>, String> {
    match value {
        serde_json::Value::String(text) => Ok(text
            .split(',')
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_string)
            .collect()),
        serde_json::Value::Array(rows) => {
            let mut entries = Vec::with_capacity(rows.len());
            for row in rows {
                let Some(id) = row.as_str() else {
                    return Err("`entries` must be an array of scrap ids".to_string());
                };
                if id.trim().is_empty() {
                    return Err("`entries` contains an empty id".to_string());
                }
                entries.push(id.trim().to_string());
            }
            Ok(entries)
        }
        _ => Err("`entries` must be a comma-separated string or an array of scrap ids".to_string()),
    }
}

/// Whether two library-root paths name the same directory (canonical when it exists).
#[cfg(feature = "library")]
fn same_path(left: &str, right: &str) -> bool {
    let normalize = |text: &str| {
        std::fs::canonicalize(Path::new(text))
            .map(|path| path.to_string_lossy().to_string())
            .unwrap_or_else(|_| text.trim_end_matches(['/', '\\']).to_string())
    };
    let left = normalize(left);
    let right = normalize(right);
    if cfg!(windows) {
        left.eq_ignore_ascii_case(&right)
    } else {
        left == right
    }
}

/// Truncate to a character count (never splits a UTF-8 sequence).
#[cfg(feature = "library")]
fn truncate_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Lowercase SHA-256 hex of bytes (the DSSE envelope digest).
fn sha256_bytes(bytes: &[u8]) -> String {
    use sha2::Digest as _;
    let mut hasher = sha2::Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}
