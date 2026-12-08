//! `/v1/agents/*` handlers (schema revision 6, scaffold step 10).
//!
//! The engine owns the routes, storage and SSE; `codedon-agents` owns the machine. This layer is
//! only the wire projection: validate the request, call the service, map the typed result onto the
//! closed error vocabulary. The mapping between the crate's views and the wire types lives in
//! [`crate::agents`].

use std::sync::Arc;

use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::response::Response;
use codedon_agents::plan::PlanStepInput;
use codedon_agents::policy::Decision;
use codedon_agents::{AgentError, AgentErrorCode, PermissionRef, ToolCallEvidence, TurnEvidence};
use codedon_api::{
    AgentCancelResponse, AgentCheckpointFileView, AgentCheckpointPreviewResponse,
    AgentCheckpointUndoRequest, AgentCheckpointUndoResponse, AgentEventView, AgentEventsQuery,
    AgentEventsResponse, AgentHarnessesResponse, AgentPermissionAnswerRequest,
    AgentPermissionsResponse, AgentPlanApproveRequest, AgentPlanResponse, AgentPlanStartRequest,
    AgentPlanStartResponse, AgentPlanWriteRequest, AgentPolicyReplayItem, AgentPolicyReplayRequest,
    AgentPolicyReplayResponse, AgentPromptRequest, AgentPromptResponse, AgentQueueClearResponse,
    AgentQueueEditRequest, AgentQueueEditResponse, AgentQueueRemoveResponse,
    AgentQueueReorderRequest, AgentQueueResponse, AgentQueueRetryResponse, AgentSessionResponse,
    AgentSessionsResponse, AgentStageResponse, AgentStartRequest, AgentTurnEvidenceResponse,
    AgentTurnEvidenceView, AgentTurnPermissionView, AgentTurnPlanView, AgentTurnToolCallView,
    ErrorCode,
};
use codedon_model::SessionId;

use crate::agents::{
    StartRefusal, harness_view, limits_response, permission_view, plan_view, probe_response,
    queue_item_view, queue_view, session_view, tiers_response,
};
use crate::http::AppState;
use crate::http::error;
use crate::http::extract::{ApiJson, ApiQuery};

