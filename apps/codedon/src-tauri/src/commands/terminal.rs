//! The terminal command layer: thin typed proxies over [`crate::terminal::TerminalManager`].
//!
//! The webview never holds the daemon token and has no generic "talk to the daemon" command. It can
//! only: list sessions, attach a pane (providing its per-pane raw byte Channel and event Channel),
//! write input for an attached session, resize it, detach it, kill it, fetch a transcript, and read
//! the backend diagnostics line. Terminal **bytes** only travel as `InvokeResponseBody::Raw` on the
//! attach command's Channel; the event Channel carries control JSON (`exit`, `gap`, `streamClosed`).
//!
//! `argv` is the **verbatim** exec shape (terminald protocol minor 4, `exec-argv-v1`): each array
//! entry is one argument, never a shell line. The daemon and the in-process fallback both exec it
//! as-is. `command` is the older platform-shell form and is mutually exclusive with `argv`.

use std::collections::HashMap;

use serde_json::{Value, json};
use tauri::State;
use tauri::ipc::{Channel, InvokeResponseBody};

use codedon_model::TermSessionId;
use codedon_terminal::client::restore_seed;
use codedon_terminal::layout::Geometry;

use crate::commands::CommandResult;
use crate::error::{ShellError, codes};
use crate::terminal::{TerminalState, terminal_error};

fn invalid(message: impl Into<String>) -> ShellError {
    ShellError::new(codes::INVALID_ARGUMENT, message)
}

fn parse_session(session_id: &str) -> CommandResult<TermSessionId> {
    TermSessionId::parse(session_id)
        .map_err(|error| invalid(format!("invalid terminal session id: {error}")))
}

fn parse_geometry(cols: u16, rows: u16) -> CommandResult<Geometry> {
    Geometry::new(cols, rows).map_err(|error| invalid(error.to_string()))
}

/// Run one manager call on a blocking worker; a slow daemon never freezes the UI thread.
async fn run_terminal<T, F>(state: &TerminalState, work: F) -> CommandResult<T>
where
    T: Send + 'static,
    F: FnOnce(&mut crate::terminal::TerminalManager) -> CommandResult<T> + Send + 'static,
{
    let handle = state.handle();
    tokio::task::spawn_blocking(move || handle.with(work))
        .await
        .map_err(|error| ShellError::new(codes::INTERNAL, error.to_string()))?
}

/// The one-line diagnostics the UI shows: which backend, which daemon build, which protocol.
#[tauri::command]
pub async fn terminal_backend(state: State<'_, TerminalState>) -> CommandResult<Value> {
    run_terminal(&state, |manager| {
        serde_json::to_value(manager.status())
            .map_err(|error| ShellError::new(codes::INTERNAL, error.to_string()))
    })
    .await
}

/// Retry the daemon attach-or-spawn probe after the diagnostics reported it unavailable.
///
/// This is the actionable half of the "daemon unavailable" state: it runs the same bounded resolver
/// and spawn the boot path ran (staged build, beside the app, then `PATH`) and returns the new honest
/// status. In-process fallback sessions keep running (`backend: in-process`); nothing is faked.
#[tauri::command]
pub async fn terminal_start_daemon(state: State<'_, TerminalState>) -> CommandResult<Value> {
    let state = (*state).clone();
    let status = tokio::task::spawn_blocking(move || state.restart())
        .await
        .map_err(|error| ShellError::new(codes::INTERNAL, error.to_string()))?;
    serde_json::to_value(status)
        .map_err(|error| ShellError::new(codes::INTERNAL, error.to_string()))
}

/// Sessions visible to the shell, with the backend's facts (state, exit code, declared status).
#[tauri::command]
pub async fn terminal_list(
    state: State<'_, TerminalState>,
    include_exited: Option<bool>,
    workspace: Option<String>,
) -> CommandResult<Value> {
    let manager = state.handle();
    let sessions = tokio::task::spawn_blocking(move || {
        manager
            .with(|manager| manager.list(include_exited.unwrap_or(false), workspace.as_deref()))
            .map_err(|error| terminal_error(&error))
    })
    .await
    .map_err(|error| ShellError::new(codes::INTERNAL, error.to_string()))??;
    serde_json::to_value(sessions)
        .map_err(|error| ShellError::new(codes::INTERNAL, error.to_string()))
}

