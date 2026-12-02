//! Phase B3 commands — thin proxies to `/v1/jobs`, `/v1/checks`, `/v1/workflows` and `/v1/stages`.
//!
//! The engine owns every rule (admission, the state machine, the gate binding, the apply
//! preconditions). This layer validates nothing about the data: it forwards ids/queries and maps
//! the engine's error envelope into [`ShellError`]. The webview never sees the bearer token.

use tauri::State;

use codedon_api::{
    CheckListQuery, CheckListResponse, CheckRequest, CheckResultView, CheckStartResponse,
    JobCancelResponse, JobListQuery, JobListResponse, JobLogChunk, JobLogQuery, JobRetryResponse,
    JobView, StageApplyRequest, StageApplyResponse, StageCreateRequest, StageDiffQuery,
    StageDiffResponse, StageDiscardResponse, StageListResponse, StageProbeResponse,
    StageRefreshResponse, StageView, WorkflowDefinitionsResponse, WorkflowGateDecisionRequest,
    WorkflowResumeRequest, WorkflowRunRequest, WorkflowRunResponse, WorkflowRunsQuery,
    WorkflowRunsResponse, WorkflowRunView,
};

use crate::commands::CommandResult;
use crate::commands::app::AppState;
use crate::error::ShellError;

fn pairs<I, S>(items: I) -> Vec<(String, String)>
where
    I: IntoIterator<Item = (S, Option<String>)>,
    S: Into<String>,
{
    items
        .into_iter()
        .filter_map(|(name, value)| {
            value
                .filter(|value| !value.is_empty())
                .map(|value| (name.into(), value))
        })
        .collect()
}

// ── jobs ─────────────────────────────────────────────────────────────────────────────────────

/// `jobs_list` — the durable job page, newest first.
#[tauri::command]
pub async fn jobs_list(
    state: State<'_, AppState>,
    query: JobListQuery,
) -> CommandResult<JobListResponse> {
    let client = state.client().await?;
    let mut params = pairs([
        ("status", query.status.clone()),
        ("kind", query.kind.clone()),
        ("after", query.after.clone()),
    ]);
    if let Some(limit) = query.limit {
        params.push(("limit".to_string(), limit.to_string()));
    }
    client
        .get_json("/v1/jobs", &params)
        .await
        .map_err(ShellError::from)
}

/// `job_get` — one durable row (redacted argv, log meta, limits).
#[tauri::command]
pub async fn job_get(state: State<'_, AppState>, id: String) -> CommandResult<JobView> {
    let client = state.client().await?;
    client
        .get_json(&format!("/v1/jobs/{id}"), &[])
        .await
        .map_err(ShellError::from)
}

/// `job_cancel` — request cancellation (the engine commits the flag before signalling).
#[tauri::command]
pub async fn job_cancel(state: State<'_, AppState>, id: String) -> CommandResult<JobCancelResponse> {
    let client = state.client().await?;
    client
        .post_json(&format!("/v1/jobs/{id}/cancel"), &serde_json::json!({}))
        .await
        .map_err(ShellError::from)
}

/// `job_retry` — submit a new job from the stored argv/cwd (refused when unsafe).
#[tauri::command]
pub async fn job_retry(state: State<'_, AppState>, id: String) -> CommandResult<JobRetryResponse> {
    let client = state.client().await?;
    client
        .post_json(&format!("/v1/jobs/{id}/retry"), &serde_json::json!({}))
        .await
        .map_err(ShellError::from)
}

/// `job_log_chunk` — `GET /v1/jobs/{id}/log` with the offset/line controls.
#[tauri::command]
pub async fn job_log_chunk(
    state: State<'_, AppState>,
    id: String,
    query: JobLogQuery,
) -> CommandResult<JobLogChunk> {
    let client = state.client().await?;
    let mut params: Vec<(String, String)> = Vec::new();
    if let Some(offset) = query.offset {
        params.push(("offset".to_string(), offset.to_string()));
    }
    if let Some(max) = query.max {
        params.push(("max".to_string(), max.to_string()));
    }
    if let Some(lines) = query.lines {
        params.push(("lines".to_string(), lines.to_string()));
    }
    client
        .get_json(&format!("/v1/jobs/{id}/log"), &params)
        .await
        .map_err(ShellError::from)
}

