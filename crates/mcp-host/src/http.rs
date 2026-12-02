//! A first-party hyper backend for `rmcp`'s streamable HTTP client.
//!
//! REA is an MCP server reached over `http://127.0.0.1:<port>/mcp`. The SDK's streamable HTTP
//! client is backend-agnostic; this module implements [`StreamableHttpClient`] with hyper, so the
//! dependency graph gains **no reqwest, no rustls and no TLS surface** (research §6.2). A
//! non-loopback URL is refused in [`LoopbackBackend::new`] *before any socket is opened*.
//!
//! ## What is implemented
//!
//! * `post_message`: one POST per JSON-RPC message with `accept: application/json, text/event-stream`.
//!   A JSON body becomes [`StreamableHttpPostResponse::Json`]; an SSE body becomes a stream (the
//!   stateless-era replies arrive as a single SSE event); 202 becomes `Accepted`.
//! * `delete_session`: DELETE with the session header (404 ⇒ `SessionExpired`).
//! * `get_stream`: a GET SSE stream when the server offers one; a server that answers 405 is
//!   `ServerDoesNotSupportSse`, which the SDK treats as "no server-initiated messages" rather than
//!   a fatal error.
//!
//! A fresh loopback TCP connection per request is deliberate: the transport has no connection pool,
//! loopback connect is microseconds, and it keeps the backend ~200 lines with no idle-connection
//! state to leak.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use futures::stream::BoxStream;
use http::{HeaderName, HeaderValue, Method, Request, StatusCode};
use http_body_util::{BodyExt as _, Full};
use hyper::body::Incoming;
use hyper_util::rt::TokioIo;
use rmcp::ServiceExt as _;
use rmcp::model::{ClientJsonRpcMessage, JsonObject, ServerJsonRpcMessage};
use rmcp::service::{RoleClient, RunningService};
use sse_stream::{Sse, SseStream};
use tokio::net::TcpStream;

use rmcp::transport::streamable_http_client::{
    AuthRequiredError, HttpStatusError, InsufficientScopeError, StreamableHttpClient,
    StreamableHttpClientTransport, StreamableHttpClientTransportConfig, StreamableHttpError,
    StreamableHttpPostResponse, StreamableHttpResponseLimits,
};

use crate::stdio::HostClient;
use crate::{
    DEFAULT_CONNECT_TIMEOUT, Era, HostError, MAX_TOOLS, ServerIdentity, ToolCallResult, ToolInfo,
    truncate,
};

/// The default HTTP body cap for one JSON reply (16 MiB, the SDK's default posture).
pub const MAX_JSON_BODY: usize = 16 * 1024 * 1024;

/// Validate that `url` is a loopback `http://` MCP endpoint, and return `(host, port, path)`.
///
/// `https` is refused: the product's loopback endpoints are plain HTTP by construction and TLS would
/// add a certificate story the engine does not have.
pub fn loopback_target(url: &str) -> Result<(String, u16, String), HostError> {
    let uri: http::Uri = url
        .parse()
        .map_err(|_| HostError::LoopbackRequired(url.to_string()))?;
    if uri.scheme_str() != Some("http") {
        return Err(HostError::LoopbackRequired(url.to_string()));
    }
    // `http::Uri` keeps IPv6 literals bracketed (`[::1]`); the socket needs them unwrapped.
    let host = uri
        .host()
        .ok_or_else(|| HostError::LoopbackRequired(url.to_string()))?
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_string();
    let loopback = matches!(host.as_str(), "127.0.0.1" | "::1" | "localhost");
    if !loopback {
        return Err(HostError::LoopbackRequired(url.to_string()));
    }
    let port = uri.port_u16().unwrap_or(80);
    let path = if uri.path().is_empty() {
        "/mcp".to_string()
    } else {
        uri.path().to_string()
    };
    Ok((host, port, path))
}

/// The hyper-backed [`StreamableHttpClient`].
#[derive(Clone, Debug)]
pub struct LoopbackBackend {
    url: Arc<str>,
    host: Arc<str>,
    port: u16,
    path: Arc<str>,
    auth: Option<Arc<str>>,
    max_json_body: usize,
}

/// Why the loopback HTTP backend could not complete a request.
#[derive(Debug, thiserror::Error)]
pub enum BackendError {
    /// The loopback connection failed.
    #[error("connect failed: {0}")]
    Connect(String),
    /// The request could not be sent or its reply read.
    #[error("request failed: {0}")]
    Request(String),
    /// The reply body was not valid for its content type.
    #[error("unsupported reply: {0}")]
    Unsupported(String),
}

