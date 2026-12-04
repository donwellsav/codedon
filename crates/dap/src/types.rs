//! The DAP envelope and the message/object subset this product uses, pinned to specification
//! **1.71.x** (research phase B4 §4.1).
//!
//! # Why the envelope is first-party (and not JSON-RPC)
//!
//! DAP is not JSON-RPC 2.0. A request is `{seq, type: "request", command, arguments?}`, a response is
//! `{seq, type: "response", request_seq, success, message?, body?}` and an event is
//! `{seq, type: "event", event, body?}`. There is no notification kind: every reverse message is a
//! request the client must answer. Our `seq` is the correlation key an adapter echoes back as
//! `request_seq`, and the adapter counts its own `seq` namespace for the messages it sends us.
//!
//! # Unknown fields
//!
//! Adapters extend DAP freely (debugpy's `debugpySockets`, lldb-dap's `outputPresentation`, dlv's
//! `substitutePath`). Every object here ignores unknown fields when consumed (serde's default) and
//! re-emits only the fields it knows; a fail-closed client would break on a vendor field, so only the
//! *type discriminator* is validated at parse time.
//!
//! # The shapes contract
//!
//! [`USED_MESSAGES`] names every definition this crate reads or writes. `contract/dap/shapes.json`
//! is the first-party record of those fields (spec 1.71 + the snapshot SHA-256 as provenance), and
//! `tests/conformance.rs` keeps the two from drifting.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// The DAP specification version this crate is written against.
pub const PROTOCOL_SPEC: &str = "1.71";

/// Every DAP definition this crate reads or writes (the ~40-message subset).
pub const USED_MESSAGES: &[&str] = &[
    "Request",
    "Response",
    "Event",
    "InitializeRequestArguments",
    "Capabilities",
    "LaunchRequestArguments",
    "AttachRequestArguments",
    "SetBreakpointsArguments",
    "Source",
    "SourceBreakpoint",
    "SetBreakpointsResponse",
    "Breakpoint",
    "SetFunctionBreakpointsArguments",
    "FunctionBreakpoint",
    "SetFunctionBreakpointsResponse",
    "SetExceptionBreakpointsArguments",
    "ExceptionFilterOptions",
    "ExceptionBreakpointFilter",
    "ConfigurationDoneArguments",
    "ThreadsResponse",
    "Thread",
    "StackTraceArguments",
    "StackTraceResponse",
    "StackFrame",
    "ScopesArguments",
    "ScopesResponse",
    "Scope",
    "VariablesArguments",
    "VariablesResponse",
    "Variable",
    "EvaluateArguments",
    "EvaluateResponse",
    "SetVariableArguments",
    "SetVariableResponse",
    "InlineValuesArguments",
    "InlineValuesResponse",
    "ContinueArguments",
    "ContinueResponse",
    "NextArguments",
    "StepInArguments",
    "StepOutArguments",
    "PauseArguments",
    "DisconnectArguments",
    "TerminateArguments",
    "RestartArguments",
    "SourceArguments",
    "SourceResponse",
    "LoadedSourcesResponse",
    "InitializedEvent",
    "StoppedEvent",
    "ContinuedEvent",
    "ExitedEvent",
    "TerminatedEvent",
    "OutputEvent",
    "BreakpointEvent",
    "ThreadEvent",
    "ProcessEvent",
    "CapabilitiesEvent",
    "ModuleEvent",
    "InvalidatedEvent",
    "RunInTerminalRequestArguments",
    "RunInTerminalResponse",
    "StartDebuggingRequestArguments",
];

/// A decoded DAP envelope message.
#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    /// A request expecting a response. It is either ours (we allocated `seq`) or the adapter's
    /// (a reverse request; we answer with `request_seq = seq`).
    Request {
        /// The sender's sequence number.
        seq: i64,
        /// The command name (`initialize`, `threads`, `runInTerminal`, …).
        command: String,
        /// The command's arguments (absent is `Value::Null`).
        arguments: Value,
    },
    /// A response to a request.
    Response {
        /// The responder's own sequence number (its namespace, not ours).
        seq: i64,
        /// The `seq` of the request this answers.
        request_seq: i64,
        /// Whether the request succeeded.
        success: bool,
        /// The failure message when `success` is false.
        message: Option<String>,
        /// The response body (absent is `Value::Null`).
        body: Value,
    },
    /// An event from the adapter.
    Event {
        /// The sender's sequence number.
        seq: i64,
        /// The event name (`stopped`, `output`, …).
        event: String,
        /// The event body (absent is `Value::Null`).
        body: Value,
    },
}

