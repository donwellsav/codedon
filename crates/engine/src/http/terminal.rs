//! `/v1/terminal/*` handlers (schema revision 7): the engine's bounded proxy to `codedon-terminald`.
//!
//! Why these routes exist at all: step 9 gave the **shell** a direct Tauri IPC path to the daemon
//! (raw byte channels, no token in the webview). An out-of-process MCP agent cannot use that path,
//! and a tool that shells out to the daemon behind the engine's back would bypass the engine's
//! policy. So the engine is the only writer: these handlers resolve the daemon exactly as the shell
//! does (same data directory, same token), call [`codedon_terminal::tools`], and project the
//! results. There is no second terminal implementation here.
//!
//! Honesty rules carried from the crate, visible in the wire types:
//!
//! * `input_accepted` is bytes-on-the-PTY, never "a turn started";
//! * `wait.satisfied:false` with `reason:"timeout"` is a result, not an error;
//! * `read.truncated`/`next_offset` are the cursor;
//! * `send` defaults to `guard_confirmation:true` and refuses a permission-shaped menu.
//!
//! Every call runs on the blocking pool: the daemon client is a synchronous socket client (the same
//! one the shell uses), and a `wait` can poll for up to 25 s (below the 30 s request deadline, so a
//! long wait cannot be killed by the transport timeout and reported as an error).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::response::Response;
use codedon_api::{
    ErrorCode, TerminalCloseQuery, TerminalCloseResponse, TerminalListQuery, TerminalListResponse,
    TerminalReadQuery, TerminalReadResponse, TerminalSendRequest, TerminalSendResponse,
    TerminalSessionView, TerminalWaitFor, TerminalWaitRequest, TerminalWaitResponse,
};
use codedon_model::TermSessionId;
use codedon_terminal::TerminalError;
use codedon_terminal::client::{ControlClient, KillOutcome, SessionSummary};
use codedon_terminal::runtime::TerminalPaths;
use codedon_terminal::tools;

use crate::http::AppState;
use crate::http::error;
use crate::http::extract::{ApiJson, ApiQuery};

/// `GET /v1/terminal/sessions`.
pub const TERMINAL_SESSIONS_PATH: &str = "/v1/terminal/sessions";
/// `GET /v1/terminal/sessions/{id}/screen`.
pub const TERMINAL_SCREEN_PATH: &str = "/v1/terminal/sessions/{id}/screen";
/// `POST /v1/terminal/sessions/{id}/input`.
pub const TERMINAL_INPUT_PATH: &str = "/v1/terminal/sessions/{id}/input";
/// `POST /v1/terminal/sessions/{id}/wait`.
pub const TERMINAL_WAIT_PATH: &str = "/v1/terminal/sessions/{id}/wait";
/// `DELETE /v1/terminal/sessions/{id}`.
pub const TERMINAL_SESSION_PATH: &str = "/v1/terminal/sessions/{id}";

/// The environment variable that points the engine at a non-default daemon data directory (tests
/// and a portable install); when unset, the client resolves the platform default like the shell.
pub const TERMINAL_DATA_DIR_ENV: &str = "CODEDON_TERMINAL_DATA_DIR";

/// The maximum `wait` deadline: below the engine's 30 s request deadline by design.
const MAX_WAIT_MS: u64 = 25_000;
/// Default `wait` deadline and idle window (the crate's defaults).
const DEFAULT_WAIT_MS: u64 = 30_000;
const DEFAULT_IDLE_MS: u64 = 500;

/// Resolve the daemon paths the same way the shell does, with the engine-only override.
fn daemon_paths() -> TerminalPaths {
    let explicit = std::env::var_os(TERMINAL_DATA_DIR_ENV).map(PathBuf::from);
    TerminalPaths::resolve(explicit.as_deref())
}

/// Run one blocking daemon call on the blocking pool with a fresh control connection.
async fn with_client<T, F>(job: F) -> Result<T, TerminalError>
where
    T: Send + 'static,
    F: FnOnce(&mut ControlClient) -> Result<T, TerminalError> + Send + 'static,
{
    let paths = daemon_paths();
    tokio::task::spawn_blocking(move || {
        let mut client = ControlClient::connect(&paths, "codedon-engine")?;
        job(&mut client)
    })
    .await
    .map_err(|error| TerminalError::Protocol(format!("the terminal task panicked: {error}")))?
}