/// Create or attach a session and start its raw byte pump.
///
/// `on_output` receives `InvokeResponseBody::Raw(bytes)` chunks (16–64 KiB, coalesced); `on_event`
/// receives control JSON. The returned payload carries the snapshot seed in the fixed order
/// `rehydrateSequences` → `snapshotAnsi` → `frameRestoreAnsi`.
///
/// `argv` (optional) is exec'd **verbatim** — the terminald minor-4 `exec-argv-v1` shape — with
/// `cwd`, `env` and the workspace tag preserved. `command` is the mutual-exclusive platform-shell
/// form.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn terminal_attach(
    state: State<'_, TerminalState>,
    session_id: String,
    cols: u16,
    rows: u16,
    cwd: Option<String>,
    command: Option<String>,
    argv: Option<Vec<String>>,
    env: Option<HashMap<String, String>>,
    workspace: Option<String>,
    on_output: Channel<InvokeResponseBody>,
    on_event: Channel<Value>,
) -> CommandResult<Value> {
    let session = parse_session(&session_id)?;
    let geometry = parse_geometry(cols, rows)?;
    run_terminal(&state, move |manager| {
        let (attached, pane) = manager
            .create_or_attach(
                session.clone(),
                geometry,
                cwd,
                command,
                argv,
                env,
                workspace,
            )
            .map_err(|error| terminal_error(&error))?;
        let client_id = format!("shell-pane-{}", session);
        manager
            .stream_into(&pane, &client_id, on_output, on_event)
            .map_err(|error| terminal_error(&error))?;
        let seed = attached
            .snapshot
            .as_ref()
            .map(restore_seed)
            .unwrap_or_default();
        Ok(json!({
            "sessionId": session.as_str(),
            "isNew": attached.is_new,
            "pid": attached.pid,
            "incarnationId": attached.incarnation_id,
            "workspace": attached.workspace,
            "seed": seed,
            "historySeeded": attached.history_seeded,
        }))
    })
    .await
}

/// Write input to an attached session. Fire-and-forget: typing never waits for an echo.
#[tauri::command]
pub async fn terminal_write(
    state: State<'_, TerminalState>,
    session_id: String,
    data: String,
) -> CommandResult<Value> {
    let session = parse_session(&session_id)?;
    run_terminal(&state, move |manager| {
        let bytes_written = manager
            .write_input(&session, &data)
            .map_err(|error| terminal_error(&error))?;
        Ok(json!({ "inputAccepted": true, "bytesWritten": bytes_written }))
    })
    .await
}

/// Resize an attached session (the daemon clamps 1..=1000; the fallback clamps the same way).
#[tauri::command]
pub async fn terminal_resize(
    state: State<'_, TerminalState>,
    session_id: String,
    cols: u16,
    rows: u16,
) -> CommandResult<Value> {
    let session = parse_session(&session_id)?;
    let geometry = parse_geometry(cols, rows)?;
    run_terminal(&state, move |manager| {
        manager
            .resize_session(&session, geometry)
            .map_err(|error| terminal_error(&error))?;
        Ok(json!({ "resized": true }))
    })
    .await
}

/// Drop the shell's attachment without killing the session (close a pane / quit).
#[tauri::command]
pub async fn terminal_detach(
    state: State<'_, TerminalState>,
    session_id: String,
) -> CommandResult<Value> {
    let session = parse_session(&session_id)?;
    run_terminal(&state, move |manager| {
        manager
            .detach(&session)
            .map_err(|error| terminal_error(&error))?;
        Ok(json!({ "detached": true }))
    })
    .await
}

/// Kill a session (close a tab). Fenced with the incarnation id so a reused id is never killed.
#[tauri::command]
pub async fn terminal_kill(
    state: State<'_, TerminalState>,
    session_id: String,
    expected_incarnation_id: Option<String>,
) -> CommandResult<Value> {
    let session = parse_session(&session_id)?;
    run_terminal(&state, move |manager| {
        let outcome = manager
            .kill(&session, expected_incarnation_id.as_deref())
            .map_err(|error| terminal_error(&error))?;
        match outcome {
            Some(word) => Ok(json!({ "outcome": word })),
            None => Ok(json!({ "outcome": "unknown_session", "sessionId": session.as_str() })),
        }
    })
    .await
}

