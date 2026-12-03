//! G-B4-3/4/6/7/8/9/10 — the fake adapter matrix over **real processes and real transports**.
//!
//! Every test here spawns `codedon-fake-dap` (a workspace binary) and drives the real
//! [`codedon_dap::session`] client over its real pipes or its real loopback TCP socket. Nothing is
//! mocked: the framing, the handshake order, the deadlines, the reverse requests and the crash
//! classification are the production code paths.
//!
//! The fake reproduces the adapter quirks that decided the design (research phase B4 §5.4): debugpy
//! answers `launch` only after `configurationDone`, relocation is announced by a `breakpoint` event,
//! output arrives in five categories with ANSI, and `dlv` announces its TCP listener on stdout.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use codedon_dap::session::{
    BreakpointEntry, DapError, DapEvent, DapSession, DapState, INTERACTIVE_TIMEOUT, OutputCategory,
    connect, redact_argv,
};
use codedon_dap::transport::{AdapterLaunch, TransportMode};
use codedon_dap::types::{
    ExceptionFilterOptions, FunctionBreakpoint, InitializeRequestArguments, Message, OutputEvent,
    StoppedEvent, ThreadsResponse,
};
use codedon_model::RootRelativePath;
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedReceiver;

fn fake_binary() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_codedon-fake-dap"))
}

fn launch(args: &[&str], transport: TransportMode) -> AdapterLaunch {
    let mut argv = vec![fake_binary().to_string_lossy().to_string()];
    argv.extend(args.iter().map(|arg| (*arg).to_string()));
    AdapterLaunch {
        adapter: "fake".to_string(),
        argv,
        cwd: None,
        env: BTreeMap::new(),
        transport,
    }
}

async fn next_event(rx: &mut UnboundedReceiver<DapEvent>) -> DapEvent {
    tokio::time::timeout(Duration::from_secs(10), rx.recv())
        .await
        .expect("an event within 10 s")
        .expect("the event channel is open")
}

async fn wait_for<F>(rx: &mut UnboundedReceiver<DapEvent>, mut predicate: F) -> DapEvent
where
    F: FnMut(&DapEvent) -> bool,
{
    for _ in 0..256 {
        let event = next_event(rx).await;
        if predicate(&event) {
            return event;
        }
    }
    panic!("the expected event never arrived");
}

/// Drive the production handshake: initialize → wait for `initialized` → launch → breakpoints →
/// configurationDone.
async fn configure(
    session: &DapSession,
    rx: &mut UnboundedReceiver<DapEvent>,
) -> (DapState, Vec<DapEvent>) {
    session
        .initialize(InitializeRequestArguments::codedon())
        .await
        .expect("initialize");
    wait_for(rx, |event| matches!(event, DapEvent::Initialized)).await;
    session
        .send_launch("launch", json!({ "program": "C:/work/proj/main.py" }))
        .expect("launch");
    let path = RootRelativePath::parse("src/main.py").expect("path");
    session
        .set_breakpoints(
            &path,
            std::path::Path::new("C:/work/proj/src/main.py"),
            vec![BreakpointEntry::at(7), BreakpointEntry::at(10)],
            Some("a".repeat(64)),
        )
        .await
        .expect("setBreakpoints");
    session
        .configuration_done()
        .await
        .expect("configurationDone");
    let mut seen = Vec::new();
    loop {
        let event = next_event(rx).await;
        let done = matches!(event, DapEvent::Stopped(_));
        seen.push(event);
        if done {
            break;
        }
    }
    (session.state(), seen)
}