/// `GET/POST /v1/agents/sessions`.
pub const AGENT_SESSIONS_PATH: &str = "/v1/agents/sessions";
/// `GET/DELETE /v1/agents/sessions/{id}`.
pub const AGENT_SESSION_PATH: &str = "/v1/agents/sessions/{id}";
/// `POST /v1/agents/sessions/{id}/restart`.
pub const AGENT_RESTART_PATH: &str = "/v1/agents/sessions/{id}/restart";
/// `POST /v1/agents/sessions/{id}/prompts`.
pub const AGENT_PROMPTS_PATH: &str = "/v1/agents/sessions/{id}/prompts";
/// `GET /v1/agents/sessions/{id}/plan`.
pub const AGENT_PLAN_PATH: &str = "/v1/agents/sessions/{id}/plan";
/// `PUT /v1/agents/sessions/{id}/plan`.
pub const AGENT_PLAN_WRITE_PATH: &str = "/v1/agents/sessions/{id}/plan";
/// `POST /v1/agents/sessions/{id}/plan/approve`.
pub const AGENT_PLAN_APPROVE_PATH: &str = "/v1/agents/sessions/{id}/plan/approve";
/// `POST /v1/agents/sessions/{id}/plan/start`.
pub const AGENT_PLAN_START_PATH: &str = "/v1/agents/sessions/{id}/plan/start";
/// `POST /v1/agents/sessions/{id}/cancel`.
pub const AGENT_CANCEL_PATH: &str = "/v1/agents/sessions/{id}/cancel";
/// `GET /v1/agents/sessions/{id}/events`.
pub const AGENT_EVENTS_PATH: &str = "/v1/agents/sessions/{id}/events";
/// `GET/DELETE /v1/agents/sessions/{id}/queue`.
pub const AGENT_QUEUE_PATH: &str = "/v1/agents/sessions/{id}/queue";
/// `PATCH/DELETE /v1/agents/sessions/{id}/queue/{item}`.
pub const AGENT_QUEUE_ITEM_PATH: &str = "/v1/agents/sessions/{id}/queue/{item}";
/// `POST /v1/agents/sessions/{id}/queue/reorder`.
pub const AGENT_QUEUE_REORDER_PATH: &str = "/v1/agents/sessions/{id}/queue/reorder";
/// `POST /v1/agents/sessions/{id}/queue/{item}/retry`.
pub const AGENT_QUEUE_RETRY_PATH: &str = "/v1/agents/sessions/{id}/queue/{item}/retry";
/// `GET/POST /v1/agents/sessions/{id}/permissions`.
pub const AGENT_PERMISSIONS_PATH: &str = "/v1/agents/sessions/{id}/permissions";
/// `GET /v1/agents/sessions/{id}/turn_evidence`.
pub const AGENT_TURN_EVIDENCE_PATH: &str = "/v1/agents/sessions/{id}/turn_evidence";
/// `POST /v1/agents/sessions/{id}/policy_replay`.
pub const AGENT_POLICY_REPLAY_PATH: &str = "/v1/agents/sessions/{id}/policy_replay";
/// `POST /v1/agents/sessions/{id}/policy_replay` — dry-run only.
pub async fn policy_replay(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiJson(request): ApiJson<AgentPolicyReplayRequest>,
) -> Response {
    match state
        .agents
        .service()
        .policy_replay(&id, request.policy)
        .await
    {
        Ok(entries) => error::json_response(
            StatusCode::OK,
            &AgentPolicyReplayResponse {
                policy: request.policy,
                items: entries
                    .into_iter()
                    .map(|entry| AgentPolicyReplayItem {
                        tool_call_id: entry.tool_call_id,
                        title: entry.title,
                        tool_kind: entry.tool_kind,
                        category: entry.category,
                        inside_cwd: entry.inside_cwd,
                        observed_decision: entry.observed_decision,
                        proposed_route: entry.proposed_route,
                        reason: entry.reason,
                    })
                    .collect(),
                note: "dry-run only: no permission is granted, remembered or written".to_string(),
            },
        ),
        Err(failure) => agent_error(failure),
    }
}

/// `GET /v1/agents/sessions/{id}/turns/{turn}/checkpoint`.
pub const AGENT_CHECKPOINT_PATH: &str = "/v1/agents/sessions/{id}/turns/{turn}/checkpoint";
/// `POST /v1/agents/sessions/{id}/turns/{turn}/checkpoint/undo`.
pub const AGENT_CHECKPOINT_UNDO_PATH: &str =
    "/v1/agents/sessions/{id}/turns/{turn}/checkpoint/undo";
/// `GET /v1/agents/sessions/{id}/turns/{turn}/checkpoint`.
pub async fn checkpoint(
    State(state): State<Arc<AppState>>,
    AxumPath((id, turn)): AxumPath<(String, String)>,
) -> Response {
    match state.agents.service().checkpoint_preview(&id, &turn).await {
        Ok(Some(preview)) => error::json_response(
            StatusCode::OK,
            &AgentCheckpointPreviewResponse {
                available: true,
                files: preview
                    .files
                    .into_iter()
                    .map(|file| AgentCheckpointFileView {
                        path: file.path,
                        status: file.status,
                        insertions: file.insertions,
                        deletions: file.deletions,
                    })
                    .collect(),
                created: preview.created,
                truncated: preview.truncated,
                skipped: preview.skipped,
                note: format!(
                    "bounded pre-turn checkpoint; {} file(s) skipped, created files are kept on undo",
                    preview.skipped
                ),
            },
        ),
        Ok(None) => error::json_response(
            StatusCode::OK,
            &AgentCheckpointPreviewResponse {
                available: false,
                files: Vec::new(),
                created: Vec::new(),
                truncated: false,
                skipped: 0,
                note: "no pre-turn checkpoint for this turn".to_string(),
            },
        ),
        Err(failure) => agent_error(failure),
    }
}