/// Map the daemon client's typed failures onto the closed wire vocabulary.
fn terminal_error(error: TerminalError) -> Response {
    let (code, message) = match &error {
        TerminalError::DaemonUnavailable(message) => (ErrorCode::Unavailable, message.clone()),
        TerminalError::Io(message) => (
            ErrorCode::Unavailable,
            format!("the terminal daemon is not reachable: {message}"),
        ),
        TerminalError::Protocol(message) => (
            ErrorCode::Unavailable,
            format!("the terminal daemon answered something unexpected: {message}"),
        ),
        TerminalError::Remote(message) => {
            let lower = message.to_ascii_lowercase();
            if lower.contains("not found") || lower.contains("unknown session") {
                (ErrorCode::NotFound, message.clone())
            } else {
                (ErrorCode::InvalidRequest, message.clone())
            }
        }
        TerminalError::UnsupportedInMinor {
            feature,
            required,
            negotiated,
        } => (
            ErrorCode::Unavailable,
            format!(
                "unsupported_in_protocol_minor: feature={feature} requires minor {required}, \
                 negotiated {negotiated}"
            ),
        ),
        TerminalError::SessionNotFound(session) => (
            ErrorCode::NotFound,
            format!("no terminal session `{session}`"),
        ),
        TerminalError::Invalid(message) => (ErrorCode::InvalidRequest, message.clone()),
        TerminalError::AgentPromptBlocked => (
            ErrorCode::AgentPolicyDenied,
            "the screen looks like a permission/confirmation menu; a human must answer it"
                .to_string(),
        ),
    };
    tracing::info!(code = %code, error = %error, "terminal.request_refused");
    error::error_response(code, message)
}

fn invalid_session(id: &str) -> Response {
    error::error_response_with(
        ErrorCode::InvalidRequest,
        format!("`{id}` is not a terminal session id"),
        Some(("field", serde_json::json!("id"))),
    )
}

fn session_summary(row: SessionSummary) -> TerminalSessionView {
    TerminalSessionView {
        session_id: row.session_id,
        incarnation_id: row.incarnation_id,
        state: row.state,
        shell_state: row.shell_state,
        is_alive: row.is_alive,
        pid: row.pid,
        cwd: row.cwd,
        cols: row.cols,
        rows: row.rows,
        created_at_ms: row.created_at,
        command_line: row.command_line,
        exit_code: row.exit_code,
        ended_at_ms: row.ended_at_ms,
        declared_status: row.declared_status,
        status_source: row.status_source,
        recording_bytes: u64::try_from(row.recording_bytes).unwrap_or(u64::MAX),
        recording_truncated: row.recording_truncated,
        workspace: row.workspace,
        foreground_process: row.foreground_process,
    }
}

