//! The workflow run's own executed steps as B2 evidence (the `workflow` imported source).
//!
//! A run that sealed a receipt used to be unable to cite its own steps: the B2 import vocabulary
//! was `ci`/`terminal`/`computer_use` only, so "step 3 exited 0" was a timeline fact, never
//! evidence. This module builds the missing bridge: it reads the run's **durable step rows** (never
//! prose, never the run's definition alone), hashes the step's observed log and its artifact files,
//! and emits bounded `workflow` import records for [`crate::receipts::ReceiptStore::collect`].
//!
//! The rules are deliberately strict, because a receipt that cites its own run must not launder a
//! broken run into a pass:
//!
//! * only a **succeeded** step can become evidence; a `skipped` step (an optional tool that did not
//!   run, a refused optional step) or a `failed`/`cancelled`/`interrupted` step is a typed refusal —
//!   the seal does not quietly drop it from the cited set;
//! * a succeeded step must still carry what it claims: the redacted argv (command/tool), the check
//!   result's output digest (check), the route id (route) or the written path (notify);
//! * every declared artifact must still exist and hash, bounded in count and per-file size;
//! * the run log must still be readable (it carries the truncation marker when the log cap was
//!   crossed, so the record can say `output_truncated`);
//! * the whole set is bounded ([`crate::receipts::collect::WORKFLOW_EVIDENCE_MAX_RECORDS`]).
//!
//! The tier is decided by the producer path in [`crate::receipts::collect::workflow_executor_tier`]:
//! T2 for an engine-executed argv/check (the codedon runner observed the child itself), T3 for a
//! product route/notify action (the product reports its own success).

use std::path::{Path, PathBuf};

use codedon_jobs::workflow::{
    StepKind, StepRun, StepStatus, ValidatedWorkflow, WorkflowRun, WorkflowStep,
};
use codedon_model::{JobId, Timestamp};
use serde_json::{Value, json};
use sha2::Digest as _;

use crate::receipts::collect::{
    WORKFLOW_ARTIFACTS_MAX, WORKFLOW_EVIDENCE_MAX_RECORDS, workflow_evidence_id,
    workflow_executor_tier,
};

/// The largest artifact a workflow evidence record may cite by digest (the bytes are hashed, never
/// copied into the receipt; the cap bounds the work one seal can do).
pub const MAX_EVIDENCE_ARTIFACT_BYTES: u64 = 64 * 1024 * 1024;

/// Why a run's steps could not be converted into evidence. The seal turns this into a typed refusal
/// (`StepOutcome::Refused`) and creates no receipt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowEvidenceRefusal {
    /// The stable refusal code (`workflow_evidence_step_skipped`, …).
    pub code: &'static str,
    /// The step the refusal is about, when there is one.
    pub step: Option<String>,
    /// The user-facing sentence.
    pub note: String,
}

impl WorkflowEvidenceRefusal {
    fn new(code: &'static str, step: impl Into<String>, note: impl Into<String>) -> Self {
        Self {
            code,
            step: Some(step.into()),
            note: note.into(),
        }
    }
}

/// The built evidence: the import rows handed to B2 and the bounded citations the seal step result
/// (and therefore the run timeline) records.
#[derive(Debug, Clone, Default)]
pub struct WorkflowEvidence {
    /// The `source: "workflow"` import rows, in run step order.
    pub rows: Vec<Value>,
    /// One bounded citation per row: step, evidence id, executor, tier, status and digests.
    pub citations: Vec<Value>,
}

/// The paths/ids one evidence record is built against (bundled so the builder signature stays
/// small).
struct RecordContext<'a> {
    data_dir: &'a Path,
    run_dir: &'a Path,
    root: &'a Path,
    run_id: &'a str,
    workflow_id: &'a str,
}