/// `POST /v1/agents/sessions/{id}/turns/{turn}/checkpoint/undo`.
pub async fn checkpoint_undo(
    State(state): State<Arc<AppState>>,
    AxumPath((id, turn)): AxumPath<(String, String)>,
    ApiJson(request): ApiJson<AgentCheckpointUndoRequest>,
) -> Response {
    if !request.confirm {
        return error::error_response(
            ErrorCode::InvalidRequest,
            "checkpoint undo requires confirm:true",
        );
    }
    match state
        .agents
        .service()
        .checkpoint_restore(&id, &turn, request.remove_created)
        .await
    {
        Ok(Some(restore)) => error::json_response(
            StatusCode::OK,
            &AgentCheckpointUndoResponse {
                restored: restore.restored,
                created_kept: restore.created_kept,
                removed: restore.removed,
                skipped: restore.skipped,
                note: "restored the pre-turn files; files created during the turn were kept"
                    .to_string(),
            },
        ),
        Ok(None) => {
            error::error_response(ErrorCode::NotFound, "no pre-turn checkpoint for this turn")
        }
        Err(failure) => agent_error(failure),
    }
}

/// `GET /v1/agents/sessions/{id}/diff`.
pub const AGENT_DIFF_PATH: &str = "/v1/agents/sessions/{id}/diff";
/// `POST /v1/agents/sessions/{id}/apply`.
pub const AGENT_APPLY_PATH: &str = "/v1/agents/sessions/{id}/apply";
/// `POST /v1/agents/sessions/{id}/discard`.
pub const AGENT_DISCARD_PATH: &str = "/v1/agents/sessions/{id}/discard";
/// `GET /v1/agents/harnesses`.
pub const AGENT_HARNESSES_PATH: &str = "/v1/agents/harnesses";
/// `GET /v1/agents/probe`.
pub const AGENT_PROBE_PATH: &str = "/v1/agents/probe";
/// `GET /v1/agents/tiers`.
pub const AGENT_TIERS_PATH: &str = "/v1/agents/tiers";
/// `GET /v1/agents/limits`.
pub const AGENT_LIMITS_PATH: &str = "/v1/agents/limits";

/// Map the machine's typed failure onto the closed wire vocabulary.
///
/// The machine never names a wire code (that is this crate's vocabulary); this is the only place
/// the two vocabularies meet. The message is the machine's sentence, which is written for a user.
pub fn agent_error(error: AgentError) -> Response {
    let code = match error.code {
        AgentErrorCode::SpawnFailed
        | AgentErrorCode::SessionFailed
        | AgentErrorCode::TransportClosed => ErrorCode::AgentSessionFailed,
        AgentErrorCode::ProtocolMismatch => ErrorCode::AgentProtocolMismatch,
        AgentErrorCode::InvalidState => ErrorCode::AgentSessionActive,
        AgentErrorCode::TurnActive => ErrorCode::AgentTurnActive,
        AgentErrorCode::Exited => ErrorCode::AgentSessionClosed,
        AgentErrorCode::PromptFailed => ErrorCode::AgentInvalidPrompt,
        AgentErrorCode::Timeout => ErrorCode::Unavailable,
        AgentErrorCode::PolicyDenied | AgentErrorCode::FsRefused => ErrorCode::AgentPolicyDenied,
        AgentErrorCode::QueueFull => ErrorCode::AgentQueueFull,
        AgentErrorCode::QueueItemInFlight => ErrorCode::AgentQueueItemInFlight,
        AgentErrorCode::QueueItemSent => ErrorCode::AgentQueueItemSent,
        AgentErrorCode::QueueItemNotFound => ErrorCode::AgentQueueItemNotFound,
        AgentErrorCode::InvalidReorder => ErrorCode::AgentInvalidReorder,
        AgentErrorCode::RetryBackoff => ErrorCode::AgentRetryBackoff,
        AgentErrorCode::PromptTooLong => ErrorCode::AgentPromptTooLong,
        AgentErrorCode::UnknownHarness => ErrorCode::AgentUnknownAdapter,
        AgentErrorCode::InvalidHarnessOption => ErrorCode::AgentInvalidHarnessOption,
        AgentErrorCode::InstallFailed => ErrorCode::AgentInstallFailed,
        AgentErrorCode::StageFailed => ErrorCode::AgentStageFailed,
        AgentErrorCode::MergeConflict => ErrorCode::AgentMergeConflict,
        AgentErrorCode::TierUnavailable => ErrorCode::AgentPolicyDenied,
        AgentErrorCode::PlanInvalid => ErrorCode::AgentPlanInvalid,
        AgentErrorCode::PlanRevisionStale => ErrorCode::AgentPlanRevisionStale,
        AgentErrorCode::PlanNotDraft => ErrorCode::AgentPlanNotDraft,
        AgentErrorCode::PermissionSessionMismatch => ErrorCode::AgentSessionActive,
        AgentErrorCode::ObserverFailed | AgentErrorCode::Other => {
            if error.message.contains("no session") {
                ErrorCode::AgentSessionNotFound
            } else {
                ErrorCode::Internal
            }
        }
    };
    tracing::info!(code = %code, error = %error, "agents.request_refused");
    error::error_response(code, error.message)
}

