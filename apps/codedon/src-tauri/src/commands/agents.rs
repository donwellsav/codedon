//! Agent, receipt and MCP commands — thin proxies to `/v1/agents/*`, `/v1/receipts/*` and `/v1/mcp*`.
//!
//! The engine owns every rule (policy, queue, permissions, receipts); the shell validates only what
//! it can validate without duplicating those rules and holds the base URL. The panel's rule is the
//! research's: the engine's rows are the truth, the panel keeps only projection state, and a mutation
//! is a request — never a local edit.

use tauri::State;

use codedon_api::{
    AgentCancelResponse, AgentCheckpointPreviewResponse, AgentCheckpointUndoRequest,
    AgentCheckpointUndoResponse, AgentEventsResponse, AgentHarnessesResponse, AgentLimitsResponse,
    AgentPermissionAnswerRequest, AgentPermissionsResponse, AgentPlanApproveRequest,
    AgentPlanResponse, AgentPlanStartRequest, AgentPlanStartResponse, AgentPlanWriteRequest,
    AgentPolicyReplayRequest, AgentPolicyReplayResponse, AgentProbeResponse, AgentPromptRequest,
    AgentPromptResponse,
    AgentQueueClearResponse, AgentQueueEditResponse, AgentQueueRemoveResponse, AgentQueueResponse,
    AgentQueueRetryResponse, AgentSessionResponse, AgentSessionsResponse, AgentStageResponse,
    AgentStartRequest, AgentTiersResponse, AgentTurnEvidenceResponse, McpStatusResponse,
    McpVerifyResponse, ReceiptAttachRequest, ReceiptAttachResponse, ReceiptAttachmentsResponse,
    ReceiptCollectRequest, ReceiptCollectResponse, ReceiptCreateRequest, ReceiptDocumentView,
    ReceiptExportRequest, ReceiptExportResponse, ReceiptKeyGenerateRequest, ReceiptKeyResponse,
    ReceiptKeyTrustRequest, ReceiptKeysResponse, ReceiptListResponse, ReceiptRecheckRequest,
    ReceiptRecheckResponse, ReceiptSignRequest, ReceiptSignResponse, ReceiptVerifyRequest,
    EgressLedgerResponse, EgressModeRequest, EgressStatusResponse, ReceiptVerifyResponse,
    VerificationAttachRequest, VerificationListResponse, VerificationRequest, VerificationResponse,
};

use crate::commands::CommandResult;
use crate::commands::app::AppState;
use crate::error::{ShellError, codes};

fn invalid(message: impl Into<String>) -> ShellError {
    ShellError::new(codes::INVALID_ARGUMENT, message)
}

fn path_with_session(base: &str, session: &str) -> String {
    format!("{base}/{}", session.replace(' ', "%20"))
}

// ── sessions ─────────────────────────────────────────────────────────────────────────────

/// `agent_sessions` — every session row (the panel's rail).
#[tauri::command]
pub async fn agent_sessions(state: State<'_, AppState>) -> CommandResult<AgentSessionsResponse> {
    let client = state.client().await?;
    client
        .get_json("/v1/agents/sessions", &[])
        .await
        .map_err(ShellError::from)
}

/// `agent_harnesses` — the detected adapters (detected:false rows included, with the reason).
#[tauri::command]
pub async fn agent_harnesses(state: State<'_, AppState>) -> CommandResult<AgentHarnessesResponse> {
    let client = state.client().await?;
    client
        .get_json("/v1/agents/harnesses", &[])
        .await
        .map_err(ShellError::from)
}

/// `agent_probe` — the measured sandbox rows and the derived tier.
#[tauri::command]
pub async fn agent_probe(state: State<'_, AppState>) -> CommandResult<AgentProbeResponse> {
    let client = state.client().await?;
    client
        .get_json("/v1/agents/probe", &[])
        .await
        .map_err(ShellError::from)
}

/// `agent_tiers` — the tier table (unavailable tiers carry their reason).
#[tauri::command]
pub async fn agent_tiers(state: State<'_, AppState>) -> CommandResult<AgentTiersResponse> {
    let client = state.client().await?;
    client
        .get_json("/v1/agents/tiers", &[])
        .await
        .map_err(ShellError::from)
}

