//! `/v1/mcp` (schema revision 6): the Streamable HTTP mount and its measured verify row.
//!
//! Two routes, one implementation:
//!
//! * `GET /v1/mcp` — the status row (the UI's MCP card): tool count + digest, resource/template
//!   counts and the deliberate refusals. It never starts the server.
//! * `POST /v1/mcp` — the MCP Streamable HTTP transport itself. The body is MCP JSON-RPC framed by
//!   `rmcp`, not one of this contract's types; the route is mounted **inside** the authenticated
//!   router, so a request reaches `rmcp` only after host/token/contract/CSRF passed. (A real MCP
//!   client must therefore send `Authorization: Bearer <token>` and `x-codedon-contract: v1`; the
//!   shell's MCP setup and `docs/scaffold-step10-evidence.md` say so.)
//! * `POST /v1/mcp/verify` — spawn the **real** stdio binary, round-trip both eras and report the
//!   counts/digest/latency. "The server loads" is measured, not promised.
//!
//! The legacy `Mcp-Session-Id` mode stays on in the service factory
//! ([`codedon_mcp::http_service`], research §6.3); modern clients are served statelessly.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Request, State};
use axum::http::{Method, StatusCode};
use axum::response::{IntoResponse, Response};
use codedon_api::{ErrorCode, McpStatusResponse};
use tower::ServiceExt as _;

use crate::http::AppState;
use crate::http::error;

/// The mount path (GET status, POST transport).
pub const MCP_PATH: &str = "/v1/mcp";
/// The verify route.
pub const MCP_VERIFY_PATH: &str = "/v1/mcp/verify";

/// The stdio binary override (the same convention as the rest of the shell-side binaries).
pub const MCP_BIN_ENV: &str = "CODEDON_MCP_BIN";

/// How long the verify round trip may take.
const VERIFY_TIMEOUT: Duration = Duration::from_secs(20);

/// The installed MCP mount: the rmcp service plus its status row.
///
/// The service is cloneable and stateless per call (`rmcp` owns the session map); it is built once
/// at engine start so the tool digest and the service cannot disagree.
pub struct McpMount {
    service: codedon_mcp::HttpService,
    status: McpStatusResponse,
}

impl std::fmt::Debug for McpMount {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("McpMount")
            .field("status", &self.status)
            .finish_non_exhaustive()
    }
}

impl McpMount {
    /// Build the mount for this engine run (loopback URL + this run's bearer token).
    #[must_use]
    pub fn new(port: u16, token_hex: String, cancel: tokio_util::sync::CancellationToken) -> Self {
        let client = codedon_mcp::EngineClient::new("127.0.0.1", port, token_hex);
        let service = codedon_mcp::http_service(client, cancel);
        let digest = codedon_mcp::tool_surface_digest();
        let (resources, templates) = resource_counts();
        Self {
            service,
            status: McpStatusResponse {
                mounted: true,
                endpoint: MCP_PATH.to_string(),
                tool_digest: digest.digest,
                tools: digest.count,
                resources,
                templates,
                refusals: codedon_mcp::UNDECLARED
                    .iter()
                    .map(|(group, reason)| format!("{group}: {reason}"))
                    .collect(),
            },
        }
    }

    /// The status row (cloned for the wire).
    #[must_use]
    pub fn status(&self) -> McpStatusResponse {
        self.status.clone()
    }

    /// The transport service (cloned per request; `rmcp` owns the session map).
    #[must_use]
    pub fn service(&self) -> &codedon_mcp::HttpService {
        &self.service
    }
}

/// The static resource and template counts the server advertises.
///
/// Kept in the engine because the counts are part of the status row the UI reads before any MCP
/// request; the MCP crate's tests pin that the server advertises the same numbers.
fn resource_counts() -> (u32, u32) {
    (codedon_mcp::RESOURCE_COUNT, codedon_mcp::TEMPLATE_COUNT)
}

/// `GET /v1/mcp` — the status row.
pub async fn status(State(state): State<Arc<AppState>>) -> Response {
    error::json_response(StatusCode::OK, &state.mcp.status())
}