fn start_refusal(refusal: StartRefusal) -> Response {
    tracing::info!(code = %refusal.code, error = %refusal.message, "agents.start_refused");
    error::error_response(refusal.code, refusal.message)
}

fn page_meta(meta: codedon_agents::ring::RingMeta) -> codedon_api::AgentEventsMeta {
    codedon_api::AgentEventsMeta {
        dropped: meta.dropped,
        emitted: meta.emitted,
        first_seq: meta.first_seq,
        last_seq: meta.last_seq,
        count: meta.count,
        gap: meta.gap,
        persist_error: meta.persist_error,
    }
}

fn event_view(event: codedon_agents::ring::AgentEvent) -> AgentEventView {
    AgentEventView {
        seq: event.seq,
        ts: event.ts.format(),
        kind: event.kind.as_str().to_string(),
        payload: event.payload,
    }
}

fn stage_id(view: &codedon_api::AgentSessionView) -> String {
    view.sandbox
        .strip_prefix("staged:")
        .or_else(|| view.sandbox.strip_prefix("worktree:"))
        .unwrap_or("none")
        .to_string()
}

/// `GET /v1/agents/sessions`.
pub async fn sessions(State(state): State<Arc<AppState>>) -> Response {
    let views = state.agents.service().list().await;
    let limit = state.agents.service().limits().sessions_per_workspace;
    error::json_response(
        StatusCode::OK,
        &AgentSessionsResponse {
            sessions: views.into_iter().map(session_view).collect(),
            limit: u64::try_from(limit).unwrap_or(u64::MAX),
        },
    )
}

/// `POST /v1/agents/sessions`.
pub async fn start(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<AgentStartRequest>,
) -> Response {
    let id = SessionId::mint().to_string();
    let prepared = match state.agents.prepare_start(&request, &id).await {
        Ok(prepared) => prepared,
        Err(refusal) => return start_refusal(refusal),
    };
    let stage = prepared.stage.clone();
    let worktree = prepared.worktree.clone();
    match state.agents.service().start(prepared).await {
        Ok(view) => error::json_response(
            StatusCode::OK,
            &AgentSessionResponse {
                session: session_view(view),
            },
        ),
        Err(failure) => {
            // A failed start must not leak the staged copy on disk.
            if let Some(stage) = stage {
                let _ = tokio::task::spawn_blocking(move || {
                    let _ = codedon_agents::sandbox::discard_stage(&stage);
                })
                .await;
            }
            if let Some(worktree) = worktree {
                let _ = tokio::task::spawn_blocking(move || {
                    let _ = codedon_agents::worktree::discard(&worktree);
                })
                .await;
            }
            agent_error(failure)
        }
    }
}

