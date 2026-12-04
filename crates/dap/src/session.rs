//! The DAP session machine: handshake order, per-request deadlines, the stop-generation fence,
//! request correlation, reverse requests, breakpoints, output mapping and the trace ring.
//!
//! The engine owns the HTTP/wire side and calls the typed methods here; this module owns the protocol
//! state and is testable against the real `codedon-fake-dap` process over real pipes.
//!
//! # Handshake order (research phase B4 §4.4)
//!
//! ```text
//! Created --initialize--> Initializing --initialized event--> Configuring
//!    Configuring --launch/attach (sent, response may be late)--> ...
//!    Configuring --setBreakpoints*/setExceptionBreakpoints + configurationDone--> Configured
//!    Configured/Stopped <--stopped/continued--> Running
//!    ... --exited/terminated/disconnect--> Terminated | Disconnected | Failed
//! ```
//!
//! debugpy answers `launch` only **after** `configurationDone` (verified in the old product's recorded
//! transcript), so waiting for the launch response before configuring would deadlock. The
//! `initialized` **event**, not the `launch` response, opens configuration.
//!
//! # Stop-generation fence
//!
//! Every `stopped` bumps the generation; every `continued` bumps it too. A `variables` request carries
//! the generation the UI built it against, and a request from an older generation is refused with
//! [`DapError::StaleReference`] *before* it reaches the adapter — a refresh, not an error banner.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{mpsc, oneshot};

use codedon_model::RootRelativePath;

use crate::ansi::strip_ansi;
use crate::frame::{self, FrameError};
use crate::transport::{AdapterLaunch, ConnectedProcess, TransportError, spawn};
use crate::types::{
    self, Breakpoint, BreakpointEvent, Capabilities, ConfigurationDoneArguments, ContinueArguments,
    ContinueResponse, ContinuedEvent, DisconnectArguments, EvaluateArguments, EvaluateResponse,
    ExceptionFilterOptions, ExitedEvent, FunctionBreakpoint, InitializeRequestArguments,
    InvalidatedEvent, Message, ModuleEvent, NextArguments, OutputEvent, PauseArguments,
    ProcessEvent, ScopesArguments, ScopesResponse, SetBreakpointsArguments, SetBreakpointsResponse,
    SetExceptionBreakpointsArguments, SetFunctionBreakpointsArguments,
    SetFunctionBreakpointsResponse, SetVariableArguments, SetVariableResponse, SourceBreakpoint,
    SourceResponse, StackTraceArguments, StackTraceResponse, StepInArguments, StepOutArguments,
    StoppedEvent, TerminateArguments, ThreadEvent, ThreadsResponse, VariablesArguments,
    VariablesResponse,
};
use crate::types::{InlineValuesArguments, InlineValuesResponse};

/// The interactive request deadline (research §4.4/§4.2: 5 s).
pub const INTERACTIVE_TIMEOUT: Duration = Duration::from_secs(5);
/// The launch/attach/initialize/disconnect deadline (research §4.2: 30 s).
pub const LIFECYCLE_TIMEOUT: Duration = Duration::from_secs(30);
/// The trace ring's entry cap (research §6.4: 1,000 messages, bodies clipped).
pub const TRACE_ENTRIES: usize = 1_000;
/// A response body's trace clip (research §8.3: 2 KiB, variable values not persisted).
pub const TRACE_BODY_BYTES: usize = 2 * 1024;
/// The retained console lines per session (research §4.8: 4,000 lines).
pub const OUTPUT_LINES: usize = 4_000;
/// The retained console bytes per session (research §4.8: 512 KiB).
pub const OUTPUT_BYTES: usize = 512 * 1024;
/// Per-page variable cap (research §4.7: 100 per request).
pub const VARIABLES_PAGE: i64 = 100;
/// Hard per-page cap (research §4.7: 200).
pub const VARIABLES_PAGE_MAX: i64 = 200;
/// Stack frames per request (research §4.7: 20).
pub const STACK_FRAMES: i64 = 20;

/// Why a DAP operation failed. Each variant is a distinct client decision in the engine's error map.
#[derive(Debug, thiserror::Error)]
pub enum DapError {
    /// The adapter binary could not be started / found.
    #[error("the debug adapter could not be started: {0}")]
    AdapterFailed(String),
    /// The adapter never became ready (a TCP adapter without a listener).
    #[error("the debug adapter did not become ready")]
    AdapterNotReady,
    /// The adapter answered `success: false`.
    #[error("the adapter refused `{command}`: {message}")]
    RequestFailed {
        /// The command.
        command: String,
        /// The adapter's message.
        message: String,
        /// The adapter's error body, when it sent one.
        body: Value,
    },
    /// The request deadline elapsed.
    #[error("`{command}` did not answer within {elapsed_ms} ms")]
    Timeout {
        /// The command.
        command: String,
        /// How long it waited.
        elapsed_ms: u64,
    },
    /// The request was for a state that does not allow it.
    #[error("`{command}` is not valid in the {state} state")]
    InvalidState {
        /// The command.
        command: String,
        /// The session state.
        state: &'static str,
    },
    /// The adapter connection died.
    #[error("the debug adapter disconnected: {0}")]
    Disconnected(String),
    /// The framing layer failed (a broken adapter).
    #[error(transparent)]
    Framing(#[from] FrameError),
    /// A variables reference from a previous stop.
    #[error("the variable reference belongs to a previous stop; refresh the variables view")]
    StaleReference,
    /// The caller asked for an unsupported capability.
    #[error("the adapter does not support {0}")]
    CapabilityMissing(String),
    /// The adapter exited while the session was live (a crash).
    #[error("the debug adapter exited during the session (code {code:?}){tail}")]
    Crashed {
        /// The exit code.
        code: Option<i32>,
        /// The stderr tail, when there was one.
        tail: String,
    },
    /// The session was already closed.
    #[error("the debug session is already closed")]
    Closed,
}

impl DapError {
    /// The engine's wire error code.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::AdapterFailed(_) | Self::Crashed { .. } | Self::Framing(_) => {
                "dap_adapter_failed"
            }
            Self::AdapterNotReady => "dap_adapter_not_ready",
            Self::RequestFailed { .. } | Self::Disconnected(_) => "dap_request_failed",
            Self::Timeout { .. } => "dap_timeout",
            Self::InvalidState { .. } => "dap_request_failed",
            Self::StaleReference => "dap_request_failed",
            Self::CapabilityMissing(_) => "dap_request_failed",
            Self::Closed => "dap_session_not_found",
        }
    }

    /// A stable short reason used in error details.
    #[must_use]
    pub const fn reason(&self) -> &'static str {
        match self {
            Self::AdapterFailed(_) => "adapter_failed",
            Self::AdapterNotReady => "adapter_not_ready",
            Self::RequestFailed { .. } => "request_failed",
            Self::Timeout { .. } => "timeout",
            Self::InvalidState { .. } => "invalid_state",
            Self::Disconnected(_) => "disconnected",
            Self::Framing(_) => "framing",
            Self::StaleReference => "stale_reference",
            Self::CapabilityMissing(_) => "capability_missing",
            Self::Crashed { .. } => "adapter_crashed",
            Self::Closed => "closed",
        }
    }
}

/// The session state (the engine's `DapSessionView.state`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DapState {
    /// Connected to the adapter, `initialize` not sent yet.
    Created,
    /// `initialize` sent, waiting for the response/`initialized` event.
    Initializing,
    /// Configuration phase (breakpoints, exception breakpoints, `configurationDone`).
    Configuring,
    /// Configured but not currently paused.
    Configured,
    /// Running.
    Running,
    /// Paused at a stop.
    Stopped,
    /// The debuggee/adapter ended cleanly.
    Terminated,
    /// The client disconnected.
    Disconnected,
    /// The session failed (a crash or a protocol violation).
    Failed,
}

impl DapState {
    /// The wire string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Initializing => "initializing",
            Self::Configuring => "configuring",
            Self::Configured => "configured",
            Self::Running => "running",
            Self::Stopped => "stopped",
            Self::Terminated => "terminated",
            Self::Disconnected => "disconnected",
            Self::Failed => "failed",
        }
    }

    /// True while the adapter process is alive and usable.
    #[must_use]
    pub const fn is_live(self) -> bool {
        matches!(
            self,
            Self::Created | Self::Initializing | Self::Configuring | Self::Configured
        ) || matches!(self, Self::Running | Self::Stopped)
    }

    /// True when the session cannot answer any further request.
    #[must_use]
    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Terminated | Self::Disconnected | Self::Failed)
    }
}

/// The last failure recorded by the machine, for the session view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionFailure {
    /// A stable reason code.
    pub reason: String,
    /// The human message.
    pub message: String,
    /// The adapter's exit code, when it crashed.
    pub exit_code: Option<i32>,
}

/// The pure session machine. Every transition is tested; the async client calls it under a lock.
#[derive(Debug)]
pub struct SessionMachine {
    state: DapState,
    capabilities: Capabilities,
    stop_generation: u64,
    exit_code: Option<i64>,
    terminated_seen: bool,
    failure: Option<SessionFailure>,
    last_stop: Option<StoppedEvent>,
}

impl Default for SessionMachine {
    fn default() -> Self {
        Self::new()
    }
}

impl SessionMachine {
    /// A machine in [`DapState::Created`].
    #[must_use]
    pub fn new() -> Self {
        Self {
            state: DapState::Created,
            capabilities: Capabilities::default(),
            stop_generation: 0,
            exit_code: None,
            terminated_seen: false,
            failure: None,
            last_stop: None,
        }
    }

    /// The current state.
    #[must_use]
    pub fn state(&self) -> DapState {
        self.state
    }

    /// The adapter's advertised capabilities.
    #[must_use]
    pub fn capabilities(&self) -> &Capabilities {
        &self.capabilities
    }

