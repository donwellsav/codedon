//! The terminal command layer: thin typed proxies over [`crate::terminal::TerminalManager`].
//!
//! The webview never holds the daemon token and has no generic "talk to the daemon" command. It can
//! only: list sessions, attach a pane (providing its per-pane raw byte Channel and event Channel),
//! write input for an attached session, resize it, detach it, kill it, fetch a transcript, and read
//! the backend diagnostics line. Terminal **bytes** only travel as `InvokeResponseBody::Raw` on the
//! attach command's Channel; the event Channel carries control JSON (`exit`, `gap`, `streamClosed`).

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

/// The one-line diagnostics the UI shows: which backend, which daemon build, which protocol.
#[tauri::command]
pub fn terminal_backend(state: State<'_, TerminalState>) -> CommandResult<Value> {
    serde_json::to_value(state.status())
        .map_err(|error| ShellError::new(codes::INTERNAL, error.to_string()))
}

/// Retry the daemon attach-or-spawn probe after the diagnostics reported it unavailable.
///
/// This is the actionable half of the "daemon unavailable" state: it runs the same bounded resolver
/// and spawn the boot path ran (staged build, beside the app, then `PATH`) and returns the new honest
/// status. A failure keeps its exact reason; nothing is faked as an in-process PTY.
#[tauri::command]
pub fn terminal_start_daemon(state: State<'_, TerminalState>) -> CommandResult<Value> {
    serde_json::to_value(state.restart())
        .map_err(|error| ShellError::new(codes::INTERNAL, error.to_string()))
}

/// Sessions visible to the shell, with the daemon's facts (state, exit code, declared status).
#[tauri::command]
pub fn terminal_list(
    state: State<'_, TerminalState>,
    include_exited: Option<bool>,
    workspace: Option<String>,
) -> CommandResult<Value> {
    let sessions = state.with(|manager| {
        manager
            .list(include_exited.unwrap_or(false), workspace.as_deref())
            .map_err(|error| terminal_error(&error))
    })?;
    serde_json::to_value(sessions)
        .map_err(|error| ShellError::new(codes::INTERNAL, error.to_string()))
}

/// Create or attach a session and start its raw byte pump.
///
/// `on_output` receives `InvokeResponseBody::Raw(bytes)` chunks (16–64 KiB, coalesced); `on_event`
/// receives control JSON. The returned payload carries the snapshot seed in the fixed order
/// `rehydrateSequences` → `snapshotAnsi` → `frameRestoreAnsi`.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub fn terminal_attach(
    state: State<'_, TerminalState>,
    session_id: String,
    cols: u16,
    rows: u16,
    cwd: Option<String>,
    command: Option<String>,
    workspace: Option<String>,
    on_output: Channel<InvokeResponseBody>,
    on_event: Channel<Value>,
) -> CommandResult<Value> {
    let session = parse_session(&session_id)?;
    let geometry = parse_geometry(cols, rows)?;
    let (attached, _pane) = state.with(|manager| {
        let (attached, pane) = manager
            .create_or_attach(session.clone(), geometry, cwd, command, workspace.clone())
            .map_err(|error| terminal_error(&error))?;
        let client_id = format!("shell-pane-{}", session);
        manager
            .stream_into(&pane, &client_id, on_output.clone(), on_event.clone())
            .map_err(|error| terminal_error(&error))?;
        Ok::<_, ShellError>((attached, pane))
    })?;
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
}

/// Write input to an attached session. Fire-and-forget: typing never waits for an echo.
#[tauri::command]
pub fn terminal_write(
    state: State<'_, TerminalState>,
    session_id: String,
    data: String,
) -> CommandResult<Value> {
    let session = parse_session(&session_id)?;
    state.with(|manager| {
        let pane = manager.pane(&session).ok_or_else(|| {
            ShellError::new(
                codes::INVALID_ARGUMENT,
                format!("no attached pane for {session}"),
            )
        })?;
        let mut control = pane
            .control
            .lock()
            .map_err(|_| ShellError::new(codes::INTERNAL, "terminal control lock poisoned"))?;
        control
            .write(&session, &data)
            .map_err(|error| terminal_error(&error))?;
        Ok(json!({ "inputAccepted": true, "bytesWritten": data.len() }))
    })
}