/// `GET /v1/agents/sessions/{id}`.
pub async fn get(State(state): State<Arc<AppState>>, AxumPath(id): AxumPath<String>) -> Response {
    match state.agents.service().get(&id).await {
        Ok(view) => error::json_response(
            StatusCode::OK,
            &AgentSessionResponse {
                session: session_view(view),
            },
        ),
        Err(failure) => agent_error(failure),
    }
}

/// `DELETE /v1/agents/sessions/{id}` — close the session (the row is returned with state closed).
pub async fn close(State(state): State<Arc<AppState>>, AxumPath(id): AxumPath<String>) -> Response {
    if let Err(failure) = state.agents.service().close(&id).await {
        return agent_error(failure);
    }
    match state.agents.service().get(&id).await {
        Ok(view) => error::json_response(
            StatusCode::OK,
            &AgentSessionResponse {
                session: session_view(view),
            },
        ),
        Err(failure) => agent_error(failure),
    }
}

/// `POST /v1/agents/sessions/{id}/restart`.
pub async fn restart(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.agents.service().restart(&id).await {
        Ok(view) => error::json_response(
            StatusCode::OK,
            &AgentSessionResponse {
                session: session_view(view),
            },
        ),
        Err(failure) => agent_error(failure),
    }
}

/// `POST /v1/agents/sessions/{id}/prompts`.
pub async fn prompts(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiJson(request): ApiJson<AgentPromptRequest>,
) -> Response {
    match state
        .agents
        .service()
        .prompt(&id, &request.text, request.queue, request.request_id)
        .await
    {
        Ok(outcome) => error::json_response(
            StatusCode::OK,
            &AgentPromptResponse {
                turn_id: outcome.turn_id,
                queued: outcome.queued.map(queue_item_view),
                deduplicated: outcome.deduplicated,
                unsent: outcome.unsent,
            },
        ),
        Err(failure) => agent_error(failure),
    }
}

/// `GET /v1/agents/sessions/{id}/plan`.
pub async fn plan_get(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.agents.service().plan(&id) {
        Ok(plan) => error::json_response(
            StatusCode::OK,
            &AgentPlanResponse {
                plan: plan.map(plan_view),
            },
        ),
        Err(failure) => agent_error(failure),
    }
}

/// `PUT /v1/agents/sessions/{id}/plan`.
pub async fn plan_write(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiJson(request): ApiJson<AgentPlanWriteRequest>,
) -> Response {
    let steps: Vec<PlanStepInput> = request
        .steps
        .into_iter()
        .map(|step| PlanStepInput {
            id: step.id,
            text: step.text,
        })
        .collect();
    match state
        .agents
        .service()
        .write_plan(&id, &request.title, &steps, request.expected_revision)
        .await
    {
        Ok(plan) => error::json_response(
            StatusCode::OK,
            &AgentPlanResponse {
                plan: Some(plan_view(plan)),
            },
        ),
        Err(failure) => agent_error(failure),
    }
}

/// `POST /v1/agents/sessions/{id}/plan/approve`.
pub async fn plan_approve(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiJson(request): ApiJson<AgentPlanApproveRequest>,
) -> Response {
    match state.agents.service().approve_plan(&id, request.revision) {
        Ok(plan) => error::json_response(
            StatusCode::OK,
            &AgentPlanResponse {
                plan: Some(plan_view(plan)),
            },
        ),
        Err(failure) => agent_error(failure),
    }
}

/// `POST /v1/agents/sessions/{id}/plan/start`.
pub async fn plan_start(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiJson(request): ApiJson<AgentPlanStartRequest>,
) -> Response {
    match state
        .agents
        .service()
        .start_plan(&id, request.revision, request.queue)
        .await
    {
        Ok((plan, outcome)) => error::json_response(
            StatusCode::OK,
            &AgentPlanStartResponse {
                plan: plan_view(plan),
                prompt: AgentPromptResponse {
                    turn_id: outcome.turn_id,
                    queued: outcome.queued.map(queue_item_view),
                    deduplicated: outcome.deduplicated,
                    unsent: outcome.unsent,
                },
            },
        ),
        Err(failure) => agent_error(failure),
    }
}