impl Message {
    /// Parse one DAP JSON body.
    ///
    /// The `type` discriminator is validated (`request`/`response`/`event`); a numeric `seq`, a
    /// string `command`/`event`, a boolean `success` and a numeric `request_seq` are required shapes.
    /// Unknown fields are ignored (vendor extensions).
    pub fn parse(body: &[u8]) -> Result<Self, EnvelopeError> {
        let value: Value = serde_json::from_slice(body)
            .map_err(|error| EnvelopeError::InvalidJson(error.to_string()))?;
        let object = value
            .as_object()
            .ok_or_else(|| EnvelopeError::InvalidJson("a DAP message must be an object".into()))?;
        let kind = object.get("type").and_then(Value::as_str).ok_or_else(|| {
            EnvelopeError::InvalidJson("a DAP message needs a string `type`".into())
        })?;
        let seq = object.get("seq").and_then(Value::as_i64).ok_or_else(|| {
            EnvelopeError::InvalidJson("a DAP message needs an integer `seq`".into())
        })?;
        match kind {
            "request" => {
                let command = object
                    .get("command")
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        EnvelopeError::InvalidJson("a request needs a string `command`".into())
                    })?;
                Ok(Self::Request {
                    seq,
                    command: command.to_string(),
                    arguments: object.get("arguments").cloned().unwrap_or(Value::Null),
                })
            }
            "response" => {
                let request_seq = object
                    .get("request_seq")
                    .and_then(Value::as_i64)
                    .ok_or_else(|| {
                        EnvelopeError::InvalidJson(
                            "a response needs an integer `request_seq`".into(),
                        )
                    })?;
                let success = object
                    .get("success")
                    .and_then(Value::as_bool)
                    .ok_or_else(|| {
                        EnvelopeError::InvalidJson("a response needs a boolean `success`".into())
                    })?;
                Ok(Self::Response {
                    seq,
                    request_seq,
                    success,
                    message: object
                        .get("message")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    body: object.get("body").cloned().unwrap_or(Value::Null),
                })
            }
            "event" => {
                let event = object.get("event").and_then(Value::as_str).ok_or_else(|| {
                    EnvelopeError::InvalidJson("an event needs a string `event`".into())
                })?;
                Ok(Self::Event {
                    seq,
                    event: event.to_string(),
                    body: object.get("body").cloned().unwrap_or(Value::Null),
                })
            }
            other => Err(EnvelopeError::UnknownType(other.to_string())),
        }
    }

    /// Encode this message as a JSON body (no framing).
    pub fn to_body(&self) -> Result<Vec<u8>, EnvelopeError> {
        let value = match self {
            Self::Request {
                seq,
                command,
                arguments,
            } => {
                let mut object = Map::new();
                object.insert("seq".into(), Value::from(*seq));
                object.insert("type".into(), Value::from("request"));
                object.insert("command".into(), Value::from(command.clone()));
                if !arguments.is_null() {
                    object.insert("arguments".into(), arguments.clone());
                }
                Value::Object(object)
            }
            Self::Response {
                seq,
                request_seq,
                success,
                message,
                body,
            } => {
                let mut object = Map::new();
                object.insert("seq".into(), Value::from(*seq));
                object.insert("type".into(), Value::from("response"));
                object.insert("request_seq".into(), Value::from(*request_seq));
                object.insert("success".into(), Value::from(*success));
                if let Some(message) = message {
                    object.insert("message".into(), Value::from(message.clone()));
                }
                if !body.is_null() {
                    object.insert("body".into(), body.clone());
                }
                Value::Object(object)
            }
            Self::Event { seq, event, body } => {
                let mut object = Map::new();
                object.insert("seq".into(), Value::from(*seq));
                object.insert("type".into(), Value::from("event"));
                object.insert("event".into(), Value::from(event.clone()));
                if !body.is_null() {
                    object.insert("body".into(), body.clone());
                }
                Value::Object(object)
            }
        };
        serde_json::to_vec(&value).map_err(|error| EnvelopeError::InvalidJson(error.to_string()))
    }

    /// The sequence number of the message.
    #[must_use]
    pub fn seq(&self) -> i64 {
        match self {
            Self::Request { seq, .. } | Self::Response { seq, .. } | Self::Event { seq, .. } => {
                *seq
            }
        }
    }
}

/// Why a DAP body is not a valid envelope message.
#[derive(Debug, thiserror::Error)]
pub enum EnvelopeError {
    /// The body was not JSON or did not have an object shape.
    #[error("invalid DAP JSON: {0}")]
    InvalidJson(String),
    /// The `type` discriminator was not `request`/`response`/`event`.
    #[error("unknown DAP message type {0:?}")]
    UnknownType(String),
}

// ── initialize ───────────────────────────────────────────────────────────────────────────────