/// Fetch a session's transcript and the document the UI saves. The header names the real producer
/// (`codedon-terminald` or the in-process fallback), never a claim one is the other.
#[tauri::command]
pub async fn terminal_transcript(
    state: State<'_, TerminalState>,
    session_id: String,
) -> CommandResult<Value> {
    let session = parse_session(&session_id)?;
    run_terminal(&state, move |manager| {
        let (view, producer) = manager
            .transcript(&session)
            .map_err(|error| terminal_error(&error))?;
        let (file_name, text) = crate::terminal::transcript_document(&view, producer);
        Ok(json!({
            "fileName": file_name,
            "text": text,
            "sessionId": view.session_id,
            "exitCode": view.exit_code,
            "truncated": view.truncated,
            "altScreenSeen": view.alt_screen_seen,
        }))
    })
    .await
}

/// Wait for one of the four agent-visible conditions (`exit`, `idle`, `attention`) over the pane.
/// `satisfied:false` on timeout; never an error that could look like success.
#[tauri::command]
pub async fn terminal_wait(
    state: State<'_, TerminalState>,
    session_id: String,
    wait_for: String,
    timeout_ms: Option<u64>,
    idle_ms: Option<u64>,
) -> CommandResult<Value> {
    let session = parse_session(&session_id)?;
    let target = match wait_for.as_str() {
        "exit" => codedon_terminal::tools::WaitFor::Exit,
        "idle" => codedon_terminal::tools::WaitFor::Idle,
        "attention" => codedon_terminal::tools::WaitFor::Attention,
        other => return Err(invalid(format!("unknown wait target `{other}`"))),
    };
    let manager = state.handle();
    tokio::task::spawn_blocking(move || {
        let result = manager.with(|manager| {
            manager
                .wait(
                    &session,
                    target,
                    std::time::Duration::from_millis(timeout_ms.unwrap_or(30_000)),
                    idle_ms.unwrap_or(codedon_terminal::tools::DEFAULT_IDLE_MS),
                )
                .map_err(|error| terminal_error(&error))
        })?;
        serde_json::to_value(result)
            .map_err(|error| ShellError::new(codes::INTERNAL, error.to_string()))
    })
    .await
    .map_err(|error| ShellError::new(codes::INTERNAL, error.to_string()))?
}

/// The in-process fallback's state: live fallback sessions (with the **heuristic-labelled**
/// attention fact, never a certainty), their journal counters, the journal root/policy, and the
/// journals left by previous app instances.
///
/// This never reports daemon facts: it is the fallback's own status, and a journal read from disk is
/// `readOnly: true` with `processGone: true`.
#[tauri::command]
pub async fn terminal_fallback_state(state: State<'_, TerminalState>) -> CommandResult<Value> {
    run_terminal(&state, |manager| Ok(manager.fallback_state())).await
}

/// Read a fallback session's journal as **read-only scrollback**.
///
/// The response carries the plain-text tail (terminal control sequences stripped), the launch facts
/// (argv/cwd/env, so Reopen can start a fresh session with the same launch) and `processGone: true`.
/// A live fallback session is refused — its pane is the live terminal, and this is not a reattach.
#[tauri::command]
pub async fn terminal_fallback_restore(
    state: State<'_, TerminalState>,
    session_id: String,
) -> CommandResult<Value> {
    let session = parse_session(&session_id)?;
    run_terminal(&state, move |manager| {
        let restored = manager
            .restore_journal(&session)
            .map_err(|error| terminal_error(&error))?;
        serde_json::to_value(restored)
            .map_err(|error| ShellError::new(codes::INTERNAL, error.to_string()))
    })
    .await
}

/// Relaunch one live fallback session in the daemon as a **new** session with the same
/// argv/cwd/env. The fallback is killed only after the daemon session is confirmed; a failure says
/// exactly what happened and leaves the fallback running (unless the new session was confirmed).
#[tauri::command]
pub async fn terminal_fallback_promote(
    state: State<'_, TerminalState>,
    session_id: String,
) -> CommandResult<Value> {
    let session = parse_session(&session_id)?;
    run_terminal(&state, move |manager| {
        let promotion = manager
            .promote(&session)
            .map_err(|error| terminal_error(&error))?;
        serde_json::to_value(promotion)
            .map_err(|error| ShellError::new(codes::INTERNAL, error.to_string()))
    })
    .await
}