/// `agent_limits` — the policy/turn/queue limits the engine enforces.
#[tauri::command]
pub async fn agent_limits(state: State<'_, AppState>) -> CommandResult<AgentLimitsResponse> {
    let client = state.client().await?;
    client
        .get_json("/v1/agents/limits", &[])
        .await
        .map_err(ShellError::from)
}

/// `agent_start` — create a session (the engine stages, spawns and handshakes).
#[tauri::command]
pub async fn agent_start(
    state: State<'_, AppState>,
    request: AgentStartRequest,
) -> CommandResult<AgentSessionResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/agents/sessions", &request)
        .await
        .map_err(ShellError::from)
}

/// `agent_get` — one session row.
#[tauri::command]
pub async fn agent_get(
    state: State<'_, AppState>,
    session: String,
) -> CommandResult<AgentSessionResponse> {
    let client = state.client().await?;
    client
        .get_json(&path_with_session("/v1/agents/sessions", &session), &[])
        .await
        .map_err(ShellError::from)
}

/// `agent_close` — close the session (pending cards become `cancelled`).
#[tauri::command]
pub async fn agent_close(
    state: State<'_, AppState>,
    session: String,
) -> CommandResult<AgentSessionResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .delete_json(&path_with_session("/v1/agents/sessions", &session))
        .await
        .map_err(ShellError::from)
}

/// `agent_restart` — restart a halted/exited session (refused during a turn).
#[tauri::command]
pub async fn agent_restart(
    state: State<'_, AppState>,
    session: String,
) -> CommandResult<AgentSessionResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json(
            &format!(
                "{}/restart",
                path_with_session("/v1/agents/sessions", &session)
            ),
            &(),
        )
        .await
        .map_err(ShellError::from)
}

/// `agent_prompt` — send or queue a prompt with the same caps as the MCP tools.
#[tauri::command]
pub async fn agent_prompt(
    state: State<'_, AppState>,
    session: String,
    request: AgentPromptRequest,
) -> CommandResult<AgentPromptResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json(
            &format!(
                "{}/prompts",
                path_with_session("/v1/agents/sessions", &session)
            ),
            &request,
        )
        .await
        .map_err(ShellError::from)
}

/// `agent_plan` — the session's durable plan artifact, if one exists.
#[tauri::command]
pub async fn agent_plan(
    state: State<'_, AppState>,
    session: String,
) -> CommandResult<AgentPlanResponse> {
    let client = state.client().await?;
    client
        .get_json(
            &format!(
                "{}/plan",
                path_with_session("/v1/agents/sessions", &session)
            ),
            &[],
        )
        .await
        .map_err(ShellError::from)
}

/// `agent_plan_write` — create/replace the draft plan with a revision guard.
#[tauri::command]
pub async fn agent_plan_write(
    state: State<'_, AppState>,
    session: String,
    request: AgentPlanWriteRequest,
) -> CommandResult<AgentPlanResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .put_json(
            &format!(
                "{}/plan",
                path_with_session("/v1/agents/sessions", &session)
            ),
            &request,
        )
        .await
        .map_err(ShellError::from)
}

/// `agent_plan_approve` — approve one exact plan revision.
#[tauri::command]
pub async fn agent_plan_approve(
    state: State<'_, AppState>,
    session: String,
    request: AgentPlanApproveRequest,
) -> CommandResult<AgentPlanResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json(
            &format!(
                "{}/plan/approve",
                path_with_session("/v1/agents/sessions", &session)
            ),
            &request,
        )
        .await
        .map_err(ShellError::from)
}

/// `agent_plan_start` — send an approved plan as one prompt.
#[tauri::command]
pub async fn agent_plan_start(
    state: State<'_, AppState>,
    session: String,
    request: AgentPlanStartRequest,
) -> CommandResult<AgentPlanStartResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json(
            &format!(
                "{}/plan/start",
                path_with_session("/v1/agents/sessions", &session)
            ),
            &request,
        )
        .await
        .map_err(ShellError::from)
}

/// `egress_status` — the mode, newest decisions and limitations.
#[tauri::command]
pub async fn egress_status(state: State<'_, AppState>) -> CommandResult<EgressStatusResponse> {
    let client = state.client().await?;
    client
        .get_json("/v1/egress", &[])
        .await
        .map_err(ShellError::from)
}