/// `POST /v1/agents/sessions/{id}/cancel`.
pub async fn cancel(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.agents.service().cancel(&id).await {
        Ok(()) => error::json_response(
            StatusCode::OK,
            &AgentCancelResponse {
                // The pre-cancel guard accepts synchronously; the turn settles asynchronously.
                cancel_requested: true,
            },
        ),
        Err(failure) => agent_error(failure),
    }
}

/// `GET /v1/agents/sessions/{id}/events?since=`.
pub async fn events(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiQuery(query): ApiQuery<AgentEventsQuery>,
) -> Response {
    match state.agents.service().events(&id, query.since).await {
        Ok(page) => error::json_response(
            StatusCode::OK,
            &AgentEventsResponse {
                events: page.events.into_iter().map(event_view).collect(),
                meta: page_meta(page.meta),
            },
        ),
        Err(failure) => agent_error(failure),
    }
}

/// `GET /v1/agents/sessions/{id}/queue`.
pub async fn queue(State(state): State<Arc<AppState>>, AxumPath(id): AxumPath<String>) -> Response {
    match state.agents.service().queue(&id).await {
        Ok(view) => error::json_response(
            StatusCode::OK,
            &AgentQueueResponse {
                queue: queue_view(view),
            },
        ),
        Err(failure) => agent_error(failure),
    }
}

/// `PATCH /v1/agents/sessions/{id}/queue/{item}`.
pub async fn queue_edit(
    State(state): State<Arc<AppState>>,
    AxumPath((id, item)): AxumPath<(String, String)>,
    ApiJson(request): ApiJson<AgentQueueEditRequest>,
) -> Response {
    match state
        .agents
        .service()
        .queue_edit(&id, &item, &request.text)
        .await
    {
        Ok((edited, queue)) => error::json_response(
            StatusCode::OK,
            &AgentQueueEditResponse {
                item: queue_item_view(edited),
                queue: queue_view(queue),
            },
        ),
        Err(failure) => agent_error(failure),
    }
}

/// `DELETE /v1/agents/sessions/{id}/queue/{item}`.
pub async fn queue_remove(
    State(state): State<Arc<AppState>>,
    AxumPath((id, item)): AxumPath<(String, String)>,
) -> Response {
    match state.agents.service().queue_remove(&id, &item).await {
        Ok((removed, queue)) => {
            let now = codedon_agents::clock::now();
            let current = queue_item_view(removed.item.view(now));
            error::json_response(
                StatusCode::OK,
                &AgentQueueRemoveResponse {
                    removed: current,
                    position: removed.position,
                    queue: queue_view(queue),
                },
            )
        }
        Err(failure) => agent_error(failure),
    }
}

/// `POST /v1/agents/sessions/{id}/queue/reorder`.
pub async fn queue_reorder(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiJson(request): ApiJson<AgentQueueReorderRequest>,
) -> Response {
    match state
        .agents
        .service()
        .queue_reorder(&id, &request.ids)
        .await
    {
        Ok(view) => error::json_response(
            StatusCode::OK,
            &AgentQueueResponse {
                queue: queue_view(view),
            },
        ),
        Err(failure) => agent_error(failure),
    }
}

/// `POST /v1/agents/sessions/{id}/queue/{item}/retry`.
pub async fn queue_retry(
    State(state): State<Arc<AppState>>,
    AxumPath((id, item)): AxumPath<(String, String)>,
) -> Response {
    match state.agents.service().queue_retry(&id, &item).await {
        Ok((row, queue)) => error::json_response(
            StatusCode::OK,
            &AgentQueueRetryResponse {
                started: true,
                item: queue_item_view(row),
                queue: queue_view(queue),
            },
        ),
        Err(failure) => agent_error(failure),
    }
}