    /// The stop generation (bumped by every stop and continue).
    #[must_use]
    pub fn stop_generation(&self) -> u64 {
        self.stop_generation
    }

    /// The debuggee exit code, once reported.
    #[must_use]
    pub fn exit_code(&self) -> Option<i64> {
        self.exit_code
    }

    /// The terminal failure, once recorded.
    #[must_use]
    pub fn failure(&self) -> Option<&SessionFailure> {
        self.failure.as_ref()
    }

    /// The last stop body.
    #[must_use]
    pub fn last_stop(&self) -> Option<&StoppedEvent> {
        self.last_stop.as_ref()
    }

    /// `initialize` is being sent. Only valid from `Created`.
    pub fn begin_initialize(&mut self) -> Result<(), DapError> {
        self.transition(DapState::Initializing, "initialize")
    }

    /// The adapter's `initialized` event arrived: configuration may start.
    pub fn on_initialized(&mut self) -> Result<(), DapError> {
        if self.state != DapState::Initializing {
            return Err(DapError::InvalidState {
                command: "initialized".into(),
                state: self.state.as_str(),
            });
        }
        self.state = DapState::Configuring;
        Ok(())
    }

    /// The adapter's capability block from the `initialize` response (merged into the current one).
    pub fn merge_capabilities(&mut self, capabilities: Capabilities) {
        merge_capabilities(&mut self.capabilities, capabilities);
    }

    /// `launch`/`attach` is being sent: only valid once configuration opened.
    pub fn on_launch_sent(&mut self, command: &str) -> Result<(), DapError> {
        // Two legal orderings exist in the wild (research phase B4 §4.4): an adapter that sends
        // `initialized` right after the initialize response (our fake, lldb-dap) and an adapter that
        // waits for `launch`/`attach` before sending it (debugpy). The engine therefore sends the
        // launch request as soon as `initialize` has answered, and configuration still starts on the
        // `initialized` event. Both `Initializing` and `Configuring` accept the launch request;
        // `Created` (initialize not sent) does not.
        if !matches!(self.state, DapState::Initializing | DapState::Configuring) {
            return Err(DapError::InvalidState {
                command: command.into(),
                state: self.state.as_str(),
            });
        }
        Ok(())
    }

    /// `configurationDone` is being sent; from then on the session is configured/running.
    pub fn on_configuration_done(&mut self) -> Result<(), DapError> {
        if self.state != DapState::Configuring {
            return Err(DapError::InvalidState {
                command: "configurationDone".into(),
                state: self.state.as_str(),
            });
        }
        self.state = DapState::Configured;
        Ok(())
    }

    /// A `stopped` event: bumps the generation and records the reason.
    pub fn on_stopped(&mut self, event: StoppedEvent) {
        self.stop_generation = self.stop_generation.wrapping_add(1);
        self.state = DapState::Stopped;
        self.last_stop = Some(event);
    }

    /// A `continued` event: bumps the generation (every variable reference is now stale).
    pub fn on_continued(&mut self) {
        self.stop_generation = self.stop_generation.wrapping_add(1);
        if !self.state.is_terminal() {
            self.state = DapState::Running;
        }
    }

    /// Our own continue/step was accepted: the session runs.
    pub fn on_our_continue(&mut self) {
        self.stop_generation = self.stop_generation.wrapping_add(1);
        if !self.state.is_terminal() {
            self.state = DapState::Running;
        }
    }

    /// An `exited` event carries the debuggee's exit code; the session stays live until `terminated`.
    pub fn on_exited(&mut self, event: ExitedEvent) {
        self.exit_code = Some(event.exit_code);
    }

    /// A `terminated` event. Duplicates are ignored (old product's rule, kept).
    pub fn on_terminated(&mut self) -> bool {
        if self.terminated_seen {
            return false;
        }
        self.terminated_seen = true;
        if !matches!(self.state, DapState::Failed) {
            self.state = DapState::Terminated;
        }
        true
    }

    /// A disconnect was requested by us.
    pub fn on_disconnecting(&mut self) {
        if !self.state.is_terminal() {
            self.state = DapState::Disconnected;
        }
    }

    /// The adapter process exited. While the session was live this is a crash, never a paused state.
    pub fn on_adapter_exit(&mut self, code: Option<i32>, stderr_tail: &str) -> bool {
        if self.state.is_terminal() {
            return false;
        }
        let tail = bounded_tail(stderr_tail);
        self.state = DapState::Failed;
        self.failure = Some(SessionFailure {
            reason: "adapter_crashed".to_string(),
            message: match &tail {
                tail if tail.is_empty() => {
                    format!("the debug adapter exited unexpectedly (code {code:?})")
                }
                tail => format!("the debug adapter exited unexpectedly: {tail}"),
            },
            exit_code: code,
        });
        true
    }

    /// The command gates: whether the adapter may receive `command` right now.
    ///
    /// `stackTrace`/`scopes`/`variables`/`evaluate` require a pause; lifecycle commands are gated on
    /// the handshake state. Optional requests are checked against `capabilities` by the caller (so an
    /// unadvertised request is a UI affordance, not a failed round-trip).
    pub fn validate_outbound(&self, command: &str) -> Result<(), DapError> {
        let paused_only = matches!(
            command,
            "stackTrace" | "scopes" | "variables" | "evaluate" | "setVariable" | "inlineValues"
        );
        if paused_only && self.state != DapState::Stopped {
            return Err(DapError::InvalidState {
                command: command.to_string(),
                state: self.state.as_str(),
            });
        }
        let configured_only = matches!(
            command,
            "threads"
                | "stackTrace"
                | "scopes"
                | "variables"
                | "evaluate"
                | "continue"
                | "next"
                | "stepIn"
                | "stepOut"
                | "pause"
                | "disconnect"
                | "terminate"
                | "restart"
                | "source"
                | "loadedSources"
                | "setVariable"
                | "inlineValues"
        );
        if configured_only
            && matches!(
                self.state,
                DapState::Created | DapState::Initializing | DapState::Configuring
            )
        {
            return Err(DapError::InvalidState {
                command: command.to_string(),
                state: self.state.as_str(),
            });
        }
        if self.state.is_terminal() && command != "disconnect" {
            return Err(DapError::Closed);
        }
        Ok(())
    }

    fn transition(&mut self, next: DapState, command: &str) -> Result<(), DapError> {
        if self.state != DapState::Created {
            return Err(DapError::InvalidState {
                command: command.to_string(),
                state: self.state.as_str(),
            });
        }
        self.state = next;
        Ok(())
    }
}

fn merge_capabilities(target: &mut Capabilities, source: Capabilities) {
    // A capability event replaces only the fields it carries; `serde` has no "was present" bit for
    // bools, so the merge is "true OR existing" for the flags we drive and replacement for the
    // filter list when the event carries one.
    target.supports_configuration_done_request |= source.supports_configuration_done_request;
    target.supports_terminate_request |= source.supports_terminate_request;
    target.supports_restart_request |= source.supports_restart_request;
    target.supports_variable_paging |= source.supports_variable_paging;
    target.supports_variable_type |= source.supports_variable_type;
    target.supports_set_variable |= source.supports_set_variable;
    target.supports_conditional_breakpoints |= source.supports_conditional_breakpoints;
    target.supports_hit_conditional_breakpoints |= source.supports_hit_conditional_breakpoints;
    target.supports_log_points |= source.supports_log_points;
    target.supports_function_breakpoints |= source.supports_function_breakpoints;
    target.supports_exception_filter_options |= source.supports_exception_filter_options;
    target.supports_evaluate_for_hovers |= source.supports_evaluate_for_hovers;
    target.supports_delayed_stack_trace_loading |= source.supports_delayed_stack_trace_loading;
    target.supports_stepping_granularity |= source.supports_stepping_granularity;
    target.supports_ansi_styling |= source.supports_ansi_styling;
    target.supports_cancel_request |= source.supports_cancel_request;
    target.supports_start_debugging_request |= source.supports_start_debugging_request;
    target.supports_inline_values |= source.supports_inline_values;
    if !source.exception_breakpoint_filters.is_empty() {
        target.exception_breakpoint_filters = source.exception_breakpoint_filters;
    }
}

/// An output category per DAP's `output` event. `telemetry` never reaches the user console (fixes the
/// old product's D7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputCategory {
    /// Adapter console output.
    Console,
    /// Debuggee stdout.
    Stdout,
    /// Debuggee stderr.
    Stderr,
    /// A notice the panel shows inline and the log records.
    Important,
    /// Adapter telemetry: engine log only.
    Telemetry,
}

impl OutputCategory {
    /// Parse the wire category (`None` is `console` per the specification).
    #[must_use]
    pub fn parse(raw: Option<&str>) -> Self {
        match raw {
            Some("stdout") => Self::Stdout,
            Some("stderr") => Self::Stderr,
            Some("important") => Self::Important,
            Some("telemetry") => Self::Telemetry,
            _ => Self::Console,
        }
    }

    /// The wire string used by `dap.output`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Console => "console",
            Self::Stdout => "stdout",
            Self::Stderr => "stderr",
            Self::Important => "important",
            Self::Telemetry => "telemetry",
        }
    }

    /// Whether the category belongs in the user console.
    #[must_use]
    pub const fn is_user_visible(self) -> bool {
        !matches!(self, Self::Telemetry)
    }
}

/// A console line retained by the bounded buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputLine {
    /// The category.
    pub category: OutputCategory,
    /// The text (ANSI stripped, no trailing newline).
    pub text: String,
    /// The source line, when the adapter reported one.
    pub line: Option<i64>,
    /// The source column.
    pub column: Option<i64>,
}

/// A bounded output buffer (4,000 lines / 512 KiB): the session remembers the tail, never an
/// unbounded debuggee flood.
#[derive(Debug, Default)]
pub struct OutputBuffer {
    lines: VecDeque<OutputLine>,
    bytes: usize,
    dropped: u64,
}

