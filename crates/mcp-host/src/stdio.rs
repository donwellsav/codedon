//! The stdio MCP client: `rmcp`'s handshake and tool surface over a child's pipes.
//!
//! One [`StdioConnection`] owns one child and one `rmcp` running service. The engine keeps the
//! fmtmcp sidecar connection for its whole lifetime (not one process per call — the old product
//! spawned per call, research §3.3 defect 7) and calls [`StdioConnection::restart`] after a crash,
//! which returns a typed `tool_protocol_mismatch`/`tool_failed` rather than taking the daemon down.

use std::sync::Arc;
use std::time::Duration;

use rmcp::ServiceExt as _;
use rmcp::model::{
    CallToolRequestParams, CallToolResult, ClientCapabilities, ClientConfig, Implementation,
    JsonObject, ProtocolVersion,
};
use rmcp::service::{RoleClient, RunningService};

use crate::spawn::{Child, ChildSpec};
use crate::{
    DEFAULT_CALL_TIMEOUT, DEFAULT_CONNECT_TIMEOUT, Era, HostError, MAX_RESULT_BYTES,
    MAX_RESULT_TEXT, MAX_TEXT_ITEM, MAX_TOOLS, ServerIdentity, ToolCallResult, ToolInfo, truncate,
};

/// The client handler: an identity plus an era. No roots/sampling/elicitation are advertised: the
/// engine is a tool runner, and advertising a capability it does not implement would be a lie.
#[derive(Debug, Clone)]
pub struct HostClient {
    /// The implementation name sent in the handshake.
    pub name: String,
    /// The implementation version sent in the handshake.
    pub version: String,
    /// The era (protocol version to advertise).
    pub era: Era,
}

impl HostClient {
    /// A handler for one connection.
    #[must_use]
    pub fn new(era: Era) -> Self {
        Self {
            name: "codedon".to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            era,
        }
    }
}

impl rmcp::ClientHandler for HostClient {
    fn get_info(&self) -> ClientConfig {
        let mut config = ClientConfig::new(
            ClientCapabilities::default(),
            Implementation::from_build_env(),
        );
        config.protocol_version = match self.era {
            Era::Legacy => ProtocolVersion::LATEST_WITH_INITIALIZE,
            Era::Modern => ProtocolVersion::LATEST,
        };
        config
    }
}

/// A live stdio MCP connection.
pub struct StdioConnection {
    spec: ChildSpec,
    era: Era,
    /// `Option` so [`Self::restart`] can replace it after closing the old one.
    service: Option<RunningService<RoleClient, HostClient>>,
    identity: ServerIdentity,
    /// The child, kept for its guard. Dropped ⇒ killed.
    child: Child,
}

impl std::fmt::Debug for StdioConnection {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("StdioConnection")
            .field("argv", &self.spec.argv)
            .field("era", &self.era)
            .field("identity", &self.identity)
            .finish_non_exhaustive()
    }
}

impl StdioConnection {
    /// Spawn the child and complete the handshake.
    pub async fn connect(spec: ChildSpec, era: Era) -> Result<Self, HostError> {
        let mut child = Child::spawn(spec.clone())?;
        let (stdout, stdin, stderr) = child.take_pipes()?;
        // The stderr tail is drained in the background: an MCP server's diagnostics must never
        // fill a pipe and deadlock the protocol. It is never parsed, only logged.
        if let Some(stderr) = stderr {
            tokio::spawn(async move {
                let tail = crate::spawn::drain_stderr(stderr, 8 * 1024).await;
                if !tail.trim().is_empty() {
                    tracing::debug!(target: "codedon.mcp_host", tail = %tail, "mcp child stderr");
                }
            });
        }
        let client = HostClient::new(era);
        let service = tokio::time::timeout(DEFAULT_CONNECT_TIMEOUT, client.serve((stdout, stdin)))
            .await
            .map_err(|_| HostError::HandshakeTimeout(DEFAULT_CONNECT_TIMEOUT))?
            .map_err(|error| HostError::Protocol(error.to_string()))?;
        let identity = identity_of(&service, era);
        Ok(Self {
            spec,
            era,
            service: Some(service),
            identity,
            child,
        })
    }

    /// The negotiated server identity.
    #[must_use]
    pub fn identity(&self) -> &ServerIdentity {
        &self.identity
    }

    /// The process id of the sidecar (recorded in `tools_state` and the audit row).
    #[must_use]
    pub fn pid(&self) -> Option<u32> {
        self.child.id()
    }

    /// The argv the child was started with.
    #[must_use]
    pub fn argv(&self) -> &[String] {
        &self.spec.argv
    }

    fn service(&self) -> Result<&RunningService<RoleClient, HostClient>, HostError> {
        self.service.as_ref().ok_or(HostError::Closed)
    }

    /// `tools/list`, capped at [`MAX_TOOLS`] and with each schema truncated.
    pub async fn list_tools(&self) -> Result<Vec<ToolInfo>, HostError> {
        let result = self
            .service()?
            .list_tools(None)
            .await
            .map_err(map_service_error)?;
        let mut tools = Vec::new();
        for tool in result.tools.into_iter().take(MAX_TOOLS) {
            let schema = serde_json::to_string(tool.input_schema.as_ref())
                .ok()
                .map(|schema| truncate(&schema, MAX_TEXT_ITEM));
            tools.push(ToolInfo {
                name: tool.name.to_string(),
                description: tool
                    .description
                    .as_deref()
                    .map(|description| truncate(description, MAX_TEXT_ITEM)),
                input_schema: schema,
            });
        }
        Ok(tools)
    }