/// `egress_set_mode` — toggle engine-mediated offline mode.
#[tauri::command]
pub async fn egress_set_mode(
    state: State<'_, AppState>,
    request: EgressModeRequest,
) -> CommandResult<EgressStatusResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .put_json("/v1/egress", &request)
        .await
        .map_err(ShellError::from)
}

/// `egress_ledger` — the append-only ledger page.
#[tauri::command]
pub async fn egress_ledger(
    state: State<'_, AppState>,
    limit: Option<u32>,
) -> CommandResult<EgressLedgerResponse> {
    let client = state.client().await?;
    let query = limit
        .map(|limit| vec![("limit".to_string(), limit.to_string())])
        .unwrap_or_default();
    client
        .get_json("/v1/egress/ledger", &query)
        .await
        .map_err(ShellError::from)
}

/// `verification_run` — run explicit checks and store the verification object.
#[tauri::command]
pub async fn verification_run(
    state: State<'_, AppState>,
    request: VerificationRequest,
) -> CommandResult<VerificationResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/verifications", &request)
        .await
        .map_err(ShellError::from)
}

/// `verification_list` — newest first, optionally filtered by workspace/receipt.
#[tauri::command]
pub async fn verification_list(
    state: State<'_, AppState>,
    workspace: Option<String>,
    receipt: Option<String>,
) -> CommandResult<VerificationListResponse> {
    let client = state.client().await?;
    let mut query = Vec::new();
    if let Some(workspace) = workspace {
        query.push(("workspace".to_string(), workspace));
    }
    if let Some(receipt) = receipt {
        query.push(("receipt".to_string(), receipt));
    }
    client
        .get_json("/v1/verifications", &query)
        .await
        .map_err(ShellError::from)
}

/// `verification_get` — one stored verification.
#[tauri::command]
pub async fn verification_get(
    state: State<'_, AppState>,
    id: String,
) -> CommandResult<VerificationResponse> {
    let client = state.client().await?;
    client
        .get_json(&format!("/v1/verifications/{id}"), &[])
        .await
        .map_err(ShellError::from)
}

/// `verification_attach` — link a verification to a receipt (outside the signed bytes).
#[tauri::command]
pub async fn verification_attach(
    state: State<'_, AppState>,
    id: String,
    request: VerificationAttachRequest,
) -> CommandResult<VerificationResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json(&format!("/v1/verifications/{id}/attach"), &request)
        .await
        .map_err(ShellError::from)
}

/// `agent_cancel` — cancel the active turn / halt the queue.
#[tauri::command]
pub async fn agent_cancel(
    state: State<'_, AppState>,
    session: String,
) -> CommandResult<AgentCancelResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json(
            &format!(
                "{}/cancel",
                path_with_session("/v1/agents/sessions", &session)
            ),
            &(),
        )
        .await
        .map_err(ShellError::from)
}

/// `agent_events` — the transcript page (`?since=`).
#[tauri::command]
pub async fn agent_events(
    state: State<'_, AppState>,
    session: String,
    since: u64,
) -> CommandResult<AgentEventsResponse> {
    let client = state.client().await?;
    client
        .get_json(
            &format!(
                "{}/events",
                path_with_session("/v1/agents/sessions", &session)
            ),
            &[("since".to_string(), since.to_string())],
        )
        .await
        .map_err(ShellError::from)
}

/// `agent_turn_evidence` — the engine's T4 draft for the latest settled turn (or no evidence).
#[tauri::command]
pub async fn agent_turn_evidence(
    state: State<'_, AppState>,
    session: String,
) -> CommandResult<AgentTurnEvidenceResponse> {
    let client = state.client().await?;
    client
        .get_json(
            &format!(
                "{}/turn_evidence",
                path_with_session("/v1/agents/sessions", &session)
            ),
            &[],
        )
        .await
        .map_err(ShellError::from)
}