/// `initialize` request arguments: what this client supports.
///
/// The client advertises `supportsRunInTerminalRequest: true` (implemented through the terminal
/// daemon), `supportsStartDebuggingRequest: false` (typed refusal), `supportsANSIStyling: false`
/// (the webview console is plain text) and `supportsVariablePaging: true`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeRequestArguments {
    /// The client identifier (`codedon`).
    pub client_id: String,
    /// The human-readable client name.
    pub client_name: String,
    /// The adapter id (python, lldb-dap, …) — required by DAP and used by the adapter to
    /// select its own behaviour.
    #[serde(rename = "adapterID")]
    pub adapter_id: String,
    /// `1` (the UI is 1-based).
    pub lines_start_at1: bool,
    /// `1` (the UI is 1-based).
    pub columns_start_at1: bool,
    /// `"path"`: source paths are passed as paths, not URIs.
    pub path_format: String,
    /// Whether this client implements the `runInTerminal` reverse request.
    pub supports_run_in_terminal_request: bool,
    /// Whether this client implements the `startDebugging` reverse request.
    pub supports_start_debugging_request: bool,
    /// Whether this client accepts ANSI escape sequences in output.
    pub supports_ansi_styling: bool,
    /// Whether this client supports the `start`/`count` paging arguments on `variables`.
    pub supports_variable_paging: bool,
    /// Whether this client supports `variables` `filter`/`exclude` arguments (1.70+).
    pub supports_variable_type: bool,
}

impl InitializeRequestArguments {
    /// This product's capability block. The engine fills `adapterID` from the registry row before
    /// the request is sent (`adapterID` is required by the DAP specification).
    #[must_use]
    pub fn codedon() -> Self {
        Self {
            client_id: "codedon".to_string(),
            client_name: "codedon".to_string(),
            adapter_id: String::new(),
            lines_start_at1: true,
            columns_start_at1: true,
            path_format: "path".to_string(),
            supports_run_in_terminal_request: true,
            supports_start_debugging_request: false,
            supports_ansi_styling: false,
            supports_variable_paging: true,
            supports_variable_type: true,
        }
    }

    /// Set the `adapterID` the adapter expects (the registry id).
    #[must_use]
    pub fn with_adapter(mut self, adapter: impl Into<String>) -> Self {
        self.adapter_id = adapter.into();
        self
    }
}

/// The adapter capability block. Unknown capabilities are ignored and the ones we drive are typed;
/// a missing capability is `false`/`None`, never a guess.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
    /// The adapter accepts `configurationDone`.
    #[serde(default)]
    pub supports_configuration_done_request: bool,
    /// The adapter accepts `terminate`.
    #[serde(default)]
    pub supports_terminate_request: bool,
    /// The adapter accepts `restart`.
    #[serde(default)]
    pub supports_restart_request: bool,
    /// `variables` supports `start`/`count`.
    #[serde(default)]
    pub supports_variable_paging: bool,
    /// `variables` returns a `type`.
    #[serde(default)]
    pub supports_variable_type: bool,
    /// `setVariable` is supported (modelled but not sent by B4).
    #[serde(default)]
    pub supports_set_variable: bool,
    /// Breakpoints may carry a `condition`.
    #[serde(default)]
    pub supports_conditional_breakpoints: bool,
    /// Breakpoints may carry a `hitCondition`.
    #[serde(default)]
    pub supports_hit_conditional_breakpoints: bool,
    /// Breakpoints may carry a `logMessage`.
    #[serde(default)]
    pub supports_log_points: bool,
    /// Function breakpoints are supported (reported, not used by B4's UI).
    #[serde(default)]
    pub supports_function_breakpoints: bool,
    /// `setExceptionBreakpoints` supports `filterOptions`.
    #[serde(default)]
    pub supports_exception_filter_options: bool,
    /// `evaluate` with `context: "hover"` is supported.
    #[serde(default)]
    pub supports_evaluate_for_hovers: bool,
    /// `stackTrace` supports paging.
    #[serde(default)]
    pub supports_delayed_stack_trace_loading: bool,
    /// Stepping granularity is supported.
    #[serde(default)]
    pub supports_stepping_granularity: bool,
    /// The adapter can emit ANSI escapes (the client still strips defensively).
    #[serde(default)]
    pub supports_ansi_styling: bool,
    /// The adapter accepts `cancel`.
    #[serde(default)]
    pub supports_cancel_request: bool,
    /// The adapter supports `startDebugging` (we refuse it regardless).
    #[serde(default)]
    pub supports_start_debugging_request: bool,
    /// The adapter supports `inlineValues` at a stop (the inline values pane's capability).
    #[serde(default)]
    pub supports_inline_values: bool,
    /// The advertised exception breakpoint filters.
    #[serde(default)]
    pub exception_breakpoint_filters: Vec<ExceptionBreakpointFilter>,
}