impl LoopbackBackend {
    /// Build a backend for a validated loopback URL.
    pub fn new(url: &str, auth: Option<String>) -> Result<Self, HostError> {
        let (host, port, path) = loopback_target(url)?;
        Ok(Self {
            url: Arc::from(url),
            host: Arc::from(host.as_str()),
            port,
            path: Arc::from(path.as_str()),
            auth: auth.map(|value| Arc::from(value.as_str())),
            max_json_body: MAX_JSON_BODY,
        })
    }

    /// The URL this backend talks to.
    #[must_use]
    pub fn url(&self) -> &str {
        &self.url
    }

    async fn send(
        &self,
        method: Method,
        headers: Vec<(HeaderName, HeaderValue)>,
        body: Option<Bytes>,
    ) -> Result<hyper::Response<Incoming>, StreamableHttpError<BackendError>> {
        let stream = TcpStream::connect((self.host.as_ref(), self.port))
            .await
            .map_err(|error| {
                StreamableHttpError::Client(BackendError::Connect(format!(
                    "{}:{}: {error}",
                    self.host, self.port
                )))
            })?;
        let io = TokioIo::new(stream);
        let (mut sender, connection) =
            hyper::client::conn::http1::handshake(io)
                .await
                .map_err(|error| {
                    StreamableHttpError::Client(BackendError::Connect(error.to_string()))
                })?;
        tokio::spawn(async move {
            // The connection future ends when the socket closes; its error is the response's.
            let _ = connection.await;
        });
        let uri = if self.path.as_ref().is_empty() {
            format!("http://{}:{}/", self.host, self.port)
        } else {
            format!("http://{}:{}{}", self.host, self.port, self.path)
        };
        let mut builder = Request::builder()
            .method(method)
            .uri(uri)
            .header("content-type", "application/json");
        for (name, value) in &headers {
            builder = builder.header(name, value);
        }
        let request = builder
            .body(Full::new(body.unwrap_or_default()))
            .map_err(|error| {
                StreamableHttpError::Client(BackendError::Request(error.to_string()))
            })?;
        sender
            .send_request(request)
            .await
            .map_err(|error| StreamableHttpError::Client(BackendError::Request(error.to_string())))
    }

    fn base_headers(
        &self,
        session_id: Option<&Arc<str>>,
        auth_header: &Option<String>,
        custom: &HashMap<HeaderName, HeaderValue>,
    ) -> Vec<(HeaderName, HeaderValue)> {
        let mut headers: Vec<(HeaderName, HeaderValue)> = Vec::new();
        headers.push((
            HeaderName::from_static("accept"),
            HeaderValue::from_static("application/json, text/event-stream"),
        ));
        if let Some(session) = session_id
            && let Ok(value) = HeaderValue::from_str(session)
        {
            headers.push((HeaderName::from_static("mcp-session-id"), value));
        }
        let auth_value: Option<&str> = auth_header.as_deref().or(self.auth.as_deref());
        if let Some(auth) = auth_value {
            // The caller passes a complete header value (`Bearer …`); never a bare token.
            if let Ok(value) = HeaderValue::from_str(auth) {
                headers.push((HeaderName::from_static("authorization"), value));
            }
        }
        for (name, value) in custom {
            headers.push((name.clone(), value.clone()));
        }
        headers
    }
}

fn status_error(status: StatusCode, www: Option<String>) -> StreamableHttpError<BackendError> {
    match status {
        StatusCode::UNAUTHORIZED => StreamableHttpError::AuthRequired(AuthRequiredError::new(
            www.unwrap_or_else(|| "authorization required".to_string()),
        )),
        StatusCode::FORBIDDEN => StreamableHttpError::InsufficientScope(
            InsufficientScopeError::new(www.unwrap_or_default(), None),
        ),
        StatusCode::NOT_FOUND => StreamableHttpError::SessionExpired,
        other => StreamableHttpError::HttpStatus(HttpStatusError::new(other.as_u16(), None)),
    }
}

impl StreamableHttpClient for LoopbackBackend {
    type Error = BackendError;

    async fn post_message(
        &self,
        _uri: Arc<str>,
        message: ClientJsonRpcMessage,
        session_id: Option<Arc<str>>,
        auth_header: Option<String>,
        custom_headers: HashMap<HeaderName, HeaderValue>,
    ) -> Result<StreamableHttpPostResponse, StreamableHttpError<Self::Error>> {
        let body = serde_json::to_vec(&message)?;
        let headers = self.base_headers(session_id.as_ref(), &auth_header, &custom_headers);
        let response = self
            .send(Method::POST, headers, Some(Bytes::from(body)))
            .await?;
        let status = response.status();
        let session = response
            .headers()
            .get("mcp-session-id")
            .and_then(|value| value.to_str().ok())
            .map(str::to_string);
        if status == StatusCode::ACCEPTED {
            return Ok(StreamableHttpPostResponse::Accepted);
        }
        if !status.is_success() {
            let www = response
                .headers()
                .get("www-authenticate")
                .and_then(|value| value.to_str().ok())
                .map(str::to_string);
            return Err(status_error(status, www));
        }
        let content_type = response
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
            .to_string();
        if content_type.starts_with("text/event-stream") {
            let stream = SseStream::new(response.into_body());
            return Ok(StreamableHttpPostResponse::Sse(Box::pin(stream), session));
        }
        let body = http_body_util::Limited::new(response.into_body(), self.max_json_body)
            .collect()
            .await
            .map_err(|error| StreamableHttpError::Client(BackendError::Request(error.to_string())))?
            .to_bytes();
        let message: ServerJsonRpcMessage = serde_json::from_slice(&body)?;
        Ok(StreamableHttpPostResponse::Json(message, session))
    }