/// `agent_checkpoint_preview` — the bounded pre-turn file preview.
#[tauri::command]
pub async fn agent_checkpoint_preview(
    state: State<'_, AppState>,
    session: String,
    turn: String,
) -> CommandResult<AgentCheckpointPreviewResponse> {
    let client = state.client().await?;
    client
        .get_json(
            &format!(
                "{}/turns/{}/checkpoint",
                path_with_session("/v1/agents/sessions", &session),
                turn
            ),
            &[],
        )
        .await
        .map_err(ShellError::from)
}

/// `agent_checkpoint_undo` — restore the pre-turn files after `confirm:true`.
#[tauri::command]
pub async fn agent_checkpoint_undo(
    state: State<'_, AppState>,
    session: String,
    turn: String,
    confirm: bool,
    remove_created: Vec<String>,
) -> CommandResult<AgentCheckpointUndoResponse> {
    let client = state.client().await?;
    client
        .post_json(
            &format!(
                "{}/turns/{}/checkpoint/undo",
                path_with_session("/v1/agents/sessions", &session),
                turn
            ),
            &AgentCheckpointUndoRequest {
                confirm,
                remove_created,
            },
        )
        .await
        .map_err(ShellError::from)
}

/// `agent_policy_replay` — replay settled tool calls against a proposed policy (dry run).
#[tauri::command]
pub async fn agent_policy_replay(
    state: State<'_, AppState>,
    session: String,
    policy: codedon_model::AgentPolicy,
) -> CommandResult<AgentPolicyReplayResponse> {
    let client = state.client().await?;
    client
        .post_json(
            &format!(
                "{}/policy_replay",
                path_with_session("/v1/agents/sessions", &session)
            ),
            &AgentPolicyReplayRequest { policy },
        )
        .await
        .map_err(ShellError::from)
}

// ── queue ────────────────────────────────────────────────────────────────────────────────

/// `agent_queue` — the engine's queue rows (the composer's truth).
#[tauri::command]
pub async fn agent_queue(
    state: State<'_, AppState>,
    session: String,
) -> CommandResult<AgentQueueResponse> {
    let client = state.client().await?;
    client
        .get_json(
            &format!(
                "{}/queue",
                path_with_session("/v1/agents/sessions", &session)
            ),
            &[],
        )
        .await
        .map_err(ShellError::from)
}

/// `agent_queue_edit` — rewrite a queued/failed row in place (`PATCH`).
#[tauri::command]
pub async fn agent_queue_edit(
    state: State<'_, AppState>,
    session: String,
    item: String,
    text: String,
) -> CommandResult<AgentQueueEditResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .patch_json(
            &format!(
                "{}/queue/{item}",
                path_with_session("/v1/agents/sessions", &session)
            ),
            &codedon_api::AgentQueueEditRequest { text },
        )
        .await
        .map_err(ShellError::from)
}

/// `agent_queue_remove` — remove a row; the returned snapshot is the UI's undo token.
#[tauri::command]
pub async fn agent_queue_remove(
    state: State<'_, AppState>,
    session: String,
    item: String,
) -> CommandResult<AgentQueueRemoveResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .delete_json(&format!(
            "{}/queue/{item}",
            path_with_session("/v1/agents/sessions", &session)
        ))
        .await
        .map_err(ShellError::from)
}

/// `agent_queue_reorder` — rewrite the queued order (exactly the queued set).
#[tauri::command]
pub async fn agent_queue_reorder(
    state: State<'_, AppState>,
    session: String,
    ids: Vec<String>,
) -> CommandResult<AgentQueueResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json(
            &format!(
                "{}/queue/reorder",
                path_with_session("/v1/agents/sessions", &session)
            ),
            &codedon_api::AgentQueueReorderRequest { ids },
        )
        .await
        .map_err(ShellError::from)
}

/// `agent_queue_retry` — retry a failed row (the backoff is enforced engine-side).
#[tauri::command]
pub async fn agent_queue_retry(
    state: State<'_, AppState>,
    session: String,
    item: String,
) -> CommandResult<AgentQueueRetryResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json(
            &format!(
                "{}/queue/{item}/retry",
                path_with_session("/v1/agents/sessions", &session)
            ),
            &(),
        )
        .await
        .map_err(ShellError::from)
}

/// `agent_queue_clear` — clear every row that is not being delivered.
#[tauri::command]
pub async fn agent_queue_clear(
    state: State<'_, AppState>,
    session: String,
) -> CommandResult<AgentQueueClearResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .delete_json(&format!(
            "{}/queue",
            path_with_session("/v1/agents/sessions", &session)
        ))
        .await
        .map_err(ShellError::from)
}