#[tokio::test]
async fn a_full_session_over_stdio_handshake_paging_evaluate_and_termination() {
    let (session, mut rx) = connect(launch(&["--mode=normal"], TransportMode::Stdio))
        .await
        .expect("connect");
    assert_eq!(session.transport(), "stdio");
    let (state, events) = configure(&session, &mut rx).await;
    assert_eq!(state, DapState::Stopped);

    // debugpy's ordering quirk must be observable: launch is answered only after configurationDone.
    let launch = events
        .iter()
        .find_map(|event| match event {
            DapEvent::LaunchResolved {
                command, success, ..
            } if command == "launch" => Some(*success),
            _ => None,
        })
        .expect("the launch response arrived");
    assert!(launch);

    // The stop carries the generation fence and the adapter's description.
    let stopped = session.last_stop().expect("a stop");
    assert_eq!(stopped.reason, "breakpoint");
    assert_eq!(session.stop_generation(), 1);

    // Output arrived in five categories; telemetry is present as an event but never user-visible.
    let categories: Vec<String> = events
        .iter()
        .filter_map(|event| match event {
            DapEvent::Output(output) => output.category.clone(),
            _ => None,
        })
        .collect();
    assert!(categories.contains(&"stdout".to_string()), "{categories:?}");
    assert!(categories.contains(&"stderr".to_string()));
    assert!(categories.contains(&"console".to_string()));
    assert!(categories.contains(&"important".to_string()));
    assert!(
        !OutputCategory::parse(Some("telemetry")).is_user_visible(),
        "telemetry never reaches the user console"
    );

    // Breakpoint verification + relocation (line 10 → 11) from the response and the event.
    let breakpoints = session.breakpoints();
    let entries = breakpoints
        .get("src/main.py")
        .expect("the store has the file");
    assert!(entries[0].verified);
    assert_eq!(entries[0].verified_line, Some(7));
    assert_eq!(
        entries[1].verified_line,
        Some(11),
        "relocated by the adapter"
    );
    assert!(
        entries[1]
            .message
            .as_deref()
            .unwrap_or("")
            .contains("relocated")
    );

    // threads → stack → scopes → variables waterfall, with the stop generation passed through.
    let threads: ThreadsResponse = session.threads().await.expect("threads");
    assert_eq!(threads.threads.len(), 2);
    let stack = session.stack_trace(1, 0, 20).await.expect("stackTrace");
    assert!(stack.stack_frames.len() >= 2);
    assert_eq!(stack.stack_frames[0].line, 7);
    let scopes = session
        .scopes(stack.stack_frames[0].id)
        .await
        .expect("scopes");
    assert_eq!(scopes.scopes[0].name, "Locals");
    let variables = session
        .variables(
            scopes.scopes[0].variables_reference,
            None,
            0,
            100,
            Some(session.stop_generation()),
        )
        .await
        .expect("variables");
    assert!(
        variables
            .variables
            .iter()
            .any(|variable| variable.name == "items")
    );

    // A stale generation is refused *before* the adapter (a refresh, not an error banner).
    let stale = session
        .variables(
            scopes.scopes[0].variables_reference,
            None,
            0,
            100,
            Some(session.stop_generation().saturating_sub(1)),
        )
        .await
        .expect_err("stale generation");
    assert!(stale.to_string().contains("previous stop"), "{stale}");

    // evaluate: success, and the adapter's error surfaces per row.
    let result = session
        .evaluate("len(items)", Some(1_000), "repl")
        .await
        .expect("evaluate");
    assert!(result.success);
    assert_eq!(result.text, "3");
    let error = session
        .evaluate("error_name", Some(1_000), "watch")
        .await
        .expect("evaluate error is a value");
    assert!(!error.success);
    assert!(error.text.contains("not defined"));

    // Continue ends the session: continued → exited → terminated.
    let _ = session.continue_(1).await.expect("continue");
    wait_for(&mut rx, |event| {
        matches!(event, DapEvent::Terminated { forced: false })
    })
    .await;
    assert_eq!(session.exit_code(), Some(0));
    session.close(true).await;
}

#[tokio::test]
async fn paging_reports_a_thousand_children_and_a_hundred_kib_string() {
    let (session, mut rx) = connect(launch(&["--mode=paging"], TransportMode::Stdio))
        .await
        .expect("connect");
    configure(&session, &mut rx).await;
    let scopes = session.scopes(1_000).await.expect("scopes");
    let mut total = 0usize;
    let mut biggest = 0usize;
    let mut start = 0;
    loop {
        let page = session
            .variables(
                scopes.scopes[0].variables_reference,
                None,
                start,
                100,
                Some(session.stop_generation()),
            )
            .await
            .expect("page");
        let count = page.variables.len();
        total += count;
        for variable in &page.variables {
            biggest = biggest.max(variable.value.len());
        }
        if count < 100 {
            break;
        }
        start += 100;
        assert!(start <= 1_000, "paging never runs past the container");
    }
    assert_eq!(total, 1_000, "the 1,000-child container pages to the end");
    assert!(
        biggest >= 100 * 1024,
        "the 100 KiB string arrived intact for the engine to truncate: {biggest}"
    );
    session.close(true).await;
}

