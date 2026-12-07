//! `codedon-fake-acp` — a real, separate process that speaks ACP v1 over stdio.
//!
//! The gate double (G10-1). It is hand-rolled NDJSON rather than built on the SDK's `Agent` role:
//! a deliberately different implementation is the point for the *wire* tests, and the SDK's agent
//! half is still covered by the engine test that drives the real SDK client against this process.
//! The deviation from `research E138`'s "build the fake with the SDK's Agent role" is recorded in
//! `docs/scaffold-step10-evidence.md` §Limits.
//!
//! Modes (argv `--mode <mode>`, or `CODEDON_FAKE_ACP_MODE`):
//!
//! `normal` (default) — a message stream, a tool call, `end_turn`.
//! `permission:<category>:<inside|outside>` — a tool call + `session/request_permission`.
//! `fs-read:<path>` / `fs-write:<path>` — one client `fs/*` request.
//! `plan`, `subagent`, `compact`, `notice` — the corresponding update kind.
//! `cancel` — waits for `session/cancel`, answers `cancelled`.
//! `precancel` — waits briefly; the client is expected to cancel before the prompt is written.
//! `exit:<code>` — exits after acknowledging the prompt.
//! `flood:<n>` — sends `n` chunk updates (ring eviction and the 64 KiB bound).
//! `big` — sends one update whose text is 100 000 chars (the bound golden).
//! `config` — a `config_option_update`.
//! `chunk-order` — two adjacent text chunks and a final tool status that must not revert.
//! `bad-version` — answers `initialize` with `protocolVersion: 2` (the mismatch gate).
//! `terminal` — calls an unadvertised `terminal/create` (must get `-32601`).
//! `stderr-noise` — writes to stderr, never to stdout, before answering normally.

use std::io::{BufRead, Write};

use serde_json::{Value, json};

const AGENT_NAME: &str = "codedon-fake-acp";
const AGENT_VERSION: &str = "0.1.0";

fn main() {
    let mode = std::env::var("CODEDON_FAKE_ACP_MODE").unwrap_or_else(|_| {
        let args: Vec<String> = std::env::args().skip(1).collect();
        args.iter()
            .position(|arg| arg == "--mode")
            .and_then(|index| args.get(index + 1).cloned())
            .unwrap_or_else(|| "normal".to_string())
    });
    eprintln!("{AGENT_NAME}: mode {mode}");
    if mode == "stderr-noise" {
        for line in 0..20 {
            eprintln!("noise line {line} {{ not json }}");
        }
    }
    let mut adapter = FakeAdapter {
        mode,
        next_id: 100,
        session: None,
        pending_permissions: Vec::new(),
        prompts: 0,
    };
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let message: Value = match serde_json::from_str(line) {
            Ok(message) => message,
            Err(error) => {
                // A malformed frame must not kill the peer; this is the fake's own honesty.
                let _ = writeln!(
                    stdout,
                    "{}",
                    json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":format!("parse error: {error}")}})
                );
                let _ = stdout.flush();
                continue;
            }
        };
        if adapter.handle(&message, &mut stdout).is_err() {
            let _ = stdout.flush();
            break;
        }
    }
}

struct FakeAdapter {
    mode: String,
    next_id: u64,
    session: Option<String>,
    pending_permissions: Vec<u64>,
    prompts: u64,
}

impl FakeAdapter {
    fn handle(&mut self, message: &Value, stdout: &mut impl Write) -> std::io::Result<()> {
        if let Some(method) = message.get("method").and_then(Value::as_str) {
            let id = message.get("id").cloned();
            let params = message.get("params").cloned().unwrap_or(Value::Null);
            match method {
                "initialize" => {
                    let version = if self.mode == "bad-version" { 2 } else { 1 };
                    self.respond(
                        stdout,
                        id,
                        json!({
                            "protocolVersion": version,
                            "agentCapabilities": {"loadSession": self.mode != "noload"},
                            "authMethods": [],
                            "agentInfo": {"name": AGENT_NAME, "version": AGENT_VERSION},
                        }),
                    )?;
                }
                "session/new" => {
                    let session = format!("fake-session-{}", self.prompts + 1);
                    self.session = Some(session.clone());
                    self.respond(stdout, id, json!({"sessionId": session}))?;
                }
                "session/load" | "session/resume" => {
                    self.session = params
                        .get("sessionId")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    self.respond(stdout, id, json!({}))?;
                }
                "session/prompt" => {
                    self.prompts += 1;
                    self.prompt(stdout, id, &params)?;
                }
                "session/cancel" => {
                    // The agent must answer the in-flight prompt `cancelled` and every pending
                    // permission with the `cancelled` outcome.
                    self.cancel(stdout)?;
                }
                "session/close" => {
                    self.respond(stdout, id, json!({}))?;
                }
                _ => {
                    if let Some(id) = id {
                        self.respond_error(
                            stdout,
                            id,
                            -32601,
                            format!("the fake adapter does not implement `{method}`"),
                        )?;
                    }
                }
            }
            return Ok(());
        }
        // A response to one of our client-bound requests.
        if let Some(id) = message.get("id").and_then(Value::as_u64) {
            self.pending_permissions.retain(|pending| *pending != id);
            if self.mode.starts_with("fs-read") || self.mode.starts_with("fs-write") {
                let update = match message.get("result") {
                    Some(result) => json!({
                        "sessionUpdate": "agent_message_chunk",
                        "content": {"type": "text", "text": result.get("content").and_then(Value::as_str).unwrap_or("{}").to_string()},
                    }),
                    None => json!({
                        "sessionUpdate": "agent_message_chunk",
                        "content": {"type": "text", "text": format!("fs-error: {}", message.get("error").cloned().unwrap_or(Value::Null))},
                    }),
                };
                self.notify(
                    stdout,
                    "session/update",
                    json!({"sessionId": self.session, "update": update}),
                )?;
                self.respond(
                    stdout,
                    Some(json!(1_000_000 + id)),
                    json!({"stopReason": "end_turn"}),
                )?;
            }
        }
        Ok(())
    }