// ── permissions ──────────────────────────────────────────────────────────────────────────

/// `agent_permissions` — the pending cards, in arrival order.
#[tauri::command]
pub async fn agent_permissions(
    state: State<'_, AppState>,
    session: String,
) -> CommandResult<AgentPermissionsResponse> {
    let client = state.client().await?;
    client
        .get_json(
            &format!(
                "{}/permissions",
                path_with_session("/v1/agents/sessions", &session)
            ),
            &[],
        )
        .await
        .map_err(ShellError::from)
}

/// `agent_answer_permission` — answer one card by id; the engine picks the adapter's option.
#[tauri::command]
pub async fn agent_answer_permission(
    state: State<'_, AppState>,
    session: String,
    request_id: String,
    decision: String,
) -> CommandResult<()> {
    let parsed = match decision.as_str() {
        "allow_once" => codedon_api::AgentPermissionDecision::AllowOnce,
        "allow_always" => codedon_api::AgentPermissionDecision::AllowAlways,
        "deny" => codedon_api::AgentPermissionDecision::Deny,
        other => {
            return Err(invalid(format!(
                "`decision` must be allow_once, allow_always or deny (got `{other}`)"
            )));
        }
    };
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json::<_, serde_json::Value>(
            &format!(
                "{}/permissions",
                path_with_session("/v1/agents/sessions", &session)
            ),
            &AgentPermissionAnswerRequest {
                request_id,
                decision: parsed,
            },
        )
        .await
        .map(|_| ())
        .map_err(ShellError::from)
}

// ── staged copy ──────────────────────────────────────────────────────────────────────────

/// `agent_diff` — the staged copy's changed paths.
#[tauri::command]
pub async fn agent_diff(
    state: State<'_, AppState>,
    session: String,
) -> CommandResult<AgentStageResponse> {
    let client = state.client().await?;
    client
        .get_json(
            &format!(
                "{}/diff",
                path_with_session("/v1/agents/sessions", &session)
            ),
            &[],
        )
        .await
        .map_err(ShellError::from)
}

/// `agent_apply` — apply the stage to the trusted root (refused during a turn).
#[tauri::command]
pub async fn agent_apply(
    state: State<'_, AppState>,
    session: String,
) -> CommandResult<AgentStageResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json(
            &format!(
                "{}/apply",
                path_with_session("/v1/agents/sessions", &session)
            ),
            &(),
        )
        .await
        .map_err(ShellError::from)
}

/// `agent_discard` — discard the stage (never applies).
#[tauri::command]
pub async fn agent_discard(state: State<'_, AppState>, session: String) -> CommandResult<()> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json::<_, serde_json::Value>(
            &format!(
                "{}/discard",
                path_with_session("/v1/agents/sessions", &session)
            ),
            &(),
        )
        .await
        .map(|_| ())
        .map_err(ShellError::from)
}

// ── receipts (phase B2: the evidence lifecycle) ──────────────────────────────────────────
//
// Every command is a thin `/v1/receipts` proxy: the engine owns the store, the collect runner, the
// git-notes channel and the key store. `receipt_collect` is a mutation (a supervisor lease) and
// takes the check plan; `receipt_export` and `receipt_sign` take a key id, never a key path.

/// `receipt_list` — the receipt summaries, newest first, with server filters.
#[tauri::command]
pub async fn receipt_list(
    state: State<'_, AppState>,
    status: Option<String>,
    workspace: Option<String>,
    search: Option<String>,
    limit: Option<u32>,
) -> CommandResult<ReceiptListResponse> {
    let client = state.client().await?;
    let mut pairs: Vec<(String, String)> = Vec::new();
    for (name, value) in [
        ("status", status.as_deref()),
        ("workspace", workspace.as_deref()),
        ("search", search.as_deref()),
    ] {
        if let Some(value) = value.filter(|value| !value.is_empty()) {
            pairs.push((name.to_string(), value.to_string()));
        }
    }
    if let Some(limit) = limit {
        pairs.push(("limit".to_string(), limit.to_string()));
    }
    client
        .get_json("/v1/receipts", &pairs)
        .await
        .map_err(ShellError::from)
}

