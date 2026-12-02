//! A tiny blocking HTTP/1.1 client for the loopback API.
//!
//! The engine's own CLI (`status`, `stop`, `doctor`) and the real-binary integration gate need to
//! speak HTTP/1.1 to `127.0.0.1:<port>` with a bearer token and a contract header. That is a few
//! hundred bytes of request framing, so this module writes it directly on `std::net::TcpStream`
//! rather than linking a full HTTP client into the daemon's dependency budget (the Tauri shell will
//! use `reqwest` in step 6; the *engine* has no business shipping one).
//!
//! Deliberate limits, which are safe because the peer is our own server on loopback:
//!
//! - one request per connection, `Connection: close`, then read to EOF — no pooling, no keep-alive
//!   state, no pipelining;
//! - `Content-Length`, `Transfer-Encoding: chunked` and read-to-EOF bodies are understood; anything
//!   else is a protocol error;
//! - an overall deadline bounds connect + write + read (`connect_timeout` plus socket timeouts plus
//!   an explicit read loop deadline), so `codedond status` cannot hang a shell.
//!
//! This client sends `Host: 127.0.0.1:<port>` and never an `Origin` header, exactly like the future
//! Tauri engine client: the CSRF rule's "neither header" case is the normal case for same-user tools.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use codedon_api::{
    ApiErrorBody, CONTRACT_HEADER, CONTRACT_VERSION, ErrorCode, HealthResponse, ShutdownResponse,
};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::AUTHORIZATION_HEADER;
use crate::record::EngineRecord;
use crate::token::{self, SecretToken};

/// The default timeout for one CLI request.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(2);

/// A request to the engine.
#[derive(Debug, Clone)]
pub struct HttpRequest {
    /// `GET`, `POST`, …
    pub method: String,
    /// The path, always beginning with `/v1/`.
    pub path: String,
    /// Extra headers, in order. Default headers (`Host`, `User-Agent`, `Accept`, `Connection`,
    /// `Content-Length`) are added unless present here.
    pub headers: Vec<(String, String)>,
    /// The body bytes.
    pub body: Vec<u8>,
}

impl HttpRequest {
    /// A `GET` request.
    #[must_use]
    pub fn get(path: impl Into<String>) -> Self {
        Self {
            method: "GET".to_string(),
            path: path.into(),
            headers: Vec::new(),
            body: Vec::new(),
        }
    }

    /// A `POST` request.
    #[must_use]
    pub fn post(path: impl Into<String>) -> Self {
        Self {
            method: "POST".to_string(),
            path: path.into(),
            headers: Vec::new(),
            body: Vec::new(),
        }
    }

    /// Add (or replace) a header.
    #[must_use]
    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        let name = name.into();
        let value = value.into();
        self.headers
            .retain(|(existing, _)| !existing.eq_ignore_ascii_case(&name));
        self.headers.push((name, value));
        self
    }

    /// Set the body.
    #[must_use]
    pub fn with_body(mut self, body: impl Into<Vec<u8>>) -> Self {
        self.body = body.into();
        self
    }

    /// The `Host` header value, if the caller set one.
    fn explicit_host(&self) -> Option<&str> {
        self.headers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("host"))
            .map(|(_, value)| value.as_str())
    }
}

/// A response from the engine.
#[derive(Debug, Clone)]
pub struct HttpResponse {
    /// The HTTP status code.
    pub status: u16,
    /// The response headers (lower-cased names).
    pub headers: Vec<(String, String)>,
    /// The response body.
    pub body: Vec<u8>,
}

impl HttpResponse {
    /// True for 2xx.
    #[must_use]
    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// Parse the body as JSON.
    pub fn json<T: DeserializeOwned>(&self) -> Result<T, ClientError> {
        serde_json::from_slice(&self.body).map_err(|error| ClientError::Json {
            message: error.to_string(),
        })
    }

    /// Parse the standard error envelope, when the body carries one.
    #[must_use]
    pub fn api_error(&self) -> Option<ApiErrorBody> {
        serde_json::from_slice(&self.body).ok()
    }

    /// The body as lossy UTF-8 (for an error message).
    #[must_use]
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).to_string()
    }
}