    /// `tools/call`, bounded and with the call clock.
    pub async fn call_tool(
        &self,
        name: &str,
        arguments: Option<JsonObject>,
    ) -> Result<ToolCallResult, HostError> {
        self.call_tool_with_timeout(name, arguments, DEFAULT_CALL_TIMEOUT)
            .await
    }

    /// `tools/call` with an explicit clock (convert needs 120 s, a Rust build 1,200 s).
    pub async fn call_tool_with_timeout(
        &self,
        name: &str,
        arguments: Option<JsonObject>,
        timeout: Duration,
    ) -> Result<ToolCallResult, HostError> {
        let mut params = CallToolRequestParams::new(name.to_string());
        if let Some(arguments) = arguments {
            params = params.with_arguments(arguments);
        }
        let result = tokio::time::timeout(timeout, self.service()?.call_tool(params))
            .await
            .map_err(|_| HostError::Timeout(timeout))?
            .map_err(map_service_error)?;
        Ok(bound_result(name, result))
    }

    /// Close the old service and spawn a fresh child with the same spec.
    pub async fn restart(&mut self) -> Result<(), HostError> {
        let spec = self.spec.clone();
        let era = self.era;
        if let Some(service) = self.service.take() {
            service.cancel().await.ok();
        }
        let mut child = Child::spawn(spec)?;
        let (stdout, stdin, stderr) = child.take_pipes()?;
        if let Some(stderr) = stderr {
            tokio::spawn(async move {
                let _ = crate::spawn::drain_stderr(stderr, 8 * 1024).await;
            });
        }
        let client = HostClient::new(era);
        let service = tokio::time::timeout(DEFAULT_CONNECT_TIMEOUT, client.serve((stdout, stdin)))
            .await
            .map_err(|_| HostError::HandshakeTimeout(DEFAULT_CONNECT_TIMEOUT))?
            .map_err(|error| HostError::Protocol(error.to_string()))?;
        self.identity = identity_of(&service, era);
        self.service = Some(service);
        self.child = child;
        Ok(())
    }

    /// True when the child is still running (a quick liveness probe, not a protocol ping).
    pub fn child_running(&mut self) -> bool {
        self.child.is_running()
    }

    /// Close the session and kill the child tree.
    pub async fn close(mut self) {
        if let Some(service) = self.service.take() {
            service.cancel().await.ok();
        }
        self.child.kill();
    }
}

fn identity_of(service: &RunningService<RoleClient, HostClient>, era: Era) -> ServerIdentity {
    let peer = service.peer_info();
    ServerIdentity {
        protocol_version: peer
            .as_ref()
            .map(|info| info.protocol_version.to_string())
            .unwrap_or_else(|| era.version().to_string()),
        name: peer
            .as_ref()
            .and_then(|info| info.server_info.as_ref())
            .map(|server| server.name.clone())
            .filter(|name| !name.is_empty()),
        version: peer
            .as_ref()
            .and_then(|info| info.server_info.as_ref())
            .map(|server| server.version.clone())
            .filter(|version| !version.is_empty()),
        tools: peer
            .as_ref()
            .is_some_and(|info| info.capabilities.tools.is_some()),
    }
}

fn map_service_error(error: rmcp::service::ServiceError) -> HostError {
    use rmcp::service::ServiceError as E;
    match error {
        E::TransportSend(_) | E::TransportClosed => HostError::Closed,
        E::Timeout { timeout } => HostError::Timeout(timeout),
        E::Cancelled { .. } => HostError::Closed,
        other => HostError::Protocol(other.to_string()),
    }
}

/// Bound one `CallToolResult` to the product's caps.
pub(crate) fn bound_result(tool: &str, result: CallToolResult) -> ToolCallResult {
    let mut text = String::new();
    let mut truncated = false;
    let mut items = 0usize;
    for block in &result.content {
        items += 1;
        if let Some(content) = block.as_text() {
            let piece = truncate(&content.text, MAX_TEXT_ITEM);
            if piece.len() < content.text.len() {
                truncated = true;
            }
            if text.len() + piece.len() > MAX_RESULT_TEXT {
                truncated = true;
                break;
            }
            text.push_str(&piece);
        }
    }
    let structured = result.structured_content.filter(|value| {
        serde_json::to_vec(value)
            .map(|bytes| bytes.len() <= MAX_RESULT_BYTES)
            .unwrap_or(false)
    });
    ToolCallResult {
        tool: tool.to_string(),
        is_error: result.is_error.unwrap_or(false),
        text,
        structured,
        content_items: items,
        truncated,
    }
}

/// A `JsonObject` from an arbitrary JSON value (refuses a non-object).
pub fn object_from(value: serde_json::Value) -> Result<JsonObject, HostError> {
    match value {
        serde_json::Value::Object(object) => Ok(object),
        serde_json::Value::Null => Ok(JsonObject::new()),
        _ => Err(HostError::ArgumentsNotObject),
    }
}

/// A cloneable handle around a connection, so the engine can share one sidecar session.
pub type SharedStdio = Arc<tokio::sync::Mutex<StdioConnection>>;