/// `receipt_create` — dispatch: capture the subject and derive a draft receipt.
#[tauri::command]
pub async fn receipt_create(
    state: State<'_, AppState>,
    request: ReceiptCreateRequest,
) -> CommandResult<ReceiptDocumentView> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/receipts", &request)
        .await
        .map_err(ShellError::from)
}

/// `receipt_get` — the document, the view, the derivation and the three facts.
#[tauri::command]
pub async fn receipt_get(
    state: State<'_, AppState>,
    receipt: String,
) -> CommandResult<ReceiptDocumentView> {
    let client = state.client().await?;
    client
        .get_json(&format!("/v1/receipts/{receipt}"), &[])
        .await
        .map_err(ShellError::from)
}

/// `receipt_verify` — reseal comparison, optionally with a workspace re-check.
#[tauri::command]
pub async fn receipt_verify(
    state: State<'_, AppState>,
    receipt: String,
    recheck: Option<bool>,
) -> CommandResult<ReceiptVerifyResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json(
            &format!("/v1/receipts/{receipt}/verify"),
            &ReceiptVerifyRequest {
                recheck: recheck.unwrap_or(false),
            },
        )
        .await
        .map_err(ShellError::from)
}

/// `receipt_recheck` — the third fact: re-hash the workspace/suite/commit and the signature.
#[tauri::command]
pub async fn receipt_recheck(
    state: State<'_, AppState>,
    receipt: String,
) -> CommandResult<ReceiptRecheckResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json(
            &format!("/v1/receipts/{receipt}/recheck"),
            &ReceiptRecheckRequest {},
        )
        .await
        .map_err(ShellError::from)
}

/// `receipt_collect` — run the planned argv checks and validate imported evidence.
#[tauri::command]
pub async fn receipt_collect(
    state: State<'_, AppState>,
    receipt: String,
    request: ReceiptCollectRequest,
) -> CommandResult<ReceiptCollectResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json(&format!("/v1/receipts/{receipt}/collect"), &request)
        .await
        .map_err(ShellError::from)
}

/// `receipt_export` — the in-toto Statement + DSSE + SVR (never a VSA), optionally signed.
#[tauri::command]
pub async fn receipt_export(
    state: State<'_, AppState>,
    receipt: String,
    key_id: Option<String>,
    recheck: Option<bool>,
) -> CommandResult<ReceiptExportResponse> {
    let client = state.client().await?;
    client
        .post_json(
            &format!("/v1/receipts/{receipt}/export"),
            &ReceiptExportRequest {
                key_id,
                recheck: recheck.unwrap_or(false),
            },
        )
        .await
        .map_err(ShellError::from)
}

/// `receipt_sign` — sign with a key from the engine's local key store (never a key path).
#[tauri::command]
pub async fn receipt_sign(
    state: State<'_, AppState>,
    receipt: String,
    key_id: String,
) -> CommandResult<ReceiptSignResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json(
            &format!("/v1/receipts/{receipt}/sign"),
            &ReceiptSignRequest { key_id },
        )
        .await
        .map_err(ShellError::from)
}

/// `receipt_attachments` — the JSONL attachment records on the receipt's commit.
#[tauri::command]
pub async fn receipt_attachments(
    state: State<'_, AppState>,
    receipt: String,
) -> CommandResult<ReceiptAttachmentsResponse> {
    let client = state.client().await?;
    client
        .get_json(&format!("/v1/receipts/{receipt}/attachments"), &[])
        .await
        .map_err(ShellError::from)
}

/// `receipt_attach` — append one JSONL line to `refs/notes/receipts` (never pushes).
#[tauri::command]
pub async fn receipt_attach(
    state: State<'_, AppState>,
    receipt: String,
) -> CommandResult<ReceiptAttachResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json(
            &format!("/v1/receipts/{receipt}/attachments"),
            &ReceiptAttachRequest::default(),
        )
        .await
        .map_err(ShellError::from)
}

/// `receipt_keys` — the local TOFU key store's public keys.
#[tauri::command]
pub async fn receipt_keys(state: State<'_, AppState>) -> CommandResult<ReceiptKeysResponse> {
    let client = state.client().await?;
    client
        .get_json("/v1/receipts/keys", &[])
        .await
        .map_err(ShellError::from)
}

