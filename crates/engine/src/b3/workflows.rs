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
use std::time::Duration;

use codedon_api::{
    WorkflowDefinitionErrorView, WorkflowDefinitionView, WorkflowDefinitionsResponse,
    WorkflowGateDecisionRequest, WorkflowGateView, WorkflowInputView, WorkflowOutputView,
    WorkflowResumeRequest, WorkflowRunRequest, WorkflowRunResponse, WorkflowRunView,
    WorkflowRunsQuery, WorkflowRunsResponse, WorkflowStepRunView, WorkflowStepView,
    WorkflowUnsafeStepView,
};
use codedon_jobs::check::{self, CheckKind};
use codedon_jobs::workflow::{
    self, GateStatus, NextAction, RunStatus, StepKind, StepOutcome, StepRun, StepStatus,
    ValidatedWorkflow, WorkflowMachine, WorkflowRun, WorkflowStep, build_receipt, load_definition,
    render_string, render_template, safe_run_relative, step_timeout,
};
use codedon_model::{EventType, JobPhase, Timestamp, WorkspaceId};
use codedon_storage::{ReadOnly, Write, WriteHandle};
use tokio::sync::Mutex as AsyncMutex;
use tracing::warn;

use crate::b3::checks::CheckService;
use crate::b3::jobs::JobService;
use crate::b3::now;

/// The definitions directory under the data directory (files are the only source; no route
/// accepts an operator-supplied definition).
pub const DEFINITIONS_DIR: &str = "definitions";
/// The run directory's parent under the data directory.
pub const RUNS_DIR: &str = "workflows";
/// The receipt file name inside a run directory.
pub const RECEIPT_FILE: &str = "receipt.json";
/// The largest notify document a step may write (one MiB, far below the response caps).
pub const NOTIFY_MAX_BYTES: usize = 1024 * 1024;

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

/// The engine-side workflow service.
pub struct WorkflowService {
    core: Arc<codedon_core::Core>,
    data_dir: PathBuf,
    writer: Option<WriteHandle>,
    jobs: Arc<JobService>,
    checks: Arc<CheckService>,
    active: AsyncMutex<BTreeMap<String, ActiveRun>>,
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
    ) -> Arc<Self> {
        Arc::new(Self {
            data_dir: PathBuf::from(core.data_dir().as_str()),
            core,
            writer,
            jobs,
            checks,
            active: AsyncMutex::new(BTreeMap::new()),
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
    pub async fn cancel(self: &Arc<Self>, id: &str) -> Result<WorkflowRunView, WorkflowRefusal> {
        let Some(mut active) = self.active.lock().await.remove(id) else {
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
            return Err(WorkflowRefusal::new(
                codedon_api::ErrorCode::InvalidRequest,
                "the run is not active in this engine session; restart it",
            ));
        };
        active.machine.cancel();
        self.finalise(id, &mut active).await;
        let record = self
            .stored_run(id)?
            .ok_or_else(|| WorkflowRefusal::from(codedon_api::ErrorCode::WorkflowRunNotFound))?;
        self.view_stored(&record)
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
            let gates = self.stored_gates(&record.id).unwrap_or_default();
            for mut gate in gates {
                if gate.status == GateStatus::Pending {
                    gate.status = GateStatus::Expired;
                    gate.decided_at = Some(now().format());
                    self.persist_gate_row(&gate).await;
                }
            }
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
            return;
        };
        loop {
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
                    let outcome = self.execute_step(&mut active, &definition).await;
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
                    return;
                }
                NextAction::Done { .. } => {
                    // A denied or expired gate no longer pauses the machine; fail its step before
                    // `finish()` so a run can never settle `succeeded` around an open gate.
                    let awaiting: Vec<(String, GateStatus, Option<String>)> = active
                        .machine
                        .run()
                        .steps
                        .iter()
                        .filter(|step| step.status == StepStatus::AwaitingGate)
                        .filter_map(|step| {
                            active
                                .machine
                                .gates()
                                .get(&step.id)
                                .map(|gate| (step.id.clone(), gate.status, gate.note.clone()))
                        })
                        .collect();
                    for (step_id, status, note) in awaiting {
                        if matches!(status, GateStatus::Denied | GateStatus::Expired) {
                            let detail = note.unwrap_or_else(|| {
                                if status == GateStatus::Expired {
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
    ) -> StepOutcome {
        let context = active.machine.context(Some(step.id.as_str()));
        match step.kind {
            StepKind::Command | StepKind::Tool => {
                self.run_command_step(active, step, &context).await
            }
            StepKind::Check => self.run_check_step(active, step).await,
            StepKind::Route => self.run_route_step(active, step, &context).await,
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
        let wait = timeout + Duration::from_secs(20);
        let Some(row) = self.jobs.wait_for(&job.id, wait).await else {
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
                            "status": result.status,
                            "errors": result.summary.errors,
                            "warnings": result.summary.warnings,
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
                    Ok(job) => match self.jobs.wait_for(&job.id, Duration::from_secs(90)).await {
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
                    },
                    Err(_) => StepOutcome::Failed {
                        note: "the git status job could not be admitted".to_string(),
                        exit_code: None,
                    },
                }
            }
            other => {
                let _ = context;
                StepOutcome::Skipped {
                    note: format!(
                        "route `{other}` is allowlisted but needs its phase's store (receipts/library); \
                         skipped in this engine session"
                    ),
                }
            }
        }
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
        let _ = run_id;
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