/// `POST /v1/mcp` — hand the request to the rmcp Streamable HTTP service.
///
/// The service's response body is a `http_body_util::BoxBody`; it is adapted to axum's body here so
/// the rmcp transport stays an implementation detail of `codedon-mcp`.
pub async fn rpc(State(state): State<Arc<AppState>>, request: Request) -> Response {
    if request.method() == Method::GET {
        return status(State(state)).await;
    }
    let service = state.mcp.service().clone();
    match service.oneshot(request).await {
        Ok(response) => response.map(axum::body::Body::new).into_response(),
        Err(error) => {
            // `rmcp`'s service error is `Infallible`, so this arm is unreachable by type; keep a
            // typed fallback rather than an `unwrap`.
            error::error_response(
                ErrorCode::McpUnavailable,
                format!("the MCP transport failed: {error}"),
            )
        }
    }
}

/// `POST /v1/mcp/verify` — spawn the real binary and report what it answered.
pub async fn verify(State(state): State<Arc<AppState>>) -> Response {
    let Some(binary) = resolve_mcp_binary() else {
        return error::error_response(
            ErrorCode::McpUnavailable,
            format!(
                "no codedon-mcp binary found: set {MCP_BIN_ENV}, place it next to codedond, or \
                 put it on PATH"
            ),
        );
    };
    let envs = vec![
        (
            "CODEDON_ENGINE_URL".to_string(),
            format!("http://127.0.0.1:{}", state.port),
        ),
        ("CODEDON_ENGINE_TOKEN".to_string(), state.token.to_hex()),
    ];
    let result = tokio::task::spawn_blocking(move || {
        codedon_mcp::verify_stdio(&binary, &envs, VERIFY_TIMEOUT)
    })
    .await;
    match result {
        Ok(Ok(response)) => error::json_response(StatusCode::OK, &response),
        Ok(Err(failure)) => error::error_response(
            ErrorCode::McpUnavailable,
            format!("the MCP server did not round-trip: {failure}"),
        ),
        Err(join_error) => error::error_response(
            ErrorCode::Internal,
            format!("the MCP verify task panicked: {join_error}"),
        ),
    }
}

/// Resolve the stdio binary: explicit override, sibling of `codedond`, then PATH.
///
/// The phase B8.8 MCP wiring route renders the same command an external agent should spawn, so it
/// reads this one resolution instead of inventing a second rule.
pub(crate) fn resolved_stdio_command() -> Option<PathBuf> {
    resolve_mcp_binary()
}

fn resolve_mcp_binary() -> Option<PathBuf> {
    let file = if cfg!(windows) {
        "codedon-mcp.exe"
    } else {
        "codedon-mcp"
    };
    if let Some(path) = std::env::var_os(MCP_BIN_ENV) {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    if let Ok(executable) = std::env::current_exe()
        && let Some(directory) = executable.parent()
    {
        let sibling = directory.join(file);
        if sibling.is_file() {
            return Some(sibling);
        }
    }
    let path = std::env::var_os("PATH")?;
    for directory in std::env::split_paths(&path) {
        let candidate = directory.join(file);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use codedon_api::ROUTES;

    #[test]
    fn the_mcp_routes_are_in_the_contract_table() {
        for path in [super::MCP_PATH, super::MCP_VERIFY_PATH] {
            assert!(
                ROUTES.iter().any(|route| route.path == path),
                "{path} is not a contract route"
            );
        }
    }

    #[test]
    fn the_status_row_reports_the_real_counts() {
        // The digest and count come from the MCP crate; the resource/template counts are pinned by
        // `cargo test -p codedon-mcp`. This asserts the two do not drift from the status contract.
        let digest = codedon_mcp::tool_surface_digest();
        assert_eq!(
            digest.count, 62,
            "21 core + 11 library + 5 scaffold/vend/repo (B8.7) + 8 fmt/extras/repo-index (B1b) + \
             7 terminal control (revision 14) + 10 computer use (revision 22)"
        );
        assert_eq!(super::resource_counts(), (7, 7));
    }
}
