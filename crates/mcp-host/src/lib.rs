//! # codedon-mcp-host
//!
//! The engine's **MCP client** stack (phase B5 of [`docs/PARITY.md`]). The old product hand-rolled
//! a newline-delimited JSON hop to its format tool and drove REA through its own HTTP client; the
//! rebuild uses one SDK for both directions and two transports:
//!
//! | transport | tool | how the child/connection is owned |
//! | --- | --- | --- |
//! | stdio (`rmcp`'s `transport-async-rw`) | the `fmtmcp` sidecar under `tools/fmt/` | `codedon-jobs`' argv/env/tree guard; stdin/stdout are the protocol pipes |
//! | streamable HTTP (`rmcp`'s client transport) | REA (`node …/rea.mjs mcp --http`) | a first-party hyper backend, **loopback only**, no TLS, no `reqwest`, no `auth` |
//!
//! ## What this crate is responsible for
//!
//! * spawning and reaping the sidecar (kill the tree at shutdown; respawn after a crash);
//! * the typed connection surface: `list_tools`, `call_tool`, server identity and negotiated
//!   protocol version;
//! * the caps the old engine applied: 4 MiB per captured result, 256 KiB of text returned to the
//!   caller, a 30 s call clock, 64 KiB per text item;
//! * the REA read-only allowlist and the `confirm` requirement, as *policy* (the engine owns the
//!   consent grant and the audit row).
//!
//! It deliberately owns **no** wire types and no route: the engine maps these results to the `/v1`
//! contract.

#![forbid(missing_docs)]

pub mod fmt;
pub mod http;
pub mod rea;
pub mod spawn;
pub mod stdio;

use std::time::Duration;

/// The MCP protocol version the host advertises by default.
///
/// `2025-11-25` is the newest *initialize-era* version: every server in the product (the fmtmcp
/// sidecar, REA, `codedon-mcp` itself) negotiates it, and it is the version the old engine's
/// handshake implemented. A caller may ask for [`Era::Modern`] to exercise the stateless
/// `2026-07-28` lifecycle (the sidecar supports both; see `tests/stdio.rs`).
pub const PROTOCOL_LEGACY: &str = "2025-11-25";
/// The stateless MCP revision (`server/discover`, per-request `_meta`).
pub const PROTOCOL_MODERN: &str = "2026-07-28";
/// The default per-call wall clock (the old engine's REA call budget).
pub const DEFAULT_CALL_TIMEOUT: Duration = Duration::from_secs(30);
/// The default handshake budget: a sidecar that has not answered in this time is a typed failure.
pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// The largest serialized tool result the host accepts (4 MiB; the old engine's cap).
pub const MAX_RESULT_BYTES: usize = 4 * 1024 * 1024;
/// The most text returned to a caller from one tool call (256 KiB; the old engine's cap).
pub const MAX_RESULT_TEXT: usize = 256 * 1024;
/// The most one text item may contribute before the caller truncates (64 KiB).
pub const MAX_TEXT_ITEM: usize = 64 * 1024;
/// The most tools one `tools/list` page returns (the old engine's 400 cap).
pub const MAX_TOOLS: usize = 400;
/// The most bytes one request body may have on the loopback transport (1 MiB).
pub const MAX_REQUEST_BYTES: usize = 1024 * 1024;

/// Which protocol era a connection asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Era {
    /// `initialize` handshake (`2025-11-25` and earlier) — the default.
    #[default]
    Legacy,
    /// The stateless `2026-07-28` lifecycle (`server/discover`, per-request `_meta`).
    Modern,
}

impl Era {
    /// The version string this era advertises.
    #[must_use]
    pub const fn version(self) -> &'static str {
        match self {
            Self::Legacy => PROTOCOL_LEGACY,
            Self::Modern => PROTOCOL_MODERN,
        }
    }
}