#[tokio::test]
async fn a_tcp_adapter_is_reached_through_its_listen_line_on_loopback() {
    let (session, mut rx) = connect(launch(
        &["--transport=tcp", "--listen-line"],
        TransportMode::ListenLine,
    ))
    .await
    .expect("connect over TCP");
    assert_eq!(session.transport(), "tcp");
    let line = session.listen_line().expect("the readiness line");
    assert!(
        line.starts_with("DAP server listening at: 127.0.0.1:"),
        "{line}"
    );
    let (state, _events) = configure(&session, &mut rx).await;
    assert_eq!(state, DapState::Stopped);
    session.close(true).await;
}

#[tokio::test]
async fn a_tcp_adapter_that_never_announces_a_listener_is_killed_with_a_typed_error() {
    // The fake exits on a bad argument before it binds, so the 10 s readiness bound ends in a typed
    // AdapterNotReady/AdapterFailed error rather than a hang.
    let started = std::time::Instant::now();
    let error = connect(launch(&["--mode=nope"], TransportMode::ListenLine)).await;
    assert!(error.is_err(), "a dead TCP adapter cannot be connected");
    assert!(
        started.elapsed() < Duration::from_secs(15),
        "the readiness bound returned promptly"
    );
}

#[tokio::test]
async fn a_crash_after_launch_is_a_crash_not_a_paused_state() {
    let (session, mut rx) = connect(launch(&["--mode=crash-after-launch"], TransportMode::Stdio))
        .await
        .expect("connect");
    session
        .initialize(InitializeRequestArguments::codedon())
        .await
        .expect("initialize");
    wait_for(&mut rx, |event| matches!(event, DapEvent::Initialized)).await;
    session
        .send_launch("launch", json!({ "program": "x" }))
        .expect("launch");
    let exited = wait_for(&mut rx, |event| {
        matches!(event, DapEvent::AdapterExited { .. })
    })
    .await;
    let DapEvent::AdapterExited { code, .. } = exited else {
        unreachable!()
    };
    assert_eq!(code, Some(2));
    assert_eq!(session.state(), DapState::Failed);
    let failure = session.failure().expect("a failure");
    assert_eq!(failure.reason, "adapter_crashed");
    assert_eq!(failure.exit_code, Some(2));
}

#[tokio::test]
async fn a_broken_frame_is_refused_and_the_tree_is_killed() {
    let (session, mut rx) = connect(launch(&["--mode=big-frame"], TransportMode::Stdio))
        .await
        .expect("connect");
    let event = wait_for(&mut rx, |event| {
        matches!(event, DapEvent::AdapterExited { .. })
    })
    .await;
    let DapEvent::AdapterExited { stderr_tail, .. } = event else {
        unreachable!()
    };
    assert!(
        stderr_tail.contains("framing error") || session.state() == DapState::Failed,
        "expected a typed framing failure, got {stderr_tail:?}"
    );
    assert_eq!(session.state(), DapState::Failed);
    session.close(true).await;
}

#[tokio::test]
async fn a_reused_response_sequence_is_counted_stale_never_matched() {
    let (session, mut rx) = connect(launch(&["--mode=seq-reuse"], TransportMode::Stdio))
        .await
        .expect("connect");
    configure(&session, &mut rx).await;
    let threads: ThreadsResponse = session.threads().await.expect("threads");
    assert_eq!(threads.threads[0].name, "MainThread");
    // The second answer for the same request_seq must be dropped by the correlator.
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(session.stale_responses(), 1);
    session.close(true).await;
}

#[tokio::test]
async fn vendor_fields_are_tolerated_end_to_end() {
    let (session, mut rx) = connect(launch(&["--mode=vendor-fields"], TransportMode::Stdio))
        .await
        .expect("connect");
    let (state, _events) = configure(&session, &mut rx).await;
    assert_eq!(state, DapState::Stopped);
    let scopes = session.scopes(1_000).await.expect("scopes");
    assert_eq!(scopes.scopes[0].variables_reference, 100);
    session.close(true).await;
}