/// Send one request to `127.0.0.1:` `port` and read the whole response.
///
/// This is the low-level entry point the gate uses to send deliberately wrong headers; the engine's
/// CLI uses [`EngineClient`], which adds the standard headers.
pub fn send(
    port: u16,
    request: &HttpRequest,
    timeout: Duration,
) -> Result<HttpResponse, ClientError> {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let deadline = Instant::now() + timeout;
    let mut stream = TcpStream::connect_timeout(&address, timeout).map_err(|source| {
        if source.kind() == std::io::ErrorKind::TimedOut {
            ClientError::Timeout { port, timeout }
        } else {
            ClientError::Connect { port, source }
        }
    })?;
    stream
        .set_read_timeout(Some(timeout))
        .and_then(|()| stream.set_write_timeout(Some(timeout)))
        .map_err(|source| ClientError::Io { source })?;

    let host = request
        .explicit_host()
        .map_or_else(|| format!("127.0.0.1:{port}"), str::to_string);
    let mut head = format!(
        "{} {} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: codedond/{}\r\nAccept: application/json\r\nConnection: close\r\n",
        request.method,
        request.path,
        crate::engine_version()
    );
    for (name, value) in &request.headers {
        if !name.eq_ignore_ascii_case("host")
            && !name.eq_ignore_ascii_case("content-length")
            && !name.eq_ignore_ascii_case("connection")
        {
            head.push_str(&format!("{name}: {value}\r\n"));
        }
    }
    if !request.body.is_empty() {
        head.push_str(&format!("Content-Length: {}\r\n", request.body.len()));
    }
    head.push_str("\r\n");

    stream
        .write_all(head.as_bytes())
        .and_then(|()| stream.write_all(&request.body))
        .and_then(|()| stream.flush())
        .map_err(|source| ClientError::Io { source })?;

    let raw = read_to_eof(&mut stream, deadline, timeout)?;
    parse_response(&raw)
}

fn read_to_eof(
    stream: &mut TcpStream,
    deadline: Instant,
    timeout: Duration,
) -> Result<Vec<u8>, ClientError> {
    let mut raw = Vec::new();
    let mut chunk = [0_u8; 8192];
    loop {
        if Instant::now() >= deadline {
            return Err(ClientError::Timeout { port: 0, timeout });
        }
        match stream.read(&mut chunk) {
            Ok(0) => return Ok(raw),
            Ok(read) => raw.extend_from_slice(&chunk[..read]),
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                return Err(ClientError::Timeout { port: 0, timeout });
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(source) => return Err(ClientError::Io { source }),
        }
    }
}

/// Parse an HTTP/1.1 response from its raw bytes.
fn parse_response(raw: &[u8]) -> Result<HttpResponse, ClientError> {
    let split = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .ok_or_else(|| ClientError::Protocol {
            message: "the response has no header terminator".to_string(),
        })?;
    let head = std::str::from_utf8(&raw[..split]).map_err(|_| ClientError::Protocol {
        message: "the response head is not UTF-8".to_string(),
    })?;
    let mut lines = head.split("\r\n");
    let status_line = lines.next().unwrap_or_default();
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| ClientError::Protocol {
            message: format!("malformed status line {status_line:?}"),
        })?;
    let mut headers: Vec<(String, String)> = Vec::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.push((name.trim().to_ascii_lowercase(), value.trim().to_string()));
        }
    }
    let body_start = split + 4;
    let mut body = raw[body_start..].to_vec();

    let header_value = |name: &str| {
        headers
            .iter()
            .find(|(header, _)| header == name)
            .map(|(_, value)| value.as_str())
    };
    if header_value("transfer-encoding").is_some_and(|value| value.contains("chunked")) {
        body = decode_chunked(&body)?;
    } else if let Some(length) =
        header_value("content-length").and_then(|v| v.parse::<usize>().ok())
        && body.len() > length
    {
        body.truncate(length);
    }
    Ok(HttpResponse {
        status,
        headers,
        body,
    })
}

