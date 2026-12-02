//! `codedon-mcp` — the dual-era MCP server (`2026-07-28` + `2025-11-25` and earlier) over `rmcp`.
//!
//! One implementation, two transports (architecture §6.7 / A7):
//!
//! * **stdio** — the thin binary agents spawn (`command: "codedon-mcp"`), configured by
//!   `CODEDON_ENGINE_URL` + a token; it fails closed (exit 3) when there is no engine.
//! * **Streamable HTTP** — the engine mounts [`http_service`] at `POST /v1/mcp` behind its existing
//!   bearer-token and Host/Origin middleware.
//!
//! Both serve the same [`server::CodedonMcp`], whose handlers are `/v1` API calls. The tool surface
//! is a contract ([`server::TOOL_NAMES`], [`server::tool_surface_digest`]); tools that cannot be
//! honoured are not listed ([`server::UNDECLARED`] says why).

pub mod client;
pub mod server;
pub mod verify;

pub use client::{ClientError, EngineClient};
pub use server::{
    CodedonMcp, INSTRUCTIONS_VERSION, RESOURCE_COUNT, TEMPLATE_COUNT, TOOL_NAMES, UNDECLARED,
    tool_surface_digest,
};
pub use verify::{VerifyError, verify_stdio};

/// Why the stdio server could not start.
#[derive(Debug, thiserror::Error)]
pub enum ServeError {
    /// The engine client configuration is invalid (the binary exits 3).
    #[error("{0}")]
    Client(#[from] ClientError),
    /// The MCP transport failed.
    #[error("the MCP stdio transport failed: {0}")]
    Transport(#[from] std::io::Error),
    /// The server loop ended with a protocol error.
    #[error("the MCP server stopped: {0}")]
    Server(String),
}

/// Serve MCP over stdio until the client closes the connection (the binary's whole job).
pub async fn serve_stdio(client: EngineClient) -> Result<(), ServeError> {
    use rmcp::ServiceExt as _;
    let service = CodedonMcp::new(client)
        .serve(rmcp::transport::stdio())
        .await
        .map_err(|error| ServeError::Server(error.to_string()))?;
    service
        .waiting()
        .await
        .map_err(|error| ServeError::Server(error.to_string()))?;
    Ok(())
}

/// The concrete Streamable HTTP service type the engine stores and mounts.
///
/// The engine depends on this alias instead of `rmcp` directly: one crate owns the transport
/// type, so an `rmcp` upgrade cannot change two crates' type signatures independently.
pub type HttpService = rmcp::transport::streamable_http_server::tower::StreamableHttpService<
    CodedonMcp,
    rmcp::transport::streamable_http_server::session::local::LocalSessionManager,
>;

/// Build the Streamable HTTP tower service the engine mounts at `/v1/mcp`.
///
/// `legacy_session_mode` stays ON: a pre-`2026-07-28` client that expects an `Mcp-Session-Id` gets
/// one, while modern clients are served statelessly regardless (research §6.3).
#[must_use]
pub fn http_service(
    client: EngineClient,
    cancel: tokio_util::sync::CancellationToken,
) -> HttpService {
    use rmcp::transport::streamable_http_server::tower::{
        StreamableHttpServerConfig, StreamableHttpService,
    };
    StreamableHttpService::new(
        move || Ok(CodedonMcp::new(client.clone())),
        Default::default(),
        StreamableHttpServerConfig::default()
            .with_legacy_session_mode(true)
            .with_sse_keep_alive(None)
            .with_cancellation_token(cancel),
    )
}