/// `DELETE /v1/agents/sessions/{id}/queue`.
pub async fn queue_clear(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.agents.service().queue_clear(&id).await {
        Ok((cleared, queue)) => error::json_response(
            StatusCode::OK,
            &AgentQueueClearResponse {
                cleared,
                queue: queue_view(queue),
            },
        ),
        Err(failure) => agent_error(failure),
    }
}

/// `GET /v1/agents/sessions/{id}/permissions`.
pub async fn permissions(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.agents.service().pending_permissions(&id).await {
        Ok(cards) => error::json_response(
            StatusCode::OK,
            &AgentPermissionsResponse {
                permissions: cards.into_iter().map(permission_view).collect(),
            },
        ),
        Err(failure) => agent_error(failure),
    }
}

/// `POST /v1/agents/sessions/{id}/permissions` — answer one card by id.
pub async fn answer_permission(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiJson(request): ApiJson<AgentPermissionAnswerRequest>,
) -> Response {
    let decision = match request.decision {
        codedon_api::AgentPermissionDecision::AllowOnce => Decision::AllowOnce,
        codedon_api::AgentPermissionDecision::AllowAlways => Decision::AllowAlways,
        codedon_api::AgentPermissionDecision::Deny => Decision::Deny,
    };
    match state
        .agents
        .service()
        .answer_permission(&id, &request.request_id, decision)
        .await
    {
        Ok(()) => error::json_response(StatusCode::NO_CONTENT, &serde_json::json!({})),
        Err(failure) => agent_error(failure),
    }
}

/// `GET /v1/agents/sessions/{id}/turn_evidence`.
pub async fn turn_evidence(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.agents.service().turn_evidence(&id).await {
        Ok(evidence) => error::json_response(
            StatusCode::OK,
            &AgentTurnEvidenceResponse {
                evidence: evidence.map(turn_evidence_view),
            },
        ),
        Err(failure) => agent_error(failure),
    }
}

fn turn_evidence_view(evidence: TurnEvidence) -> AgentTurnEvidenceView {
    AgentTurnEvidenceView {
        session: evidence.session,
        harness: evidence.harness,
        adapter_version: evidence.adapter_version,
        policy: evidence.policy,
        tier: evidence.tier,
        turn_id: evidence.turn_id,
        started_at: evidence.started_at,
        ended_at: evidence.ended_at,
        stop_reason: evidence.stop_reason,
        status: evidence.status,
        prompt_sha256: evidence.prompt_sha256,
        transcript_path: evidence.transcript_path,
        transcript_lines: evidence.transcript_lines,
        transcript_sha256: evidence.transcript_sha256,
        tool_calls: evidence
            .tool_calls
            .into_iter()
            .map(tool_call_view)
            .collect(),
        changed_paths: evidence.changed_paths,
        attribution: evidence.attribution,
        plan: evidence.plan.map(|plan| AgentTurnPlanView {
            revision: plan.revision,
            title: plan.title,
            steps: plan.steps,
            approved_at: plan.approved_at,
        }),
    }
}

fn tool_call_view(call: ToolCallEvidence) -> AgentTurnToolCallView {
    AgentTurnToolCallView {
        id: call.id,
        kind: call.kind,
        title: call.title,
        status: call.status,
        locations: call.locations,
        raw_input_sha256: call.raw_input_sha256,
        permission: call.permission.map(turn_permission_view),
    }
}

fn turn_permission_view(permission: PermissionRef) -> AgentTurnPermissionView {
    AgentTurnPermissionView {
        request_id: permission.request_id,
        decision: permission.decision,
        policy_sha256: permission.policy_sha256,
        nonce: permission.nonce,
    }
}

/// `GET /v1/agents/sessions/{id}/diff`.
pub async fn diff(State(state): State<Arc<AppState>>, AxumPath(id): AxumPath<String>) -> Response {
    let stage = match state.agents.service().get(&id).await {
        Ok(view) => stage_id(&session_view(view)),
        Err(failure) => return agent_error(failure),
    };
    match state.agents.service().diff(&id).await {
        Ok(changed) => error::json_response(StatusCode::OK, &AgentStageResponse { changed, stage }),
        Err(failure) => agent_error(failure),
    }
}