/// One advertised exception breakpoint filter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExceptionBreakpointFilter {
    /// The filter id sent in `setExceptionBreakpoints`.
    pub filter: String,
    /// The label shown by the UI.
    pub label: String,
    /// Whether it is on by default.
    #[serde(default)]
    pub default: bool,
    /// The adapter's description of the filter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Whether the filter takes a condition (1.60+).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_condition: Option<bool>,
}

/// `launch`/`attach` request arguments: the engine validates the subset it maps and passes every
/// other key through to the adapter (that is how adapter-specific options keep working).
pub type LaunchArguments = Value;

// ── breakpoints ──────────────────────────────────────────────────────────────────────────────

/// A DAP source. `path` is the only field B4 reads; `sourceReference` is used for the bounded
/// `source` request.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    /// The display name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The absolute path (the engine maps it back to a workspace-relative path).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// A reference for a source the adapter owns (disassembly, generated code).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_reference: Option<i64>,
    /// The adapter's hint (`normal`, `decompile`, …).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub presentation_hint: Option<String>,
}

/// One requested breakpoint.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceBreakpoint {
    /// The 1-based line.
    pub line: i64,
    /// The 1-based column.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<i64>,
    /// The condition expression.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condition: Option<String>,
    /// The hit-count condition.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hit_condition: Option<String>,
    /// The log message (a log point).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log_message: Option<String>,
}

/// `setBreakpoints` arguments: the **whole** current set for one source (DAP replaces it).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetBreakpointsArguments {
    /// The source.
    pub source: Source,
    /// The breakpoints for this source.
    pub breakpoints: Vec<SourceBreakpoint>,
    /// Always `false`: B4 does not send source text.
    pub source_modified: bool,
}

/// The adapter's answer for one source breakpoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Breakpoint {
    /// The adapter-side id (used by `breakpoint` events).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<i64>,
    /// Whether the adapter accepted it.
    pub verified: bool,
    /// The adapter's message (why unverified / relocated).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// The source the adapter resolved (may differ after relocation).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Source>,
    /// The verified line (may differ from the requested one).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<i64>,
    /// The verified column.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<i64>,
    /// The end line of a multi-line breakpoint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_line: Option<i64>,
    /// The end column.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_column: Option<i64>,
    /// The adapter's reason for a `breakpoint` event (`changed`/`new`/`removed`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// `setBreakpoints` response body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetBreakpointsResponse {
    /// One entry per requested breakpoint, in request order.
    pub breakpoints: Vec<Breakpoint>,
}

/// `setFunctionBreakpoints` arguments: the whole set (DAP replaces it).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetFunctionBreakpointsArguments {
    /// The function breakpoints.
    pub breakpoints: Vec<FunctionBreakpoint>,
}

/// One requested function breakpoint (DAP 1.71 `FunctionBreakpoint`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FunctionBreakpoint {
    /// The function name (or adapter expression).
    pub name: String,
    /// The condition expression.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condition: Option<String>,
    /// The hit-count condition.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hit_condition: Option<String>,
}

/// `setFunctionBreakpoints` response body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetFunctionBreakpointsResponse {
    /// One entry per requested breakpoint, in request order.
    pub breakpoints: Vec<Breakpoint>,
}

/// A requested exception filter option (1.60+).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExceptionFilterOptions {
    /// The filter id.
    pub filter_id: String,
    /// The filter's condition expression.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condition: Option<String>,
}

/// `setExceptionBreakpoints` arguments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetExceptionBreakpointsArguments {
    /// The enabled filters.
    pub filters: Vec<String>,
    /// The filter options, when the adapter advertises them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter_options: Option<Vec<ExceptionFilterOptions>>,
}

/// `configurationDone` arguments (empty).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigurationDoneArguments {}

// ── threads / stack / scopes / variables ─────────────────────────────────────────────────────

/// One thread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Thread {
    /// The thread id used by `stackTrace`/`continue`/`next`.
    pub id: i64,
    /// The thread name.
    pub name: String,
}

/// `threads` response body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadsResponse {
    /// The threads.
    pub threads: Vec<Thread>,
}

/// `stackTrace` arguments (paged: `startFrame`/`levels`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StackTraceArguments {
    /// The thread.
    pub thread_id: i64,
    /// The first frame index.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_frame: Option<i64>,
    /// The maximum number of frames.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub levels: Option<i64>,
    /// The granularity (`statement`/`line`/`instruction`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub granularity: Option<String>,
}

/// One stack frame.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StackFrame {
    /// The frame id used by `scopes`/`evaluate`.
    pub id: i64,
    /// The frame name.
    pub name: String,
    /// The source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Source>,
    /// The 1-based line.
    pub line: i64,
    /// The 1-based column.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<i64>,
    /// The end line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_line: Option<i64>,
    /// The end column.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_column: Option<i64>,
    /// The adapter's frame display hint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub presentation_hint: Option<String>,
}