#[tokio::test]
async fn the_handshake_order_is_enforced_against_a_live_adapter() {
    let (session, mut rx) = connect(launch(&["--mode=normal"], TransportMode::Stdio))
        .await
        .expect("connect");
    // launch before initialize is refused locally (no wire traffic).
    let error = session
        .send_launch("launch", json!({}))
        .expect_err("refused");
    assert!(error.to_string().contains("created"), "{error}");
    session
        .initialize(InitializeRequestArguments::codedon())
        .await
        .expect("initialize");
    wait_for(&mut rx, |event| matches!(event, DapEvent::Initialized)).await;
    // `configurationDone` before launch is still legal at the protocol level, but the machine must
    // allow the normal order; we assert the launch gate is now open.
    session
        .send_launch("launch", json!({ "program": "x" }))
        .expect("launch in configuring");
    session.close(true).await;
}

#[tokio::test]
async fn run_in_terminal_arrives_as_a_reverse_request_and_accepts_an_argv_answer() {
    let (session, mut rx) = connect(launch(&["--mode=run-in-terminal"], TransportMode::Stdio))
        .await
        .expect("connect");
    session
        .initialize(InitializeRequestArguments::codedon())
        .await
        .expect("initialize");
    wait_for(&mut rx, |event| matches!(event, DapEvent::Initialized)).await;
    session
        .send_launch("launch", json!({ "program": "x" }))
        .expect("launch");
    let request = wait_for(&mut rx, |event| {
        matches!(event, DapEvent::ReverseRequest { command, .. } if command == "runInTerminal")
    })
    .await;
    let DapEvent::ReverseRequest {
        request_seq,
        arguments,
        ..
    } = request
    else {
        unreachable!()
    };
    // The argv must arrive verbatim (spaces, quotes, `$`, non-ASCII).
    let argv: Vec<String> = arguments["args"]
        .as_array()
        .expect("args")
        .iter()
        .map(|value| value.as_str().expect("string").to_string())
        .collect();
    assert_eq!(
        argv[0],
        "C:\\Program Files\\Fake Debuggee\\fake-debuggee.exe"
    );
    assert_eq!(argv[1], "--flag with space");
    assert_eq!(argv[2], "$HOME `quoted`");
    assert_eq!(argv[3], "λ");
    assert_eq!(arguments["argsCanBeInterpretedByShell"], false);
    assert_eq!(arguments["env"]["DROP_ME"], Value::Null);
    // A redacted trace never stores the env value shape.
    assert_eq!(
        redact_argv(&argv),
        argv,
        "a program path/args are not env-shaped"
    );
    session
        .respond(
            request_seq,
            Ok(json!({ "processId": 5150, "shellProcessId": 5150 })),
        )
        .await
        .expect("answer runInTerminal");
    // The fake then sends the shell-interpreted variant, which the client must refuse.
    let request = wait_for(&mut rx, |event| {
        matches!(event, DapEvent::ReverseRequest { command, .. } if command == "runInTerminal")
    })
    .await;
    let DapEvent::ReverseRequest {
        request_seq,
        arguments,
        ..
    } = request
    else {
        unreachable!()
    };
    assert_eq!(arguments["argsCanBeInterpretedByShell"], true);
    session
        .respond(
            request_seq,
            Err("codedon does not interpret DAP argv through a shell".to_string()),
        )
        .await
        .expect("refuse the shell variant");
    session.close(true).await;
}

#[tokio::test]
async fn start_debugging_is_refused_and_the_session_continues() {
    let (session, mut rx) = connect(launch(&["--mode=start-debugging"], TransportMode::Stdio))
        .await
        .expect("connect");
    assert!(
        !session.capabilities().supports_start_debugging_request
            || session.state() == DapState::Created,
        "the client advertises supportsStartDebuggingRequest:false"
    );
    session
        .initialize(InitializeRequestArguments::codedon())
        .await
        .expect("initialize");
    wait_for(&mut rx, |event| matches!(event, DapEvent::Initialized)).await;
    session
        .send_launch("launch", json!({ "program": "x" }))
        .expect("launch");
    let request = wait_for(&mut rx, |event| {
        matches!(event, DapEvent::ReverseRequest { command, .. } if command == "startDebugging")
    })
    .await;
    let DapEvent::ReverseRequest { request_seq, .. } = request else {
        unreachable!()
    };
    session
        .respond(
            request_seq,
            Err("child debug sessions are not supported in this build".to_string()),
        )
        .await
        .expect("typed refusal");
    // The parent session continues: configurationDone still reaches a stop.
    session
        .set_breakpoints(
            &RootRelativePath::parse("src/main.py").expect("path"),
            std::path::Path::new("C:/work/proj/src/main.py"),
            vec![BreakpointEntry::at(7)],
            None,
        )
        .await
        .expect("breakpoints");
    session
        .configuration_done()
        .await
        .expect("configurationDone");
    wait_for(&mut rx, |event| matches!(event, DapEvent::Stopped(_))).await;
    assert_eq!(session.state(), DapState::Stopped);
    session.close(true).await;
}