/// Resize an attached session (the daemon clamps 1..=1000).
#[tauri::command]
pub fn terminal_resize(
    state: State<'_, TerminalState>,
    session_id: String,
    cols: u16,
    rows: u16,
) -> CommandResult<Value> {
    let session = parse_session(&session_id)?;
    let geometry = parse_geometry(cols, rows)?;
    state.with(|manager| {
        let pane = manager.pane(&session).ok_or_else(|| {
            ShellError::new(
                codes::INVALID_ARGUMENT,
                format!("no attached pane for {session}"),
            )
        })?;
        let mut control = pane
            .control
            .lock()
            .map_err(|_| ShellError::new(codes::INTERNAL, "terminal control lock poisoned"))?;
        control
            .resize(&session, geometry)
            .map_err(|error| terminal_error(&error))?;
        Ok(json!({ "resized": true }))
    })
}

/// Drop the shell's attachment without killing the session (close a pane / quit).
#[tauri::command]
pub fn terminal_detach(
    state: State<'_, TerminalState>,
    session_id: String,
) -> CommandResult<Value> {
    let session = parse_session(&session_id)?;
    state.with(|manager| {
        manager
            .detach(&session)
            .map_err(|error| terminal_error(&error))?;
        Ok(json!({ "detached": true }))
    })
}

/// Kill a session (close a tab). Fenced with the incarnation id so a reused id is never killed.
#[tauri::command]
pub fn terminal_kill(
    state: State<'_, TerminalState>,
    session_id: String,
    expected_incarnation_id: Option<String>,
) -> CommandResult<Value> {
    let session = parse_session(&session_id)?;
    state.with(|manager| {
        let pane = manager.pane(&session);
        let expected = expected_incarnation_id
            .or_else(|| pane.as_ref().map(|pane| pane.incarnation_id.clone()));
        let outcome = match pane {
            Some(pane) => {
                let mut control = pane.control.lock().map_err(|_| {
                    ShellError::new(codes::INTERNAL, "terminal control lock poisoned")
                })?;
                control
                    .kill(&session, expected.as_deref())
                    .map_err(|error| terminal_error(&error))?
            }
            None => {
                // No local attachment: the engine or a CLI may hold it; report the honest state.
                return Ok(json!({ "outcome": "unknown_session", "sessionId": session.as_str() }));
            }
        };
        Ok(json!({ "outcome": format!("{outcome:?}").to_lowercase() }))
    })
}

/// Fetch a session's transcript and the document the UI saves.
#[tauri::command]
pub fn terminal_transcript(
    state: State<'_, TerminalState>,
    session_id: String,
) -> CommandResult<Value> {
    let session = parse_session(&session_id)?;
    let view = state.with(|manager| {
        let pane = manager.pane(&session).ok_or_else(|| {
            ShellError::new(
                codes::INVALID_ARGUMENT,
                format!("no attached pane for {session}"),
            )
        })?;
        let mut control = pane
            .control
            .lock()
            .map_err(|_| ShellError::new(codes::INTERNAL, "terminal control lock poisoned"))?;
        control
            .transcript(&session)
            .map_err(|error| terminal_error(&error))
    })?;
    let (file_name, text) = crate::terminal::transcript_document(&view);
    Ok(json!({
        "fileName": file_name,
        "text": text,
        "sessionId": view.session_id,
        "exitCode": view.exit_code,
        "truncated": view.truncated,
        "altScreenSeen": view.alt_screen_seen,
    }))
}

/// Wait for one of the four agent-visible conditions (`exit`, `idle`, `attention`) over the pane's
/// control connection. `satisfied:false` on timeout; never an error that could look like success.
#[tauri::command]
pub fn terminal_wait(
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
    state.with(|manager| {
        let pane = manager.pane(&session).ok_or_else(|| {
            ShellError::new(
                codes::INVALID_ARGUMENT,
                format!("no attached pane for {session}"),
            )
        })?;
        let mut control = pane
            .control
            .lock()
            .map_err(|_| ShellError::new(codes::INTERNAL, "terminal control lock poisoned"))?;
        // The pump thread owns the stream; polling through the pane's control connection is safe
        // because both the daemon and this client serialise on the connection.
        let result = codedon_terminal::tools::wait(
            &mut control,
            &session,
            target,
            std::time::Duration::from_millis(timeout_ms.unwrap_or(30_000)),
            idle_ms.unwrap_or(codedon_terminal::tools::DEFAULT_IDLE_MS),
        )
        .map_err(|error| terminal_error(&error))?;
        serde_json::to_value(result)
            .map_err(|error| ShellError::new(codes::INTERNAL, error.to_string()))
    })
}