// ── checks ───────────────────────────────────────────────────────────────────────────────────

/// `checks_start` — submit a cargo check (202) or answer from the 30 s cache.
#[tauri::command]
pub async fn checks_start(
    state: State<'_, AppState>,
    request: CheckRequest,
) -> CommandResult<CheckStartResponse> {
    let client = state.client().await?;
    client
        .post_json("/v1/checks", &request)
        .await
        .map_err(ShellError::from)
}

/// `checks_list` — the finished `check-result/1` records, newest first.
#[tauri::command]
pub async fn checks_list(
    state: State<'_, AppState>,
    query: CheckListQuery,
) -> CommandResult<CheckListResponse> {
    let client = state.client().await?;
    let mut params = pairs([("root", query.root.clone())]);
    if let Some(limit) = query.limit {
        params.push(("limit".to_string(), limit.to_string()));
    }
    client
        .get_json("/v1/checks", &params)
        .await
        .map_err(ShellError::from)
}

/// `check_get` — one check record.
#[tauri::command]
pub async fn check_get(state: State<'_, AppState>, id: String) -> CommandResult<CheckResultView> {
    let client = state.client().await?;
    client
        .get_json(&format!("/v1/checks/{id}"), &[])
        .await
        .map_err(ShellError::from)
}

// ── workflows ───────────────────────────────────────────────────────────────────────────────

/// `workflows_list` — the installed definitions (valid and invalid, every error).
#[tauri::command]
pub async fn workflows_list(
    state: State<'_, AppState>,
) -> CommandResult<WorkflowDefinitionsResponse> {
    let client = state.client().await?;
    client
        .get_json("/v1/workflows", &[])
        .await
        .map_err(ShellError::from)
}

/// `workflow_run` — start a run from a file definition (the engine validates the DAG).
#[tauri::command]
pub async fn workflow_run(
    state: State<'_, AppState>,
    id: String,
    request: WorkflowRunRequest,
) -> CommandResult<WorkflowRunResponse> {
    let client = state.client().await?;
    client
        .post_json(&format!("/v1/workflows/{id}/run"), &request)
        .await
        .map_err(ShellError::from)
}

/// `workflow_runs` — the run page.
#[tauri::command]
pub async fn workflow_runs(
    state: State<'_, AppState>,
    query: WorkflowRunsQuery,
) -> CommandResult<WorkflowRunsResponse> {
    let client = state.client().await?;
    let mut params = pairs([
        ("status", query.status.clone()),
        ("workflow", query.workflow.clone()),
    ]);
    if let Some(limit) = query.limit {
        params.push(("limit".to_string(), limit.to_string()));
    }
    client
        .get_json("/v1/workflows/runs", &params)
        .await
        .map_err(ShellError::from)
}

/// `workflow_run_get` — one run with its steps and gates.
#[tauri::command]
pub async fn workflow_run_get(
    state: State<'_, AppState>,
    id: String,
) -> CommandResult<WorkflowRunView> {
    let client = state.client().await?;
    client
        .get_json(&format!("/v1/workflows/runs/{id}"), &[])
        .await
        .map_err(ShellError::from)
}

/// `workflow_run_cancel` — cancel an active run.
#[tauri::command]
pub async fn workflow_run_cancel(
    state: State<'_, AppState>,
    id: String,
) -> CommandResult<WorkflowRunView> {
    let client = state.client().await?;
    client
        .post_json(
            &format!("/v1/workflows/runs/{id}/cancel"),
            &serde_json::json!({}),
        )
        .await
        .map_err(ShellError::from)
}

/// `workflow_run_resume` — resume an interrupted run (safe steps only unless `restart`).
#[tauri::command]
pub async fn workflow_run_resume(
    state: State<'_, AppState>,
    id: String,
    request: WorkflowResumeRequest,
) -> CommandResult<WorkflowRunResponse> {
    let client = state.client().await?;
    client
        .post_json(&format!("/v1/workflows/runs/{id}/resume"), &request)
        .await
        .map_err(ShellError::from)
}