    fn prompt(
        &mut self,
        stdout: &mut impl Write,
        id: Option<Value>,
        _params: &Value,
    ) -> std::io::Result<()> {
        let session = self.session.clone().unwrap_or_default();
        let mode = self.mode.clone();
        if mode == "exit" || mode.starts_with("exit:") {
            let code: i32 = mode
                .split_once(':')
                .and_then(|(_, code)| code.parse().ok())
                .unwrap_or(7);
            std::process::exit(code);
        }
        if mode == "bad-version" {
            self.respond(stdout, id, json!({"stopReason": "end_turn"}))?;
            return Ok(());
        }
        if mode == "hang" {
            // Deliberately never answers the prompt; the engine's turn clock must settle it.
            return Ok(());
        }
        if let Some(ms) = mode.strip_prefix("slow:") {
            let millis = ms.parse::<u64>().unwrap_or(1000).min(10_000);
            std::thread::sleep(std::time::Duration::from_millis(millis));
            self.respond(stdout, id, json!({"stopReason": "end_turn"}))?;
            return Ok(());
        }
        if mode == "cancel" || mode == "precancel" {
            // Wait for `session/cancel`; the main loop keeps reading.
            return Ok(());
        }
        if let Some(rest) = mode.strip_prefix("permission:") {
            let mut parts = rest.split(':');
            let category = parts.next().unwrap_or("write");
            let inside = parts.next().unwrap_or("inside");
            // The wire vocabulary is ACP's `ToolKind`, not our category names.
            let acp_kind = match category {
                "write" => "edit",
                other => other,
            };
            let tool_call_id = format!("tc-{}", self.prompts);
            // The permission request names the same location the tool call does: the policy's
            // inside-cwd cell is decided from the request, not from the earlier notification.
            let location = if inside == "inside" {
                std::env::current_dir()
                    .map(|path| path.join("inside.txt").display().to_string())
                    .unwrap_or_default()
            } else {
                "C:/outside.txt".to_string()
            };
            self.notify(
                stdout,
                "session/update",
                json!({
                    "sessionId": session,
                    "update": {
                        "sessionUpdate": "tool_call",
                        "toolCallId": tool_call_id,
                        "kind": acp_kind,
                        "title": format!("Fake {category} tool"),
                        "status": "pending",
                        "locations": [{"path": location}],
                        "rawInput": {"category": category, "inside": inside},
                    }
                }),
            )?;
            let request_id = self.next_id;
            self.next_id += 1;
            self.pending_permissions.push(request_id);
            self.send(
                stdout,
                json!({
                    "jsonrpc": "2.0",
                    "id": request_id,
                    "method": "session/request_permission",
                    "params": {
                        "sessionId": session,
                        "toolCall": {"toolCallId": tool_call_id, "kind": acp_kind, "title": format!("Fake {category} tool"), "locations": [{"path": location}]},
                        "options": [
                            {"optionId": "allow-once", "name": "Allow once", "kind": "allow_once"},
                            {"optionId": "allow-always", "name": "Always allow", "kind": "allow_always"},
                            {"optionId": "reject-once", "name": "Deny", "kind": "reject_once"}
                        ]
                    }
                }),
            )?;
            // The client's answer arrives as a response; the main loop answers with `end_turn`
            // on the response path. To keep the scripted order simple, answer the prompt right
            // away: the permission decision is what this mode is about.
            self.respond(stdout, id, json!({"stopReason": "end_turn"}))?;
            return Ok(());
        }
        if let Some(path) = mode.strip_prefix("fs-read:") {
            let request_id = self.next_id;
            self.next_id += 1;
            self.send(
                stdout,
                json!({
                    "jsonrpc":"2.0","id":request_id,"method":"fs/read_text_file",
                    "params":{"sessionId":session,"path":path}
                }),
            )?;
            return Ok(());
        }
        if let Some(rest) = mode.strip_prefix("fs-write:") {
            let (path, text) = rest.split_once('=').unwrap_or((rest, "hello"));
            let request_id = self.next_id;
            self.next_id += 1;
            self.send(
                stdout,
                json!({
                    "jsonrpc":"2.0","id":request_id,"method":"fs/write_text_file",
                    "params":{"sessionId":session,"path":path,"content":text}
                }),
            )?;
            return Ok(());
        }
        if mode == "terminal" {
            let request_id = self.next_id;
            self.next_id += 1;
            self.send(
                stdout,
                json!({
                    "jsonrpc":"2.0","id":request_id,"method":"terminal/create",
                    "params":{"sessionId":session,"command":"echo","args":["x"]}
                }),
            )?;
            self.respond(stdout, id, json!({"stopReason": "end_turn"}))?;
            return Ok(());
        }
        if mode == "plan" {
            self.notify(
                stdout,
                "session/update",
                json!({"sessionId": session, "update": {"sessionUpdate": "plan", "entries": [
                    {"content":"first","status":"completed"},
                    {"content":"second","status":"pending"}
                ]}}),
            )?;
        }
        if mode == "subagent" {
            self.notify(
                stdout,
                "session/update",
                json!({"sessionId": session, "update": {"sessionUpdate": "subagent_update",
                    "childSessionId": "child-1", "label": "researcher", "state": "running"}}),
            )?;
        }
        if mode == "compact" {
            self.notify(
                stdout,
                "session/update",
                json!({"sessionId": session, "update": {"sessionUpdate": "compaction_update", "summary": "context compacted"}}),
            )?;
        }
        if mode == "notice" {
            self.notify(
                stdout,
                "session/update",
                json!({"sessionId": session, "update": {"sessionUpdate": "notice", "message": "a notice row"}}),
            )?;
        }
        if mode == "config" {
            self.notify(
                stdout,
                "session/update",
                json!({"sessionId": session, "update": {"sessionUpdate": "config_option_update", "configOptions": []}}),
            )?;
        }
        if let Some(count) = mode.strip_prefix("flood:") {
            let count: usize = count.parse().unwrap_or(10);
            for index in 0..count {
                self.notify(
                    stdout,
                    "session/update",
                    json!({"sessionId": session, "update": {
                        "sessionUpdate": "agent_message_chunk",
                        "content": {"type": "text", "text": format!("chunk {index}")}
                    }}),
                )?;
            }
        }
        if mode == "big" {
            self.notify(
                stdout,
                "session/update",
                json!({"sessionId": session, "update": {
                    "sessionUpdate": "agent_message_chunk",
                    "content": {"type": "text", "text": "x".repeat(100_000)}
                }}),
            )?;
        }
        if mode == "chunk-order" {
            for text in ["first", ", second"] {
                self.notify(
                    stdout,
                    "session/update",
                    json!({"sessionId": session, "update": {
                        "sessionUpdate": "agent_message_chunk",
                        "content": {"type": "text", "text": text}
                    }}),
                )?;
            }
            self.notify(
                stdout,
                "session/update",
                json!({"sessionId": session, "update": {
                    "sessionUpdate": "tool_call", "toolCallId": "tc-order", "kind": "edit",
                    "title": "edit", "status": "completed"
                }}),
            )?;
            self.notify(
                stdout,
                "session/update",
                json!({"sessionId": session, "update": {
                    "sessionUpdate": "tool_call_update", "toolCallId": "tc-order", "status": "pending"
                }}),
            )?;
        }
        // The normal stream: one message chunk and one tool call, then `end_turn`.
        self.notify(
            stdout,
            "session/update",
            json!({"sessionId": session, "update": {
                "sessionUpdate": "agent_message_chunk",
                "content": {"type": "text", "text": "hello from codedon-fake-acp"}
            }}),
        )?;
        self.respond(stdout, id, json!({"stopReason": "end_turn"}))
    }