/// Build the evidence records for a run's executed steps.
///
/// `self_step` is the `receipt.seal` step currently executing (its row is `running`; it is not
/// evidence for the receipt it is creating). Steps that have not executed yet are ignored, and a
/// citable step in any terminal state other than `succeeded` is a refusal.
pub fn collect_workflow_evidence(
    run: &WorkflowRun,
    workflow: &ValidatedWorkflow,
    data_dir: &Path,
    run_dir: &Path,
    root: &Path,
    self_step: &str,
) -> Result<WorkflowEvidence, WorkflowEvidenceRefusal> {
    let context = RecordContext {
        data_dir,
        run_dir,
        root,
        run_id: &run.id,
        workflow_id: &workflow.definition.id,
    };
    let mut built = WorkflowEvidence::default();
    for row in &run.steps {
        if row.id == self_step {
            continue;
        }
        let Some(definition) = workflow.step(&row.id) else {
            return Err(WorkflowEvidenceRefusal::new(
                "workflow_evidence_step_unknown",
                row.id.clone(),
                format!(
                    "the run has a step row `{}` that the definition does not name",
                    row.id
                ),
            ));
        };
        let Some(executor) = citable_executor(definition) else {
            // A gate is an approval, not evidence: it is the run's durable decision row.
            continue;
        };
        match row.status {
            StepStatus::Succeeded => {}
            StepStatus::Skipped => {
                return Err(WorkflowEvidenceRefusal::new(
                    "workflow_evidence_step_skipped",
                    row.id.clone(),
                    format!(
                        "step `{}` was skipped ({}); a skipped step did not execute and cannot be \
                         cited as evidence — remove it, make it required, or seal an explicit \
                         evidence set",
                        row.id,
                        row.note.as_deref().unwrap_or("no note")
                    ),
                ));
            }
            StepStatus::Failed | StepStatus::Cancelled | StepStatus::Interrupted => {
                return Err(WorkflowEvidenceRefusal::new(
                    "workflow_evidence_step_failed",
                    row.id.clone(),
                    format!(
                        "step `{}` settled {} ({}); a run whose own step did not succeed cannot be \
                         cited as evidence",
                        row.id,
                        row.status.as_str(),
                        row.note.as_deref().unwrap_or("no note")
                    ),
                ));
            }
            // Not executed yet (or paused): not evidence, and not a refusal.
            StepStatus::Pending | StepStatus::Running | StepStatus::AwaitingGate => continue,
        }
        if built.rows.len() >= WORKFLOW_EVIDENCE_MAX_RECORDS {
            return Err(WorkflowEvidenceRefusal::new(
                "workflow_evidence_too_many_steps",
                row.id.clone(),
                format!(
                    "the run has more than {WORKFLOW_EVIDENCE_MAX_RECORDS} executable steps; split \
                     the run or seal explicit evidence"
                ),
            ));
        }
        let record = step_record(row, definition, executor, &context)?;
        let index = built.rows.len() + 1;
        let evidence_id = workflow_evidence_id(index, &row.id);
        let tier = workflow_executor_tier(executor)
            .map(|(tier, _)| tier.as_str())
            .unwrap_or("T4");
        // The citation is what the run timeline shows; it carries the ids/digests, bounded so a
        // 64-step run still fits the step-result cap (the full digests live in the receipt).
        let artifact_digests: Vec<Value> = record
            .get("artifacts")
            .and_then(Value::as_array)
            .map(|rows| {
                rows.iter()
                    .take(4)
                    .map(|artifact| artifact.get("sha256").cloned().unwrap_or(Value::Null))
                    .collect()
            })
            .unwrap_or_default();
        let artifact_count = record
            .get("artifacts")
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        built.citations.push(json!({
            "step": row.id.clone(),
            "evidence_id": evidence_id,
            "executor": executor,
            "tier": tier,
            "status": "passed",
            "log_sha256": record.get("log_sha256").cloned().unwrap_or(Value::Null),
            "result_sha256": record.get("result_sha256").cloned().unwrap_or(Value::Null),
            "artifact_digests": artifact_digests,
            "artifact_count": artifact_count,
        }));
        built.rows.push(record);
    }
    Ok(built)
}