    async fn post_message_with_response_limits(
        &self,
        uri: Arc<str>,
        message: ClientJsonRpcMessage,
        session_id: Option<Arc<str>>,
        auth_header: Option<String>,
        custom_headers: HashMap<HeaderName, HeaderValue>,
        limits: StreamableHttpResponseLimits,
    ) -> Result<StreamableHttpPostResponse, StreamableHttpError<Self::Error>> {
        // The backend's body cap is fixed at construction; the per-call JSON limit is honoured by
        // refusing a message whose declared limit is smaller than what arrives.
        let body = serde_json::to_vec(&message)?;
        let headers = self.base_headers(session_id.as_ref(), &auth_header, &custom_headers);
        let response = self
            .send(Method::POST, headers, Some(Bytes::from(body)))
            .await?;
        let status = response.status();
        let session = response
            .headers()
            .get("mcp-session-id")
            .and_then(|value| value.to_str().ok())
            .map(str::to_string);
        if status == StatusCode::ACCEPTED {
            return Ok(StreamableHttpPostResponse::Accepted);
        }
        if !status.is_success() {
            let www = response
                .headers()
                .get("www-authenticate")
                .and_then(|value| value.to_str().ok())
                .map(str::to_string);
            return Err(status_error(status, www));
        }
        let content_type = response
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
            .to_string();
        if content_type.starts_with("text/event-stream") {
            let stream = SseStream::new(response.into_body());
            return Ok(StreamableHttpPostResponse::Sse(Box::pin(stream), session));
        }
        let cap = limits.max_json_response_size.max(1);
        let body = http_body_util::Limited::new(response.into_body(), cap)
            .collect()
            .await
            .map_err(|_| StreamableHttpError::ResponseBodyTooLarge { max_size: cap })?
            .to_bytes();
        let message: ServerJsonRpcMessage = serde_json::from_slice(&body)?;
        let _ = uri;
        Ok(StreamableHttpPostResponse::Json(message, session))
    }

    async fn delete_session(
        &self,
        _uri: Arc<str>,
        session_id: Arc<str>,
        auth_header: Option<String>,
        custom_headers: HashMap<HeaderName, HeaderValue>,
    ) -> Result<(), StreamableHttpError<Self::Error>> {
        let headers = self.base_headers(Some(&session_id), &auth_header, &custom_headers);
        let response = self.send(Method::DELETE, headers, None).await?;
        match response.status() {
            status if status.is_success() => Ok(()),
            StatusCode::METHOD_NOT_ALLOWED => {
                Err(StreamableHttpError::ServerDoesNotSupportDeleteSession)
            }
            StatusCode::NOT_FOUND => Err(StreamableHttpError::SessionExpired),
            other => Err(status_error(other, None)),
        }
    }

    async fn get_stream(
        &self,
        _uri: Arc<str>,
        session_id: Option<Arc<str>>,
        _last_event_id: Option<String>,
        auth_header: Option<String>,
        custom_headers: HashMap<HeaderName, HeaderValue>,
    ) -> Result<BoxStream<'static, Result<Sse, sse_stream::Error>>, StreamableHttpError<Self::Error>>
    {
        let headers = self.base_headers(session_id.as_ref(), &auth_header, &custom_headers);
        let response = self.send(Method::GET, headers, None).await?;
        match response.status() {
            status if status.is_success() => {
                let stream = SseStream::new(response.into_body());
                Ok(Box::pin(stream))
            }
            StatusCode::METHOD_NOT_ALLOWED => Err(StreamableHttpError::ServerDoesNotSupportSse),
            StatusCode::NOT_FOUND => Err(StreamableHttpError::SessionExpired),
            other => Err(status_error(other, None)),
        }
    }
}

/// A live streamable-HTTP MCP connection.
pub struct HttpConnection {
    service: Option<RunningService<RoleClient, HostClient>>,
    url: String,
    identity: ServerIdentity,
}