/// `POST /v1/agents/sessions/{id}/apply`.
pub async fn apply(State(state): State<Arc<AppState>>, AxumPath(id): AxumPath<String>) -> Response {
    let stage = match state.agents.service().get(&id).await {
        Ok(view) => stage_id(&session_view(view)),
        Err(failure) => return agent_error(failure),
    };
    match state.agents.service().apply(&id).await {
        Ok(changed) => error::json_response(StatusCode::OK, &AgentStageResponse { changed, stage }),
        Err(failure) => agent_error(failure),
    }
}

/// `POST /v1/agents/sessions/{id}/discard`.
pub async fn discard(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.agents.service().discard(&id).await {
        Ok(()) => error::json_response(StatusCode::OK, &serde_json::json!({"discarded": true})),
        Err(failure) => agent_error(failure),
    }
}

/// `GET /v1/agents/harnesses`.
pub async fn harnesses(State(state): State<Arc<AppState>>) -> Response {
    let service = state.agents.service().clone();
    let rows = tokio::task::spawn_blocking(move || service.harnesses(false))
        .await
        .unwrap_or_default();
    error::json_response(
        StatusCode::OK,
        &AgentHarnessesResponse {
            harnesses: rows.into_iter().map(harness_view).collect(),
        },
    )
}

/// `GET /v1/agents/probe`.
pub async fn probe(State(state): State<Arc<AppState>>) -> Response {
    let service = state.agents.service().clone();
    let report = tokio::task::spawn_blocking(move || service.probe())
        .await
        .ok();
    match report {
        Some(report) => error::json_response(StatusCode::OK, &probe_response(report)),
        None => error::error_response(ErrorCode::Internal, "the probe worker failed"),
    }
}

/// `GET /v1/agents/tiers`.
pub async fn tiers(State(state): State<Arc<AppState>>) -> Response {
    error::json_response(
        StatusCode::OK,
        &tiers_response(state.agents.service().tiers()),
    )
}

/// `GET /v1/agents/limits`.
pub async fn limits(State(state): State<Arc<AppState>>) -> Response {
    error::json_response(
        StatusCode::OK,
        &limits_response(state.agents.service().limits()),
    )
}

#[cfg(test)]
mod tests {
    use codedon_api::ROUTES;

    #[test]
    fn every_agent_route_is_in_the_contract_table() {
        for path in [
            super::AGENT_SESSIONS_PATH,
            super::AGENT_SESSION_PATH,
            super::AGENT_RESTART_PATH,
            super::AGENT_PROMPTS_PATH,
            super::AGENT_PLAN_PATH,
            super::AGENT_PLAN_APPROVE_PATH,
            super::AGENT_PLAN_START_PATH,
            super::AGENT_CANCEL_PATH,
            super::AGENT_EVENTS_PATH,
            super::AGENT_TURN_EVIDENCE_PATH,
            super::AGENT_POLICY_REPLAY_PATH,
            super::AGENT_CHECKPOINT_PATH,
            super::AGENT_CHECKPOINT_UNDO_PATH,
            super::AGENT_QUEUE_PATH,
            super::AGENT_QUEUE_ITEM_PATH,
            super::AGENT_QUEUE_REORDER_PATH,
            super::AGENT_QUEUE_RETRY_PATH,
            super::AGENT_PERMISSIONS_PATH,
            super::AGENT_DIFF_PATH,
            super::AGENT_APPLY_PATH,
            super::AGENT_DISCARD_PATH,
            super::AGENT_HARNESSES_PATH,
            super::AGENT_PROBE_PATH,
            super::AGENT_TIERS_PATH,
            super::AGENT_LIMITS_PATH,
        ] {
            assert!(
                ROUTES.iter().any(|route| route.path == path),
                "{path} is not a contract route"
            );
        }
    }
}