/// `stackTrace` response body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StackTraceResponse {
    /// The frames for this page.
    pub stack_frames: Vec<StackFrame>,
    /// The adapter's total frame count, when it knows one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_frames: Option<i64>,
}

/// `scopes` arguments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScopesArguments {
    /// The frame whose scopes are requested.
    pub frame_id: i64,
}

/// One scope (a variable container).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Scope {
    /// The scope's display name (`Locals`, `Registers`, …).
    pub name: String,
    /// The container reference passed to `variables`.
    pub variables_reference: i64,
    /// The adapter's named-variable count hint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub named_variables: Option<i64>,
    /// The adapter's indexed-variable count hint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub indexed_variables: Option<i64>,
    /// True when reading the scope is expensive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expensive: Option<bool>,
}

/// `scopes` response body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScopesResponse {
    /// The scopes.
    pub scopes: Vec<Scope>,
}

/// `variables` arguments (paged: `start`/`count`; DAP 1.71 clarifies `start` beyond the end is an
/// empty array and fewer than `count` means no more).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VariablesArguments {
    /// The container reference from a scope or a variable.
    pub variables_reference: i64,
    /// The filter (`named`/`indexed`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<String>,
    /// The first child index.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<i64>,
    /// The maximum number of children.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<i64>,
}

/// One variable value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Variable {
    /// The variable name.
    pub name: String,
    /// The rendered value (an adapter-formatted string).
    pub value: String,
    /// The value's type, when the adapter reports one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r#type: Option<String>,
    /// The reference for expanding the value; 0 means a leaf.
    #[serde(default)]
    pub variables_reference: i64,
    /// The named-child count hint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub named_variables: Option<i64>,
    /// The indexed-child count hint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub indexed_variables: Option<i64>,
    /// The expression to reproduce this value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evaluate_name: Option<String>,
    /// The adapter's display hint. This is a **DAP object** (`{kind, attributes, visibility, lazy}`),
    /// not a string: CodeLLDB sends `{"attributes":["readOnly"]}` for a `for`-loop iterator, and a
    /// string-typed field made the whole `variables` response unparsable against the real adapter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub presentation_hint: Option<VariablePresentationHint>,
}

/// The DAP `VariablePresentationHint` object (all fields optional).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VariablePresentationHint {
    /// The kind (`property`, `method`, `class`, `data`, `event`, `inner`, `virtual`, …).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// The attributes (`static`, `constant`, `readOnly`, `rawString`, …).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attributes: Option<Vec<String>>,
    /// The visibility (`public`, `private`, `protected`, `internal`, …).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visibility: Option<String>,
    /// Whether the value can be fetched lazily.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lazy: Option<bool>,
}

/// `variables` response body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VariablesResponse {
    /// The variables in this page.
    pub variables: Vec<Variable>,
}

// ── evaluate / stepping / lifecycle ─────────────────────────────────────────────────────────

/// `evaluate` arguments. `context` is one of `watch`/`repl`/`hover`/`variables`/`clipboard`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EvaluateArguments {
    /// The expression to evaluate.
    pub expression: String,
    /// The frame to evaluate in (the selected frame when paused).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame_id: Option<i64>,
    /// The evaluation context.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
}

/// `evaluate` response body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EvaluateResponse {
    /// The rendered result.
    pub result: String,
    /// The result's type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r#type: Option<String>,
    /// The reference for expanding the result; 0 means a leaf.
    #[serde(default)]
    pub variables_reference: i64,
    /// The named-child count hint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub named_variables: Option<i64>,
    /// The indexed-child count hint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub indexed_variables: Option<i64>,
}

/// `setVariable` arguments. The wire shape exists so the follow-up does not re-cut the contract;
/// B4's variable UI is read-only and never sends it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetVariableArguments {
    /// The container reference.
    pub variables_reference: i64,
    /// The variable name.
    pub name: String,
    /// The new value expression.
    pub value: String,
}

/// `setVariable` response body: the adapter's projection of the new value.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetVariableResponse {
    /// The adapter's rendered value.
    pub value: String,
    /// The value's type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r#type: Option<String>,
    /// The expansion reference for the new value (0 is a leaf).
    #[serde(default)]
    pub variables_reference: i64,
    /// The named-child count hint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub named_variables: Option<i64>,
    /// The indexed-child count hint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub indexed_variables: Option<i64>,
}

// ── inline values (DAP 1.68+) ─────────────────────────────────────────────────────────────────

/// One zero-based line/character position, as DAP's `Position` object spells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InlineValuePosition {
    /// The zero-based line.
    pub line: i64,
    /// The zero-based character.
    pub character: i64,
}

