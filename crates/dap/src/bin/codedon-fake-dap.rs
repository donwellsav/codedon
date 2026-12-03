//! `codedon-fake-dap`: the protocol double (research phase B4 §9.1).
//!
//! A real separate process speaking the real DAP wire over **real stdio and real loopback TCP**, with
//! a misbehaviour matrix so framing, the handshake order, breakpoints, paging, reverse requests,
//! crash classification and stale-response handling are testable in CI without any debug adapter
//! installed. It is a workspace binary (so `cargo test --workspace --locked` and `cargo deny` cover
//! it) and is **never spawned by the product** (the engine selects it through `CODEDON_TEST_DAP_ADAPTER`
//! in tests only).
//!
//! ```text
//! codedon-fake-dap [--version]
//!                  [--transport=stdio|tcp]        # tcp prints the dlv listen line or takes --port
//!                  [--listen-line | --port=N]     # tcp readiness shape
//!                  [--mode=normal|paging|crash-after-initialize|crash-after-launch|
//!                          crash-after-stopped|run-in-terminal|start-debugging|
//!                          vendor-fields|big-frame|seq-reuse]
//!                  [--slow-ms=N]
//! ```
//!
//! Machine-readable lines on stderr (the tests parse them):
//!
//! ```text
//! fake-dap mode=<mode> transport=<stdio|tcp>
//! run_in_terminal success=<true|false> process_id=<n> argv_len=<n>
//! run_in_terminal_shell refused=<true|false>
//! start_debugging refused=<true|false>
//! launch_after_configuration_done=<true|false>
//! ```

use std::time::Duration;