/// Why an MCP connection or call failed. Every variant maps to one closed `/v1` error code; the
/// engine owns the envelope.
#[derive(Debug, thiserror::Error)]
pub enum HostError {
    /// The child could not be spawned (missing binary, bad argv, no cwd).
    #[error("the MCP child could not be started: {0}")]
    Spawn(String),
    /// The handshake did not complete in time.
    #[error("the MCP handshake timed out after {0:?}")]
    HandshakeTimeout(Duration),
    /// The server's protocol is not one this build speaks, or its reply did not parse.
    #[error("MCP protocol mismatch: {0}")]
    Protocol(String),
    /// A transport-level failure (a closed pipe, a reset socket).
    #[error("MCP transport failed: {0}")]
    Transport(String),
    /// The call did not finish in time.
    #[error("the MCP call timed out after {0:?}")]
    Timeout(Duration),
    /// The peer is gone (the child exited, the socket closed).
    #[error("the MCP session is closed")]
    Closed,
    /// A result exceeded a cap.
    #[error("the MCP result exceeds the {limit} byte cap")]
    OutputTooLarge {
        /// The cap that was exceeded.
        limit: usize,
    },
    /// The endpoint is not loopback (refused before any socket is opened).
    #[error("the MCP endpoint `{0}` is not loopback: only 127.0.0.1 or ::1 is allowed")]
    LoopbackRequired(String),
    /// The endpoint is unreachable (nothing listening, connection refused).
    #[error("the MCP endpoint is unreachable: {0}")]
    Unreachable(String),
    /// The endpoint rejected the credentials.
    #[error("the MCP endpoint refused authorization: {0}")]
    Unauthorized(String),
    /// The tool ran and reported its own failure (`isError: true`).
    #[error("the tool `{tool}` failed: {message}")]
    ToolFailed {
        /// The tool name.
        tool: String,
        /// The server's own message (already bounded).
        message: String,
    },
    /// A REA write tool was refused by the read-only policy.
    #[error("the tool `{0}` is not on the read-only allowlist; writes need an explicit grant")]
    ToolDenied(String),
    /// A mutating action needs an explicit confirmation token.
    #[error("confirmation required: send `confirm: \"call\"` to run `{0}`")]
    ConfirmationRequired(String),
    /// A JSON argument was not an object.
    #[error("the tool arguments must be a JSON object")]
    ArgumentsNotObject,
}

impl HostError {
    /// The closed `/v1` error code for this failure.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Spawn(_) => "tool_failed",
            Self::HandshakeTimeout(_) => "tool_protocol_mismatch",
            Self::Protocol(_) => "tool_protocol_mismatch",
            Self::Transport(_) => "rea_unreachable",
            Self::Timeout(_) => "rea_timeout",
            Self::Closed => "tool_failed",
            Self::OutputTooLarge { .. } => "tool_output_too_large",
            Self::LoopbackRequired(_) => "tool_protocol_mismatch",
            Self::Unreachable(_) => "rea_unreachable",
            Self::Unauthorized(_) => "rea_unauthorized",
            Self::ToolFailed { .. } => "rea_mcp_error",
            Self::ToolDenied(_) => "rea_tool_denied",
            Self::ConfirmationRequired(_) => "confirmation_required",
            Self::ArgumentsNotObject => "invalid_request",
        }
    }
}

/// One tool the peer advertises (bounded; the schema is capped by [`MAX_TEXT_ITEM`]).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ToolInfo {
    /// The tool name.
    pub name: String,
    /// The description, when the server provides one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The input schema, rendered as JSON text (capped at [`MAX_TEXT_ITEM`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_schema: Option<String>,
}

/// What the peer said about itself during the handshake.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ServerIdentity {
    /// The negotiated protocol version.
    pub protocol_version: String,
    /// The server's own name, when it reported one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The server's own version, when it reported one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Whether the peer advertises the tools capability.
    pub tools: bool,
}

/// The bounded result of one `tools/call`.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolCallResult {
    /// The tool name.
    pub tool: String,
    /// True when the server reported `isError: true`.
    pub is_error: bool,
    /// The concatenated text blocks (each capped, then the total capped).
    pub text: String,
    /// The `structuredContent`, when the server sent it (bounded by [`MAX_RESULT_BYTES`]).
    pub structured: Option<serde_json::Value>,
    /// How many content blocks the result carried.
    pub content_items: usize,
    /// True when a cap truncated `text`.
    pub truncated: bool,
}

impl ToolCallResult {
    /// The text parsed as JSON, when it is JSON.
    #[must_use]
    pub fn json(&self) -> Option<serde_json::Value> {
        serde_json::from_str(&self.text).ok()
    }

    /// Fail the call when the server said `isError`.
    pub fn require_ok(self) -> Result<Self, HostError> {
        if self.is_error {
            return Err(HostError::ToolFailed {
                tool: self.tool,
                message: truncate(&self.text, 2_000),
            });
        }
        Ok(self)
    }
}

/// Truncate text at a character boundary, appending a marker.
#[must_use]
pub fn truncate(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_string();
    }
    let mut end = limit;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}… [truncated]", &text[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_codes_are_the_contract_vocabulary() {
        assert_eq!(HostError::Closed.code(), "tool_failed");
        assert_eq!(
            HostError::ToolDenied("x".to_string()).code(),
            "rea_tool_denied"
        );
        assert_eq!(
            HostError::ConfirmationRequired("x".to_string()).code(),
            "confirmation_required"
        );
        assert_eq!(
            HostError::LoopbackRequired("http://10.0.0.1/mcp".to_string()).code(),
            "tool_protocol_mismatch"
        );
    }

    #[test]
    fn truncate_keeps_char_boundaries() {
        let text = "é".repeat(10);
        let truncated = truncate(&text, 5);
        assert!(truncated.starts_with('é'));
        assert!(truncated.ends_with("[truncated]"));
        assert_eq!(truncate("short", 50), "short");
    }
}