impl OutputBuffer {
    /// Push one `output` event. Returns the complete lines it produced (the caller publishes them).
    pub fn push(&mut self, event: &OutputEvent) -> Vec<OutputLine> {
        let category = OutputCategory::parse(event.category.as_deref());
        if !category.is_user_visible() {
            return Vec::new();
        }
        let text = strip_ansi(&event.output);
        let parts: Vec<&str> = text.split('\n').collect();
        let line_count = parts.len();
        let produced: Vec<OutputLine> = parts
            .into_iter()
            .enumerate()
            .filter(|(index, line)| !(line.is_empty() && *index + 1 == line_count))
            .map(|(_, line)| OutputLine {
                category,
                text: line.trim_end_matches('\r').to_string(),
                line: event.line,
                column: event.column,
            })
            .collect();
        for line in &produced {
            self.bytes += line.text.len();
            self.lines.push_back(line.clone());
        }
        while self.lines.len() > OUTPUT_LINES || self.bytes > OUTPUT_BYTES {
            if let Some(removed) = self.lines.pop_front() {
                self.bytes = self.bytes.saturating_sub(removed.text.len());
                self.dropped += 1;
            } else {
                break;
            }
        }
        produced
    }

    /// The retained lines.
    #[must_use]
    pub fn retained(&self) -> &VecDeque<OutputLine> {
        &self.lines
    }

    /// How many lines were dropped by the cap.
    #[must_use]
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    /// The retained byte count.
    #[must_use]
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// Clear the buffer (the UI's clear action).
    pub fn clear(&mut self) {
        self.lines.clear();
        self.bytes = 0;
    }
}

/// One entry in the protocol trace ring. Commands/seqs/durations/sizes are recorded; a response body
/// is clipped and variable **values** are never persisted (research §8.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraceEntry {
    /// The direction: `out` (request) / `in` (response/event) / `reverse`.
    pub direction: &'static str,
    /// The command or event name.
    pub name: String,
    /// The DAP `seq`.
    pub seq: i64,
    /// The correlated request `seq`, for a response.
    pub request_seq: Option<i64>,
    /// Whether a response succeeded.
    pub success: Option<bool>,
    /// How long the request took, when measurable.
    pub duration_ms: Option<u64>,
    /// The body size in bytes.
    pub body_bytes: usize,
    /// The clipped body (2 KiB; values redacted for variables).
    pub body: String,
}

/// The bounded trace ring.
#[derive(Debug, Default)]
pub struct TraceRing {
    entries: VecDeque<TraceEntry>,
}

impl TraceRing {
    /// Append one entry, dropping the oldest beyond [`TRACE_ENTRIES`].
    pub fn push(&mut self, entry: TraceEntry) {
        self.entries.push_back(entry);
        while self.entries.len() > TRACE_ENTRIES {
            self.entries.pop_front();
        }
    }

    /// The retained entries, oldest first.
    #[must_use]
    pub fn entries(&self) -> &VecDeque<TraceEntry> {
        &self.entries
    }
}

/// Redact env-shaped argv entries (`NAME=value` → `NAME=<redacted>`) and URL userinfo.
#[must_use]
pub fn redact_argv(argv: &[String]) -> Vec<String> {
    argv.iter().map(|arg| redact_argument(arg)).collect()
}

/// Redact one argument.
#[must_use]
pub fn redact_argument(argument: &str) -> String {
    if let Some((name, _)) = argument.split_once('=')
        && is_env_name(name)
    {
        return format!("{name}=<redacted>");
    }
    if let Some((scheme, rest)) = argument.split_once("://")
        && let Some((userinfo, host)) = rest.split_once('@')
        && userinfo.contains(':')
    {
        return format!("{scheme}://<redacted>@{host}");
    }
    argument.to_string()
}

fn is_env_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    match bytes.next() {
        Some(first) if first.is_ascii_alphabetic() || first == b'_' => {}
        _ => return false,
    }
    bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

/// The console transcript's REPL entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvaluateResult {
    /// The expression the user typed.
    pub expression: String,
    /// Whether the adapter accepted it.
    pub success: bool,
    /// The rendered result (or the adapter's error message).
    pub text: String,
    /// The result type.
    pub r#type: Option<String>,
    /// The container reference for expanding the result.
    pub variables_reference: i64,
}

/// One breakpoint as the engine models it (per workspace-relative source).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BreakpointEntry {
    /// The 1-based line the user asked for.
    pub line: i64,
    /// The 1-based column.
    pub column: Option<i64>,
    /// The condition.
    pub condition: Option<String>,
    /// The hit-count condition.
    pub hit_condition: Option<String>,
    /// The log message (a log point).
    pub log_message: Option<String>,
    /// Whether the point is enabled in the UI.
    pub enabled: bool,
    /// Whether the adapter verified it.
    pub verified: bool,
    /// The line the adapter verified (after relocation).
    pub verified_line: Option<i64>,
    /// The adapter's id.
    pub adapter_id: Option<i64>,
    /// The adapter's message.
    pub message: Option<String>,
}

impl BreakpointEntry {
    /// A plain enabled breakpoint on one line.
    #[must_use]
    pub fn at(line: i64) -> Self {
        Self {
            line,
            column: None,
            condition: None,
            hit_condition: None,
            log_message: None,
            enabled: true,
            verified: false,
            verified_line: None,
            adapter_id: None,
            message: None,
        }
    }

    /// The DAP wire shape for this entry.
    #[must_use]
    pub fn wire(&self) -> SourceBreakpoint {
        SourceBreakpoint {
            line: self.line,
            column: self.column,
            condition: self.condition.clone(),
            hit_condition: self.hit_condition.clone(),
            log_message: self.log_message.clone(),
        }
    }
}

/// The per-session breakpoint store: keyed by workspace-relative source, with the digest that was
/// current when the points were set (so the UI can mark a point stale when the file changes).
#[derive(Debug, Default)]
pub struct BreakpointStore {
    files: BTreeMap<String, Vec<BreakpointEntry>>,
    digests: BTreeMap<String, String>,
}

impl BreakpointStore {
    /// Create an empty store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Replace one file's breakpoint set (and record the digest).
    pub fn set_file(
        &mut self,
        path: &str,
        entries: Vec<BreakpointEntry>,
        source_sha256: Option<String>,
    ) {
        self.files.insert(path.to_string(), entries);
        match source_sha256 {
            Some(digest) => {
                self.digests.insert(path.to_string(), digest);
            }
            None => {
                self.digests.remove(path);
            }
        }
    }

    /// One file's breakpoints.
    #[must_use]
    pub fn file(&self, path: &str) -> &[BreakpointEntry] {
        self.files.get(path).map(Vec::as_slice).unwrap_or(&[])
    }

    /// Every file with at least one breakpoint.
    #[must_use]
    pub fn all(&self) -> &BTreeMap<String, Vec<BreakpointEntry>> {
        &self.files
    }

    /// True when the recorded digest differs from the file's current digest.
    #[must_use]
    pub fn is_stale(&self, path: &str, current_sha256: &str) -> bool {
        self.digests
            .get(path)
            .is_some_and(|digest| digest != current_sha256)
    }

    /// Apply the adapter's verification results for a file (same order as the request).
    pub fn apply_results(&mut self, path: &str, results: &[Breakpoint]) {
        let Some(entries) = self.files.get_mut(path) else {
            return;
        };
        for (entry, result) in entries.iter_mut().zip(results) {
            entry.verified = result.verified;
            entry.verified_line = result.line;
            entry.adapter_id = result.id;
            entry.message = result.message.clone();
        }
    }

    /// Apply one `breakpoint` event by adapter id. Returns true when a point changed.
    pub fn apply_event(&mut self, event: &BreakpointEvent) -> bool {
        let Some(id) = event.breakpoint.id else {
            return false;
        };
        let reason = event.reason.as_str();
        if reason == "removed" {
            for entries in self.files.values_mut() {
                let before = entries.len();
                entries.retain(|entry| entry.adapter_id != Some(id));
                if entries.len() != before {
                    return true;
                }
            }
            return false;
        }
        for entries in self.files.values_mut() {
            for entry in entries.iter_mut() {
                if entry.adapter_id == Some(id) {
                    entry.verified = event.breakpoint.verified;
                    if event.breakpoint.line.is_some() {
                        entry.verified_line = event.breakpoint.line;
                    }
                    entry.message = event.breakpoint.message.clone();
                    return true;
                }
            }
        }
        false
    }

    /// The files with at least one enabled point, as `(path, enabled entries)` — the order the
    /// session sets them in on configuration.
    #[must_use]
    pub fn configured_files(&self) -> Vec<(String, Vec<BreakpointEntry>)> {
        self.files
            .iter()
            .filter_map(|(path, entries)| {
                let enabled: Vec<BreakpointEntry> = entries
                    .iter()
                    .filter(|entry| entry.enabled)
                    .cloned()
                    .collect();
                (!enabled.is_empty()).then(|| (path.clone(), enabled))
            })
            .collect()
    }
}

/// The exception breakpoints the client last sent (kept so the engine can show/persist them).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExceptionBreakpointState {
    /// The enabled filter ids.
    pub filters: Vec<String>,
    /// The enabled filter conditions.
    pub filter_options: Vec<ExceptionFilterOptions>,
}

/// One function breakpoint as sent plus the adapter's answer for it (when one arrived).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionBreakpointEntry {
    /// The requested breakpoint.
    pub requested: FunctionBreakpoint,
    /// The adapter's answer (absent if the adapter returned fewer rows than requested).
    pub result: Option<Breakpoint>,
}