    fn cancel(&mut self, stdout: &mut impl Write) -> std::io::Result<()> {
        // Every pending permission is answered `cancelled` by the client; the in-flight prompt is
        // settled here with `cancelled`.
        for request_id in std::mem::take(&mut self.pending_permissions) {
            self.send(
                stdout,
                json!({"jsonrpc":"2.0","method":"$/cancel_request","params":{"id":request_id}}),
            )?;
        }
        self.respond(stdout, Some(json!(1)), json!({"stopReason": "cancelled"}))
    }

    fn respond(
        &mut self,
        stdout: &mut impl Write,
        id: Option<Value>,
        result: Value,
    ) -> std::io::Result<()> {
        let Some(id) = id else { return Ok(()) };
        self.send(stdout, json!({"jsonrpc":"2.0","id":id,"result":result}))
    }

    fn respond_error(
        &mut self,
        stdout: &mut impl Write,
        id: Value,
        code: i64,
        message: String,
    ) -> std::io::Result<()> {
        self.send(
            stdout,
            json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}}),
        )
    }

    fn notify(
        &mut self,
        stdout: &mut impl Write,
        method: &str,
        params: Value,
    ) -> std::io::Result<()> {
        self.send(
            stdout,
            json!({"jsonrpc":"2.0","method":method,"params":params}),
        )
    }

    fn send(&mut self, stdout: &mut impl Write, message: Value) -> std::io::Result<()> {
        writeln!(stdout, "{message}")?;
        stdout.flush()
    }
}