/// `GET /v1/terminal/sessions`.
pub async fn list(
    State(_state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<TerminalListQuery>,
) -> Response {
    let workspace = query.workspace.clone();
    let include_exited = query.include_exited;
    match with_client(move |client| tools::list(client, workspace.as_deref(), include_exited)).await
    {
        Ok(rows) => error::json_response(
            StatusCode::OK,
            &TerminalListResponse {
                sessions: rows.into_iter().map(session_summary).collect(),
            },
        ),
        Err(failure) => terminal_error(failure),
    }
}

/// `GET /v1/terminal/sessions/{id}/screen`.
pub async fn screen(
    State(_state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiQuery(query): ApiQuery<TerminalReadQuery>,
) -> Response {
    let Ok(session) = TermSessionId::parse(&id) else {
        return invalid_session(&id);
    };
    let options = tools::ReadOptions {
        offset: usize::try_from(query.offset).unwrap_or(usize::MAX),
        limit: query.limit.map_or(usize::MAX, |limit| {
            usize::try_from(limit).unwrap_or(usize::MAX)
        }),
        include_scrollback: query.include_scrollback,
    };
    match with_client(move |client| tools::read(client, &session, &options)).await {
        Ok(result) => error::json_response(
            StatusCode::OK,
            &TerminalReadResponse {
                text: result.text,
                offset: u64::try_from(result.offset).unwrap_or(u64::MAX),
                next_offset: u64::try_from(result.next_offset).unwrap_or(u64::MAX),
                total_chars: u64::try_from(result.total_chars).unwrap_or(u64::MAX),
                truncated: result.truncated,
                output_sequence: result.output_sequence,
            },
        ),
        Err(failure) => terminal_error(failure),
    }
}

/// `POST /v1/terminal/sessions/{id}/input`.
pub async fn input(
    State(_state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiJson(request): ApiJson<TerminalSendRequest>,
) -> Response {
    let Ok(session) = TermSessionId::parse(&id) else {
        return invalid_session(&id);
    };
    let TerminalSendRequest {
        text,
        submit,
        guard_confirmation,
    } = request;
    match with_client(move |client| {
        tools::send(client, &session, &text, submit, guard_confirmation)
    })
    .await
    {
        Ok(result) => error::json_response(
            StatusCode::OK,
            &TerminalSendResponse {
                input_accepted: result.input_accepted,
                submitted: result.submitted,
                bytes_written: u64::try_from(result.bytes_written).unwrap_or(u64::MAX),
            },
        ),
        Err(failure) => terminal_error(failure),
    }
}

/// `POST /v1/terminal/sessions/{id}/wait`.
pub async fn wait(
    State(_state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiJson(request): ApiJson<TerminalWaitRequest>,
) -> Response {
    let Ok(session) = TermSessionId::parse(&id) else {
        return invalid_session(&id);
    };
    let target = match request.wait_for {
        TerminalWaitFor::Exit => tools::WaitFor::Exit,
        TerminalWaitFor::Idle => tools::WaitFor::Idle,
        TerminalWaitFor::Attention => tools::WaitFor::Attention,
    };
    let timeout = Duration::from_millis(
        request
            .timeout_ms
            .unwrap_or(DEFAULT_WAIT_MS)
            .clamp(1, MAX_WAIT_MS),
    );
    let idle_ms = request.idle_ms.unwrap_or(DEFAULT_IDLE_MS);
    match with_client(move |client| tools::wait(client, &session, target, timeout, idle_ms)).await {
        Ok(result) => error::json_response(
            StatusCode::OK,
            &TerminalWaitResponse {
                satisfied: result.satisfied,
                awaiting: result.awaiting,
                exit_code: result.exit_code,
                reason: result.reason,
                output_sequence: result.output_sequence,
            },
        ),
        Err(failure) => terminal_error(failure),
    }
}

/// `DELETE /v1/terminal/sessions/{id}` — the fenced kill (the daemon's outcome is the result).
pub async fn close(
    State(_state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiQuery(query): ApiQuery<TerminalCloseQuery>,
) -> Response {
    let Ok(session) = TermSessionId::parse(&id) else {
        return invalid_session(&id);
    };
    let expected = query.expected_incarnation_id.clone();
    match with_client(move |client| client.kill(&session, expected.as_deref())).await {
        Ok(KillOutcome::Ended) => error::json_response(
            StatusCode::OK,
            &TerminalCloseResponse {
                session_id: id,
                outcome: "ended".to_string(),
                refused_reason: None,
            },
        ),
        Ok(KillOutcome::AlreadyExited) => error::json_response(
            StatusCode::OK,
            &TerminalCloseResponse {
                session_id: id,
                outcome: "already_exited".to_string(),
                refused_reason: None,
            },
        ),
        Ok(KillOutcome::Refused(reason)) => error::json_response(
            StatusCode::CONFLICT,
            &TerminalCloseResponse {
                session_id: id,
                outcome: "refused".to_string(),
                refused_reason: Some(reason),
            },
        ),
        Err(failure) => terminal_error(failure),
    }
}

#[cfg(test)]
mod tests {
    use codedon_api::ROUTES;

    #[test]
    fn every_terminal_route_is_in_the_contract_table() {
        for path in [
            super::TERMINAL_SESSIONS_PATH,
            super::TERMINAL_SCREEN_PATH,
            super::TERMINAL_INPUT_PATH,
            super::TERMINAL_WAIT_PATH,
            super::TERMINAL_SESSION_PATH,
        ] {
            assert!(
                ROUTES.iter().any(|route| route.path == path),
                "{path} is not a contract route"
            );
        }
    }
}