/// An event the engine turns into a `dap.*` SSE frame (or logs).
#[derive(Debug, Clone, PartialEq)]
pub enum DapEvent {
    /// The session state changed.
    StateChanged(DapState),
    /// The adapter's `initialized` event: configuration may start.
    Initialized,
    /// The adapter sent its capability block (initialize response or `capabilities` event).
    Capabilities(Capabilities),
    /// A `stopped` event (the generation was bumped).
    Stopped(StoppedEvent),
    /// A `continued` event.
    Continued(ContinuedEvent),
    /// Console output (telemetry excluded), already ANSI-stripped by [`OutputBuffer`] in the engine.
    Output(OutputEvent),
    /// A breakpoint event (verification/relocation/removal).
    Breakpoint(BreakpointEvent),
    /// The thread list changed.
    Thread(ThreadEvent),
    /// Process metadata.
    Process(ProcessEvent),
    /// A module was added/changed/removed.
    Module(ModuleEvent),
    /// State became invalid (a run started).
    Invalidated(InvalidatedEvent),
    /// The debuggee exited.
    Exited(ExitedEvent),
    /// The session terminated.
    Terminated {
        /// True when the engine forced the teardown.
        forced: bool,
    },
    /// The adapter sent a request the engine must answer (`runInTerminal` / `startDebugging`).
    ReverseRequest {
        /// The adapter's request `seq` (echoed as `request_seq` in the answer).
        request_seq: i64,
        /// The command name.
        command: String,
        /// The raw arguments.
        arguments: Value,
    },
    /// The `launch`/`attach` request resolved (debugpy answers it after `configurationDone`).
    LaunchResolved {
        /// `launch`/`attach`.
        command: String,
        /// Whether it succeeded.
        success: bool,
        /// The adapter's message when it failed.
        message: Option<String>,
    },
    /// The adapter process exited while the session was live (a crash).
    AdapterExited {
        /// The exit code.
        code: Option<i32>,
        /// The bounded stderr tail.
        stderr_tail: String,
    },
    /// An event this build does not model (kept inspectable, never silently dropped).
    UnknownEvent {
        /// The event name.
        event: String,
        /// The raw body.
        body: Value,
    },
}

type PendingMap = Mutex<HashMap<i64, (String, oneshot::Sender<Result<Value, DapError>>)>>;

struct Inner {
    adapter: String,
    process: Arc<codedon_lsp::transport::ServerProcess>,
    writer: tokio::sync::Mutex<Box<dyn AsyncWrite + Unpin + Send>>,
    next_seq: AtomicI64,
    pending: PendingMap,
    machine: Mutex<SessionMachine>,
    events: mpsc::UnboundedSender<DapEvent>,
    trace: Mutex<TraceRing>,
    stale_responses: AtomicU64,
    closed: AtomicI64,
    transport_kind: &'static str,
    listen_line: Option<String>,
    stdout_log: Arc<Mutex<String>>,
    breakpoints: Mutex<BreakpointStore>,
    exception_breakpoints: Mutex<ExceptionBreakpointState>,
    function_breakpoints: Mutex<Vec<FunctionBreakpointEntry>>,
    output: Mutex<OutputBuffer>,
}

impl std::fmt::Debug for Inner {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DapSession")
            .field("adapter", &self.adapter)
            .field("pid", &self.process.pid())
            .field("transport", &self.transport_kind)
            .finish_non_exhaustive()
    }
}

/// A live DAP session. Cheap to clone (it is an `Arc` inside).
#[derive(Debug, Clone)]
pub struct DapSession {
    inner: Arc<Inner>,
}

/// Connect to an adapter: spawn it (argv only), establish the transport, start the reader loop.
pub async fn connect(
    launch: AdapterLaunch,
) -> Result<(DapSession, mpsc::UnboundedReceiver<DapEvent>), DapError> {
    let connected = spawn(&launch).await.map_err(transport_error)?;
    let ConnectedProcess {
        adapter,
        process,
        reader,
        writer,
        kind,
        listen_line,
        stdout_log,
    } = connected;
    let (events, events_rx) = mpsc::unbounded_channel();
    let inner = Arc::new(Inner {
        adapter,
        process,
        writer: tokio::sync::Mutex::new(writer),
        next_seq: AtomicI64::new(1),
        pending: Mutex::new(HashMap::new()),
        machine: Mutex::new(SessionMachine::new()),
        events,
        trace: Mutex::new(TraceRing::default()),
        stale_responses: AtomicU64::new(0),
        closed: AtomicI64::new(0),
        transport_kind: kind.as_str(),
        listen_line,
        stdout_log,
        breakpoints: Mutex::new(BreakpointStore::new()),
        exception_breakpoints: Mutex::new(ExceptionBreakpointState::default()),
        function_breakpoints: Mutex::new(Vec::new()),
        output: Mutex::new(OutputBuffer::default()),
    });
    let session = DapSession {
        inner: Arc::clone(&inner),
    };
    let reader_session = DapSession {
        inner: Arc::clone(&inner),
    };
    tokio::spawn(async move {
        reader_session.read_loop(reader).await;
    });
    Ok((session, events_rx))
}

fn transport_error(error: TransportError) -> DapError {
    match error {
        TransportError::NotReady => DapError::AdapterNotReady,
        other => DapError::AdapterFailed(other.to_string()),
    }
}

impl DapSession {
    /// The adapter id.
    #[must_use]
    pub fn adapter(&self) -> &str {
        &self.inner.adapter
    }

    /// The adapter process id.
    #[must_use]
    pub fn pid(&self) -> u32 {
        self.inner.process.pid()
    }

