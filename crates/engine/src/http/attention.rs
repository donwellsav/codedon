//! `/v1/attention` (schema revision 37): the engine-owned durable attention list.

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;

use codedon_api::{
    AttentionDismissRequest, AttentionDismissResponse, AttentionItemView, AttentionResponse,
    CheckListQuery, JobListQuery,
};

use crate::http::AppState;
use crate::http::error;

/// `GET /v1/attention`.
pub async fn list(State(state): State<Arc<AppState>>) -> Response {
    let mut items = Vec::new();
    // A failed check owns a failed job; the check row is the human-facing one, so suppress the
    // duplicate job row by its exact job id.
    let failed_check_jobs = state.b3.checks.failed_job_ids().unwrap_or_default();
    for status in ["failed", "interrupted"] {
        let query = JobListQuery {
            status: Some(status.to_string()),
            kind: None,
            limit: Some(100),
            after: None,
        };
        let Ok(response) = state.b3.jobs.list(&query) else {
            return error::error_response(codedon_api::ErrorCode::Internal, "job list failed");
        };
        for job in response.jobs {
            if failed_check_jobs.contains(&job.id) {
                continue;
            }
            let id = format!("job:{}", job.id);
            if state.attention.is_dismissed(&id) {
                continue;
            }
            let failed = job.phase == "failed";
            items.push(AttentionItemView {
                id,
                source: "job".to_string(),
                severity: if failed { "failure" } else { "warning" }.to_string(),
                title: format!(
                    "{} {}",
                    job.label.as_deref().unwrap_or(&job.kind),
                    job.phase
                ),
                detail: job
                    .error
                    .clone()
                    .or_else(|| {
                        job.exit_code
                            .map(|code| format!("exit code {code}; open the job log"))
                    })
                    .unwrap_or_else(|| "open the job log for details".to_string()),
                at: job.finished_at.clone().or(Some(job.created_at.clone())),
                command: "activity.jobs".to_string(),
                action: "Open job".to_string(),
            });
        }
    }
    let query = CheckListQuery {
        root: None,
        limit: Some(100),
    };
    let Ok(checks) = state.b3.checks.list(&query) else {
        return error::error_response(codedon_api::ErrorCode::Internal, "check list failed");
    };
    for check in checks.checks {
        if check.status != "fail" && check.status != "error" {
            continue;
        }
        let id = format!("check:{}", check.id);
        if state.attention.is_dismissed(&id) {
            continue;
        }
        items.push(AttentionItemView {
            id,
            source: "check".to_string(),
            severity: "failure".to_string(),
            title: format!("{} check {}", check.kind, check.status),
            detail: format!(
                "{} error(s), {} warning(s); open Problems for the rows",
                check.summary.errors, check.summary.warnings
            ),
            at: Some(check.finished_at.clone()),
            command: "activity.problems".to_string(),
            action: "Open Problems".to_string(),
        });
    }
    if let Ok(terminals) = crate::http::terminal::attention_sessions().await {
        for terminal in terminals {
            let declared = terminal.summary.declared_status.as_deref() == Some("blocked");
            let heuristic = terminal.confirmation;
            if !declared && !heuristic {
                continue;
            }
            let id = format!("terminal:{}", terminal.summary.session_id);
            if state.attention.is_dismissed(&id) {
                continue;
            }
            let label = if terminal.summary.command_line.trim().is_empty() {
                "terminal".to_string()
            } else {
                terminal.summary.command_line.clone()
            };
            let detail = if declared {
                terminal.summary.cwd.clone().map_or_else(
                    || "declared blocked by the terminal".to_string(),
                    |cwd| format!("declared blocked · {cwd}"),
                )
            } else {
                format!(
                    "heuristic prompt-shaped line: \"{}\"",
                    terminal
                        .last_line
                        .as_deref()
                        .unwrap_or_default()
                        .trim()
                        .chars()
                        .take(120)
                        .collect::<String>()
                )
            };
            items.push(AttentionItemView {
                id,
                source: "terminal".to_string(),
                severity: "needs-you".to_string(),
                title: format!("{label} needs you"),
                detail,
                at: None,
                command: "dock.terminal".to_string(),
                action: "Open terminal".to_string(),
            });
        }
    }
    let sessions = state.agents.service().list().await;
    for session in sessions {
        for permission in session.pending_permissions {
            let id = format!("agent:{}", permission.request_id);
            if state.attention.is_dismissed(&id) {
                continue;
            }
            items.push(AttentionItemView {
                id,
                source: "agent".to_string(),
                severity: "needs-you".to_string(),
                title: format!("{} needs approval", session.harness),
                detail: permission.tool_title,
                at: Some(permission.at),
                command: "activity.agents".to_string(),
                action: "Review".to_string(),
            });
        }
    }
    let rank = |severity: &str| match severity {
        "needs-you" => 0,
        "failure" => 1,
        _ => 2,
    };
    items.sort_by(|left, right| {
        rank(&left.severity)
            .cmp(&rank(&right.severity))
            .then_with(|| right.at.cmp(&left.at))
    });
    items.truncate(100);
    error::json_response(StatusCode::OK, &AttentionResponse { items })
}

/// `POST /v1/attention/dismiss` — never an agent approval.
pub async fn dismiss(
    State(state): State<Arc<AppState>>,
    axum::Json(request): axum::Json<AttentionDismissRequest>,
) -> Response {
    if request.id.starts_with("agent:") || request.id.starts_with("terminal:") {
        return error::error_response(
            codedon_api::ErrorCode::InvalidRequest,
            "a live agent approval or terminal needs-you is not dismissible; answer it or clear it",
        );
    }
    if !state.attention.dismiss(&request.id) {
        return error::error_response(
            codedon_api::ErrorCode::Internal,
            "the dismissal could not be persisted",
        );
    }
    error::json_response(
        StatusCode::OK,
        &AttentionDismissResponse {
            id: request.id,
            dismissed: true,
        },
    )
}