/// `receipt_key_generate` — generate a key (untrusted until the explicit trust action).
#[tauri::command]
pub async fn receipt_key_generate(
    state: State<'_, AppState>,
    label: Option<String>,
) -> CommandResult<ReceiptKeyResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/receipts/keys", &ReceiptKeyGenerateRequest { label })
        .await
        .map_err(ShellError::from)
}

/// `receipt_key_trust` — trust or stop trusting a public key.
#[tauri::command]
pub async fn receipt_key_trust(
    state: State<'_, AppState>,
    key_id: String,
    trusted: bool,
) -> CommandResult<ReceiptKeyResponse> {
    let client = state.client().await?;
    client
        .post_json(
            &format!("/v1/receipts/keys/{key_id}/trust"),
            &ReceiptKeyTrustRequest { trusted },
        )
        .await
        .map_err(ShellError::from)
}

// ── MCP ──────────────────────────────────────────────────────────────────────────────────

/// `mcp_status` — the mount's status row (counts, digest and deliberate refusals).
#[tauri::command]
pub async fn mcp_status(state: State<'_, AppState>) -> CommandResult<McpStatusResponse> {
    let client = state.client().await?;
    client
        .get_json("/v1/mcp", &[])
        .await
        .map_err(ShellError::from)
}

/// `mcp_verify` — spawn the real server and report the measured round trip.
#[tauri::command]
pub async fn mcp_verify(state: State<'_, AppState>) -> CommandResult<McpVerifyResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/mcp/verify", &())
        .await
        .map_err(ShellError::from)
}

// ── phase B8.8: the terminal-agent workflow layer ─────────────────────────────────────────────
//
// Eleven thin proxies over `/v1/agents/*`: the preset catalogue, the MCP wiring snapshot and
// project writer, the review snapshot and per-hunk decisions, the pinned adapter status/install,
// the persisted history/resume rows and the receipt-bridge draft. Every rule (detection timeout,
// merge/backup/refusals, attribution, npm argv, history bounds) lives in the engine; the shell
// only carries the typed request/response across the IPC boundary.

fn agent_workspace_pair(workspace: &codedon_model::WorkspaceId) -> (String, String) {
    ("workspace".to_string(), workspace.as_str().to_string())
}

/// `agent_presets` — the eight documented terminal presets with their bounded detection rows.
///
/// `query.workspace` decides the launch-argv projection (the documented MCP injection when the
/// project file is wired); `query.refresh` bypasses the engine's 60 s detection cache.
#[tauri::command]
pub async fn agent_presets(
    state: State<'_, AppState>,
    query: Option<codedon_api::AgentPresetsQuery>,
) -> CommandResult<codedon_api::AgentPresetsResponse> {
    let client = state.client().await?;
    let mut pairs: Vec<(String, String)> = Vec::new();
    if let Some(query) = query {
        if let Some(workspace) = query.workspace.as_ref() {
            pairs.push(agent_workspace_pair(workspace));
        }
        if query.refresh {
            pairs.push(("refresh".to_string(), "true".to_string()));
        }
    }
    client
        .get_json("/v1/agents/presets", &pairs)
        .await
        .map_err(ShellError::from)
}

/// `agent_mcp_wiring` — the engine's MCP server command plus every documented snippet.
#[tauri::command]
pub async fn agent_mcp_wiring(
    state: State<'_, AppState>,
) -> CommandResult<codedon_api::AgentMcpResponse> {
    let client = state.client().await?;
    client
        .get_json("/v1/agents/mcp", &[])
        .await
        .map_err(ShellError::from)
}

/// `agent_config_write` — the project-scope MCP writer (merge/backup/refusals engine-side).
#[tauri::command]
pub async fn agent_config_write(
    state: State<'_, AppState>,
    request: codedon_api::AgentConfigRequest,
) -> CommandResult<codedon_api::AgentConfigResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/agents/config", &request)
        .await
        .map_err(ShellError::from)
}