/// The executor string a step kind contributes to evidence, or `None` for a gate.
fn citable_executor(step: &WorkflowStep) -> Option<&'static str> {
    match step.kind {
        StepKind::Command => Some("command"),
        StepKind::Tool => Some("tool"),
        StepKind::Check => Some("check"),
        StepKind::Route => Some("route"),
        StepKind::Notify => Some("notify"),
        StepKind::Gate => None,
    }
}

fn now_text() -> String {
    crate::b3::now().format()
}

fn result_of(row: &StepRun) -> &Value {
    row.result.as_ref().unwrap_or(&Value::Null)
}

fn result_digest(row: &StepRun) -> String {
    let bytes = serde_json::to_vec(result_of(row)).unwrap_or_default();
    hex::encode(sha2::Sha256::digest(&bytes))
}

fn duration_ms(row: &StepRun) -> Option<u64> {
    let started = row
        .started_at
        .as_deref()
        .and_then(|text| Timestamp::parse(text).ok())?;
    let finished = row
        .finished_at
        .as_deref()
        .and_then(|text| Timestamp::parse(text).ok())?;
    let delta = finished
        .as_unix_millis()
        .saturating_sub(started.as_unix_millis());
    Some(u64::try_from(delta.max(0)).unwrap_or(0))
}

/// Read a job log (bounded by the log cap itself) and return its SHA-256 plus whether it carries the
/// truncation marker.
fn log_digest(path: &Path) -> Option<(String, bool)> {
    let bytes = std::fs::read(path).ok()?;
    let truncated = bytes.starts_with(codedon_jobs::log::TRUNCATION_MARKER.as_bytes());
    Some((hex::encode(sha2::Sha256::digest(&bytes)), truncated))
}

fn relative_to(base: &Path, path: &Path) -> Option<String> {
    let base = base.canonicalize().ok()?;
    let path = path.canonicalize().ok()?;
    let relative = path.strip_prefix(base).ok()?;
    Some(relative.to_string_lossy().replace('\\', "/"))
}

fn artifacts_of(
    row: &StepRun,
    run_dir: &Path,
    root: &Path,
) -> Result<Vec<Value>, WorkflowEvidenceRefusal> {
    if row.produces.len() > WORKFLOW_ARTIFACTS_MAX {
        return Err(WorkflowEvidenceRefusal::new(
            "workflow_evidence_artifacts_too_many",
            row.id.clone(),
            format!(
                "step `{}` produced {} artifacts (at most {WORKFLOW_ARTIFACTS_MAX} can be cited)",
                row.id,
                row.produces.len()
            ),
        ));
    }
    let mut artifacts = Vec::with_capacity(row.produces.len());
    for path in &row.produces {
        let native = PathBuf::from(path);
        let metadata = match std::fs::metadata(&native) {
            Ok(metadata) if metadata.is_file() => metadata,
            Ok(_) => {
                return Err(WorkflowEvidenceRefusal::new(
                    "workflow_evidence_artifact_missing",
                    row.id.clone(),
                    format!("artifact `{path}` is no longer a regular file"),
                ));
            }
            Err(error) => {
                return Err(WorkflowEvidenceRefusal::new(
                    "workflow_evidence_artifact_missing",
                    row.id.clone(),
                    format!("artifact `{path}` is no longer readable: {error}"),
                ));
            }
        };
        if metadata.len() > MAX_EVIDENCE_ARTIFACT_BYTES {
            return Err(WorkflowEvidenceRefusal::new(
                "workflow_evidence_artifact_too_large",
                row.id.clone(),
                format!(
                    "artifact `{path}` is {} bytes (at most {MAX_EVIDENCE_ARTIFACT_BYTES} can be \
                     cited by digest)",
                    metadata.len()
                ),
            ));
        }
        let (scope, relative) = if let Some(relative) = relative_to(run_dir, &native) {
            ("run", relative)
        } else if let Some(relative) = relative_to(root, &native) {
            ("workspace", relative)
        } else {
            return Err(WorkflowEvidenceRefusal::new(
                "workflow_evidence_artifact_unconfined",
                row.id.clone(),
                format!("artifact `{path}` is outside the run directory and the workspace"),
            ));
        };
        let Some(sha256) = codedon_core::stage::sha256_file(&native) else {
            return Err(WorkflowEvidenceRefusal::new(
                "workflow_evidence_artifact_missing",
                row.id.clone(),
                format!("artifact `{path}` could not be hashed"),
            ));
        };
        artifacts.push(json!({
            "scope": scope,
            "path": relative,
            "sha256": sha256,
            "bytes": metadata.len(),
        }));
    }
    Ok(artifacts)
}

