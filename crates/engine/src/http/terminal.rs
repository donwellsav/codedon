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

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::response::Response;
use codedon_api::{
    ErrorCode, TerminalCloseQuery, TerminalCloseResponse, TerminalCreateRequest,
    TerminalCreatedView, TerminalFocusResponse, TerminalKind, TerminalListQuery,
    TerminalListResponse, TerminalReadQuery, TerminalReadResponse, TerminalRenameRequest,
    TerminalRenameResponse, TerminalResizeRequest, TerminalResizeResponse, TerminalSendRequest,
    TerminalSendResponse, TerminalSessionView, TerminalSplitDirection, TerminalSplitRequest,
    TerminalTranscriptResponse, TerminalWaitFor, TerminalWaitRequest, TerminalWaitResponse,
};
use codedon_model::TermSessionId;
use codedon_terminal::TerminalError;
use codedon_terminal::client::{ControlClient, KillOutcome, ListFilter, SessionSummary};
use codedon_terminal::control_env::ControlEnv;
use codedon_terminal::layout::Geometry;
use codedon_terminal::runtime::TerminalPaths;
use codedon_terminal::tools;
use serde::{Deserialize, Serialize};

use crate::http::AppState;
use crate::http::error;
use crate::http::extract::{ApiJson, ApiQuery};

/// `GET /v1/terminal/sessions`.
pub const TERMINAL_SESSIONS_PATH: &str = "/v1/terminal/sessions";
/// `POST /v1/terminal/sessions` (schema revision 14: create or reattach).
pub const TERMINAL_CREATE_PATH: &str = "/v1/terminal/sessions";
/// `GET /v1/terminal/sessions/{id}/screen`.
pub const TERMINAL_SCREEN_PATH: &str = "/v1/terminal/sessions/{id}/screen";
/// `POST /v1/terminal/sessions/{id}/input`.
pub const TERMINAL_INPUT_PATH: &str = "/v1/terminal/sessions/{id}/input";
/// `POST /v1/terminal/sessions/{id}/wait`.
pub const TERMINAL_WAIT_PATH: &str = "/v1/terminal/sessions/{id}/wait";
/// `POST /v1/terminal/sessions/{id}/split` (schema revision 14).
pub const TERMINAL_SPLIT_PATH: &str = "/v1/terminal/sessions/{id}/split";
/// `POST /v1/terminal/sessions/{id}/rename` (schema revision 14).
pub const TERMINAL_RENAME_PATH: &str = "/v1/terminal/sessions/{id}/rename";
/// `POST /v1/terminal/sessions/{id}/focus` (schema revision 14).
pub const TERMINAL_FOCUS_PATH: &str = "/v1/terminal/sessions/{id}/focus";
/// `POST /v1/terminal/sessions/{id}/resize` (schema revision 14).
pub const TERMINAL_RESIZE_PATH: &str = "/v1/terminal/sessions/{id}/resize";
/// `GET /v1/terminal/sessions/{id}/transcript` (schema revision 14).
pub const TERMINAL_TRANSCRIPT_PATH: &str = "/v1/terminal/sessions/{id}/transcript";
/// `DELETE /v1/terminal/sessions/{id}`.
pub const TERMINAL_SESSION_PATH: &str = "/v1/terminal/sessions/{id}";

/// The environment variable that points the engine at a non-default daemon data directory (tests
/// and a portable install); when unset, the client resolves the platform default like the shell.
pub const TERMINAL_DATA_DIR_ENV: &str = "CODEDON_TERMINAL_DATA_DIR";