use codedon_dap::frame::{read_message, write_message};
use codedon_dap::types::{
    Breakpoint, Capabilities, ContinuedEvent, ExceptionBreakpointFilter, ExitedEvent,
    InitializedEvent, Message, OutputEvent, StoppedEvent, TerminatedEvent,
};
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Transport {
    Stdio,
    Tcp,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Mode {
    Normal,
    Paging,
    CrashAfterInitialize,
    CrashAfterLaunch,
    CrashAfterStopped,
    RunInTerminal,
    RunInTerminalArgv,
    StartDebugging,
    Limited,
    VendorFields,
    BigFrame,
    SeqReuse,
    /// `continue` stops at the last requested breakpoint line instead of terminating, so the engine's
    /// temporary-breakpoint run-to-cursor path can be driven end to end.
    RunToCursor,
    /// A log-point hit emits an `output` event and the program ends without a `stopped` event.
    Logpoints,
}

impl Mode {
    fn label(&self) -> String {
        match self {
            Self::Normal => "normal".into(),
            Self::Paging => "paging".into(),
            Self::CrashAfterInitialize => "crash-after-initialize".into(),
            Self::CrashAfterLaunch => "crash-after-launch".into(),
            Self::CrashAfterStopped => "crash-after-stopped".into(),
            Self::RunInTerminal => "run-in-terminal".into(),
            Self::RunInTerminalArgv => "run-in-terminal-argv".into(),
            Self::StartDebugging => "start-debugging".into(),
            Self::Limited => "limited".into(),
            Self::VendorFields => "vendor-fields".into(),
            Self::BigFrame => "big-frame".into(),
            Self::SeqReuse => "seq-reuse".into(),
            Self::RunToCursor => "run-to-cursor".into(),
            Self::Logpoints => "logpoints".into(),
        }
    }
}

#[derive(Debug, Clone)]
struct Options {
    transport: Transport,
    listen_line: bool,
    port: Option<u16>,
    mode: Mode,
    slow_ms: u64,
    slow_command: Option<String>,
}

impl Options {
    fn parse(args: &[String]) -> Result<Self, String> {
        let mut options = Self {
            transport: Transport::Stdio,
            listen_line: true,
            port: None,
            mode: Mode::Normal,
            slow_ms: 0,
            slow_command: None,
        };
        for arg in args {
            match arg.as_str() {
                "--transport=stdio" => options.transport = Transport::Stdio,
                "--transport=tcp" => options.transport = Transport::Tcp,
                "--listen-line" => options.listen_line = true,
                "--mode=normal" => options.mode = Mode::Normal,
                "--mode=paging" => options.mode = Mode::Paging,
                "--mode=crash-after-initialize" => options.mode = Mode::CrashAfterInitialize,
                "--mode=crash-after-launch" => options.mode = Mode::CrashAfterLaunch,
                "--mode=crash-after-stopped" => options.mode = Mode::CrashAfterStopped,
                "--mode=run-in-terminal" => options.mode = Mode::RunInTerminal,
                "--mode=run-in-terminal-argv" => options.mode = Mode::RunInTerminalArgv,
                "--mode=start-debugging" => options.mode = Mode::StartDebugging,
                "--mode=limited" => options.mode = Mode::Limited,
                "--mode=vendor-fields" => options.mode = Mode::VendorFields,
                "--mode=big-frame" => options.mode = Mode::BigFrame,
                "--mode=seq-reuse" => options.mode = Mode::SeqReuse,
                "--mode=run-to-cursor" => options.mode = Mode::RunToCursor,
                "--mode=logpoints" => options.mode = Mode::Logpoints,
                other => {
                    if let Some(value) = other.strip_prefix("--port=") {
                        options.port =
                            Some(value.parse().map_err(|_| format!("bad port {value}"))?);
                        options.listen_line = false;
                    } else if let Some(value) = other.strip_prefix("--slow-ms=") {
                        options.slow_ms =
                            value.parse().map_err(|_| format!("bad slow-ms {value}"))?;
                    } else if let Some(value) = other.strip_prefix("--slow-command=") {
                        options.slow_command = Some(value.to_string());
                    } else {
                        return Err(format!("unknown argument {other}"));
                    }
                }
            }
        }
        Ok(options)
    }
}

struct Adapter<W> {
    writer: W,
    options: Options,
    next_seq: i64,
    launch_args: Option<Value>,
    launch_sequence: Option<i64>,
    pending_launch: bool,
    stopped: bool,
    stopped_line: i64,
    source_path: String,
    seq_reused: bool,
    /// The last requested breakpoint rows (line/condition/logMessage), for the run-to-cursor and
    /// log-point modes.
    breakpoints: Vec<Value>,
}

impl<W: AsyncWrite + Unpin> Adapter<W> {
    fn next_seq(&mut self) -> i64 {
        self.next_seq += 1;
        self.next_seq
    }

    async fn send(&mut self, message: &Message) -> Result<(), String> {
        let mut message = message.clone();
        if self.options.mode == Mode::VendorFields {
            message = add_vendor_fields(message);
        }
        if self.options.slow_ms > 0 && self.options.slow_command.is_none() {
            tokio::time::sleep(Duration::from_millis(self.options.slow_ms)).await;
        }
        write_message(&mut self.writer, &message)
            .await
            .map_err(|error| format!("write: {error}"))
    }

    async fn respond(&mut self, request_seq: i64, body: Value) -> Result<(), String> {
        let seq = self.next_seq();
        self.send(&Message::Response {
            seq,
            request_seq,
            success: true,
            message: None,
            body,
        })
        .await
    }

    async fn respond_error(&mut self, request_seq: i64, message: &str) -> Result<(), String> {
        let seq = self.next_seq();
        self.send(&Message::Response {
            seq,
            request_seq,
            success: false,
            message: Some(message.to_string()),
            body: Value::Null,
        })
        .await
    }

    async fn event(&mut self, name: &str, body: Value) -> Result<(), String> {
        let seq = self.next_seq();
        self.send(&Message::Event {
            seq,
            event: name.to_string(),
            body,
        })
        .await
    }

    async fn advertise_capabilities(&mut self, request_seq: i64) -> Result<(), String> {
        // `--mode=limited` advertises none of the B4b depth features: the engine must refuse a
        // setVariable/function-breakpoint request with its typed reason instead of a round-trip.
        let limited = self.options.mode == Mode::Limited;
        let capabilities = Capabilities {
            supports_configuration_done_request: true,
            supports_terminate_request: true,
            supports_restart_request: false,
            supports_variable_paging: true,
            supports_variable_type: true,
            supports_set_variable: !limited,
            supports_conditional_breakpoints: true,
            supports_hit_conditional_breakpoints: true,
            supports_log_points: !limited,
            supports_function_breakpoints: !limited,
            supports_exception_filter_options: !limited,
            supports_evaluate_for_hovers: true,
            supports_delayed_stack_trace_loading: false,
            supports_stepping_granularity: false,
            supports_ansi_styling: false,
            supports_cancel_request: true,
            supports_start_debugging_request: false,
            supports_inline_values: !limited,
            exception_breakpoint_filters: if limited {
                Vec::new()
            } else {
                vec![
                    ExceptionBreakpointFilter {
                        filter: "uncaught".into(),
                        label: "Uncaught Exceptions".into(),
                        default: true,
                        description: Some("break on an uncaught exception".into()),
                        supports_condition: None,
                    },
                    ExceptionBreakpointFilter {
                        filter: "raised".into(),
                        label: "Raised Exceptions".into(),
                        default: false,
                        description: Some("break on any raised exception".into()),
                        supports_condition: Some(true),
                    },
                ]
            },
        };
        self.respond(
            request_seq,
            serde_json::to_value(capabilities).unwrap_or(Value::Null),
        )
        .await?;
        self.event(
            "initialized",
            serde_json::to_value(InitializedEvent {}).unwrap_or(Value::Null),
        )
        .await
    }

    async fn breakpoints(&mut self, request_seq: i64, arguments: &Value) -> Result<(), String> {
        let requested = arguments["breakpoints"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let source_path = arguments["source"]["path"]
            .as_str()
            .unwrap_or("C:/work/proj/main.py")
            .to_string();
        self.source_path.clone_from(&source_path);
        self.breakpoints.clone_from(&requested);
        let mut results = Vec::new();
        for (index, breakpoint) in requested.iter().enumerate() {
            let line = breakpoint["line"].as_i64().unwrap_or(1);
            match line {
                9 => results.push(json!({
                    "verified": false,
                    "message": "fake adapter: no code at line 9",
                })),
                10 => results.push(json!({
                    "id": index as i64 + 1,
                    "verified": true,
                    "line": 11,
                    "message": "relocated by the fake adapter",
                })),
                _ => results.push(json!({
                    "id": index as i64 + 1,
                    "verified": true,
                    "line": line,
                })),
            }
        }
        self.stopped_line = results
            .first()
            .and_then(|result| result["line"].as_i64())
            .unwrap_or(7);
        self.respond(request_seq, json!({ "breakpoints": results.clone() }))
            .await?;
        // A relocation is announced by a `breakpoint` event (DAP applies it by adapter id).
        if let Some(relocated) = results.iter().find(|result| {
            result["message"]
                .as_str()
                .is_some_and(|m| m.contains("relocated"))
        }) {
            let breakpoint: Breakpoint =
                serde_json::from_value(relocated.clone()).unwrap_or(Breakpoint {
                    id: None,
                    verified: true,
                    message: None,
                    source: None,
                    line: None,
                    column: None,
                    end_line: None,
                    end_column: None,
                    reason: None,
                });
            self.event(
                "breakpoint",
                serde_json::to_value(codedon_dap::types::BreakpointEvent {
                    reason: "changed".into(),
                    breakpoint,
                })
                .unwrap_or(Value::Null),
            )
            .await?;
        }
        Ok(())
    }

    async fn stack_frames(&self, arguments: &Value) -> Value {
        let start = arguments["startFrame"].as_i64().unwrap_or(0).max(0);
        let levels = arguments["levels"].as_i64().unwrap_or(20).clamp(1, 20);
        let total = match self.options.mode {
            Mode::Paging => 1_000,
            _ => 2,
        };
        let mut frames = Vec::new();
        for index in start..(start + levels).min(total) {
            let line = if index == 0 { self.stopped_line } else { 1 };
            frames.push(json!({
                "id": 1_000 + index,
                "name": if index == 0 { "main".to_string() } else { format!("frame{index}") },
                "source": { "path": self.source_path },
                "line": line,
                "column": 1,
            }));
        }
        json!({ "stackFrames": frames, "totalFrames": total })
    }

    async fn scopes(&self, frame_id: i64) -> Value {
        if frame_id >= 2_000 {
            json!({ "scopes": [{ "name": "Globals", "variablesReference": 200, "namedVariables": 1 }] })
        } else {
            json!({ "scopes": [
                { "name": "Locals", "variablesReference": 100, "namedVariables": 3 },
                { "name": "Globals", "variablesReference": 200, "namedVariables": 1 },
            ] })
        }
    }

    fn variables(&self, arguments: &Value) -> Value {
        let reference = arguments["variablesReference"].as_i64().unwrap_or(0);
        let start = arguments["start"].as_i64().unwrap_or(0).max(0);
        let count = arguments["count"].as_i64().unwrap_or(100).clamp(1, 200);
        match reference {
            100 => {
                if self.options.mode == Mode::Paging {
                    let mut variables = Vec::new();
                    for offset in 0..count {
                        let index = start + offset;
                        if index >= 1_000 {
                            break;
                        }
                        if index == 500 {
                            variables.push(json!({
                                "name": "big_string",
                                "value": "x".repeat(100 * 1024),
                                "type": "str",
                                "variablesReference": 0,
                            }));
                        } else {
                            variables.push(json!({
                                "name": format!("item{index:04}"),
                                "value": format!("{index}"),
                                "type": "int",
                                "variablesReference": 0,
                            }));
                        }
                    }
                    json!({ "variables": variables })
                } else {
                    json!({ "variables": [
                        { "name": "s", "value": "'hello'", "type": "str", "variablesReference": 0 },
                        { "name": "items", "value": "[1, 2, 3]", "type": "list", "variablesReference": 101 },
                        { "name": "n", "value": "42", "type": "int", "variablesReference": 0 },
                    ] })
                }
            }
            101 => json!({ "variables": [
                { "name": "0", "value": "1", "type": "int", "variablesReference": 0 },
                { "name": "1", "value": "2", "type": "int", "variablesReference": 0 },
                { "name": "2", "value": "3", "type": "int", "variablesReference": 0 },
            ] }),
            _ => json!({ "variables": [
                { "name": "__name__", "value": "'__main__'", "type": "str", "variablesReference": 0 },
            ] }),
        }
    }

    async fn output_burst(&mut self) -> Result<(), String> {
        for (category, text) in [
            ("stdout", "fake stdout line\n"),
            ("stderr", "\x1b[31mfake stderr line\x1b[0m\n"),
            ("console", "\x1b[32mfake console line\x1b[0m\n"),
            ("important", "fake important notice\n"),
            ("telemetry", "fake telemetry line\n"),
        ] {
            let event = OutputEvent {
                category: Some(category.to_string()),
                output: text.to_string(),
                group: None,
                variables_reference: None,
                source: None,
                line: Some(self.stopped_line),
                column: Some(1),
            };
            self.event("output", serde_json::to_value(event).unwrap_or(Value::Null))
                .await?;
        }
        Ok(())
    }

    async fn stop(&mut self, reason: &str) -> Result<(), String> {
        self.stopped = true;
        let event = StoppedEvent {
            reason: reason.to_string(),
            description: Some("fake adapter stop".to_string()),
            thread_id: Some(1),
            all_threads_stopped: Some(true),
            text: None,
            preserve_focus_hint: Some(false),
            hit_breakpoint_ids: None,
        };
        self.event(
            "stopped",
            serde_json::to_value(event).unwrap_or(Value::Null),
        )
        .await
    }

    async fn run_in_terminal<R: AsyncRead + Unpin>(
        &mut self,
        reader: &mut R,
    ) -> Result<(), String> {
        if self.options.mode == Mode::RunInTerminalArgv {
            // The engine-daemon end-to-end mode: a real argv the terminal daemon can execute in
            // the workspace, including one argument with a space so a shell-string join would break
            // it. The test workspace creates `run-in-terminal marker.txt`.
            let argv = if cfg!(windows) {
                json!(["cmd.exe", "/c", "type", "run-in-terminal marker.txt"])
            } else {
                json!(["cat", "run-in-terminal marker.txt"])
            };
            let argv_len = argv.as_array().map(|items| items.len()).unwrap_or(0);
            let request_seq = self.next_seq();
            self.send(&Message::Request {
                seq: request_seq,
                command: "runInTerminal".into(),
                arguments: json!({
                    "kind": "integrated",
                    "title": "DAP argv e2e",
                    "cwd": ".",
                    "args": argv,
                    "argsCanBeInterpretedByShell": false,
                }),
            })
            .await?;
            let response = self
                .wait_for_response_answering(reader, request_seq)
                .await?;
            let process_id = response["processId"].as_i64().unwrap_or(0);
            eprintln!("run_in_terminal_argv process_id={process_id} argv_len={argv_len}");
            return Ok(());
        }
        let arguments = json!({
            "kind": "integrated",
            "title": "Python Debug Console",
            "cwd": ".",
            "args": [
                "C:\\Program Files\\Fake Debuggee\\fake-debuggee.exe",
                "--flag with space",
                "$HOME `quoted`",
                "λ",
            ],
            "env": { "FAKE_MODE": "1", "DROP_ME": null },
            "argsCanBeInterpretedByShell": false,
        });
        let request_seq = self.next_seq();
        self.send(&Message::Request {
            seq: request_seq,
            command: "runInTerminal".into(),
            arguments,
        })
        .await?;
        let response = self
            .wait_for_response_answering(reader, request_seq)
            .await?;
        let success = response["processId"].as_i64().is_some();
        let process_id = response["processId"].as_i64().unwrap_or(0);
        eprintln!("run_in_terminal success={success} process_id={process_id} argv_len=4");

        // The shell-interpreted variant must be refused by the client (no shell in codedon).
        let request_seq = self.next_seq();
        self.send(&Message::Request {
            seq: request_seq,
            command: "runInTerminal".into(),
            arguments: json!({
                "kind": "integrated",
                "cwd": ".",
                "args": ["fake-debuggee", "&& echo injected"],
                "argsCanBeInterpretedByShell": true,
            }),
        })
        .await?;
        let refused = self
            .wait_for_response_answering(reader, request_seq)
            .await
            .is_err();
        eprintln!("run_in_terminal_shell refused={refused}");
        Ok(())
    }

    async fn start_debugging<R: AsyncRead + Unpin>(
        &mut self,
        reader: &mut R,
    ) -> Result<(), String> {
        let request_seq = self.next_seq();
        self.send(&Message::Request {
            seq: request_seq,
            command: "startDebugging".into(),
            arguments: json!({
                "configuration": { "name": "child", "type": "fake" },
                "request": "launch",
            }),
        })
        .await?;
        let refused = self
            .wait_for_response_answering(reader, request_seq)
            .await
            .is_err();
        eprintln!("start_debugging refused={refused}");
        Ok(())
    }

    /// Wait for the answer to a reverse request while still **answering the client's requests** —
    /// a real adapter keeps servicing the session while a reverse request is outstanding, and the
    /// end-to-end engine test depends on that interleaving (configuration requests arrive during
    /// `runInTerminal`/`startDebugging`).
    async fn wait_for_response_answering<R: AsyncRead + Unpin>(
        &mut self,
        reader: &mut R,
        request_seq: i64,
    ) -> Result<Value, String> {
        for _ in 0..64 {
            let Some(message) = read_message(reader)
                .await
                .map_err(|error| format!("read: {error}"))?
            else {
                return Err("connection closed".to_string());
            };
            match message {
                Message::Response {
                    request_seq: answered,
                    success,
                    message,
                    body,
                    ..
                } if answered == request_seq => {
                    return match success {
                        true => Ok(body),
                        false => Err(message.unwrap_or_else(|| "refused".to_string())),
                    };
                }
                Message::Request {
                    seq,
                    command,
                    arguments,
                } => {
                    if command == "configurationDone" {
                        // Configuration must still complete while the reverse request is pending:
                        // answer it, resolve the launch and emit the stop, then keep waiting for
                        // the reverse answer (a real adapter does exactly this).
                        self.respond(seq, Value::Null).await?;
                        if let Some(launch_seq) = self.launch_sequence.take()
                            && self.pending_launch
                        {
                            eprintln!("launch_after_configuration_done=true");
                            self.respond(launch_seq, json!({})).await?;
                            self.pending_launch = false;
                        }
                        self.output_burst().await?;
                        self.stop("breakpoint").await?;
                        continue;
                    }
                    let body = match command.as_str() {
                        "setBreakpoints" => json!({
                            "breakpoints": arguments["breakpoints"]
                                .as_array()
                                .map(|rows| {
                                    rows.iter()
                                        .map(|_| json!({ "verified": true }))
                                        .collect::<Vec<_>>()
                                })
                                .unwrap_or_default(),
                        }),
                        "setFunctionBreakpoints" => json!({ "breakpoints": [] }),
                        _ => Value::Null,
                    };
                    self.respond(seq, body).await?;
                }
                _ => {}
            }
        }
        Err("no response".to_string())
    }

    async fn handle<R: AsyncRead + Unpin>(
        &mut self,
        reader: &mut R,
        message: Message,
    ) -> Result<bool, String> {
        let Message::Request {
            seq,
            command,
            arguments,
        } = message
        else {
            return Ok(true);
        };
        if self.options.slow_command.as_deref() == Some(command.as_str())
            && self.options.slow_ms > 0
        {
            tokio::time::sleep(Duration::from_millis(self.options.slow_ms)).await;
        }
        match command.as_str() {
            "initialize" => {
                self.advertise_capabilities(seq).await?;
                if self.options.mode == Mode::CrashAfterInitialize {
                    std::process::exit(1);
                }
            }
            "launch" | "attach" => {
                self.launch_args = Some(arguments);
                self.launch_sequence = Some(seq);
                self.pending_launch = true;
                if self.options.mode == Mode::CrashAfterLaunch {
                    std::process::exit(2);
                }
                if self.options.mode == Mode::RunInTerminal
                    || self.options.mode == Mode::RunInTerminalArgv
                {
                    self.run_in_terminal(reader).await?;
                }
                if self.options.mode == Mode::StartDebugging {
                    self.start_debugging(reader).await?;
                }
                // Deliberately do not answer yet: debugpy answers launch only after
                // configurationDone, and the client must configure first.
            }
            "configurationDone" => {
                self.respond(seq, Value::Null).await?;
                if let Some(launch_seq) = self.launch_sequence.take()
                    && self.pending_launch
                {
                    eprintln!("launch_after_configuration_done=true");
                    self.respond(launch_seq, json!({})).await?;
                    self.pending_launch = false;
                }
                self.output_burst().await?;
                self.stop("breakpoint").await?;
                if self.options.mode == Mode::CrashAfterStopped {
                    std::process::exit(3);
                }
            }
            "setBreakpoints" => {
                self.breakpoints(seq, &arguments).await?;
            }
            "setExceptionBreakpoints" => {
                let filters: Vec<String> = arguments["filters"]
                    .as_array()
                    .map(|rows| {
                        rows.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                let options = arguments["filterOptions"]
                    .as_array()
                    .map(|rows| rows.len())
                    .unwrap_or(0);
                self.respond(seq, Value::Null).await?;
                // Observable on the wire: the engine's event loop turns this into a `dap.output`.
                self.event(
                    "output",
                    serde_json::to_value(OutputEvent {
                        category: Some("console".into()),
                        output: format!(
                            "exception-filters={} filter-options={options}\n",
                            filters.join(",")
                        ),
                        group: None,
                        variables_reference: None,
                        source: None,
                        line: None,
                        column: None,
                    })
                    .unwrap_or(Value::Null),
                )
                .await?;
            }
            "setFunctionBreakpoints" => {
                let requested = arguments["breakpoints"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                let mut results = Vec::new();
                for (index, breakpoint) in requested.iter().enumerate() {
                    let name = breakpoint["name"].as_str().unwrap_or("");
                    if name == "missing" {
                        results.push(json!({
                            "verified": false,
                            "message": "fake adapter: no function named `missing`",
                        }));
                    } else {
                        results.push(json!({
                            "id": 100 + index as i64,
                            "verified": true,
                            "line": index as i64 + 2,
                        }));
                    }
                }
                self.respond(seq, json!({ "breakpoints": results })).await?;
            }
            "setVariable" => {
                let value = arguments["value"].as_str().unwrap_or("");
                let name = arguments["name"].as_str().unwrap_or("");
                if value.contains("error") {
                    self.respond_error(seq, "fake adapter: cannot assign that expression")
                        .await?;
                } else {
                    self.respond(
                        seq,
                        json!({
                            "value": value,
                            "type": "int",
                            "variablesReference": 0,
                            "namedVariables": 0,
                            "indexedVariables": 0,
                        }),
                    )
                    .await?;
                    self.event(
                        "output",
                        serde_json::to_value(OutputEvent {
                            category: Some("console".into()),
                            output: format!("set-variable {name}={value}\n"),
                            group: None,
                            variables_reference: None,
                            source: None,
                            line: None,
                            column: None,
                        })
                        .unwrap_or(Value::Null),
                    )
                    .await?;
                }
            }
            "threads" => {
                self.respond(
                    seq,
                    json!({ "threads": [
                        { "id": 1, "name": "MainThread" },
                        { "id": 2, "name": "Worker" },
                    ] }),
                )
                .await?;
                if self.options.mode == Mode::SeqReuse && !self.seq_reused {
                    self.seq_reused = true;
                    // A misbehaving adapter answers the same request twice.
                    self.respond(seq, json!({ "threads": [{ "id": 99, "name": "Ghost" }] }))
                        .await?;
                }
            }
            "stackTrace" => {
                let body = self.stack_frames(&arguments).await;
                self.respond(seq, body).await?;
            }
            "scopes" => {
                let frame = arguments["frameId"].as_i64().unwrap_or(1_000);
                let body = self.scopes(frame).await;
                self.respond(seq, body).await?;
            }
            "variables" => {
                let body = self.variables(&arguments);
                self.respond(seq, body).await?;
            }
            "evaluate" => {
                let expression = arguments["expression"].as_str().unwrap_or("");
                if expression.contains("error") {
                    self.respond_error(seq, "fake adapter: name 'error' is not defined")
                        .await?;
                } else {
                    self.respond(
                        seq,
                        json!({ "result": "3", "type": "int", "variablesReference": 0 }),
                    )
                    .await?;
                }
            }
            "inlineValues" => {
                // DAP 1.68 `inlineValues`: a rendered text value plus two expression forms the client
                // must resolve through `evaluate` (line/character are zero-based per the spec).
                self.respond(
                    seq,
                    json!({ "inlineValues": [
                        {
                            "type": "text",
                            "text": "items = [1, 2, 3]",
                            "range": {
                                "start": { "line": self.stopped_line - 1, "character": 0 },
                                "end": { "line": self.stopped_line - 1, "character": 5 },
                            },
                        },
                        { "type": "variableLookup", "variableName": "n", "caseSensitiveLookup": true },
                        { "type": "evaluatableExpression", "expression": "a + b" },
                    ] }),
                )
                .await?;
            }
            "continue" => {
                self.respond(seq, json!({ "allThreadsContinued": true }))
                    .await?;
                self.stopped = false;
                let event = ContinuedEvent {
                    thread_id: 1,
                    all_threads_continued: Some(true),
                };
                self.event(
                    "continued",
                    serde_json::to_value(event).unwrap_or(Value::Null),
                )
                .await?;
                if self.options.mode == Mode::RunToCursor {
                    // The temporary breakpoint is the last requested row; the engine's run-to-cursor
                    // path must observe a real stop at that line and then remove it.
                    if let Some(line) = self.breakpoints.last().and_then(|row| row["line"].as_i64())
                    {
                        self.stopped_line = line;
                    }
                    self.stop("breakpoint").await?;
                } else {
                    if self.options.mode == Mode::Logpoints {
                        // A log point never stops: the adapter emits an `output` event and continues.
                        let messages: Vec<String> = self
                            .breakpoints
                            .iter()
                            .filter_map(|row| row["logMessage"].as_str().map(str::to_string))
                            .collect();
                        for message in messages {
                            let event = OutputEvent {
                                category: Some("console".into()),
                                output: format!("logpoint: {message}\n"),
                                group: None,
                                variables_reference: None,
                                source: None,
                                line: Some(self.stopped_line),
                                column: Some(1),
                            };
                            self.event(
                                "output",
                                serde_json::to_value(event).unwrap_or(Value::Null),
                            )
                            .await?;
                        }
                    }
                    self.event(
                        "exited",
                        serde_json::to_value(ExitedEvent { exit_code: 0 }).unwrap_or(Value::Null),
                    )
                    .await?;
                    self.event(
                        "terminated",
                        serde_json::to_value(TerminatedEvent::default()).unwrap_or(Value::Null),
                    )
                    .await?;
                }
            }
            "next" | "stepIn" | "stepOut" | "pause" => {
                self.respond(seq, Value::Null).await?;
                self.stop(if command == "pause" { "pause" } else { "step" })
                    .await?;
            }
            "disconnect" | "terminate" => {
                self.respond(seq, Value::Null).await?;
                self.event(
                    "terminated",
                    serde_json::to_value(TerminatedEvent::default()).unwrap_or(Value::Null),
                )
                .await?;
                return Ok(false);
            }
            "source" => {
                self.respond(
                    seq,
                    json!({ "content": "print('fake source')\n", "mimeType": "text/x-python" }),
                )
                .await?;
            }
            "loadedSources" => {
                self.respond(seq, json!({ "sources": [{ "path": self.source_path }] }))
                    .await?;
            }
            "restart" => {
                self.respond(seq, Value::Null).await?;
            }
            "cancel" => {
                self.respond(seq, Value::Null).await?;
            }
            other => {
                self.respond_error(seq, &format!("fake adapter does not implement `{other}`"))
                    .await?;
            }
        }
        Ok(true)
    }
}

fn add_vendor_fields(message: Message) -> Message {
    let vendor = json!({ "vendorField": true, "debugpySockets": { "x": 1 } });
    match message {
        Message::Response {
            seq,
            request_seq,
            success,
            message,
            mut body,
        } => {
            if let Value::Object(object) = &mut body {
                object.insert("__vendor".into(), vendor);
            }
            Message::Response {
                seq,
                request_seq,
                success,
                message,
                body,
            }
        }
        Message::Event {
            seq,
            event,
            mut body,
        } => {
            if let Value::Object(object) = &mut body {
                object.insert("__vendor".into(), vendor);
            }
            Message::Event { seq, event, body }
        }
        other => other,
    }
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--version") {
        println!(
            "codedon-fake-dap {} (codedon phase B4)",
            env!("CARGO_PKG_VERSION")
        );
        return;
    }
    let options = match Options::parse(&args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("codedon-fake-dap: {error}");
            std::process::exit(9);
        }
    };
    eprintln!(
        "fake-dap mode={} transport={}",
        options.mode.label(),
        match options.transport {
            Transport::Stdio => "stdio",
            Transport::Tcp => "tcp",
        }
    );
    let mut adapter = Adapter::new(tokio::io::stdout(), options.clone());
    adapter.options.listen_line = options.listen_line;
    match options.transport {
        Transport::Stdio => serve_stdio(&mut adapter).await,
        Transport::Tcp => serve_tcp(options).await,
    }
}

impl<W: AsyncWrite + Unpin> Adapter<W> {
    fn new(writer: W, options: Options) -> Self {
        Self {
            writer,
            options,
            next_seq: 0,
            launch_args: None,
            launch_sequence: None,
            pending_launch: false,
            stopped: false,
            stopped_line: 7,
            source_path: "C:/work/proj/main.py".to_string(),
            seq_reused: false,
            breakpoints: Vec::new(),
        }
    }
}

async fn serve_stdio(adapter: &mut Adapter<tokio::io::Stdout>) {
    if adapter.options.mode == Mode::BigFrame {
        // Declare a 40 MiB frame and send no body: the client must refuse on the header and kill.
        let mut stdout = tokio::io::stdout();
        let _ = stdout.write_all(b"Content-Length: 41943040\r\n\r\n").await;
        let _ = stdout.flush().await;
        tokio::time::sleep(Duration::from_secs(5)).await;
        return;
    }
    let stdin = tokio::io::stdin();
    let mut reader = tokio::io::BufReader::new(stdin);
    loop {
        match read_message(&mut reader).await {
            Ok(Some(message)) => match adapter.handle(&mut reader, message).await {
                Ok(true) => {}
                Ok(false) => return,
                Err(error) => {
                    eprintln!("fake-dap: {error}");
                    std::process::exit(4);
                }
            },
            Ok(None) => return,
            Err(error) => {
                eprintln!("fake-dap: framing error: {error}");
                std::process::exit(5);
            }
        }
    }
}

async fn serve_tcp(options: Options) {
    let listener =
        match tokio::net::TcpListener::bind(("127.0.0.1", options.port.unwrap_or(0))).await {
            Ok(listener) => listener,
            Err(error) => {
                eprintln!("fake-dap: bind: {error}");
                std::process::exit(6);
            }
        };
    let address = match listener.local_addr() {
        Ok(address) => address,
        Err(error) => {
            eprintln!("fake-dap: local_addr: {error}");
            std::process::exit(6);
        }
    };
    if options.listen_line {
        // The `dlv dap` contract: the readiness line is on stdout.
        println!("DAP server listening at: 127.0.0.1:{}", address.port());
        use std::io::Write as _;
        let _ = std::io::stdout().flush();
    }
    let (stream, _) = match listener.accept().await {
        Ok(pair) => pair,
        Err(error) => {
            eprintln!("fake-dap: accept: {error}");
            std::process::exit(7);
        }
    };
    let (read_half, write_half) = stream.into_split();
    let mut adapter = Adapter::new(write_half, options);
    let mut reader = tokio::io::BufReader::new(read_half);
    loop {
        match read_message(&mut reader).await {
            Ok(Some(message)) => match adapter.handle(&mut reader, message).await {
                Ok(true) => {}
                Ok(false) => return,
                Err(error) => {
                    eprintln!("fake-dap: {error}");
                    std::process::exit(4);
                }
            },
            Ok(None) => return,
            Err(error) => {
                eprintln!("fake-dap: framing error: {error}");
                std::process::exit(5);
            }
        }
    }
}