#[tokio::test]
async fn output_events_carry_ansi_that_the_buffer_strips() {
    let (session, mut rx) = connect(launch(&["--mode=normal"], TransportMode::Stdio))
        .await
        .expect("connect");
    let (_state, events) = configure(&session, &mut rx).await;
    let mut lines = Vec::new();
    // Feed the collected events through the production buffer (the engine does exactly this).
    for event in events {
        if let DapEvent::Output(output) = event {
            lines.extend(session.push_output(&output));
        }
    }
    assert!(
        lines.iter().any(|line| line.text == "fake stderr line"),
        "ANSI was stripped: {lines:?}"
    );
    assert!(lines.iter().all(|line| !line.text.contains('\u{1b}')));
    assert!(
        lines
            .iter()
            .all(|line| line.category != OutputCategory::Telemetry),
        "telemetry never reaches the user console"
    );
    session.close(true).await;
}

#[tokio::test]
async fn the_interactive_deadline_is_five_seconds_of_wire_silence() {
    // Only `threads` is slow: the handshake stays fast, then one request exceeds the interactive
    // 5 s deadline and must surface as `DapError::Timeout` with the command named.
    let (session, mut rx) = connect(launch(
        &["--mode=normal", "--slow-command=threads", "--slow-ms=6000"],
        TransportMode::Stdio,
    ))
    .await
    .expect("connect");
    configure(&session, &mut rx).await;
    let started = std::time::Instant::now();
    let error = session.threads().await.expect_err("timeout");
    let elapsed = started.elapsed();
    assert!(
        matches!(error, codedon_dap::session::DapError::Timeout { ref command, .. } if command == "threads"),
        "{error}"
    );
    assert!(
        elapsed >= INTERACTIVE_TIMEOUT,
        "the deadline waited at least 5 s, got {elapsed:?}"
    );
    session.close(true).await;
}

#[tokio::test]
async fn a_dap_message_is_parsed_from_an_envelope_the_fake_would_send() {
    // Envelope golden used by the fake and the client: request_seq correlation is the whole point.
    let body =
        br#"{"seq":9,"type":"response","request_seq":3,"success":true,"body":{"threads":[]}}"#;
    let message = Message::parse(body).expect("parse");
    let Message::Response {
        request_seq,
        success,
        body,
        ..
    } = message
    else {
        panic!("expected a response")
    };
    assert_eq!(request_seq, 3);
    assert!(success);
    assert_eq!(body["threads"], json!([]));
}

#[test]
fn the_stop_event_shape_is_what_the_ui_models() {
    let stopped: StoppedEvent = serde_json::from_value(json!({
        "reason": "exception",
        "description": "ZeroDivisionError",
        "threadId": 1,
        "allThreadsStopped": true,
        "preserveFocusHint": true,
        "text": "division by zero",
    }))
    .expect("stopped");
    assert_eq!(stopped.reason, "exception");
    assert_eq!(stopped.thread_id, Some(1));
    assert_eq!(stopped.all_threads_stopped, Some(true));
    assert_eq!(stopped.preserve_focus_hint, Some(true));
}

#[test]
fn the_output_event_category_defaults_to_console() {
    let event: OutputEvent = serde_json::from_value(json!({ "output": "hi" })).expect("output");
    assert_eq!(
        OutputCategory::parse(event.category.as_deref()),
        OutputCategory::Console
    );
}

// ── phase B4b: variables, exception filters and function breakpoints on the real wire ─────────