/// `workflow_gate_decide` — approve or deny the durable gate (a deny needs a note).
#[tauri::command]
pub async fn workflow_gate_decide(
    state: State<'_, AppState>,
    id: String,
    gate: String,
    request: WorkflowGateDecisionRequest,
) -> CommandResult<WorkflowRunView> {
    let client = state.client().await?;
    client
        .post_json(
            &format!("/v1/workflows/runs/{id}/gates/{gate}"),
            &request,
        )
        .await
        .map_err(ShellError::from)
}

// ── stages ──────────────────────────────────────────────────────────────────────────────────

/// `stages_list` — the staged-workspace index with the measured tier.
#[tauri::command]
pub async fn stages_list(state: State<'_, AppState>) -> CommandResult<StageListResponse> {
    let client = state.client().await?;
    client
        .get_json("/v1/stages", &[])
        .await
        .map_err(ShellError::from)
}

/// `stage_create` — create a stage for a trusted workspace.
#[tauri::command]
pub async fn stage_create(
    state: State<'_, AppState>,
    request: StageCreateRequest,
) -> CommandResult<StageView> {
    let client = state.client().await?;
    client
        .post_json("/v1/stages", &request)
        .await
        .map_err(ShellError::from)
}

/// `stage_get` — one stage (its `changed` counter converges from the manifest).
#[tauri::command]
pub async fn stage_get(state: State<'_, AppState>, id: String) -> CommandResult<StageView> {
    let client = state.client().await?;
    client
        .get_json(&format!("/v1/stages/{id}"), &[])
        .await
        .map_err(ShellError::from)
}

/// `stage_diff` — the changed files as the editor's `FileDiff` shape.
#[tauri::command]
pub async fn stage_diff(
    state: State<'_, AppState>,
    id: String,
    query: StageDiffQuery,
) -> CommandResult<StageDiffResponse> {
    let client = state.client().await?;
    let params = pairs([("paths", query.paths.clone())]);
    client
        .get_json(&format!("/v1/stages/{id}/diff"), &params)
        .await
        .map_err(ShellError::from)
}

/// `stage_apply` — all-or-nothing apply of the selected paths.
#[tauri::command]
pub async fn stage_apply(
    state: State<'_, AppState>,
    id: String,
    request: StageApplyRequest,
) -> CommandResult<StageApplyResponse> {
    let client = state.client().await?;
    client
        .post_json(&format!("/v1/stages/{id}/apply"), &request)
        .await
        .map_err(ShellError::from)
}

/// `stage_discard` — remove the stage tree and its row; never the root.
#[tauri::command]
pub async fn stage_discard(
    state: State<'_, AppState>,
    id: String,
) -> CommandResult<StageDiscardResponse> {
    let client = state.client().await?;
    client
        .delete_json(&format!("/v1/stages/{id}"))
        .await
        .map_err(ShellError::from)
}

/// `stage_refresh` — pull root edits into a copy stage (a worktree stage reports unsupported).
#[tauri::command]
pub async fn stage_refresh(
    state: State<'_, AppState>,
    id: String,
) -> CommandResult<StageRefreshResponse> {
    let client = state.client().await?;
    client
        .post_json(
            &format!("/v1/stages/{id}/refresh"),
            &serde_json::json!({}),
        )
        .await
        .map_err(ShellError::from)
}

/// `stage_probe` — measure the six probe rows again.
#[tauri::command]
pub async fn stage_probe(
    state: State<'_, AppState>,
    id: String,
) -> CommandResult<StageProbeResponse> {
    let client = state.client().await?;
    client
        .post_json(&format!("/v1/stages/{id}/probe"), &serde_json::json!({}))
        .await
        .map_err(ShellError::from)
}

/// Unused import guard: `JobView`/`StageView` are part of the command signatures' documentation.
#[allow(dead_code)]
fn _wire_types(_: Option<JobView>, _: Option<StageView>) {}
