//! REA over MCP: the reverse-engineering tool's lifecycle and its read-only call surface.
//!
//! REA (`rea-agents` 6.9.0) is a Node/npm MCP server installed on demand into the data dir; the
//! engine never bundles it (research §0 finding 2). This module is the **client** half: connect,
//! list tools, call a tool under the read-only policy. The lifecycle (install/launch/stop, consent,
//! audit) belongs to the engine's tool service.
//!
//! ## The policy, stated once
//!
//! * A tool name on [`READ_ONLY_PREFIXES`] is read-only: allowed after consent.
//! * Anything else is a **write**: refused with `rea_tool_denied` unless the engine was started
//!   with `--tools-allow-writes`, and even then it needs `confirm: "call"`.
//! * Every call needs `confirm: "call"`; a bare call is a `confirmation_required` refusal.
//! * The arguments are never logged; the audit row carries the tool name and the outcome only.

use std::time::Duration;

use rmcp::model::JsonObject;
use serde_json::Value;

use crate::http::HttpConnection;
use crate::{Era, HostError, ToolCallResult, ToolInfo};

/// The name prefixes that mark a read-only REA tool (the old engine's allowlist rule).
pub const READ_ONLY_PREFIXES: [&str; 5] = ["inspect_", "list_", "get_", "discover_", "status"];

/// True when a tool name is read-only under the name-prefix rule.
#[must_use]
pub fn is_read_only(name: &str) -> bool {
    READ_ONLY_PREFIXES
        .iter()
        .any(|prefix| name.starts_with(prefix))
}

/// The confirmation token a mutating call must carry.
pub const CONFIRM_TOKEN: &str = "call";

/// The REA MCP client.
pub struct ReaClient {
    connection: HttpConnection,
    allow_writes: bool,
}

impl std::fmt::Debug for ReaClient {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ReaClient")
            .field("url", &self.connection.url())
            .field("allow_writes", &self.allow_writes)
            .finish_non_exhaustive()
    }
}

impl ReaClient {
    /// Connect to a loopback REA MCP endpoint (validating loopback before any socket).
    pub async fn connect(
        url: &str,
        token: Option<&str>,
        allow_writes: bool,
        timeout: Duration,
    ) -> Result<Self, HostError> {
        let connection = HttpConnection::connect(url, token, Era::Legacy, timeout).await?;
        Ok(Self {
            connection,
            allow_writes,
        })
    }

    /// The endpoint.
    #[must_use]
    pub fn url(&self) -> &str {
        self.connection.url()
    }

    /// The MCP session state (protocol version, server identity, tools capability).
    #[must_use]
    pub fn identity(&self) -> &crate::ServerIdentity {
        self.connection.identity()
    }

    /// The advertised tools (bounded).
    pub async fn tools(&self) -> Result<Vec<ToolInfo>, HostError> {
        self.connection.list_tools().await
    }

    /// Call one tool under the policy.
    ///
    /// `confirm` is the raw request value; only [`CONFIRM_TOKEN`] proceeds. `arguments` must be a
    /// JSON object.
    pub async fn call(
        &self,
        name: &str,
        arguments: Option<Value>,
        confirm: Option<&str>,
        timeout: Duration,
    ) -> Result<ToolCallResult, HostError> {
        if !is_read_only(name) && !self.allow_writes {
            return Err(HostError::ToolDenied(name.to_string()));
        }
        if confirm != Some(CONFIRM_TOKEN) {
            return Err(HostError::ConfirmationRequired(name.to_string()));
        }
        let arguments: Option<JsonObject> = match arguments {
            Some(value) => Some(crate::stdio::object_from(value)?),
            None => None,
        };
        self.connection.call_tool(name, arguments, timeout).await
    }

    /// Close the session.
    pub async fn close(self) {
        self.connection.close().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_allowlist_is_the_name_prefix_rule() {
        for name in [
            "inspect_metadata",
            "list_functions",
            "get_callers",
            "discover_project",
            "status",
        ] {
            assert!(is_read_only(name), "{name}");
        }
        for name in ["apply_patch", "write_file", "call_graph", "tasks_run"] {
            assert!(!is_read_only(name), "{name}");
        }
    }
}