impl std::fmt::Debug for HttpConnection {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("HttpConnection")
            .field("url", &self.url)
            .field("identity", &self.identity)
            .finish_non_exhaustive()
    }
}

impl HttpConnection {
    /// Validate the URL, open the transport and complete the handshake.
    pub async fn connect(
        url: &str,
        token: Option<&str>,
        era: Era,
        timeout: Duration,
    ) -> Result<Self, HostError> {
        let auth = token.map(|token| format!("Bearer {token}"));
        // The backend validates loopback *before* a socket exists.
        let backend = LoopbackBackend::new(url, auth.clone())?;
        let mut config = StreamableHttpClientTransportConfig::with_uri(url);
        if let Some(auth) = auth {
            config = config.auth_header(auth);
        }
        let transport = StreamableHttpClientTransport::with_client(backend, config);
        let client = HostClient::new(era);
        let service = tokio::time::timeout(timeout, client.serve(transport))
            .await
            .map_err(|_| HostError::HandshakeTimeout(timeout))?
            .map_err(|error| classify_handshake_error(&error.to_string()))?;
        let peer = service.peer_info();
        let identity = ServerIdentity {
            protocol_version: peer
                .as_ref()
                .map(|info| info.protocol_version.to_string())
                .unwrap_or_else(|| era.version().to_string()),
            name: peer
                .as_ref()
                .and_then(|info| info.server_info.as_ref())
                .map(|server| server.name.clone()),
            version: peer
                .as_ref()
                .and_then(|info| info.server_info.as_ref())
                .map(|server| server.version.clone()),
            tools: peer
                .as_ref()
                .is_some_and(|info| info.capabilities.tools.is_some()),
        };
        Ok(Self {
            service: Some(service),
            url: url.to_string(),
            identity,
        })
    }

    /// The endpoint.
    #[must_use]
    pub fn url(&self) -> &str {
        &self.url
    }

    /// The negotiated identity.
    #[must_use]
    pub fn identity(&self) -> &ServerIdentity {
        &self.identity
    }

    fn service(&self) -> Result<&RunningService<RoleClient, HostClient>, HostError> {
        self.service.as_ref().ok_or(HostError::Closed)
    }

    /// `tools/list`, capped.
    pub async fn list_tools(&self) -> Result<Vec<ToolInfo>, HostError> {
        let result = self
            .service()?
            .list_tools(None)
            .await
            .map_err(|error| map_service_error(&error))?;
        let mut tools = Vec::new();
        for tool in result.tools.into_iter().take(MAX_TOOLS) {
            tools.push(ToolInfo {
                name: tool.name.to_string(),
                description: tool
                    .description
                    .as_deref()
                    .map(|description| truncate(description, 64 * 1024)),
                input_schema: serde_json::to_string(tool.input_schema.as_ref())
                    .ok()
                    .map(|schema| truncate(&schema, 8 * 1024)),
            });
        }
        Ok(tools)
    }

    /// `tools/call` with the product's clock and caps.
    pub async fn call_tool(
        &self,
        name: &str,
        arguments: Option<JsonObject>,
        timeout: Duration,
    ) -> Result<ToolCallResult, HostError> {
        let mut params = rmcp::model::CallToolRequestParams::new(name.to_string());
        if let Some(arguments) = arguments {
            params = params.with_arguments(arguments);
        }
        let result = tokio::time::timeout(timeout, self.service()?.call_tool(params))
            .await
            .map_err(|_| HostError::Timeout(timeout))?
            .map_err(|error| map_service_error(&error))?;
        Ok(crate::stdio::bound_result(name, result))
    }

    /// Close the session.
    pub async fn close(mut self) {
        if let Some(service) = self.service.take() {
            service.cancel().await.ok();
        }
    }
}

fn classify_handshake_error(message: &str) -> HostError {
    let lower = message.to_lowercase();
    if lower.contains("401")
        || lower.contains("403")
        || lower.contains("unauthorized")
        || lower.contains("insufficient")
        || lower.contains("auth")
    {
        HostError::Unauthorized(message.to_string())
    } else if lower.contains("refused")
        || lower.contains("connect")
        || lower.contains("unreachable")
    {
        HostError::Unreachable(message.to_string())
    } else {
        HostError::Protocol(message.to_string())
    }
}

fn map_service_error(error: &rmcp::service::ServiceError) -> HostError {
    use rmcp::service::ServiceError as E;
    match error {
        E::TransportSend(_) | E::TransportClosed => HostError::Closed,
        E::Timeout { timeout } => HostError::Timeout(*timeout),
        E::Cancelled { .. } => HostError::Closed,
        other => HostError::Protocol(other.to_string()),
    }
}

/// The handshake budget the engine uses for a REA probe.
pub const PROBE_TIMEOUT: Duration = DEFAULT_CONNECT_TIMEOUT;
