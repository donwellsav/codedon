//! G-B4-18 — the **opt-in** real-adapter job.
//!
//! ```text
//! cargo test -p codedon-dap --test real_adapters -- --ignored --nocapture
//! ```
//!
//! It records, per adapter **present on this machine**, the version, the transport, the message count,
//! the elapsed time and the outcome. An adapter that is not installed is a **reported skip**, never a
//! silent pass; an installed adapter that fails is a failure. The test is `#[ignore]`d (the step-10
//! rule) and the scheduled job runs it, because it depends on the machine.
//!
//! debugpy gets the full session (the old product's live proof, reproduced on the new stack): a real
//! `python -m debugpy.adapter` process, a breakpoint, a stop, stack/scopes/locals, evaluate, continue,
//! exit 0. The other four adapters get a real `initialize` handshake and then close: that proves
//! detection, the transport and the initialize contract on the real binary, without inventing a
//! debuggee the repository does not have.

use std::time::{Duration, Instant};

use codedon_dap::detect::Detector;
use codedon_dap::session::{DapEvent, DapSession, DapState, connect, redact_argv};
use codedon_dap::transport::{AdapterLaunch, TransportMode};
use codedon_dap::types::InitializeRequestArguments;
use serde_json::json;
use tokio::sync::mpsc::UnboundedReceiver;

async fn wait_for<F>(
    rx: &mut UnboundedReceiver<DapEvent>,
    mut predicate: F,
    label: &str,
) -> DapEvent
where
    F: FnMut(&DapEvent) -> bool,
{
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if Instant::now() > deadline {
            panic!("{label}: the expected event never arrived");
        }
        let Ok(Some(event)) = tokio::time::timeout(Duration::from_secs(10), rx.recv()).await else {
            panic!("{label}: the event stream closed");
        };
        if predicate(&event) {
            return event;
        }
    }
}

#[tokio::test]
#[ignore = "opt-in real adapters: needs at least one installed; scheduled CI job"]
async fn real_adapters_are_detected_and_a_present_one_completes_a_session() {
    // A managed install (the digest-pinned shell installer's tree) is part of the probe chain; a
    // test host that ran `tests/dap_install_real` points this at the same root.
    let mut detector = Detector::new();
    if let Some(root) =
        std::env::var_os("CODEDON_TEST_DAP_INSTALL_ROOT").map(std::path::PathBuf::from)
        && root.is_dir()
    {
        detector = detector.with_install_root(root);
    }
    let mut present = Vec::new();
    for id in ["python", "lldb-dap", "codelldb", "go", "dotnet"] {
        let detection = detector.detect(id);
        match detection.available {
            true => {
                println!(
                    "adapter {id}: available version={:?} source={:?} transport={} digest={:?}",
                    detection.version, detection.source, detection.transport, detection.digest
                );
                present.push(detection);
            }
            false => println!("adapter {id}: SKIP reason={:?}", detection.reason),
        }
    }
    if present.is_empty() {
        // A reported skip: the job stays green on a host with no adapter installed, but it says so
        // loudly and never claims a pass. An installed adapter that fails below is a failure.
        println!(
            "SKIP: this host has no debug adapter installed; the real-adapter job is opt-in and \
             this run exercised nothing. Install debugpy, lldb-dap, codelldb, dlv or netcoredbg (or \
             set CODEDON_TEST_DAP_INSTALL_ROOT to the shell installer's root) and re-run."
        );
        return;
    }

    let mut failures = Vec::new();
    for detection in &present {
        let started = Instant::now();
        let transport = match detection.transport.as_str() {
            "tcp" => TransportMode::ListenLine,
            _ => TransportMode::Stdio,
        };
        let launch = AdapterLaunch {
            adapter: detection.id.clone(),
            argv: codedon_dap::detect::launch_argv(detection, &transport),
            cwd: None,
            // The managed debugpy install runs from its private `pip --target` site directory.
            env: detection.env.clone(),
            transport,
        };
        println!(
            "adapter {}: argv={:?}",
            detection.id,
            redact_argv(&launch.argv)
        );
        let result = async {
            let (session, mut rx) = connect(launch.clone())
                .await
                .map_err(|error| error.to_string())?;
            session
                .initialize(
                    InitializeRequestArguments::codedon().with_adapter(detection.id.clone()),
                )
                .await
                .map_err(|error| error.to_string())?;
            // debugpy sends `initialized` only after it has seen launch/attach; CodeLLDB and
            // netcoredbg likewise open the configuration phase only after the launch request. The
            // Python branch therefore sends its launch request and drives a full session; the other
            // adapters stop after a real `initialize` (spawn + transport + capabilities) because
            // this test has no debuggee for them. The full real Rust/C#/Go sessions are the opt-in
            // `crates/engine/tests/dap_real.rs` gate.
            if detection.id == "python" {
                run_python_session(&session, &mut rx).await?;
            }
            let capabilities = session.capabilities();
            let messages = session.trace().len();
            println!(
                "adapter {}: handshake in {:?}, capabilities(configDone={}, terminate={}, variablePaging={}), messages={messages}",
                detection.id,
                started.elapsed(),
                capabilities.supports_configuration_done_request,
                capabilities.supports_terminate_request,
                capabilities.supports_variable_paging,
            );
            session.close(true).await;
            Ok::<(), String>(())
        }
        .await;
        let elapsed = started.elapsed();
        match result {
            Ok(()) => println!(
                "adapter {}: PASS transport={:?} elapsed={elapsed:?}",
                detection.id, transport
            ),
            Err(error) => failures.push(format!("{}: {error}", detection.id)),
        }
    }
    assert!(
        failures.is_empty(),
        "installed adapters failed: {failures:?}"
    );
}