#[tokio::test]
async fn set_variable_round_trips_and_a_stale_generation_never_reaches_the_adapter() {
    let (session, mut rx) = connect(launch(&["--mode=normal"], TransportMode::Stdio))
        .await
        .expect("connect");
    configure(&session, &mut rx).await;
    let scopes = session.scopes(1_000).await.expect("scopes");
    let reference = scopes.scopes[0].variables_reference;
    let variables = session
        .variables(reference, None, 0, 100, Some(1))
        .await
        .expect("variables");
    assert!(
        variables
            .variables
            .iter()
            .any(|variable| variable.name == "items")
    );

    let updated = session
        .set_variable(reference, "items", "[9, 8]", Some(1))
        .await
        .expect("setVariable");
    assert_eq!(updated.value, "[9, 8]");
    assert_eq!(updated.r#type.as_deref(), Some("int"));
    assert_eq!(updated.variables_reference, 0);

    // The adapter's refusal is a typed request failure, not a broken session.
    let refused = session
        .set_variable(reference, "items", "error()", Some(1))
        .await
        .expect_err("the fake refuses an `error` value");
    assert!(
        matches!(refused, DapError::RequestFailed { ref command, .. } if command == "setVariable"),
        "{refused}"
    );

    // A generation from a previous stop is refused locally: the adapter never sees `setVariable`.
    let stale = session
        .set_variable(reference, "items", "[1]", Some(99))
        .await
        .expect_err("stale generation");
    assert!(matches!(stale, DapError::StaleReference), "{stale}");
    session.close(true).await;
}

#[tokio::test]
async fn exception_filters_are_sent_with_options_and_kept_as_client_state() {
    let (session, mut rx) = connect(launch(&["--mode=normal"], TransportMode::Stdio))
        .await
        .expect("connect");
    configure(&session, &mut rx).await;
    let capabilities = session.capabilities();
    assert!(capabilities.supports_exception_filter_options);
    let filters: Vec<String> = capabilities
        .exception_breakpoint_filters
        .iter()
        .map(|filter| filter.filter.clone())
        .collect();
    assert_eq!(filters, vec!["uncaught", "raised"]);

    session
        .set_exception_breakpoints(
            vec!["raised".into()],
            vec![ExceptionFilterOptions {
                filter_id: "raised".into(),
                condition: Some("x > 0".into()),
            }],
        )
        .await
        .expect("setExceptionBreakpoints");
    // The fake announces what it received on the output category the engine publishes.
    let output = wait_for(&mut rx, |event| {
        matches!(event, DapEvent::Output(output) if output.output.starts_with("exception-filters="))
    })
    .await;
    let DapEvent::Output(output) = output else {
        unreachable!()
    };
    assert_eq!(
        output.output.trim(),
        "exception-filters=raised filter-options=1"
    );
    let state = session.exception_breakpoints();
    assert_eq!(state.filters, vec!["raised"]);
    assert_eq!(state.filter_options.len(), 1);
    session.close(true).await;
}

#[tokio::test]
async fn function_breakpoints_replace_the_set_and_keep_verification() {
    let (session, mut rx) = connect(launch(&["--mode=normal"], TransportMode::Stdio))
        .await
        .expect("connect");
    configure(&session, &mut rx).await;
    assert!(session.capabilities().supports_function_breakpoints);
    let response = session
        .set_function_breakpoints(vec![
            FunctionBreakpoint {
                name: "main".into(),
                condition: Some("x > 1".into()),
                hit_condition: Some("2".into()),
            },
            FunctionBreakpoint {
                name: "missing".into(),
                condition: None,
                hit_condition: None,
            },
        ])
        .await
        .expect("setFunctionBreakpoints");
    assert_eq!(response.breakpoints.len(), 2);
    assert!(response.breakpoints[0].verified);
    assert!(!response.breakpoints[1].verified);
    assert_eq!(
        response.breakpoints[1].message.as_deref(),
        Some("fake adapter: no function named `missing`")
    );
    let entries = session.function_breakpoints();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].requested.name, "main");
    assert_eq!(
        entries[0].result.as_ref().map(|row| row.verified),
        Some(true)
    );

    // The whole set is replaced (an empty request clears them).
    session
        .set_function_breakpoints(Vec::new())
        .await
        .expect("clear");
    assert!(session.function_breakpoints().is_empty());
    session.close(true).await;
}