/// The engine's own small display records (tab label, launcher kind, focus intent).
///
/// The daemon has no label/kind/focus field: those are presentation facts. Keeping them in the
/// engine's data directory (rather than in memory) means an engine restart does not lose the names
/// an agent and a human agreed on, and the file is bounded so it can never grow without limit.
pub const TERMINAL_STORE_FILE: &str = "terminal-store.json";
/// The most labels/kinds the store keeps (ULID order means the oldest fall out first).
const TERMINAL_STORE_MAX_ENTRIES: usize = 256;
/// The most characters a renamed tab label keeps (the old panel's rule).
const TERMINAL_LABEL_MAX_CHARS: usize = 48;
/// The default geometry a create without explicit dimensions uses.
const DEFAULT_COLS: u16 = 120;
const DEFAULT_ROWS: u16 = 30;

/// The maximum `wait` deadline: below the engine's 30 s request deadline by design.
const MAX_WAIT_MS: u64 = 25_000;
/// Default `wait` deadline and idle window (the crate's defaults).
const DEFAULT_WAIT_MS: u64 = 30_000;
const DEFAULT_IDLE_MS: u64 = 500;

/// The engine-kept presentation records for terminal sessions.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
struct TerminalStore {
    /// Display labels by durable session id.
    #[serde(default)]
    labels: BTreeMap<String, String>,
    /// Launcher tags by durable session id (so a split can inherit the parent's tag).
    #[serde(default)]
    kinds: BTreeMap<String, TerminalKind>,
    /// The session the last `focus` route recorded as the one a shell should focus.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    focused: Option<String>,
}

impl TerminalStore {
    /// Drop the oldest labels/kinds when the store is over its bound (ids sort by creation time).
    fn trim(&mut self) {
        while self.labels.len() > TERMINAL_STORE_MAX_ENTRIES {
            let oldest = self.labels.keys().next().cloned();
            match oldest {
                Some(key) => {
                    self.labels.remove(&key);
                }
                None => break,
            }
        }
        while self.kinds.len() > TERMINAL_STORE_MAX_ENTRIES {
            let oldest = self.kinds.keys().next().cloned();
            match oldest {
                Some(key) => {
                    self.kinds.remove(&key);
                }
                None => break,
            }
        }
    }
}

/// Resolve the store path inside the engine's data directory (never outside it).
fn store_path(state: &AppState) -> Option<PathBuf> {
    state
        .data_dir
        .join_component(TERMINAL_STORE_FILE)
        .ok()
        .map(|path| PathBuf::from(path.as_str()))
}

/// Read the store; a missing or unreadable file is the empty store (never a request failure: the
/// terminal routes must keep working when only presentation metadata is lost).
fn read_store(state: &AppState) -> TerminalStore {
    let Some(path) = store_path(state) else {
        return TerminalStore::default();
    };
    read_store_at(&path)
}

fn read_store_at(path: &Path) -> TerminalStore {
    match std::fs::read_to_string(path) {
        Ok(text) => match serde_json::from_str::<TerminalStore>(&text) {
            Ok(store) => store,
            Err(error) => {
                tracing::warn!(%error, "terminal.store_unreadable");
                TerminalStore::default()
            }
        },
        Err(_) => TerminalStore::default(),
    }
}

/// Write the store atomically (temp file in the same directory, then rename).
fn write_store(state: &AppState, store: TerminalStore) -> std::io::Result<()> {
    let Some(path) = store_path(state) else {
        return Ok(());
    };
    write_store_at(&path, &store)
}

fn write_store_at(path: &Path, store: &TerminalStore) -> std::io::Result<()> {
    let mut trimmed = store.clone();
    trimmed.trim();
    let text = serde_json::to_string_pretty(&trimmed)
        .map_err(|error| std::io::Error::other(error.to_string()))?;
    let temp = path.with_extension("json.tmp");
    std::fs::write(&temp, text)?;
    if std::fs::rename(&temp, path).is_err() {
        // Windows refuses to rename over an existing file; the store is small and re-writable, so
        // removing the stale copy first is the safe fallback (a lost update costs one label).
        let _ = std::fs::remove_file(path);
        std::fs::rename(&temp, path)?;
    }
    Ok(())
}