/// The old product's live proof, reproduced: debugpy over stdio (not the old TCP endpoint-file route),
/// one breakpoint, a stop, stack/scopes/locals, evaluate, continue, exit 0.
async fn run_python_session(
    session: &DapSession,
    rx: &mut UnboundedReceiver<DapEvent>,
) -> Result<(), String> {
    let temp = tempfile::TempDir::new().map_err(|error| format!("temp dir: {error}"))?;
    let program = temp.path().join("main.py");
    std::fs::write(
        &program,
        "def add(a, b):\n    return a + b\n\nresult = add(1, 2)\nprint(result)\n",
    )
    .map_err(|error| format!("write program: {error}"))?;
    session
        .send_launch(
            "launch",
            json!({
                "program": program.to_string_lossy(),
                "cwd": temp.path().to_string_lossy(),
                "args": [],
                "console": "internalConsole",
                "justMyCode": true,
                "stopOnEntry": false,
            }),
        )
        .map_err(|error| error.to_string())?;
    // debugpy now sends `initialized` (it waited for the launch request above).
    wait_for(
        rx,
        |event| matches!(event, DapEvent::Initialized),
        "initialized",
    )
    .await;
    let path =
        codedon_model::RootRelativePath::parse("main.py").map_err(|error| error.to_string())?;
    session
        .set_breakpoints(
            &path,
            &program,
            vec![codedon_dap::session::BreakpointEntry::at(2)],
            None,
        )
        .await
        .map_err(|error| error.to_string())?;
    if session.capabilities().supports_configuration_done_request {
        session
            .configuration_done()
            .await
            .map_err(|error| error.to_string())?;
    }
    wait_for(rx, |event| matches!(event, DapEvent::Stopped(_)), "stopped").await;
    let stopped = session.last_stop().ok_or("no stop body")?;
    println!(
        "debugpy stopped: reason={} description={:?}",
        stopped.reason, stopped.description
    );
    let threads = session.threads().await.map_err(|error| error.to_string())?;
    let thread_id = threads.threads.first().map(|thread| thread.id).unwrap_or(1);
    let stack = session
        .stack_trace(thread_id, 0, 20)
        .await
        .map_err(|error| error.to_string())?;
    let frame = stack.stack_frames.first().ok_or("no frame")?;
    println!(
        "debugpy frame: {} at {}:{}",
        frame.name,
        frame.line,
        frame.column.unwrap_or(1)
    );
    let scopes = session
        .scopes(frame.id)
        .await
        .map_err(|error| error.to_string())?;
    let locals = scopes
        .scopes
        .iter()
        .find(|scope| scope.name.eq_ignore_ascii_case("locals"))
        .ok_or("no locals scope")?;
    let variables = session
        .variables(
            locals.variables_reference,
            None,
            0,
            100,
            Some(session.stop_generation()),
        )
        .await
        .map_err(|error| error.to_string())?;
    println!(
        "debugpy locals: {:?}",
        variables
            .variables
            .iter()
            .map(|variable| format!("{}={}", variable.name, variable.value))
            .collect::<Vec<_>>()
    );
    // B4b (real adapter): setVariable writes a local, and the adapter reports the new value.
    let writable = variables
        .variables
        .iter()
        .find(|variable| variable.name == "a")
        .ok_or("debugpy did not report the local `a`")?;
    let written = session
        .set_variable(
            locals.variables_reference,
            &writable.name,
            "40",
            Some(session.stop_generation()),
        )
        .await
        .map_err(|error| error.to_string())?;
    assert_eq!(
        written.value, "40",
        "debugpy should report the written value"
    );
    println!("debugpy setVariable: a = {}", written.value);
    // B4b (real adapter): the exception filters debugpy advertises are accepted over the wire.
    if let Some(filter) = session
        .capabilities()
        .exception_breakpoint_filters
        .first()
        .map(|filter| filter.filter.clone())
    {
        session
            .set_exception_breakpoints(vec![filter.clone()], Vec::new())
            .await
            .map_err(|error| format!("setExceptionBreakpoints({filter}): {error}"))?;
        let state = session.exception_breakpoints();
        assert_eq!(state.filters, vec![filter.clone()]);
        println!("debugpy setExceptionBreakpoints: {filter}");
    } else {
        println!("debugpy setExceptionBreakpoints: SKIP (no filters advertised)");
    }
    let evaluated = session
        .evaluate("a + b", Some(frame.id), "repl")
        .await
        .map_err(|error| error.to_string())?;
    assert!(evaluated.success, "evaluate failed: {}", evaluated.text);
    println!(
        "debugpy evaluate: {} -> {}",
        evaluated.expression, evaluated.text
    );
    session
        .continue_(thread_id)
        .await
        .map_err(|error| error.to_string())?;
    wait_for(
        rx,
        |event| matches!(event, DapEvent::Terminated { .. }),
        "terminated",
    )
    .await;
    if let Some(code) = session.exit_code() {
        assert_eq!(code, 0, "the Python debuggee should exit 0");
    }
    assert_eq!(session.state(), DapState::Terminated);
    Ok(())
}