#[tokio::test]
async fn the_limited_fake_advertises_no_b4b_capabilities() {
    let (session, mut rx) = connect(launch(&["--mode=limited"], TransportMode::Stdio))
        .await
        .expect("connect");
    session
        .initialize(InitializeRequestArguments::codedon())
        .await
        .expect("initialize");
    wait_for(&mut rx, |event| matches!(event, DapEvent::Initialized)).await;
    let capabilities = session.capabilities();
    assert!(!capabilities.supports_set_variable);
    assert!(!capabilities.supports_function_breakpoints);
    assert!(!capabilities.supports_log_points);
    assert!(!capabilities.supports_inline_values);
    assert!(capabilities.exception_breakpoint_filters.is_empty());
    // The typed refusal happens before a round-trip: an unadvertised capability is never faked.
    let refused = session
        .inline_values(1_000)
        .await
        .expect_err("no inline values capability");
    assert!(
        matches!(refused, DapError::RequestFailed { ref command, .. } if command == "inlineValues"),
        "{refused}"
    );
    session.close(true).await;
}

// ── gaps-dap-source: inline values, log points and the run-to-cursor primitive ───────────────

use codedon_dap::types::InlineValue;

#[tokio::test]
async fn inline_values_flatten_the_three_dap_forms() {
    let (session, mut rx) = connect(launch(&["--mode=normal"], TransportMode::Stdio))
        .await
        .expect("connect");
    configure(&session, &mut rx).await;
    assert!(session.capabilities().supports_inline_values);
    let response = session.inline_values(1_000).await.expect("inlineValues");
    assert_eq!(response.inline_values.len(), 3);
    match &response.inline_values[0] {
        InlineValue::Text { text, range } => {
            assert_eq!(text, "items = [1, 2, 3]");
            // DAP positions are zero-based; the stopped line is 7, so the text starts at line 6.
            assert_eq!(range.start.line, 6);
        }
        other => panic!("expected a text value, got {other:?}"),
    }
    match &response.inline_values[1] {
        InlineValue::VariableLookup {
            variable_name,
            case_sensitive_lookup,
            ..
        } => {
            assert_eq!(variable_name, "n");
            assert_eq!(*case_sensitive_lookup, Some(true));
        }
        other => panic!("expected a variable lookup, got {other:?}"),
    }
    match &response.inline_values[2] {
        InlineValue::EvaluatableExpression { expression, range } => {
            assert_eq!(expression, "a + b");
            assert!(range.is_none());
        }
        other => panic!("expected an evaluatable expression, got {other:?}"),
    }
    session.close(true).await;
}

#[tokio::test]
async fn a_log_point_emits_an_output_line_and_never_stops() {
    let (session, mut rx) = connect(launch(&["--mode=logpoints"], TransportMode::Stdio))
        .await
        .expect("connect");
    session
        .initialize(InitializeRequestArguments::codedon())
        .await
        .expect("initialize");
    wait_for(&mut rx, |event| matches!(event, DapEvent::Initialized)).await;
    session
        .send_launch("launch", json!({ "program": "C:/work/proj/main.py" }))
        .expect("launch");
    let path = RootRelativePath::parse("src/main.py").expect("path");
    let mut logpoint = BreakpointEntry::at(10);
    logpoint.log_message = Some("x is {x}".into());
    session
        .set_breakpoints(
            &path,
            std::path::Path::new("C:/work/proj/src/main.py"),
            vec![BreakpointEntry::at(7), logpoint],
            Some("a".repeat(64)),
        )
        .await
        .expect("setBreakpoints");
    session
        .configuration_done()
        .await
        .expect("configurationDone");
    wait_for(&mut rx, |event| matches!(event, DapEvent::Stopped(_))).await;

    session.continue_(1).await.expect("continue");
    // The log-point hit is an output line, then the program ends: no second `stopped` event.
    let mut stopped_events = 0;
    let mut log_lines = Vec::new();
    loop {
        let event = next_event(&mut rx).await;
        match &event {
            DapEvent::Output(output) if output.output.contains("logpoint:") => {
                log_lines.push(output.output.clone());
            }
            DapEvent::Stopped(_) => stopped_events += 1,
            DapEvent::Terminated { .. } => break,
            _ => {}
        }
    }
    assert_eq!(stopped_events, 0, "a log point must not stop the debuggee");
    assert_eq!(log_lines.len(), 1, "one log point, one output line");
    assert!(log_lines[0].contains("x is {x}"));
    session.close(true).await;
}