    /// `stdio`/`tcp`.
    #[must_use]
    pub fn transport(&self) -> &'static str {
        self.inner.transport_kind
    }

    /// The readiness line, for a TCP adapter.
    #[must_use]
    pub fn listen_line(&self) -> Option<&str> {
        self.inner.listen_line.as_deref()
    }

    /// The adapter's bounded stdout log.
    #[must_use]
    pub fn stdout_log(&self) -> String {
        self.inner
            .stdout_log
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The current state.
    #[must_use]
    pub fn state(&self) -> DapState {
        self.inner
            .machine
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .state()
    }

    /// The adapter's capabilities.
    #[must_use]
    pub fn capabilities(&self) -> Capabilities {
        self.inner
            .machine
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .capabilities()
            .clone()
    }

    /// The stop generation.
    #[must_use]
    pub fn stop_generation(&self) -> u64 {
        self.inner
            .machine
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .stop_generation()
    }

    /// The debuggee exit code.
    #[must_use]
    pub fn exit_code(&self) -> Option<i64> {
        self.inner
            .machine
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .exit_code()
    }

    /// The terminal failure, when the adapter crashed.
    #[must_use]
    pub fn failure(&self) -> Option<SessionFailure> {
        self.inner
            .machine
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .failure()
            .cloned()
    }

    /// The last stop body.
    #[must_use]
    pub fn last_stop(&self) -> Option<StoppedEvent> {
        self.inner
            .machine
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .last_stop()
            .cloned()
    }

    /// The adapter's stderr tail.
    #[must_use]
    pub fn stderr_tail(&self) -> String {
        self.inner.process.stderr_tail()
    }

    /// How many responses arrived for a request we no longer track (a stale/misbehaving adapter).
    #[must_use]
    pub fn stale_responses(&self) -> u64 {
        self.inner.stale_responses.load(Ordering::Relaxed)
    }

    /// The protocol trace ring.
    #[must_use]
    pub fn trace(&self) -> Vec<TraceEntry> {
        self.inner
            .trace
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entries()
            .iter()
            .cloned()
            .collect()
    }

    /// The output buffer snapshot.
    #[must_use]
    pub fn output(&self) -> Vec<OutputLine> {
        self.inner
            .output
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retained()
            .iter()
            .cloned()
            .collect()
    }

    /// The breakpoint store snapshot.
    #[must_use]
    pub fn breakpoints(&self) -> BTreeMap<String, Vec<BreakpointEntry>> {
        self.inner
            .breakpoints
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .all()
            .clone()
    }

    /// Replace one file's breakpoint set and send it to the adapter (the whole set, as DAP replaces
    /// a source's breakpoints).
    pub async fn set_breakpoints(
        &self,
        path: &RootRelativePath,
        absolute_path: &Path,
        entries: Vec<BreakpointEntry>,
        source_sha256: Option<String>,
    ) -> Result<SetBreakpointsResponse, DapError> {
        {
            let mut store = self
                .inner
                .breakpoints
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            store.set_file(path.as_str(), entries.clone(), source_sha256);
        }
        let enabled: Vec<SourceBreakpoint> = entries
            .iter()
            .filter(|entry| entry.enabled)
            .map(BreakpointEntry::wire)
            .collect();
        let arguments = SetBreakpointsArguments {
            source: types::Source {
                name: absolute_path
                    .file_name()
                    .map(|name| name.to_string_lossy().to_string()),
                path: Some(absolute_path.to_string_lossy().to_string()),
                source_reference: None,
                presentation_hint: None,
            },
            breakpoints: enabled,
            source_modified: false,
        };
        let body = self
            .request_value(
                "setBreakpoints",
                serde_json::to_value(arguments).unwrap_or(Value::Null),
                INTERACTIVE_TIMEOUT,
            )
            .await?;
        let response: SetBreakpointsResponse =
            serde_json::from_value(body).map_err(|error| DapError::RequestFailed {
                command: "setBreakpoints".into(),
                message: format!("invalid setBreakpoints body: {error}"),
                body: Value::Null,
            })?;
        {
            let mut store = self
                .inner
                .breakpoints
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            store.apply_results(path.as_str(), &response.breakpoints);
        }
        Ok(response)
    }

    /// `setVariable`: replace one variable's value. The **adapter** evaluates the expression; the
    /// client only relays it. A stale stop generation is refused before the adapter (same fence as
    /// `variables`).
    pub async fn set_variable(
        &self,
        variables_reference: i64,
        name: &str,
        value: &str,
        generation: Option<u64>,
    ) -> Result<SetVariableResponse, DapError> {
        if let Some(generation) = generation
            && generation != self.stop_generation()
        {
            return Err(DapError::StaleReference);
        }
        let arguments = SetVariableArguments {
            variables_reference,
            name: name.to_string(),
            value: value.to_string(),
        };
        let body = self
            .request_value(
                "setVariable",
                serde_json::to_value(arguments).unwrap_or(Value::Null),
                INTERACTIVE_TIMEOUT,
            )
            .await?;
        serde_json::from_value(body).map_err(|error| body_error("setVariable", error))
    }

    /// Set exception breakpoints (only when the adapter advertised filters; the engine decides).
    pub async fn set_exception_breakpoints(
        &self,
        filters: Vec<String>,
        filter_options: Vec<ExceptionFilterOptions>,
    ) -> Result<(), DapError> {
        let arguments = SetExceptionBreakpointsArguments {
            filters: filters.clone(),
            filter_options: if filter_options.is_empty() {
                None
            } else {
                Some(filter_options.clone())
            },
        };
        self.request_value(
            "setExceptionBreakpoints",
            serde_json::to_value(arguments).unwrap_or(Value::Null),
            INTERACTIVE_TIMEOUT,
        )
        .await?;
        {
            let mut state = self
                .inner
                .exception_breakpoints
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            state.filters = filters;
            state.filter_options = filter_options;
        }
        Ok(())
    }

    /// The exception breakpoints the client last sent.
    #[must_use]
    pub fn exception_breakpoints(&self) -> ExceptionBreakpointState {
        self.inner
            .exception_breakpoints
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// `setFunctionBreakpoints`: replace the whole function breakpoint set, keeping the requested
    /// entries beside the adapter's verification rows.
    pub async fn set_function_breakpoints(
        &self,
        requested: Vec<FunctionBreakpoint>,
    ) -> Result<SetFunctionBreakpointsResponse, DapError> {
        let arguments = SetFunctionBreakpointsArguments {
            breakpoints: requested.clone(),
        };
        let body = self
            .request_value(
                "setFunctionBreakpoints",
                serde_json::to_value(arguments).unwrap_or(Value::Null),
                INTERACTIVE_TIMEOUT,
            )
            .await?;
        let response: SetFunctionBreakpointsResponse = serde_json::from_value(body)
            .map_err(|error| body_error("setFunctionBreakpoints", error))?;
        let entries: Vec<FunctionBreakpointEntry> = requested
            .into_iter()
            .enumerate()
            .map(|(index, breakpoint)| FunctionBreakpointEntry {
                requested: breakpoint,
                result: response.breakpoints.get(index).cloned(),
            })
            .collect();
        *self
            .inner
            .function_breakpoints
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = entries;
        Ok(response)
    }

    /// The function breakpoints as last requested, with the adapter's rows where they arrived.
    #[must_use]
    pub fn function_breakpoints(&self) -> Vec<FunctionBreakpointEntry> {
        self.inner
            .function_breakpoints
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Send `configurationDone` (the end of the configuration phase).
    pub async fn configuration_done(&self) -> Result<(), DapError> {
        {
            let mut machine = self
                .inner
                .machine
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            machine.on_configuration_done()?;
        }
        let capacity = self.capabilities();
        if capacity.supports_configuration_done_request {
            let body = serde_json::to_value(ConfigurationDoneArguments {}).unwrap_or(Value::Null);
            self.request_value("configurationDone", body, LIFECYCLE_TIMEOUT)
                .await?;
        }
        self.emit(DapEvent::StateChanged(self.state()));
        Ok(())
    }

    /// Send `initialize` and store the adapter's capability block.
    pub async fn initialize(&self, arguments: InitializeRequestArguments) -> Result<(), DapError> {
        {
            let mut machine = self
                .inner
                .machine
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            machine.begin_initialize()?;
        }
        let body = serde_json::to_value(&arguments).unwrap_or(Value::Null);
        let body = self
            .request_value("initialize", body, LIFECYCLE_TIMEOUT)
            .await?;
        let capabilities: Capabilities = serde_json::from_value(body).unwrap_or_default();
        {
            let mut machine = self
                .inner
                .machine
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            machine.merge_capabilities(capabilities.clone());
        }
        self.emit(DapEvent::Capabilities(capabilities));
        self.emit(DapEvent::StateChanged(self.state()));
        Ok(())
    }

    /// Send `launch`/`attach` **without waiting** for the response.
    ///
    /// debugpy answers `launch` only after `configurationDone`, so the engine must continue with
    /// breakpoints/configuration while the response is in flight. The resolution arrives as
    /// [`DapEvent::LaunchResolved`].
    pub fn send_launch(&self, command: &str, arguments: Value) -> Result<(), DapError> {
        if !matches!(command, "launch" | "attach") {
            return Err(DapError::AdapterFailed(format!(
                "not a launch command: {command}"
            )));
        }
        {
            let mut machine = self
                .inner
                .machine
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            machine.on_launch_sent(command)?;
        }
        self.spawn_request(command, arguments, LIFECYCLE_TIMEOUT, true)
    }

    /// `threads`.
    pub async fn threads(&self) -> Result<ThreadsResponse, DapError> {
        let body = self
            .request_value("threads", Value::Null, INTERACTIVE_TIMEOUT)
            .await?;
        serde_json::from_value(body).map_err(|error| body_error("threads", error))
    }

    /// `stackTrace` (paged, 20 frames by default).
    pub async fn stack_trace(
        &self,
        thread_id: i64,
        start_frame: i64,
        levels: i64,
    ) -> Result<StackTraceResponse, DapError> {
        let levels = levels.clamp(1, STACK_FRAMES);
        let arguments = StackTraceArguments {
            thread_id,
            start_frame: Some(start_frame.max(0)),
            levels: Some(levels),
            granularity: None,
        };
        let body = self
            .request_value(
                "stackTrace",
                serde_json::to_value(arguments).unwrap_or(Value::Null),
                INTERACTIVE_TIMEOUT,
            )
            .await?;
        serde_json::from_value(body).map_err(|error| body_error("stackTrace", error))
    }

    /// `scopes`.
    pub async fn scopes(&self, frame_id: i64) -> Result<ScopesResponse, DapError> {
        let arguments = ScopesArguments { frame_id };
        let body = self
            .request_value(
                "scopes",
                serde_json::to_value(arguments).unwrap_or(Value::Null),
                INTERACTIVE_TIMEOUT,
            )
            .await?;
        serde_json::from_value(body).map_err(|error| body_error("scopes", error))
    }

    /// `variables`, paged and fenced on the stop generation.
    ///
    /// `generation` is the generation the UI built the reference against; a request from an earlier
    /// stop is refused here, before it reaches the adapter.
    pub async fn variables(
        &self,
        variables_reference: i64,
        filter: Option<String>,
        start: i64,
        count: i64,
        generation: Option<u64>,
    ) -> Result<VariablesResponse, DapError> {
        let current = self.stop_generation();
        if let Some(generation) = generation
            && generation != current
        {
            return Err(DapError::StaleReference);
        }
        let arguments = VariablesArguments {
            variables_reference,
            filter,
            start: Some(start.max(0)),
            count: Some(count.clamp(1, VARIABLES_PAGE_MAX)),
        };
        let body = self
            .request_value(
                "variables",
                serde_json::to_value(arguments).unwrap_or(Value::Null),
                INTERACTIVE_TIMEOUT,
            )
            .await?;
        serde_json::from_value(body).map_err(|error| body_error("variables", error))
    }

    /// `evaluate` (watch/repl/hover/variables/clipboard). The engine never evaluates anything.
    pub async fn evaluate(
        &self,
        expression: &str,
        frame_id: Option<i64>,
        context: &str,
    ) -> Result<EvaluateResult, DapError> {
        let arguments = EvaluateArguments {
            expression: expression.to_string(),
            frame_id,
            context: Some(context.to_string()),
        };
        let body = self
            .request_value(
                "evaluate",
                serde_json::to_value(arguments).unwrap_or(Value::Null),
                INTERACTIVE_TIMEOUT,
            )
            .await;
        match body {
            Ok(body) => {
                let response: EvaluateResponse =
                    serde_json::from_value(body).map_err(|error| body_error("evaluate", error))?;
                Ok(EvaluateResult {
                    expression: expression.to_string(),
                    success: true,
                    text: response.result,
                    r#type: response.r#type,
                    variables_reference: response.variables_reference,
                })
            }
            Err(DapError::RequestFailed { message, .. }) => Ok(EvaluateResult {
                expression: expression.to_string(),
                success: false,
                text: message,
                r#type: None,
                variables_reference: 0,
            }),
            Err(other) => Err(other),
        }
    }

    /// `inlineValues`: the adapter's inline values for one paused frame (DAP 1.68+).
    ///
    /// The **adapter** decides what is worth showing (`InlineValueText` already rendered, or an
    /// expression the engine resolves through `evaluate`). An adapter that did not advertise
    /// `supportsInlineValues` is a typed refusal here, before a round-trip.
    pub async fn inline_values(&self, frame_id: i64) -> Result<InlineValuesResponse, DapError> {
        if !self.capabilities().supports_inline_values {
            return Err(DapError::RequestFailed {
                command: "inlineValues".into(),
                message: "the adapter does not support inline values (supportsInlineValues is not advertised)".into(),
                body: Value::Null,
            });
        }
        let arguments = InlineValuesArguments {
            frame_id,
            start: None,
            end: None,
        };
        let body = self
            .request_value(
                "inlineValues",
                serde_json::to_value(arguments).unwrap_or(Value::Null),
                INTERACTIVE_TIMEOUT,
            )
            .await?;
        serde_json::from_value(body).map_err(|error| body_error("inlineValues", error))
    }

    /// `continue`.
    pub async fn continue_(&self, thread_id: i64) -> Result<ContinueResponse, DapError> {
        let arguments = ContinueArguments {
            thread_id,
            single_thread: None,
        };
        let body = self
            .request_value(
                "continue",
                serde_json::to_value(arguments).unwrap_or(Value::Null),
                INTERACTIVE_TIMEOUT,
            )
            .await?;
        self.on_our_continue();
        Ok(serde_json::from_value(body).unwrap_or_default())
    }

    /// `next` (step over).
    pub async fn next(&self, thread_id: i64) -> Result<(), DapError> {
        let arguments = NextArguments {
            thread_id,
            granularity: None,
            single_thread: None,
        };
        self.request_value(
            "next",
            serde_json::to_value(arguments).unwrap_or(Value::Null),
            INTERACTIVE_TIMEOUT,
        )
        .await?;
        self.on_our_continue();
        Ok(())
    }

    /// `stepIn`.
    pub async fn step_in(&self, thread_id: i64) -> Result<(), DapError> {
        let arguments = StepInArguments {
            thread_id,
            target_id: None,
            granularity: None,
        };
        self.request_value(
            "stepIn",
            serde_json::to_value(arguments).unwrap_or(Value::Null),
            INTERACTIVE_TIMEOUT,
        )
        .await?;
        self.on_our_continue();
        Ok(())
    }

    /// `stepOut`.
    pub async fn step_out(&self, thread_id: i64) -> Result<(), DapError> {
        let arguments = StepOutArguments {
            thread_id,
            granularity: None,
        };
        self.request_value(
            "stepOut",
            serde_json::to_value(arguments).unwrap_or(Value::Null),
            INTERACTIVE_TIMEOUT,
        )
        .await?;
        self.on_our_continue();
        Ok(())
    }

    /// `terminate` (only when advertised).
    pub async fn terminate(&self) -> Result<(), DapError> {
        if !self.capabilities().supports_terminate_request {
            return Err(DapError::CapabilityMissing("terminate".into()));
        }
        self.request_value(
            "terminate",
            serde_json::to_value(TerminateArguments {}).unwrap_or(Value::Null),
            LIFECYCLE_TIMEOUT,
        )
        .await?;
        Ok(())
    }

    /// `pause`.
    pub async fn pause(&self, thread_id: i64) -> Result<(), DapError> {
        let arguments = PauseArguments { thread_id };
        self.request_value(
            "pause",
            serde_json::to_value(arguments).unwrap_or(Value::Null),
            INTERACTIVE_TIMEOUT,
        )
        .await?;
        Ok(())
    }

    /// `restart` (only when advertised).
    ///
    /// `launch_arguments` is the launch/attach configuration the session was created with. DAP's
    /// `RestartArguments` carries it as `{"arguments": <launch args>}`, which CodeLLDB 1.12.3
    /// **requires**: its restart handler deserializes `arguments` as the launch/attach config and a
    /// missing key makes the real adapter panic/exit. Adapters that ignore restart arguments see the
    /// same spec shape.
    pub async fn restart(&self, launch_arguments: Option<Value>) -> Result<(), DapError> {
        if !self.capabilities().supports_restart_request {
            return Err(DapError::CapabilityMissing("restart".into()));
        }
        let arguments = match launch_arguments {
            Some(arguments) => serde_json::json!({ "arguments": arguments }),
            None => serde_json::json!({}),
        };
        self.request_value("restart", arguments, LIFECYCLE_TIMEOUT)
            .await?;
        Ok(())
    }

    /// The bounded `source` fetch for a `sourceReference`.
    pub async fn source(&self, source_reference: i64) -> Result<SourceResponse, DapError> {
        self.request_value(
            "source",
            serde_json::json!({ "sourceReference": source_reference }),
            INTERACTIVE_TIMEOUT,
        )
        .await
        .and_then(|body| serde_json::from_value(body).map_err(|error| body_error("source", error)))
    }

    /// `cancel` a request the adapter still advertises as cancellable.
    pub async fn cancel(&self, request_seq: i64) -> Result<(), DapError> {
        self.request_value(
            "cancel",
            serde_json::json!({ "requestId": request_seq }),
            INTERACTIVE_TIMEOUT,
        )
        .await?;
        Ok(())
    }

    /// Answer an adapter's reverse request. `result` is the body on success, or the error message on
    /// failure (DAP responses carry `success`/`message` rather than a JSON-RPC error object).
    pub async fn respond(
        &self,
        request_seq: i64,
        result: Result<Value, String>,
    ) -> Result<(), DapError> {
        let (success, message, body) = match result {
            Ok(body) => (true, None, body),
            Err(message) => (false, Some(message), Value::Null),
        };
        let seq = self.next_seq();
        let response = Message::Response {
            seq,
            request_seq,
            success,
            message,
            body,
        };
        self.write_message(&response).await?;
        let outcome = if success { "ok" } else { "error" };
        self.trace_push(TraceEntry {
            direction: "reverse",
            name: "response".to_string(),
            seq,
            request_seq: Some(request_seq),
            success: Some(success),
            duration_ms: None,
            body_bytes: 0,
            body: outcome.to_string(),
        });
        Ok(())
    }

    /// Record one breakpoint event into the store. Returns true when a point changed.
    pub fn apply_breakpoint_event(&self, event: &BreakpointEvent) -> bool {
        self.inner
            .breakpoints
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .apply_event(event)
    }

    /// The breakpoint store's configured files.
    #[must_use]
    pub fn configured_breakpoints(&self) -> Vec<(String, Vec<BreakpointEntry>)> {
        self.inner
            .breakpoints
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .configured_files()
    }

    /// True when a file's recorded breakpoint digest is stale.
    #[must_use]
    pub fn breakpoints_stale(&self, path: &str, current_sha256: &str) -> bool {
        self.inner
            .breakpoints
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_stale(path, current_sha256)
    }

    /// Push an output event through the bounded buffer, returning the complete lines to publish.
    pub fn push_output(&self, event: &OutputEvent) -> Vec<OutputLine> {
        self.inner
            .output
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(event)
    }

    /// The retained output snapshot.
    #[must_use]
    pub fn output_lines(&self) -> Vec<OutputLine> {
        self.inner
            .output
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retained()
            .iter()
            .cloned()
            .collect()
    }

    /// Disconnect gracefully (best effort), then tree-kill. `terminate_debuggee` is DAP's flag; the
    /// adapter's own capability decides whether it is honoured.
    pub async fn close(&self, terminate_debuggee: bool) {
        if self
            .inner
            .closed
            .compare_exchange(0, 1, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }
        let state = self.state();
        if !state.is_terminal() {
            let arguments = DisconnectArguments {
                restart: None,
                terminate_debuggee: Some(terminate_debuggee),
                suspend_debuggee: None,
            };
            let _ = tokio::time::timeout(
                INTERACTIVE_TIMEOUT,
                self.request_value(
                    "disconnect",
                    serde_json::to_value(arguments).unwrap_or(Value::Null),
                    INTERACTIVE_TIMEOUT,
                ),
            )
            .await;
        }
        {
            let mut machine = self
                .inner
                .machine
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            machine.on_disconnecting();
        }
        self.inner.process.kill_tree().await;
        self.emit(DapEvent::StateChanged(DapState::Disconnected));
        self.emit(DapEvent::Terminated { forced: true });
    }

    // ── internals ─────────────────────────────────────────────────────────────────────────

    async fn read_loop(&self, mut reader: Box<dyn AsyncRead + Unpin + Send>) {
        loop {
            match frame::read_message(&mut reader).await {
                Ok(Some(message)) => {
                    self.handle_message(message).await;
                    if self.inner.closed.load(Ordering::SeqCst) != 0 {
                        return;
                    }
                }
                Ok(None) => break,
                Err(error) => {
                    let stderr_tail = self.inner.process.stderr_tail();
                    {
                        let mut machine = self
                            .inner
                            .machine
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner);
                        machine.on_adapter_exit(None, &format!("framing error: {error}"));
                    }
                    self.emit(DapEvent::AdapterExited {
                        code: None,
                        stderr_tail: bounded_tail(&stderr_tail),
                    });
                    self.emit(DapEvent::StateChanged(DapState::Failed));
                    self.fail(format!("framing error: {error}"));
                    return;
                }
            }
        }
        // EOF: the adapter closed its side. Classify it.
        let closed = self.inner.closed.load(Ordering::SeqCst) != 0;
        let code = tokio::time::timeout(Duration::from_secs(2), self.inner.process.wait_exit())
            .await
            .ok()
            .flatten();
        if closed {
            return;
        }
        let stderr_tail = self.inner.process.stderr_tail();
        let crashed = {
            let mut machine = self
                .inner
                .machine
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            machine.on_adapter_exit(code, &stderr_tail)
        };
        if crashed {
            self.emit(DapEvent::AdapterExited {
                code,
                stderr_tail: bounded_tail(&stderr_tail),
            });
            self.emit(DapEvent::StateChanged(DapState::Failed));
            self.fail("the debug adapter exited unexpectedly".to_string());
        }
    }

    fn fail(&self, message: String) {
        let mut pending = self
            .inner
            .pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        for (_, (_, sender)) in pending.drain() {
            let _ = sender.send(Err(DapError::Disconnected(message.clone())));
        }
        let _ = self
            .inner
            .events
            .send(DapEvent::StateChanged(DapState::Failed));
    }

    async fn handle_message(&self, message: Message) {
        match message {
            Message::Response {
                seq,
                request_seq,
                success,
                message,
                body,
            } => {
                self.trace_in(
                    Some(request_seq),
                    if success {
                        "response"
                    } else {
                        "response_error"
                    },
                    body.to_string().len(),
                    clip_body(&body),
                );
                let sender = self
                    .inner
                    .pending
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .remove(&request_seq);
                let Some((command, sender)) = sender else {
                    self.inner.stale_responses.fetch_add(1, Ordering::Relaxed);
                    return;
                };
                let _ = sender.send(match success {
                    true => Ok(body),
                    false => Err(DapError::RequestFailed {
                        command,
                        message: message
                            .unwrap_or_else(|| "the adapter refused the request".into()),
                        body,
                    }),
                });
                let _ = seq;
            }
            Message::Event { seq, event, body } => {
                self.trace_in(
                    None,
                    &format!("event:{event}"),
                    body.to_string().len(),
                    clip_body(&body),
                );
                let _ = seq;
                self.handle_event(&event, body);
            }
            Message::Request {
                seq,
                command,
                arguments,
            } => {
                self.trace_push(TraceEntry {
                    direction: "reverse",
                    name: command.clone(),
                    seq,
                    request_seq: None,
                    success: None,
                    duration_ms: None,
                    body_bytes: arguments.to_string().len(),
                    body: clip_body(&arguments),
                });
                self.emit(DapEvent::ReverseRequest {
                    request_seq: seq,
                    command,
                    arguments,
                });
            }
        }
    }

    fn handle_event(&self, event: &str, body: Value) {
        match event {
            "initialized" => {
                let accepted = {
                    let mut machine = self
                        .inner
                        .machine
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner);
                    machine.on_initialized().is_ok()
                };
                self.emit(DapEvent::Initialized);
                if accepted {
                    self.emit(DapEvent::StateChanged(DapState::Configuring));
                }
            }
            "stopped" => match serde_json::from_value::<StoppedEvent>(body.clone()) {
                Ok(event) => {
                    {
                        let mut machine = self
                            .inner
                            .machine
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner);
                        machine.on_stopped(event.clone());
                    }
                    self.emit(DapEvent::Stopped(event));
                    self.emit(DapEvent::StateChanged(DapState::Stopped));
                }
                Err(error) => self.event_body_error(event, error, body),
            },
            "continued" => match serde_json::from_value::<ContinuedEvent>(body.clone()) {
                Ok(event) => {
                    {
                        let mut machine = self
                            .inner
                            .machine
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner);
                        machine.on_continued();
                    }
                    self.emit(DapEvent::Continued(event));
                    self.emit(DapEvent::StateChanged(self.state()));
                }
                Err(error) => self.event_body_error(event, error, body),
            },
            "output" => match serde_json::from_value::<OutputEvent>(body.clone()) {
                Ok(event) => self.emit(DapEvent::Output(event)),
                Err(error) => self.event_body_error(event, error, body),
            },
            "breakpoint" => match serde_json::from_value::<BreakpointEvent>(body.clone()) {
                Ok(event) => {
                    self.apply_breakpoint_event(&event);
                    self.emit(DapEvent::Breakpoint(event));
                }
                Err(error) => self.event_body_error(event, error, body),
            },
            "thread" => match serde_json::from_value::<ThreadEvent>(body.clone()) {
                Ok(event) => self.emit(DapEvent::Thread(event)),
                Err(error) => self.event_body_error(event, error, body),
            },
            "process" => match serde_json::from_value::<ProcessEvent>(body.clone()) {
                Ok(event) => self.emit(DapEvent::Process(event)),
                Err(error) => self.event_body_error(event, error, body),
            },
            "capabilities" => {
                match serde_json::from_value::<types::CapabilitiesEvent>(body.clone()) {
                    Ok(event) => {
                        {
                            let mut machine = self
                                .inner
                                .machine
                                .lock()
                                .unwrap_or_else(PoisonError::into_inner);
                            machine.merge_capabilities(event.capabilities.clone());
                        }
                        self.emit(DapEvent::Capabilities(event.capabilities));
                    }
                    Err(error) => self.event_body_error(event, error, body),
                }
            }
            "module" => match serde_json::from_value::<ModuleEvent>(body.clone()) {
                Ok(event) => self.emit(DapEvent::Module(event)),
                Err(error) => self.event_body_error(event, error, body),
            },
            "invalidated" => match serde_json::from_value::<InvalidatedEvent>(body.clone()) {
                Ok(event) => self.emit(DapEvent::Invalidated(event)),
                Err(error) => self.event_body_error(event, error, body),
            },
            "exited" => match serde_json::from_value::<ExitedEvent>(body.clone()) {
                Ok(event) => {
                    {
                        let mut machine = self
                            .inner
                            .machine
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner);
                        machine.on_exited(event.clone());
                    }
                    self.emit(DapEvent::Exited(event));
                }
                Err(error) => self.event_body_error(event, error, body),
            },
            "terminated" => {
                let first = {
                    let mut machine = self
                        .inner
                        .machine
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner);
                    machine.on_terminated()
                };
                if first {
                    self.emit(DapEvent::Terminated { forced: false });
                    self.emit(DapEvent::StateChanged(DapState::Terminated));
                }
                // A duplicate `terminated` is ignored (never a second event, never a state merge).
            }
            other => {
                self.emit(DapEvent::UnknownEvent {
                    event: other.to_string(),
                    body,
                });
            }
        }
    }

    fn event_body_error(&self, event: &str, error: serde_json::Error, body: Value) {
        self.emit(DapEvent::UnknownEvent {
            event: format!("{event} (invalid body: {error})"),
            body,
        });
    }

    fn emit(&self, event: DapEvent) {
        let _ = self.inner.events.send(event);
    }

    fn next_seq(&self) -> i64 {
        self.inner.next_seq.fetch_add(1, Ordering::SeqCst)
    }

    fn on_our_continue(&self) {
        let mut machine = self
            .inner
            .machine
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        machine.on_our_continue();
        drop(machine);
        self.emit(DapEvent::StateChanged(DapState::Running));
    }

    fn trace_push(&self, entry: TraceEntry) {
        self.inner
            .trace
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(entry);
    }

    fn trace_request(&self, command: &str, seq: i64, arguments: &Value) {
        self.trace_push(TraceEntry {
            direction: "out",
            name: command.to_string(),
            seq,
            request_seq: None,
            success: None,
            duration_ms: None,
            body_bytes: arguments.to_string().len(),
            body: clip_body(arguments),
        });
    }

    fn trace_in(&self, request_seq: Option<i64>, name: &str, body_bytes: usize, body: String) {
        self.inner
            .trace
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(TraceEntry {
                direction: "in",
                name: name.to_string(),
                seq: 0,
                request_seq,
                success: None,
                duration_ms: None,
                body_bytes,
                body,
            });
    }

    async fn write_message(&self, message: &Message) -> Result<(), DapError> {
        if self.inner.closed.load(Ordering::SeqCst) != 0 {
            return Err(DapError::Closed);
        }
        let mut writer = self.inner.writer.lock().await;
        frame::write_message(&mut *writer, message).await?;
        Ok(())
    }

    async fn request_value(
        &self,
        command: &str,
        arguments: Value,
        timeout: Duration,
    ) -> Result<Value, DapError> {
        {
            let machine = self
                .inner
                .machine
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            machine.validate_outbound(command)?;
        }
        let (seq, receiver) = self.enqueue(command)?;
        let started = std::time::Instant::now();
        let request = Message::Request {
            seq,
            command: command.to_string(),
            arguments: arguments.clone(),
        };
        self.trace_request(command, seq, &arguments);
        self.write_message(&request).await?;
        match tokio::time::timeout(timeout, receiver).await {
            Ok(Ok(result)) => {
                let elapsed = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
                self.inner
                    .trace
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(TraceEntry {
                        direction: "timing",
                        name: command.to_string(),
                        seq,
                        request_seq: Some(seq),
                        success: Some(result.is_ok()),
                        duration_ms: Some(elapsed),
                        body_bytes: 0,
                        body: String::new(),
                    });
                result
            }
            Ok(Err(_)) => Err(DapError::Disconnected(
                "the adapter connection closed while waiting for a response".into(),
            )),
            Err(_) => {
                self.inner
                    .pending
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .remove(&seq);
                Err(DapError::Timeout {
                    command: command.to_string(),
                    elapsed_ms: u64::try_from(timeout.as_millis()).unwrap_or(u64::MAX),
                })
            }
        }
    }

    fn spawn_request(
        &self,
        command: &str,
        arguments: Value,
        timeout: Duration,
        lifecycle: bool,
    ) -> Result<(), DapError> {
        let (seq, receiver) = self.enqueue(command)?;
        let request = Message::Request {
            seq,
            command: command.to_string(),
            arguments: arguments.clone(),
        };
        self.trace_request(command, seq, &arguments);
        let session = self.clone();
        let command_name = command.to_string();
        tokio::spawn(async move {
            let _ = lifecycle;
            let outcome = match session.write_message(&request).await {
                Err(error) => Err(error),
                Ok(()) => match tokio::time::timeout(timeout, receiver).await {
                    Ok(Ok(result)) => result,
                    Ok(Err(_)) => Err(DapError::Disconnected(
                        "the adapter closed before answering".into(),
                    )),
                    Err(_) => Err(DapError::Timeout {
                        command: command_name.clone(),
                        elapsed_ms: u64::try_from(timeout.as_millis()).unwrap_or(u64::MAX),
                    }),
                },
            };
            match outcome {
                Ok(_) => session.emit(DapEvent::LaunchResolved {
                    command: command_name,
                    success: true,
                    message: None,
                }),
                Err(error) => session.emit(DapEvent::LaunchResolved {
                    command: command_name,
                    success: false,
                    message: Some(error.to_string()),
                }),
            }
        });
        Ok(())
    }

    fn enqueue(
        &self,
        command: &str,
    ) -> Result<(i64, oneshot::Receiver<Result<Value, DapError>>), DapError> {
        if self.inner.closed.load(Ordering::SeqCst) != 0 {
            return Err(DapError::Closed);
        }
        let seq = self.next_seq();
        let (sender, receiver) = oneshot::channel();
        self.inner
            .pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(seq, (command.to_string(), sender));
        Ok((seq, receiver))
    }
}