fn step_record(
    row: &StepRun,
    definition: &WorkflowStep,
    executor: &'static str,
    context: &RecordContext<'_>,
) -> Result<Value, WorkflowEvidenceRefusal> {
    let result = result_of(row);
    let mut argv: Vec<String> = Vec::new();
    let mut log_sha256: Option<String> = None;
    let mut log_truncated = false;
    let mut route: Option<String> = None;
    let mut path: Option<String> = None;
    let mut check_kind: Option<String> = None;
    match executor {
        "command" | "tool" => {
            argv = result
                .get("argv")
                .and_then(Value::as_array)
                .map(|tokens| {
                    tokens
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            if argv.is_empty() {
                return Err(WorkflowEvidenceRefusal::new(
                    "workflow_evidence_step_invalid",
                    row.id.clone(),
                    format!(
                        "step `{}` succeeded without recording its argv; it cannot be cited",
                        row.id
                    ),
                ));
            }
            let job = result
                .get("job")
                .and_then(Value::as_str)
                .and_then(|text| JobId::parse(text).ok())
                .ok_or_else(|| {
                    WorkflowEvidenceRefusal::new(
                        "workflow_evidence_step_invalid",
                        row.id.clone(),
                        format!(
                            "step `{}` succeeded without a job id; its log cannot be cited",
                            row.id
                        ),
                    )
                })?;
            let log_path = codedon_jobs::log::log_path(context.data_dir, &job);
            let Some((digest, truncated)) = log_digest(&log_path) else {
                return Err(WorkflowEvidenceRefusal::new(
                    "workflow_evidence_log_missing",
                    row.id.clone(),
                    format!(
                        "step `{}`'s job log `{}` is no longer readable; the run cannot be cited \
                         as evidence",
                        row.id,
                        log_path.display()
                    ),
                ));
            };
            log_sha256 = Some(digest);
            log_truncated = truncated;
        }
        "check" => {
            check_kind = result
                .get("kind")
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| definition.check.as_ref().map(|check| check.kind.clone()));
            let Some(digest) = result.get("output_sha256").and_then(Value::as_str) else {
                return Err(WorkflowEvidenceRefusal::new(
                    "workflow_evidence_log_missing",
                    row.id.clone(),
                    format!(
                        "step `{}` succeeded without a check output digest; the run cannot be cited \
                         as evidence",
                        row.id
                    ),
                ));
            };
            log_sha256 = Some(digest.to_string());
            log_truncated = result
                .get("truncated")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            argv = result
                .get("argv")
                .and_then(Value::as_array)
                .map(|tokens| {
                    tokens
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
        }
        "route" => {
            route = result
                .get("route")
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| definition.route.as_ref().map(|route| route.id.clone()));
            if route.is_none() {
                return Err(WorkflowEvidenceRefusal::new(
                    "workflow_evidence_step_invalid",
                    row.id.clone(),
                    format!(
                        "step `{}` succeeded without recording its route; it cannot be cited",
                        row.id
                    ),
                ));
            }
        }
        "notify" => {
            path = result
                .get("path")
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| definition.notify.as_ref().map(|notify| notify.path.clone()));
            if path.is_none() {
                return Err(WorkflowEvidenceRefusal::new(
                    "workflow_evidence_step_invalid",
                    row.id.clone(),
                    format!(
                        "step `{}` succeeded without recording its path; it cannot be cited",
                        row.id
                    ),
                ));
            }
        }
        other => {
            return Err(WorkflowEvidenceRefusal::new(
                "workflow_evidence_step_invalid",
                row.id.clone(),
                format!("executor `{other}` has no evidence shape"),
            ));
        }
    }
    let artifacts = artifacts_of(row, context.run_dir, context.root)?;
    let captured_at = row
        .finished_at
        .clone()
        .or_else(|| row.started_at.clone())
        .unwrap_or_else(now_text);
    Ok(json!({
        "source": "workflow",
        "run": context.run_id,
        "workflow": context.workflow_id,
        "step": row.id,
        "executor": executor,
        "route": route,
        "path": path,
        "check_kind": check_kind,
        "status": "passed",
        "exit_code": row.exit_code,
        "argv": argv,
        "log_sha256": log_sha256,
        "result_sha256": result_digest(row),
        "output_truncated": log_truncated || result.get("truncated").and_then(Value::as_bool).unwrap_or(false),
        "duration_ms": duration_ms(row),
        "artifacts": artifacts,
        "captured_at": captured_at,
    }))
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use codedon_jobs::workflow::{
        CheckBlock, CommandBlock, NotifyBlock, RouteBlock, RunStatus, StepKind, StepRun,
        StepStatus, ValidatedWorkflow, WorkflowDefinition, WorkflowRun, WorkflowStep,
    };
    use codedon_model::JobId;
    use serde_json::json;

    use super::collect_workflow_evidence;

    const START: &str = "2026-12-03T12:00:00.000Z";
    const END: &str = "2026-12-03T12:00:02.500Z";

    fn step_run(id: &str, status: StepStatus) -> StepRun {
        StepRun {
            id: id.to_string(),
            status,
            started_at: Some(START.to_string()),
            finished_at: Some(END.to_string()),
            exit_code: None,
            note: None,
            produces: Vec::new(),
            result: None,
            attempt: 1,
        }
    }

    fn definition_step(id: &str, kind: StepKind) -> WorkflowStep {
        let (command, route, notify, check) = match kind {
            StepKind::Command | StepKind::Tool => (
                Some(CommandBlock {
                    argv: vec!["cargo".to_string(), "--version".to_string()],
                    cwd: None,
                    detect: Vec::new(),
                }),
                None,
                None,
                None,
            ),
            StepKind::Route => (
                None,
                Some(RouteBlock {
                    id: "git.status".to_string(),
                    args: BTreeMap::new(),
                }),
                None,
                None,
            ),
            StepKind::Notify => (
                None,
                None,
                Some(NotifyBlock {
                    render: "summary".to_string(),
                    path: "summary.md".to_string(),
                    sources: BTreeMap::new(),
                }),
                None,
            ),
            StepKind::Check => (
                None,
                None,
                None,
                Some(CheckBlock {
                    kind: "test".to_string(),
                    package: None,
                    deny_warnings: false,
                }),
            ),
            StepKind::Gate => (None, None, None, None),
        };
        WorkflowStep {
            id: id.to_string(),
            kind,
            label: None,
            needs: Vec::new(),
            timeout_s: None,
            optional: false,
            resume: Default::default(),
            produces: Vec::new(),
            command,
            route,
            notify,
            check,
            gate: None,
            args: BTreeMap::new(),
            env: BTreeMap::new(),
        }
    }

    fn validated(steps: Vec<WorkflowStep>) -> ValidatedWorkflow {
        ValidatedWorkflow {
            definition: WorkflowDefinition {
                schema: "workflow/2".to_string(),
                id: "evidence-proof".to_string(),
                name: "Evidence proof".to_string(),
                description: None,
                inputs: Vec::new(),
                steps: steps.clone(),
                outputs: Vec::new(),
                confirm: None,
                notes: Vec::new(),
            },
            definition_sha256: "a".repeat(64),
            order: steps.iter().map(|step| step.id.clone()).collect(),
            ancestors: BTreeMap::<String, BTreeSet<String>>::new(),
        }
    }

    fn run_with(steps: Vec<StepRun>) -> WorkflowRun {
        WorkflowRun {
            id: "run-0192f3c4a5b6789abcdef012345678ab".to_string(),
            workflow: "evidence-proof".to_string(),
            definition_sha256: "a".repeat(64),
            status: RunStatus::Running,
            inputs: json!({"root": "workspace:test"}),
            created_at: START.to_string(),
            started_at: Some(START.to_string()),
            finished_at: None,
            job_id: None,
            resumed_from: None,
            resume_mode: None,
            steps,
            error: None,
        }
    }

    fn succeeded_command(
        data: &tempfile::TempDir,
        run_dir: &std::path::Path,
    ) -> (JobId, StepRun, std::path::PathBuf) {
        let job = JobId::mint();
        let log_path = codedon_jobs::log::log_path(data.path(), &job);
        std::fs::create_dir_all(log_path.parent().expect("log parent")).expect("log dir");
        std::fs::write(&log_path, "[stdout] cargo 1.99.0\n[stderr] \n").expect("log");
        let artifact = run_dir.join("summary.md");
        std::fs::write(&artifact, "# summary\n").expect("artifact");
        let mut row = step_run("probe", StepStatus::Succeeded);
        row.exit_code = Some(0);
        row.result = Some(json!({
            "argv": ["cargo", "--version"],
            "job": job.as_str(),
            "exit_code": 0,
        }));
        row.produces = vec![artifact.to_string_lossy().to_string()];
        (job, row, artifact)
    }

    #[test]
    fn a_command_step_becomes_a_bounded_workflow_record_with_digests() {
        let data = tempfile::tempdir().expect("data dir");
        let run_dir = data.path().join("workflows").join("run-1");
        let root = data.path().join("workspace");
        std::fs::create_dir_all(&run_dir).expect("run dir");
        std::fs::create_dir_all(&root).expect("root");
        let (job, row, artifact) = succeeded_command(&data, &run_dir);
        let run = run_with(vec![row]);
        let workflow = validated(vec![definition_step("probe", StepKind::Command)]);
        let built =
            collect_workflow_evidence(&run, &workflow, data.path(), &run_dir, &root, "seal")
                .expect("evidence");
        assert_eq!(built.rows.len(), 1);
        let record = &built.rows[0];
        assert_eq!(record["source"], json!("workflow"));
        assert_eq!(record["executor"], json!("command"));
        assert_eq!(record["step"], json!("probe"));
        assert_eq!(record["status"], json!("passed"));
        assert_eq!(record["argv"], json!(["cargo", "--version"]));
        assert_eq!(record["log_sha256"].as_str().expect("log digest").len(), 64);
        assert_eq!(
            record["result_sha256"]
                .as_str()
                .expect("result digest")
                .len(),
            64
        );
        let artifacts = record["artifacts"].as_array().expect("artifacts");
        assert_eq!(artifacts.len(), 1);
        assert_eq!(artifacts[0]["scope"], json!("run"));
        assert_eq!(artifacts[0]["path"], json!("summary.md"));
        assert_eq!(
            artifacts[0]["sha256"]
                .as_str()
                .expect("artifact digest")
                .len(),
            64
        );
        assert_eq!(record["captured_at"], json!(END));
        let citations = &built.citations;
        assert_eq!(citations.len(), 1);
        assert_eq!(citations[0]["step"], json!("probe"));
        assert_eq!(
            citations[0]["evidence_id"],
            json!("ev_workflow_1_probe"),
            "the citation names the id the store will mint"
        );
        assert_eq!(citations[0]["tier"], json!("T2"));
        assert_eq!(citations[0]["artifact_count"], json!(1));
        // The log file the record cites exists at the path the engine recorded.
        assert!(codedon_jobs::log::log_path(data.path(), &job).is_file());
        assert!(artifact.is_file());
    }

    #[test]
    fn a_skipped_or_failed_step_is_a_typed_refusal_not_evidence() {
        let data = tempfile::tempdir().expect("data dir");
        let run_dir = data.path().join("workflows").join("run-1");
        let root = data.path().join("workspace");
        std::fs::create_dir_all(&run_dir).expect("run dir");
        std::fs::create_dir_all(&root).expect("root");
        let workflow = validated(vec![definition_step("probe", StepKind::Command)]);

        let mut skipped = step_run("probe", StepStatus::Skipped);
        skipped.note = Some("tool is not available".to_string());
        let refusal = collect_workflow_evidence(
            &run_with(vec![skipped]),
            &workflow,
            data.path(),
            &run_dir,
            &root,
            "seal",
        )
        .expect_err("skipped step refuses");
        assert_eq!(refusal.code, "workflow_evidence_step_skipped");
        assert!(refusal.note.contains("did not execute"));

        let failure = collect_workflow_evidence(
            &run_with(vec![step_run("probe", StepStatus::Failed)]),
            &workflow,
            data.path(),
            &run_dir,
            &root,
            "seal",
        )
        .expect_err("failed step refuses");
        assert_eq!(failure.code, "workflow_evidence_step_failed");
    }

    #[test]
    fn a_missing_artifact_or_log_is_a_typed_refusal() {
        let data = tempfile::tempdir().expect("data dir");
        let run_dir = data.path().join("workflows").join("run-1");
        let root = data.path().join("workspace");
        std::fs::create_dir_all(&run_dir).expect("run dir");
        std::fs::create_dir_all(&root).expect("root");
        let workflow = validated(vec![definition_step("probe", StepKind::Command)]);

        let (_, mut row, artifact) = succeeded_command(&data, &run_dir);
        std::fs::remove_file(&artifact).expect("remove artifact");
        let refusal = collect_workflow_evidence(
            &run_with(vec![row.clone()]),
            &workflow,
            data.path(),
            &run_dir,
            &root,
            "seal",
        )
        .expect_err("missing artifact refuses");
        assert_eq!(refusal.code, "workflow_evidence_artifact_missing");

        row.produces.clear();
        std::fs::remove_file(codedon_jobs::log::log_path(
            data.path(),
            &JobId::parse(
                row.result.as_ref().expect("result")["job"]
                    .as_str()
                    .expect("job"),
            )
            .expect("job id"),
        ))
        .expect("remove log");
        let refusal = collect_workflow_evidence(
            &run_with(vec![row]),
            &workflow,
            data.path(),
            &run_dir,
            &root,
            "seal",
        )
        .expect_err("missing log refuses");
        assert_eq!(refusal.code, "workflow_evidence_log_missing");
    }

    #[test]
    fn gates_pending_steps_and_the_sealing_step_are_not_evidence() {
        let data = tempfile::tempdir().expect("data dir");
        let run_dir = data.path().join("workflows").join("run-1");
        let root = data.path().join("workspace");
        std::fs::create_dir_all(&run_dir).expect("run dir");
        std::fs::create_dir_all(&root).expect("root");
        let workflow = validated(vec![
            definition_step("review", StepKind::Gate),
            definition_step("later", StepKind::Command),
            definition_step("seal", StepKind::Route),
        ]);
        let mut gate = step_run("review", StepStatus::Succeeded);
        gate.result = Some(json!({"gate": "gate-1", "status": "approved"}));
        let pending = step_run("later", StepStatus::Pending);
        let mut sealing = step_run("seal", StepStatus::Running);
        sealing.result = None;
        let built = collect_workflow_evidence(
            &run_with(vec![gate, pending, sealing]),
            &workflow,
            data.path(),
            &run_dir,
            &root,
            "seal",
        )
        .expect("nothing to cite");
        assert!(built.rows.is_empty());
        assert!(built.citations.is_empty());
    }
}