/// Clean a rename label the way the old panel did: control characters removed, whitespace
/// collapsed, trimmed, at most 48 characters. Empty means "reset to the default".
fn clean_label(raw: &str) -> Option<String> {
    let filtered: String = raw
        .chars()
        .filter(|character| !character.is_control() || matches!(character, '\t' | '\n' | '\r'))
        .collect();
    let collapsed = filtered.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return None;
    }
    Some(collapsed.chars().take(TERMINAL_LABEL_MAX_CHARS).collect())
}

/// Resolve the daemon paths the same way the shell does, with the engine-only override.
fn daemon_paths() -> TerminalPaths {
    let explicit = std::env::var_os(TERMINAL_DATA_DIR_ENV).map(PathBuf::from);
    TerminalPaths::resolve(explicit.as_deref())
}

/// The documented `CODEDON_TERMINAL_*` control environment injected into a created session.
///
/// This is what lets an agent that is launched **through the engine** (the MCP `terminal_create` /
/// `terminal_split` tools, the launcher's engine-created rows) drive its own session with the
/// `codedond terminal` CLI even though the caller never supplied the environment. It mirrors the
/// shell's injection (`codedon_terminal::control_env`): the session id, the daemon endpoint and its
/// per-start token, the resolved working directory and the engine binary path. The token is read
/// into a zeroizing buffer, goes only into the child's environment, and is never returned, logged or
/// written to the terminal store; when the token file cannot be read the session gets the
/// session/workspace/CLI variables only (the honest degrade, exactly like the in-process fallback).
fn control_env(session: &TermSessionId, cwd: Option<&str>) -> Vec<(String, String)> {
    control_env_at(&daemon_paths(), session, cwd)
}