/// A zero-based range for inline values (`InlineValueText`/`InlineValueEvaluatableExpression`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InlineValueRange {
    /// The range start.
    pub start: InlineValuePosition,
    /// The range end.
    pub end: InlineValuePosition,
}

/// One adapter inline value (the DAP `InlineValue` union).
///
/// `VariableLookup` and `EvaluatableExpression` are *expressions* the engine resolves through the
/// adapter's `evaluate`; `Text` is already the adapter's rendered string.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum InlineValue {
    /// The adapter already rendered the value.
    #[serde(rename = "text")]
    Text {
        /// The rendered text.
        text: String,
        /// The range the value belongs to (zero-based, per DAP).
        range: InlineValueRange,
    },
    /// The adapter asked the client to look up a variable in the frame.
    #[serde(rename = "variableLookup")]
    VariableLookup {
        /// The variable name to look up.
        #[serde(rename = "variableName")]
        variable_name: String,
        /// Whether the lookup is case-sensitive.
        #[serde(
            rename = "caseSensitiveLookup",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        case_sensitive_lookup: Option<bool>,
        /// The frame to evaluate in; the request's frame is the fallback.
        #[serde(rename = "frameId", default, skip_serializing_if = "Option::is_none")]
        frame_id: Option<i64>,
    },
    /// The adapter gave an evaluatable expression.
    #[serde(rename = "evaluatableExpression")]
    EvaluatableExpression {
        /// The expression to evaluate.
        expression: String,
        /// The range, when the adapter named one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        range: Option<InlineValueRange>,
    },
}

/// `inlineValues` arguments: the frame (and optionally a line window).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InlineValuesArguments {
    /// The frame whose inline values are requested (a paused frame).
    pub frame_id: i64,
    /// The first line of the window (zero-based), when the client restricts it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<i64>,
    /// The end of the window (exclusive, zero-based).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<i64>,
}

/// `inlineValues` response body.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InlineValuesResponse {
    /// The adapter's values, in its order.
    pub inline_values: Vec<InlineValue>,
}

// ── continue / stepping ─────────────────────────────────────────────────────────────────────

/// `continue` arguments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContinueArguments {
    /// The thread to continue.
    pub thread_id: i64,
    /// Whether only that thread should continue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub single_thread: Option<bool>,
}

/// `continue` response body.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContinueResponse {
    /// Whether every thread continued (default true when absent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub all_threads_continued: Option<bool>,
}

/// `next` arguments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NextArguments {
    /// The thread to step.
    pub thread_id: i64,
    /// The granularity (`statement`/`line`/`instruction`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub granularity: Option<String>,
    /// Whether only that thread should step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub single_thread: Option<bool>,
}

/// `stepIn` arguments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StepInArguments {
    /// The thread to step into.
    pub thread_id: i64,
    /// The target frame id of a `stepIn` reverse shape (rare; passed through).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_id: Option<i64>,
    /// The granularity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub granularity: Option<String>,
}

/// `stepOut` arguments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StepOutArguments {
    /// The thread to step out of.
    pub thread_id: i64,
    /// The granularity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub granularity: Option<String>,
}

/// `pause` arguments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PauseArguments {
    /// The thread to pause.
    pub thread_id: i64,
}

/// `disconnect` arguments.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DisconnectArguments {
    /// Restart after disconnect.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restart: Option<bool>,
    /// Terminate the debuggee (`None` lets the adapter decide).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminate_debuggee: Option<bool>,
    /// Suspend the debuggee.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suspend_debuggee: Option<bool>,
}

/// `terminate` arguments (empty).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminateArguments {}

/// `restart` arguments (empty; adapter-specific restart arguments pass through as a value).
pub type RestartArguments = Value;

/// `source` arguments for a bounded `sourceReference` fetch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceArguments {
    /// The source reference from a frame/stack.
    pub source_reference: i64,
    /// The source identity, when the frame carried one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Source>,
}

/// `source` response body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceResponse {
    /// The source text (bounded by the engine, never written to disk).
    pub content: String,
    /// The MIME type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime_type: Option<String>,
}

/// `loadedSources` response body (optional view; B4 does not render a source list).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadedSourcesResponse {
    /// The loaded sources.
    pub sources: Vec<Source>,
}

// ── events ──────────────────────────────────────────────────────────────────────────────────

/// `initialized` event body (empty).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InitializedEvent {}

/// `stopped` event body. Every field is recorded; the UI renders `reason` with a friendly word and
/// the adapter's `description` alongside it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoppedEvent {
    /// `step`/`breakpoint`/`exception`/`pause`/`entry`/`goto`/`function breakpoint`/`data breakpoint`/…
    pub reason: String,
    /// The adapter's description of the stop.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The stopped thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<i64>,
    /// Whether all threads stopped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub all_threads_stopped: Option<bool>,
    /// The adapter's stop text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Whether the UI should keep focus where it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preserve_focus_hint: Option<bool>,
    /// The breakpoint ids that hit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hit_breakpoint_ids: Option<Vec<i64>>,
}