/// `agent_review` — the changed-paths snapshot with the ACP attribution heuristic.
#[tauri::command]
pub async fn agent_review(
    state: State<'_, AppState>,
    query: codedon_api::AgentReviewQuery,
) -> CommandResult<codedon_api::AgentReviewResponse> {
    let client = state.client().await?;
    client
        .get_json(
            "/v1/agents/review",
            &[agent_workspace_pair(&query.workspace)],
        )
        .await
        .map_err(ShellError::from)
}

/// `agent_review_hunks` — both sides of every change with attribution (one parser with git).
#[tauri::command]
pub async fn agent_review_hunks(
    state: State<'_, AppState>,
    query: codedon_api::GitHunksQuery,
) -> CommandResult<codedon_api::GitHunksResponse> {
    let client = state.client().await?;
    client
        .get_json(
            "/v1/agents/review/hunks",
            &[agent_workspace_pair(&query.workspace)],
        )
        .await
        .map_err(ShellError::from)
}

/// `agent_review_hunk_decision` — accept (`stage`) or revert (`discard`) exactly one hunk.
#[tauri::command]
pub async fn agent_review_hunk_decision(
    state: State<'_, AppState>,
    request: codedon_api::GitHunkDecisionRequest,
) -> CommandResult<codedon_api::GitHunkDecisionResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/agents/review/hunks", &request)
        .await
        .map_err(ShellError::from)
}

/// `agent_adapters` — the two pinned ACP adapters, their install dir and npm availability.
#[tauri::command]
pub async fn agent_adapters(
    state: State<'_, AppState>,
    query: codedon_api::AgentAdaptersQuery,
) -> CommandResult<codedon_api::AgentAdaptersResponse> {
    let client = state.client().await?;
    let pairs: Vec<(String, String)> = query
        .workspace
        .as_ref()
        .map(|workspace| vec![agent_workspace_pair(workspace)])
        .unwrap_or_default();
    client
        .get_json("/v1/agents/adapters", &pairs)
        .await
        .map_err(ShellError::from)
}

/// `agent_adapter_install` — the pinned npm argv, bounded and audited by the engine.
#[tauri::command]
pub async fn agent_adapter_install(
    state: State<'_, AppState>,
    request: codedon_api::AgentInstallRequest,
) -> CommandResult<codedon_api::AgentInstallResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/agents/adapters/install", &request)
        .await
        .map_err(ShellError::from)
}

/// `agent_history` — the persisted History rail (bounded, newest first).
#[tauri::command]
pub async fn agent_history(
    state: State<'_, AppState>,
    query: codedon_api::AgentHistoryQuery,
) -> CommandResult<codedon_api::AgentHistoryResponse> {
    let client = state.client().await?;
    let mut pairs = vec![("limit".to_string(), query.limit.to_string())];
    if let Some(workspace) = query.workspace.as_ref() {
        pairs.push(agent_workspace_pair(workspace));
    }
    client
        .get_json("/v1/agents/history", &pairs)
        .await
        .map_err(ShellError::from)
}

/// `agent_session_history` — one session's persisted transcript rows.
#[tauri::command]
pub async fn agent_session_history(
    state: State<'_, AppState>,
    session: String,
) -> CommandResult<codedon_api::AgentSessionHistoryResponse> {
    let client = state.client().await?;
    client
        .get_json(&format!("/v1/agents/sessions/{session}/history"), &[])
        .await
        .map_err(ShellError::from)
}

/// `agent_session_resume` — a `session/load`/`session/resume` start against a persisted session.
#[tauri::command]
pub async fn agent_session_resume(
    state: State<'_, AppState>,
    session: String,
    request: codedon_api::AgentHistoryResumeRequest,
) -> CommandResult<codedon_api::AgentSessionResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json(&format!("/v1/agents/sessions/{session}/resume"), &request)
        .await
        .map_err(ShellError::from)
}

/// `agent_receipt_draft` — the receipt-bridge draft over an exited terminal session.
#[tauri::command]
pub async fn agent_receipt_draft(
    state: State<'_, AppState>,
    request: codedon_api::AgentReceiptDraftRequest,
) -> CommandResult<codedon_api::AgentReceiptDraftResponse> {
    let client = state.client().await?;
    client
        .post_json("/v1/agents/receipt-draft", &request)
        .await
        .map_err(ShellError::from)
}