/// [`control_env`] with explicit paths (the unit-testable half; the route passes the resolved
/// daemon paths).
fn control_env_at(
    paths: &TerminalPaths,
    session: &TermSessionId,
    cwd: Option<&str>,
) -> Vec<(String, String)> {
    let record = paths.pid_record();
    let endpoint = paths.endpoint_for(record.as_ref());
    let cli = std::env::current_exe()
        .ok()
        .map(|path| path.to_string_lossy().into_owned());
    let mut env = BTreeMap::new();
    match paths.read_token() {
        Ok(token) => ControlEnv::daemon(
            session.as_str(),
            endpoint,
            token.as_str(),
            cwd.map(str::to_string),
            cli,
        ),
        Err(_) => ControlEnv::in_process(session.as_str(), cwd.map(str::to_string), cli),
    }
    .apply(&mut env);
    env.into_iter().collect()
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
        TerminalError::Timeout(message) => (
            ErrorCode::Unavailable,
            format!("the terminal daemon did not answer: {message}"),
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

fn session_summary(row: SessionSummary, store: &TerminalStore) -> TerminalSessionView {
    let focused = store.focused.as_deref() == Some(row.session_id.as_str());
    TerminalSessionView {
        label: store.labels.get(&row.session_id).cloned(),
        focused,
        kind: store.kinds.get(&row.session_id).copied(),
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
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<TerminalListQuery>,
) -> Response {
    let workspace = query.workspace.clone();
    let include_exited = query.include_exited;
    match with_client(move |client| tools::list(client, workspace.as_deref(), include_exited)).await
    {
        Ok(rows) => {
            let store = read_store(&state);
            error::json_response(
                StatusCode::OK,
                &TerminalListResponse {
                    sessions: rows
                        .into_iter()
                        .map(|row| session_summary(row, &store))
                        .collect(),
                },
            )
        }
        Err(failure) => terminal_error(failure),
    }
}

/// One live terminal row for attention: the daemon facts plus the last non-empty line.
pub struct AttentionTerminal {
    /// The daemon row.
    pub summary: SessionSummary,
    /// The last visible non-empty line (escape-free), when readable.
    pub last_line: Option<String>,
    /// True only for the bounded confirmation/menu heuristic (never a plain shell prompt).
    pub confirmation: bool,
}

/// The daemon's live sessions for the durable attention list.
///
/// At most 20 live sessions are screen-read; a daemon problem in one session never hides the
/// declared-status rows.
pub async fn attention_sessions() -> Result<Vec<AttentionTerminal>, TerminalError> {
    with_client(|client| {
        let mut filter = ListFilter::all();
        filter.include_exited = true;
        let rows = client.list_sessions(&filter)?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let (last_line, confirmation) = if row.is_alive && out.len() < 20 {
                row.term_id()
                    .ok()
                    .and_then(|session| {
                        let payload = client.get_snapshot(&session, true).ok()?;
                        let screen = tools::parse_visible_projection(&payload).ok()?;
                        Some((
                            screen.last_non_empty_line().map(str::to_string),
                            tools::looks_like_confirmation_menu(&screen),
                        ))
                    })
                    .unwrap_or((None, false))
            } else {
                (None, false)
            };
            out.push(AttentionTerminal {
                summary: row,
                last_line,
                confirmation,
            });
        }
        Ok(out)
    })
    .await
}

fn invalid_field(field: &str, message: impl Into<String>) -> Response {
    error::error_response_with(
        ErrorCode::InvalidRequest,
        message.into(),
        Some(("field", serde_json::json!(field))),
    )
}

/// The daemon's session rows, including retained exited ones (the existence check).
async fn find_session(session: TermSessionId) -> Result<Option<SessionSummary>, TerminalError> {
    with_client(move |client| {
        let mut filter = ListFilter::all();
        filter.include_exited = true;
        let rows = client.list_sessions(&filter)?;
        Ok(rows
            .into_iter()
            .find(|row| row.session_id == session.as_str()))
    })
    .await
}

/// Validate the launcher tag and the mutually-exclusive process selection.
fn process_selection(argv: Option<Vec<String>>, command: Option<String>) -> Result<(), Response> {
    if argv.is_some() && command.is_some() {
        return Err(invalid_field(
            "argv",
            "argv and command are mutually exclusive: argv runs verbatim, command goes through the shell",
        ));
    }
    Ok(())
}

/// Validate the workspace tag before any daemon contact (a bad label is a caller error, not an
/// availability failure) and return the geometry the request asked for.
fn requested_geometry(cols: Option<u16>, rows: Option<u16>) -> Result<Geometry, Response> {
    Geometry::new(cols.unwrap_or(DEFAULT_COLS), rows.unwrap_or(DEFAULT_ROWS))
        .map_err(|error| invalid_field("cols", error.to_string()))
}

/// Validate a `ws-…` scope label with the daemon's own rule.
fn validate_workspace(workspace: &str) -> Result<(), Response> {
    codedon_terminal::protocol::validate_workspace_tag(workspace)
        .map_err(|error| invalid_field("workspace", error))
}

/// `POST /v1/terminal/sessions` — create a session, or attach to the remembered one.
pub async fn create(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<TerminalCreateRequest>,
) -> Response {
    if let Err(response) = process_selection(request.argv.clone(), request.command.clone()) {
        return response;
    }
    let geometry = match requested_geometry(request.cols, request.rows) {
        Ok(geometry) => geometry,
        Err(response) => return response,
    };
    if let Some(workspace) = request.workspace.as_deref()
        && let Err(response) = validate_workspace(workspace)
    {
        return response;
    }
    let session = match request.session_id.as_deref() {
        Some(raw) => match TermSessionId::parse(raw) {
            Ok(session) => session,
            Err(_) => return invalid_session(raw),
        },
        None => TermSessionId::mint(),
    };
    let label = request.label.as_deref().and_then(clean_label);
    let kind = request.kind;
    let mut create = codedon_terminal::client::CreateRequest::shell(
        session.clone(),
        geometry,
        request.cwd.clone(),
    );
    create.argv = request.argv;
    create.command = request.command;
    create.attach_only = request.attach_only;
    // The documented control environment: an agent launched through this route can drive its own
    // session with `codedond terminal` (the shell injects the same variables when it creates one).
    create.env = control_env(&session, request.cwd.as_deref());
    if let Some(workspace) = request.workspace.clone() {
        create = match create.with_workspace(workspace) {
            Ok(create) => create,
            Err(failure) => return terminal_error(failure),
        };
    }
    let created_session = session.clone();
    let outcome = with_client(move |client| {
        let attached = client.create_or_attach(&create)?;
        // One extra read resolves the facts the daemon observed (the resolved cwd, pid, command
        // line) rather than echoing the request.
        let mut filter = ListFilter::all();
        filter.include_exited = true;
        let row = client
            .list_sessions(&filter)?
            .into_iter()
            .find(|row| row.session_id == created_session.as_str());
        Ok((attached, row))
    })
    .await;
    match outcome {
        Ok((attached, row)) => {
            if attached.is_new {
                let mut store = read_store(&state);
                store.kinds.insert(session.as_str().to_string(), kind);
                if let Some(label) = label.as_deref() {
                    store
                        .labels
                        .insert(session.as_str().to_string(), label.to_string());
                }
                if let Err(error) = write_store(&state, store) {
                    tracing::warn!(%error, "terminal.store_write_failed");
                }
            }
            error::json_response(
                StatusCode::OK,
                &TerminalCreatedView {
                    session_id: session.as_str().to_string(),
                    incarnation_id: attached.incarnation_id,
                    is_new: attached.is_new,
                    pid: attached
                        .pid
                        .or_else(|| row.as_ref().and_then(|row| row.pid)),
                    cwd: row.as_ref().and_then(|row| row.cwd.clone()).or(request.cwd),
                    workspace: attached.workspace,
                    kind,
                    label,
                    split_from: None,
                    direction: None,
                    cols: row.as_ref().map_or(geometry.cols, |row| row.cols),
                    rows: row.as_ref().map_or(geometry.rows, |row| row.rows),
                },
            )
        }
        Err(failure) => terminal_error(failure),
    }
}

/// `POST /v1/terminal/sessions/{id}/split` — a second session in the parent's workspace/cwd.
///
/// The engine has no pane tree: it creates the sibling session and reports the parent/direction so
/// the shell can place it. The pane geometry and the split ratio stay the shell's.
pub async fn split(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiJson(request): ApiJson<TerminalSplitRequest>,
) -> Response {
    let Ok(parent_id) = TermSessionId::parse(&id) else {
        return invalid_session(&id);
    };
    if let Err(response) = process_selection(request.argv.clone(), request.command.clone()) {
        return response;
    }
    let parent = match find_session(parent_id.clone()).await {
        Ok(Some(parent)) => parent,
        Ok(None) => {
            return error::error_response_with(
                ErrorCode::NotFound,
                format!("no terminal session `{parent_id}`"),
                None,
            );
        }
        Err(failure) => return terminal_error(failure),
    };
    if !parent.is_alive {
        return error::error_response_with(
            ErrorCode::InvalidRequest,
            format!("terminal session `{parent_id}` has exited; create a new session instead"),
            Some(("field", serde_json::json!("id"))),
        );
    }
    let direction = request.direction.unwrap_or(TerminalSplitDirection::Right);
    let geometry = match Geometry::new(parent.cols, parent.rows) {
        Ok(geometry) => geometry,
        Err(failure) => return invalid_field("cols", failure.to_string()),
    };
    let session = TermSessionId::mint();
    let store = read_store(&state);
    let kind = store
        .kinds
        .get(parent_id.as_str())
        .copied()
        .unwrap_or(TerminalKind::Shell);
    let label = request.label.as_deref().and_then(clean_label);
    let session_cwd = request.cwd.clone().or_else(|| parent.cwd.clone());
    let mut create = codedon_terminal::client::CreateRequest::shell(
        session.clone(),
        geometry,
        session_cwd.clone(),
    );
    create.argv = request.argv;
    create.command = request.command;
    create.env = control_env(&session, session_cwd.as_deref());
    if let Some(workspace) = parent.workspace.clone() {
        create = match create.with_workspace(workspace) {
            Ok(create) => create,
            Err(failure) => return terminal_error(failure),
        };
    }
    let created_session = session.clone();
    let outcome = with_client(move |client| {
        let attached = client.create_or_attach(&create)?;
        let mut filter = ListFilter::all();
        filter.include_exited = true;
        let row = client
            .list_sessions(&filter)?
            .into_iter()
            .find(|row| row.session_id == created_session.as_str());
        Ok((attached, row))
    })
    .await;
    match outcome {
        Ok((attached, row)) => {
            let mut updated = store;
            updated.kinds.insert(session.as_str().to_string(), kind);
            if let Some(label) = label.as_deref() {
                updated
                    .labels
                    .insert(session.as_str().to_string(), label.to_string());
            }
            if let Err(error) = write_store(&state, updated) {
                tracing::warn!(%error, "terminal.store_write_failed");
            }
            error::json_response(
                StatusCode::OK,
                &TerminalCreatedView {
                    session_id: session.as_str().to_string(),
                    incarnation_id: attached.incarnation_id,
                    is_new: attached.is_new,
                    pid: attached
                        .pid
                        .or_else(|| row.as_ref().and_then(|row| row.pid)),
                    cwd: row.as_ref().and_then(|row| row.cwd.clone()),
                    workspace: attached.workspace.or(parent.workspace),
                    kind,
                    label,
                    split_from: Some(parent_id.as_str().to_string()),
                    direction: Some(direction),
                    cols: row.as_ref().map_or(geometry.cols, |row| row.cols),
                    rows: row.as_ref().map_or(geometry.rows, |row| row.rows),
                },
            )
        }
        Err(failure) => terminal_error(failure),
    }
}

/// `POST /v1/terminal/sessions/{id}/rename` — record the tab label (the daemon has no label field).
pub async fn rename(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiJson(request): ApiJson<TerminalRenameRequest>,
) -> Response {
    let Ok(session) = TermSessionId::parse(&id) else {
        return invalid_session(&id);
    };
    match find_session(session.clone()).await {
        Ok(Some(_)) => {}
        Ok(None) => {
            return error::error_response_with(
                ErrorCode::NotFound,
                format!("no terminal session `{session}`"),
                None,
            );
        }
        Err(failure) => return terminal_error(failure),
    }
    let label = clean_label(&request.label);
    let mut store = read_store(&state);
    match label.as_deref() {
        Some(label) => {
            store
                .labels
                .insert(session.as_str().to_string(), label.to_string());
        }
        None => {
            store.labels.remove(session.as_str());
        }
    }
    if let Err(error) = write_store(&state, store) {
        return error::error_response(
            ErrorCode::Internal,
            format!("could not record the terminal label: {error}"),
        );
    }
    error::json_response(
        StatusCode::OK,
        &TerminalRenameResponse {
            session_id: session.as_str().to_string(),
            label,
        },
    )
}

/// `POST /v1/terminal/sessions/{id}/focus` — record the session a shell should focus.
///
/// This is intent, not GUI state: the engine cannot move the focus of another process's window.
/// `applies_to:"shell"` says where the action must happen; the answer carries the daemon's liveness
/// fact so a caller can tell "focus recorded on a dead session" from a live one.
pub async fn focus(State(state): State<Arc<AppState>>, AxumPath(id): AxumPath<String>) -> Response {
    let Ok(session) = TermSessionId::parse(&id) else {
        return invalid_session(&id);
    };
    let row = match find_session(session.clone()).await {
        Ok(Some(row)) => row,
        Ok(None) => {
            return error::error_response_with(
                ErrorCode::NotFound,
                format!("no terminal session `{session}`"),
                None,
            );
        }
        Err(failure) => return terminal_error(failure),
    };
    let mut store = read_store(&state);
    store.focused = Some(session.as_str().to_string());
    if let Err(error) = write_store(&state, store) {
        return error::error_response(
            ErrorCode::Internal,
            format!("could not record the terminal focus intent: {error}"),
        );
    }
    error::json_response(
        StatusCode::OK,
        &TerminalFocusResponse {
            session_id: session.as_str().to_string(),
            focused: true,
            live: row.is_alive,
            applies_to: "shell".to_string(),
        },
    )
}

/// `POST /v1/terminal/sessions/{id}/resize` — advisory: the shell's next measured frame may win.
pub async fn resize(
    State(_state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiJson(request): ApiJson<TerminalResizeRequest>,
) -> Response {
    let Ok(session) = TermSessionId::parse(&id) else {
        return invalid_session(&id);
    };
    let geometry = match Geometry::new(request.cols, request.rows) {
        Ok(geometry) => geometry,
        Err(failure) => return invalid_field("cols", failure.to_string()),
    };
    match with_client(move |client| client.resize(&session, geometry)).await {
        Ok(()) => error::json_response(
            StatusCode::OK,
            &TerminalResizeResponse {
                session_id: id,
                cols: geometry.cols,
                rows: geometry.rows,
            },
        ),
        Err(failure) => terminal_error(failure),
    }
}

/// `GET /v1/terminal/sessions/{id}/transcript` — the raw recording, never a rendered screen.
pub async fn transcript(
    State(_state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let Ok(session) = TermSessionId::parse(&id) else {
        return invalid_session(&id);
    };
    match with_client(move |client| client.transcript(&session)).await {
        Ok(view) => error::json_response(
            StatusCode::OK,
            &TerminalTranscriptResponse {
                session_id: view.session_id,
                incarnation_id: view.incarnation_id,
                command_line: view.command_line,
                cwd: view.cwd,
                cols: view.cols,
                rows: view.rows,
                started_at_ms: view.started_at_ms,
                ended_at_ms: view.ended_at_ms,
                exit_code: view.exit_code,
                is_alive: view.is_alive,
                retained_bytes: u64::try_from(view.bytes).unwrap_or(u64::MAX),
                total_bytes: view.total_bytes,
                truncated: view.truncated,
                alt_screen_seen: view.alt_screen_seen,
                alt_screen_active: view.alt_screen_active,
                text: view.data,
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
    use super::*;
    use codedon_api::{ROUTES, TerminalKind};

    /// The engine's create/split injection: a daemon-backed session gets the session id, the
    /// endpoint from the daemon's own pid record, the token file's value, the cwd and the CLI path;
    /// a missing token degrades to the session-only environment instead of failing the create.
    #[test]
    fn the_control_environment_is_built_from_the_daemon_paths_without_leaking_in_debug() {
        use codedon_terminal::control_env;

        let dir = tempfile::tempdir().expect("daemon dir");
        let token = "0f8fad5b-d9cb-469f-a165-70867728950e";
        std::fs::write(dir.path().join("terminald.token"), token).expect("token");
        let endpoint = if cfg!(windows) {
            r"\\.\pipe\codedon-engine-env-unit".to_string()
        } else {
            dir.path()
                .join("terminald.sock")
                .to_string_lossy()
                .into_owned()
        };
        let record = codedon_terminal::protocol::DaemonPidRecord {
            pid: 4242,
            started_at_ms: 0,
            entry_path: None,
            app_version: None,
            launch_nonce: None,
            spawner_exec_path: None,
            endpoint: Some(endpoint.clone()),
            token_path: Some(
                dir.path()
                    .join("terminald.token")
                    .to_string_lossy()
                    .into_owned(),
            ),
            linux_start_ticks: None,
            boot_id: None,
            cgroup_unit: None,
        };
        std::fs::write(
            dir.path().join("terminald.pid.json"),
            serde_json::to_vec(&record).expect("record json"),
        )
        .expect("pid record");

        let paths = TerminalPaths::resolve(Some(dir.path()));
        let session = TermSessionId::mint();
        let env = super::control_env_at(&paths, &session, Some("/work/project"));
        let map: BTreeMap<_, _> = env.into_iter().collect();
        assert_eq!(map[control_env::SESSION_ENV], session.as_str());
        assert_eq!(map[control_env::SOCKET_ENV], endpoint);
        assert_eq!(map[control_env::TOKEN_ENV], token);
        assert_eq!(map[control_env::WORKSPACE_ENV], "/work/project");
        assert!(map.contains_key(control_env::CLI_ENV));

        // A token that cannot be read degrades, it does not invent one.
        std::fs::remove_file(dir.path().join("terminald.token")).expect("remove token");
        let degraded = super::control_env_at(&paths, &session, None);
        let degraded: BTreeMap<_, _> = degraded.into_iter().collect();
        assert!(!degraded.contains_key(control_env::TOKEN_ENV));
        assert!(!degraded.contains_key(control_env::SOCKET_ENV));
        assert_eq!(degraded[control_env::SESSION_ENV], session.as_str());
    }

    #[test]
    fn every_terminal_route_is_in_the_contract_table() {
        for path in [
            super::TERMINAL_SESSIONS_PATH,
            super::TERMINAL_CREATE_PATH,
            super::TERMINAL_SCREEN_PATH,
            super::TERMINAL_INPUT_PATH,
            super::TERMINAL_WAIT_PATH,
            super::TERMINAL_SPLIT_PATH,
            super::TERMINAL_RENAME_PATH,
            super::TERMINAL_FOCUS_PATH,
            super::TERMINAL_RESIZE_PATH,
            super::TERMINAL_TRANSCRIPT_PATH,
            super::TERMINAL_SESSION_PATH,
        ] {
            assert!(
                ROUTES.iter().any(|route| route.path == path),
                "{path} is not a contract route"
            );
        }
    }

    #[test]
    fn rename_labels_are_cleaned_the_old_panel_way() {
        assert_eq!(super::clean_label("  Tests  "), Some("Tests".to_string()));
        assert_eq!(
            super::clean_label("a\tb\nc  d"),
            Some("a b c d".to_string()),
            "control characters are removed and runs collapse"
        );
        assert_eq!(super::clean_label("   "), None, "empty resets the label");
        assert_eq!(super::clean_label("x\u{1b}[31m"), Some("x[31m".to_string()));
        let long = "a".repeat(120);
        assert_eq!(
            super::clean_label(&long).map(|label| label.chars().count()),
            Some(super::TERMINAL_LABEL_MAX_CHARS)
        );
    }

    #[test]
    fn the_store_is_bounded_and_round_trips() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(super::TERMINAL_STORE_FILE);
        let mut store = super::TerminalStore::default();
        for index in 0..(super::TERMINAL_STORE_MAX_ENTRIES + 10) {
            store
                .labels
                .insert(format!("term-{index:032}"), format!("label-{index}"));
        }
        store
            .kinds
            .insert("term-keep".to_string(), TerminalKind::Agent);
        store.focused = Some("term-keep".to_string());
        super::write_store_at(&path, &store).expect("write");
        let loaded = super::read_store_at(&path);
        assert_eq!(loaded.labels.len(), super::TERMINAL_STORE_MAX_ENTRIES);
        assert_eq!(loaded.kinds.get("term-keep"), Some(&TerminalKind::Agent));
        assert_eq!(loaded.focused.as_deref(), Some("term-keep"));
        // A corrupt store is the empty store, never a request failure.
        std::fs::write(&path, "{not json").expect("corrupt");
        let recovered = super::read_store_at(&path);
        assert!(recovered.labels.is_empty());
        assert!(recovered.focused.is_none());
    }
}