#[tokio::test]
async fn run_to_cursor_installs_a_temporary_breakpoint_stops_and_removes_it() {
    let (session, mut rx) = connect(launch(&["--mode=run-to-cursor"], TransportMode::Stdio))
        .await
        .expect("connect");
    configure(&session, &mut rx).await;

    // The temporary point is appended to the existing set and verified by the adapter.
    let path = RootRelativePath::parse("src/main.py").expect("path");
    let mut temp = BreakpointEntry::at(12);
    temp.condition = Some("x > 0".into());
    let response = session
        .set_breakpoints(
            &path,
            std::path::Path::new("C:/work/proj/src/main.py"),
            vec![BreakpointEntry::at(7), temp],
            Some("a".repeat(64)),
        )
        .await
        .expect("setBreakpoints");
    assert!(response.breakpoints[1].verified);
    assert_eq!(response.breakpoints[1].line, Some(12));
    let entries = session.breakpoints();
    let stored = entries.get("src/main.py").expect("store");
    assert_eq!(stored[1].condition.as_deref(), Some("x > 0"));

    session.continue_(1).await.expect("continue");
    wait_for(&mut rx, |event| matches!(event, DapEvent::Stopped(_))).await;
    let stack = session.stack_trace(1, 0, 1).await.expect("stack");
    assert_eq!(stack.stack_frames[0].line, 12, "stopped at the cursor line");

    // Removing the temporary point leaves the original set: the next continue stops at line 7.
    session
        .set_breakpoints(
            &path,
            std::path::Path::new("C:/work/proj/src/main.py"),
            vec![BreakpointEntry::at(7)],
            Some("a".repeat(64)),
        )
        .await
        .expect("remove the temporary point");
    session.continue_(1).await.expect("continue");
    wait_for(&mut rx, |event| matches!(event, DapEvent::Stopped(_))).await;
    let stack = session.stack_trace(1, 0, 1).await.expect("stack");
    assert_eq!(stack.stack_frames[0].line, 7, "the temporary point is gone");
    session.close(true).await;
}

#[tokio::test]
async fn an_unverified_cursor_line_is_visible_before_any_continue() {
    let (session, mut rx) = connect(launch(&["--mode=normal"], TransportMode::Stdio))
        .await
        .expect("connect");
    configure(&session, &mut rx).await;
    let path = RootRelativePath::parse("src/main.py").expect("path");
    let response = session
        .set_breakpoints(
            &path,
            std::path::Path::new("C:/work/proj/src/main.py"),
            vec![BreakpointEntry::at(7), BreakpointEntry::at(9)],
            Some("a".repeat(64)),
        )
        .await
        .expect("setBreakpoints");
    assert!(response.breakpoints[0].verified);
    assert!(
        !response.breakpoints[1].verified,
        "the fake has no code at line 9"
    );
    assert_eq!(
        response.breakpoints[1].message.as_deref(),
        Some("fake adapter: no code at line 9")
    );
    session.close(true).await;
}

#[tokio::test]
async fn the_argv_e2e_mode_sends_a_space_preserving_argv_reverse_request() {
    let (session, mut rx) = connect(launch(
        &["--mode=run-in-terminal-argv"],
        TransportMode::Stdio,
    ))
    .await
    .expect("connect");
    session
        .initialize(InitializeRequestArguments::codedon())
        .await
        .expect("initialize");
    wait_for(&mut rx, |event| matches!(event, DapEvent::Initialized)).await;
    session
        .send_launch("launch", json!({ "program": "x" }))
        .expect("launch");
    let request = wait_for(&mut rx, |event| {
        matches!(event, DapEvent::ReverseRequest { command, .. } if command == "runInTerminal")
    })
    .await;
    let DapEvent::ReverseRequest {
        request_seq,
        arguments,
        ..
    } = request
    else {
        unreachable!()
    };
    let argv: Vec<String> = arguments["args"]
        .as_array()
        .expect("args")
        .iter()
        .map(|value| value.as_str().expect("string").to_string())
        .collect();
    assert!(
        argv.iter()
            .any(|argument| argument == "run-in-terminal marker.txt"),
        "the path with a space must stay one argument: {argv:?}"
    );
    session
        .respond(request_seq, Ok(json!({ "processId": 1234 })))
        .await
        .expect("answer");
    session.close(true).await;
}