/// `continued` event body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContinuedEvent {
    /// The thread that continued.
    pub thread_id: i64,
    /// Whether all threads continued.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub all_threads_continued: Option<bool>,
}

/// `exited` event body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExitedEvent {
    /// The debuggee exit code.
    pub exit_code: i64,
}

/// `terminated` event body.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminatedEvent {
    /// Restart data, when the adapter asks for a restart (passed through, not used).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restart: Option<Value>,
}

/// `output` event body. Categories: `console`, `important`, `stdout`, `stderr`, `telemetry`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutputEvent {
    /// The category (`None` means `console` per the specification).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    /// The output text (may contain a partial line and ANSI escapes).
    pub output: String,
    /// The output group (`start`/`startCollapsed`/`end`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// A variables reference for structured output (passed through).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variables_reference: Option<i64>,
    /// The source location of the output.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Source>,
    /// The 1-based line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<i64>,
    /// The 1-based column.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<i64>,
}

/// `breakpoint` event body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BreakpointEvent {
    /// `changed`/`new`/`removed`.
    pub reason: String,
    /// The breakpoint.
    pub breakpoint: Breakpoint,
}

/// `thread` event body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadEvent {
    /// `started`/`exited`.
    pub reason: String,
    /// The thread.
    pub thread_id: i64,
}

/// `process` event body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessEvent {
    /// The process name.
    pub name: String,
    /// The OS process id, when the adapter knows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_process_id: Option<i64>,
    /// Whether the process is local.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_local_process: Option<bool>,
    /// `launch`/`attach`/`attachForSuspendedLaunch`/`runInTerminal`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_method: Option<String>,
}

/// `capabilities` event body.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilitiesEvent {
    /// The changed capabilities (merged over the initialize response's block).
    pub capabilities: Capabilities,
}

/// One module (from `module` events; B4 records it, the UI does not render a module list).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Module {
    /// The adapter-side id (number or string, preserved as JSON).
    pub id: Value,
    /// The module name.
    pub name: String,
    /// The module path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Whether it is optimized.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_optimized: Option<bool>,
    /// Whether it is user code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_user_code: Option<bool>,
    /// The module version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// The symbol status.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbol_status: Option<String>,
}

/// `module` event body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModuleEvent {
    /// `new`/`changed`/`removed`.
    pub reason: String,
    /// The module.
    pub module: Module,
}

/// `invalidated` event body (1.56+): what became stale after a run.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InvalidatedEvent {
    /// The invalidated areas.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub areas: Option<Vec<String>>,
    /// The affected thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<i64>,
    /// The affected frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack_frame_id: Option<i64>,
}

// ── reverse requests ────────────────────────────────────────────────────────────────────────

/// `runInTerminal` reverse-request arguments.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunInTerminalRequestArguments {
    /// `integrated`/`external`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// The terminal title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The working directory (must be inside the trusted workspace).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// The argv. **Verbatim**: never joined into a shell string.
    #[serde(default)]
    pub args: Vec<String>,
    /// Environment overrides; a `null` value means remove.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<Map<String, Value>>,
    /// When true the client must interpret args through a shell — B4 refuses this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args_can_be_interpreted_by_shell: Option<bool>,
}

/// `runInTerminal` response body.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunInTerminalResponse {
    /// The process id of the terminal's child.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process_id: Option<i64>,
    /// The shell process id, when the terminal has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shell_process_id: Option<i64>,
}