fn decode_chunked(mut raw: &[u8]) -> Result<Vec<u8>, ClientError> {
    let mut decoded = Vec::new();
    loop {
        let line_end = raw
            .windows(2)
            .position(|window| window == b"\r\n")
            .ok_or_else(|| ClientError::Protocol {
                message: "truncated chunk size".to_string(),
            })?;
        let size_text =
            std::str::from_utf8(&raw[..line_end]).map_err(|_| ClientError::Protocol {
                message: "chunk size is not ASCII".to_string(),
            })?;
        let size = usize::from_str_radix(size_text.split(';').next().unwrap_or("0").trim(), 16)
            .map_err(|_| ClientError::Protocol {
                message: format!("malformed chunk size {size_text:?}"),
            })?;
        raw = &raw[line_end + 2..];
        if size == 0 {
            return Ok(decoded);
        }
        if raw.len() < size {
            return Err(ClientError::Protocol {
                message: "truncated chunk body".to_string(),
            });
        }
        decoded.extend_from_slice(&raw[..size]);
        raw = raw.get(size + 2..).unwrap_or_default();
    }
}

/// A typed engine client: standard headers, health and shutdown.
#[derive(Debug)]
pub struct EngineClient {
    port: u16,
    timeout: Duration,
    token: Option<SecretToken>,
}

impl EngineClient {
    /// An anonymous client (health only).
    #[must_use]
    pub fn new(port: u16, timeout: Duration) -> Self {
        Self {
            port,
            timeout,
            token: None,
        }
    }

    /// Attach the bearer token (read from `engine.json`'s `token_path`).
    #[must_use]
    pub fn with_token(mut self, token: SecretToken) -> Self {
        self.token = Some(token);
        self
    }

    /// Build a client from a discovery record, reading the token file.
    pub fn from_record(record: &EngineRecord, timeout: Duration) -> Result<Self, ClientError> {
        let token_path = record.token_path().map_err(|error| ClientError::Protocol {
            message: error.to_string(),
        })?;
        let token = token::read_token(&token_path).map_err(|error| ClientError::Protocol {
            message: error.to_string(),
        })?;
        Ok(Self::new(record.port, timeout).with_token(token))
    }

    /// The port this client talks to.
    #[must_use]
    pub const fn port(&self) -> u16 {
        self.port
    }

    /// Send a request with only the standard headers.
    pub fn request(&self, request: &HttpRequest) -> Result<HttpResponse, ClientError> {
        send(self.port, request, self.timeout)
    }

    /// Send a request with the bearer token and the contract header added.
    pub fn request_authenticated(&self, request: HttpRequest) -> Result<HttpResponse, ClientError> {
        let token = self.token.as_ref().ok_or_else(|| ClientError::Protocol {
            message: "this client has no bearer token".to_string(),
        })?;
        let request = request
            .with_header(AUTHORIZATION_HEADER, format!("Bearer {}", token.to_hex()))
            .with_header(CONTRACT_HEADER, CONTRACT_VERSION);
        self.request(&request)
    }

    /// `GET /v1/health`.
    pub fn health(&self) -> Result<HealthResponse, ClientError> {
        let response = self.request(&HttpRequest::get("/v1/health"))?;
        self.require_success(&response)?;
        response.json()
    }

    /// `POST /v1/shutdown` (authenticated).
    pub fn shutdown(&self) -> Result<ShutdownResponse, ClientError> {
        let response = self.request_authenticated(HttpRequest::post("/v1/shutdown"))?;
        self.require_success(&response)?;
        response.json()
    }

    fn require_success(&self, response: &HttpResponse) -> Result<(), ClientError> {
        if response.is_success() {
            return Ok(());
        }
        let error = response.api_error();
        Err(ClientError::Rejected {
            status: response.status,
            code: error.as_ref().map(ApiErrorBody::code),
            message: error.map_or_else(|| response.text(), |body| body.message().to_string()),
        })
    }
}