fn body_error(command: &str, error: serde_json::Error) -> DapError {
    DapError::RequestFailed {
        command: command.to_string(),
        message: format!("invalid {command} response body: {error}"),
        body: Value::Null,
    }
}

fn bounded_tail(tail: &str) -> String {
    let trimmed = tail.trim();
    if trimmed.len() <= 1_024 {
        return trimmed.to_string();
    }
    let start = trimmed.len() - 1_024;
    let start = trimmed
        .char_indices()
        .map(|(index, _)| index)
        .find(|index| *index >= start)
        .unwrap_or(0);
    trimmed[start..].to_string()
}

fn clip_body(body: &Value) -> String {
    let text = body.to_string();
    if text.len() <= TRACE_BODY_BYTES {
        return text;
    }
    let end = text
        .char_indices()
        .map(|(index, _)| index)
        .find(|index| *index >= TRACE_BODY_BYTES)
        .unwrap_or(text.len());
    format!("{}… ({} bytes)", &text[..end], text.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn machine_in_configuration() -> SessionMachine {
        let mut machine = SessionMachine::new();
        machine.begin_initialize().expect("initialize");
        machine.on_initialized().expect("initialized");
        machine
    }

    #[test]
    fn the_handshake_order_is_enforced() {
        let mut machine = SessionMachine::new();
        // launch before initialize is invalid.
        assert!(machine.on_launch_sent("launch").is_err());
        machine.begin_initialize().expect("initialize");
        // After the initialize response the launch request is legal in both adapter orderings
        // (debugpy answers `initialized` only after it has seen launch/attach).
        machine
            .on_launch_sent("launch")
            .expect("launch after initialize");
        machine.on_initialized().expect("initialized");
        machine.on_configuration_done().expect("configurationDone");
        assert_eq!(machine.state(), DapState::Configured);
        // A second configurationDone is refused, not silently ignored.
        assert!(machine.on_configuration_done().is_err());
    }

    #[test]
    fn duplicate_terminated_events_are_ignored_and_bump_nothing() {
        let mut machine = machine_in_configuration();
        machine.on_configuration_done().expect("configured");
        machine.on_stopped(StoppedEvent {
            reason: "breakpoint".into(),
            description: None,
            thread_id: Some(1),
            all_threads_stopped: Some(true),
            text: None,
            preserve_focus_hint: None,
            hit_breakpoint_ids: None,
        });
        assert!(machine.on_terminated());
        assert!(!machine.on_terminated(), "the duplicate is ignored");
        assert_eq!(machine.state(), DapState::Terminated);
    }

    #[test]
    fn every_stop_and_continue_bumps_the_generation() {
        let mut machine = machine_in_configuration();
        machine.on_configuration_done().expect("configured");
        assert_eq!(machine.stop_generation(), 0);
        machine.on_stopped(StoppedEvent {
            reason: "entry".into(),
            description: None,
            thread_id: Some(1),
            all_threads_stopped: None,
            text: None,
            preserve_focus_hint: None,
            hit_breakpoint_ids: None,
        });
        assert_eq!(machine.stop_generation(), 1);
        machine.on_continued();
        assert_eq!(machine.stop_generation(), 2);
        machine.on_stopped(StoppedEvent {
            reason: "step".into(),
            description: None,
            thread_id: Some(1),
            all_threads_stopped: None,
            text: None,
            preserve_focus_hint: None,
            hit_breakpoint_ids: None,
        });
        assert_eq!(machine.stop_generation(), 3);
    }

    #[test]
    fn paused_only_commands_are_refused_while_running() {
        let mut machine = machine_in_configuration();
        machine.on_configuration_done().expect("configured");
        machine.on_our_continue();
        assert_eq!(machine.state(), DapState::Running);
        let error = machine.validate_outbound("evaluate").expect_err("refused");
        assert!(error.to_string().contains("running"), "{error}");
        assert!(machine.validate_outbound("pause").is_ok());
        machine.on_stopped(StoppedEvent {
            reason: "breakpoint".into(),
            description: None,
            thread_id: Some(1),
            all_threads_stopped: None,
            text: None,
            preserve_focus_hint: None,
            hit_breakpoint_ids: None,
        });
        assert!(machine.validate_outbound("evaluate").is_ok());
    }

    #[test]
    fn an_adapter_exit_while_live_is_a_crash_with_the_stderr_tail() {
        let mut machine = machine_in_configuration();
        machine.on_configuration_done().expect("configured");
        assert!(machine.on_adapter_exit(Some(3), "ImportError: no debugpy"));
        assert_eq!(machine.state(), DapState::Failed);
        let failure = machine.failure().expect("failure");
        assert_eq!(failure.reason, "adapter_crashed");
        assert_eq!(failure.exit_code, Some(3));
        assert!(failure.message.contains("ImportError"), "{failure:?}");
        // A clean termination is not a crash.
        let mut clean = machine_in_configuration();
        clean.on_configuration_done().expect("configured");
        clean.on_terminated();
        assert!(!clean.on_adapter_exit(Some(0), ""), "already terminated");
        assert_eq!(clean.state(), DapState::Terminated);
    }

    #[test]
    fn the_output_buffer_bounds_lines_and_strips_ansi_and_telemetry_never_reaches_the_console() {
        let mut buffer = OutputBuffer::default();
        let produced = buffer.push(&OutputEvent {
            category: Some("stdout".into()),
            output: "\x1b[32mgreen\x1b[0m\nplain\n".into(),
            group: None,
            variables_reference: None,
            source: None,
            line: None,
            column: None,
        });
        assert_eq!(produced.len(), 2);
        assert_eq!(produced[0].text, "green");
        assert_eq!(buffer.retained().len(), 2);

        // Telemetry is engine-log material, never console output (old D7 fixed).
        let telemetry = buffer.push(&OutputEvent {
            category: Some("telemetry".into()),
            output: "debugpy internals".into(),
            group: None,
            variables_reference: None,
            source: None,
            line: None,
            column: None,
        });
        assert!(telemetry.is_empty());
        assert_eq!(buffer.retained().len(), 2);

        // A flood keeps only the tail and counts the drop.
        for _ in 0..(OUTPUT_LINES + 50) {
            buffer.push(&OutputEvent {
                category: Some("stdout".into()),
                output: "line".into(),
                group: None,
                variables_reference: None,
                source: None,
                line: None,
                column: None,
            });
        }
        assert_eq!(buffer.retained().len(), OUTPUT_LINES);
        assert!(buffer.dropped() > 0);
    }

    #[test]
    fn argv_redaction_masks_env_values_and_url_userinfo() {
        let argv = vec![
            "python".to_string(),
            "-m".to_string(),
            "debugpy.adapter".to_string(),
            "API_KEY=SUPERSECRET".to_string(),
            "PATH=/usr/bin".to_string(),
            "https://user:pass@example.test/x".to_string(),
            "--flag=value".to_string(),
        ];
        let redacted = redact_argv(&argv);
        assert_eq!(redacted[3], "API_KEY=<redacted>");
        assert_eq!(redacted[4], "PATH=<redacted>");
        assert_eq!(redacted[5], "https://<redacted>@example.test/x");
        assert_eq!(redacted[6], "--flag=value", "a non-env argument is kept");
        assert!(!redacted.iter().any(|arg| arg.contains("SUPERSECRET")));
    }

    #[test]
    fn the_breakpoint_store_applies_verification_relocation_and_events() {
        let mut store = BreakpointStore::new();
        store.set_file(
            "src/main.py",
            vec![BreakpointEntry::at(7), BreakpointEntry::at(9)],
            Some("a".repeat(64)),
        );
        assert!(store.is_stale("src/main.py", &"b".repeat(64)));
        assert!(!store.is_stale("src/main.py", &"a".repeat(64)));
        store.apply_results(
            "src/main.py",
            &[
                Breakpoint {
                    id: Some(1),
                    verified: true,
                    message: None,
                    source: None,
                    line: Some(7),
                    column: None,
                    end_line: None,
                    end_column: None,
                    reason: None,
                },
                Breakpoint {
                    id: Some(2),
                    verified: false,
                    message: Some("no code at line 9".into()),
                    source: None,
                    line: None,
                    column: None,
                    end_line: None,
                    end_column: None,
                    reason: None,
                },
            ],
        );
        let file = store.file("src/main.py");
        assert!(file[0].verified);
        assert!(!file[1].verified);
        assert_eq!(file[1].message.as_deref(), Some("no code at line 9"));

        // A `changed` event relocates the verified line by adapter id.
        assert!(store.apply_event(&BreakpointEvent {
            reason: "changed".into(),
            breakpoint: Breakpoint {
                id: Some(1),
                verified: true,
                message: None,
                source: None,
                line: Some(8),
                column: None,
                end_line: None,
                end_column: None,
                reason: None,
            },
        }));
        assert_eq!(store.file("src/main.py")[0].verified_line, Some(8));
    }

    #[test]
    fn the_trace_ring_is_bounded_and_clips_large_bodies() {
        let mut ring = TraceRing::default();
        let big = "x".repeat(TRACE_BODY_BYTES * 2);
        ring.push(TraceEntry {
            direction: "in",
            name: "event:output".into(),
            seq: 1,
            request_seq: None,
            success: None,
            duration_ms: None,
            body_bytes: big.len(),
            body: clip_body(&Value::String(big)),
        });
        assert!(ring.entries().back().expect("entry").body.len() < TRACE_BODY_BYTES + 64);
        for index in 0..(TRACE_ENTRIES + 10) {
            ring.push(TraceEntry {
                direction: "out",
                name: format!("request:{index}"),
                seq: index as i64,
                request_seq: None,
                success: None,
                duration_ms: None,
                body_bytes: 0,
                body: String::new(),
            });
        }
        assert_eq!(ring.entries().len(), TRACE_ENTRIES);
        assert_eq!(
            ring.entries().back().expect("last").name,
            format!("request:{}", TRACE_ENTRIES + 9)
        );
    }
}