/// `startDebugging` reverse-request arguments. B4 refuses the request with a typed answer; the type
/// exists so the refusal can name what was asked.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartDebuggingRequestArguments {
    /// The launch/attach configuration to start.
    #[serde(default)]
    pub configuration: Value,
    /// `launch`/`attach`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_responses_and_events_round_trip_byte_shapes() {
        // The envelope is built through `serde_json::Map`, so key order is the map's (sorted)
        // order rather than a struct's declaration order; the contract is the *set* of fields and
        // their values, which is what these assertions pin.
        let request = Message::Request {
            seq: 1,
            command: "initialize".into(),
            arguments: serde_json::json!({ "clientID": "codedon" }),
        };
        let body = request.to_body().expect("body");
        let value: Value = serde_json::from_slice(&body).expect("json");
        assert_eq!(value["type"], "request");
        assert_eq!(value["seq"], 1);
        assert_eq!(value["command"], "initialize");
        assert_eq!(value["arguments"]["clientID"], "codedon");
        assert!(value.get("request_seq").is_none());
        assert_eq!(Message::parse(&body).expect("parse"), request);

        let response = Message::Response {
            seq: 2,
            request_seq: 1,
            success: false,
            message: Some("nope".into()),
            body: Value::Null,
        };
        let body = response.to_body().expect("body");
        let value: Value = serde_json::from_slice(&body).expect("json");
        assert_eq!(value["type"], "response");
        assert_eq!(value["request_seq"], 1);
        assert_eq!(value["success"], false);
        assert_eq!(value["message"], "nope");
        assert!(value.get("body").is_none(), "a null body is omitted");
        assert_eq!(Message::parse(&body).expect("parse"), response);

        let event = Message::Event {
            seq: 3,
            event: "stopped".into(),
            body: serde_json::json!({ "reason": "breakpoint", "threadId": 1 }),
        };
        let body = event.to_body().expect("body");
        let value: Value = serde_json::from_slice(&body).expect("json");
        assert_eq!(value["type"], "event");
        assert_eq!(value["event"], "stopped");
        assert_eq!(value["body"]["threadId"], 1);
        assert_eq!(Message::parse(&body).expect("parse"), event);
    }

    #[test]
    fn unknown_vendor_fields_are_ignored_not_fatal() {
        let message = Message::parse(
            br#"{"seq":4,"type":"event","event":"stopped","body":{"reason":"breakpoint","debugpySockets":{"x":1}},"vendorTop":true}"#,
        )
        .expect("parse");
        let Message::Event { event, body, .. } = message else {
            panic!("expected an event");
        };
        assert_eq!(event, "stopped");
        assert_eq!(body["reason"], "breakpoint");
    }

    #[test]
    fn a_bad_discriminator_or_missing_field_is_a_typed_envelope_error() {
        assert!(matches!(
            Message::parse(br#"{"seq":1,"type":"notification","method":"x"}"#),
            Err(EnvelopeError::UnknownType(_))
        ));
        assert!(matches!(
            Message::parse(br#"{"type":"event","event":"x"}"#),
            Err(EnvelopeError::InvalidJson(_))
        ));
        assert!(matches!(
            Message::parse(br#"{"seq":1,"type":"response","request_seq":1}"#),
            Err(EnvelopeError::InvalidJson(_))
        ));
    }

    #[test]
    fn a_variable_presentation_hint_is_the_dap_object_real_adapters_send() {
        // CodeLLDB 1.12.3 answers a Rust `for`-loop local with
        // `"presentationHint": { "attributes": ["readOnly"] }`; the field used to be a `String`, so
        // the whole `variables` response failed to parse and the engine reported the adapter as
        // refusing the request.
        let body = br#"{"variables":[
            {"name":"total","value":"0","type":"int","variablesReference":0},
            {"name":"iter","value":"{start:1, end:3}","type":"core::ops::range::Range<i32>",
             "variablesReference":1015,"presentationHint":{"attributes":["readOnly"]}},
            {"name":"lazy","value":"0","variablesReference":0,
             "presentationHint":{"kind":"property","visibility":"private","lazy":true}}
        ]}"#;
        let response: VariablesResponse = serde_json::from_slice(body).expect("parse");
        assert_eq!(response.variables.len(), 3);
        assert!(response.variables[0].presentation_hint.is_none());
        let hint = response.variables[1]
            .presentation_hint
            .as_ref()
            .expect("the object hint parses");
        assert_eq!(
            hint.attributes.as_deref(),
            Some(&["readOnly".to_string()][..])
        );
        let hint = response.variables[2]
            .presentation_hint
            .as_ref()
            .expect("hint");
        assert_eq!(hint.kind.as_deref(), Some("property"));
        assert_eq!(hint.visibility.as_deref(), Some("private"));
        assert_eq!(hint.lazy, Some(true));
    }

    #[test]
    fn the_advertised_capabilities_are_the_documented_b4_choices() {
        let arguments = InitializeRequestArguments::codedon();
        assert!(arguments.supports_run_in_terminal_request);
        assert!(
            !arguments.supports_start_debugging_request,
            "B4 refuses startDebugging (research §4.9)"
        );
        assert!(
            !arguments.supports_ansi_styling,
            "the webview console is plain text; ANSI is stripped defensively"
        );
        assert!(arguments.supports_variable_paging);
        assert_eq!(arguments.path_format, "path");
        assert!(
            arguments.adapter_id.is_empty(),
            "the engine fills the adapter id"
        );
    }

    #[test]
    fn every_used_message_is_named_once() {
        let mut seen = std::collections::BTreeSet::new();
        for name in USED_MESSAGES {
            assert!(seen.insert(*name), "{name} is listed twice");
        }
        assert!(seen.contains("RunInTerminalRequestArguments"));
        assert!(seen.contains("StoppedEvent"));
    }
}