/// Why a client request failed. The variants are chosen for the CLI's exit-code mapping:
/// a refused connection is "not running" (exit 3), a 401/403/426 is "auth or contract" (exit 4).
#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    /// The loopback connection was refused or failed before any HTTP exchange.
    #[error("cannot connect to codedond on 127.0.0.1:{port}: {source}")]
    Connect {
        /// The port that was attempted.
        port: u16,
        /// The OS error.
        source: std::io::Error,
    },
    /// The engine did not answer within the deadline.
    #[error("codedond on 127.0.0.1:{port} did not answer within {} ms", timeout.as_millis())]
    Timeout {
        /// The port that was attempted.
        port: u16,
        /// The timeout.
        timeout: Duration,
    },
    /// The engine answered with a non-2xx status.
    #[error("codedond refused the request with HTTP {status}: {message}")]
    Rejected {
        /// The HTTP status.
        status: u16,
        /// The contract error code, when the envelope parsed.
        code: Option<ErrorCode>,
        /// The human message from the envelope (or the raw body).
        message: String,
    },
    /// The response was not valid HTTP/1.1.
    #[error("HTTP protocol error: {message}")]
    Protocol {
        /// What was wrong.
        message: String,
    },
    /// A socket read/write failed after the connection was established.
    #[error("the loopback connection failed: {source}")]
    Io {
        /// The OS error.
        source: std::io::Error,
    },
    /// The body did not parse as the expected JSON type.
    #[error("unexpected response body: {message}")]
    Json {
        /// The serde message.
        message: String,
    },
}

impl ClientError {
    /// True when the failure means "no engine is listening" (the CLI exits 3).
    #[must_use]
    pub fn is_connect_failure(&self) -> bool {
        matches!(self, Self::Connect { .. })
    }

    /// True when no engine answered at all: refused, or nothing back within the deadline.
    ///
    /// `status` uses this: a discovery record whose engine neither accepts nor answers is a stale
    /// record for the caller's purposes. `stop` deliberately does **not** use it — a timeout there
    /// could mean a wedged engine, which is a different (fatal) outcome.
    #[must_use]
    pub fn is_no_engine_answer(&self) -> bool {
        matches!(self, Self::Connect { .. } | Self::Timeout { .. })
    }

    /// True when the engine answered but refused the credential or the contract (exit 4).
    #[must_use]
    pub fn is_auth_or_contract_refusal(&self) -> bool {
        match self {
            Self::Rejected { status, code, .. } => {
                matches!(status, 401 | 403 | 426)
                    || matches!(
                        code,
                        Some(
                            ErrorCode::Unauthorized
                                | ErrorCode::ForbiddenOrigin
                                | ErrorCode::ContractMismatch
                        )
                    )
            }
            _ => false,
        }
    }
}

/// Serialise a value as pretty JSON + newline (for `--json` CLI output).
#[must_use]
pub fn pretty_json<T: Serialize>(value: &T) -> String {
    serde_json::to_string_pretty(value).unwrap_or_else(|_| "{}".to_string())
}

#[cfg(test)]
mod tests {
    use super::{HttpRequest, decode_chunked, parse_response};

    #[test]
    fn a_content_length_response_parses() {
        let raw = b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 11\r\n\r\n{\"ok\":true}";
        let response = parse_response(raw).expect("parse");
        assert_eq!(response.status, 200);
        assert_eq!(response.body, b"{\"ok\":true}");
        assert_eq!(response.headers.len(), 2);
        assert!(response.is_success());
        assert_eq!(
            response.json::<serde_json::Value>().expect("json")["ok"],
            true
        );
    }

    #[test]
    fn a_chunked_response_parses() {
        let raw = b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n";
        let response = parse_response(raw).expect("parse");
        assert_eq!(response.body, b"hello world");
        assert_eq!(
            decode_chunked(b"3\r\nabc\r\n0\r\n\r\n").expect("decode"),
            b"abc"
        );
    }

    #[test]
    fn malformed_responses_are_protocol_errors() {
        assert!(parse_response(b"").is_err());
        assert!(parse_response(b"HTTP/1.1\r\n\r\n").is_err());
        assert!(parse_response(b"NOT HTTP\r\n\r\n").is_err());
    }

    #[test]
    fn requests_keep_only_the_last_value_of_a_header() {
        let request = HttpRequest::get("/v1/health")
            .with_header("Host", "a")
            .with_header("host", "b");
        assert_eq!(request.explicit_host(), Some("b"));
        assert_eq!(request.headers.len(), 1);
    }
}
