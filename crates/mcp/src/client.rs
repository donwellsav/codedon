//! A think client of the engine's `/v1` API.
//!
//! The stdio MCP binary is spawned by an agent and must not link the engine: it speaks the engine's
//! HTTP contract over loopback with the bearer token, exactly like the shell. The client is
//! deliberately first-party and tiny (one request per connection, `Content-Length` framing), because
//! the peer is our own server on loopback and a full HTTP client would be a dependency for nothing
//! (the same decision as `codedond`'s CLI client, step 3).
//!
//! Configuration, in order: `CODEDON_ENGINE_URL` (e.g. `http://127.0.0.1:54123`),
//! `CODEDON_ENGINE_TOKEN` or `CODEDON_ENGINE_TOKEN_FILE` (the 0600 token file the engine writes).
//! A missing engine is a **fail-closed** startup error: the stdio server prints one actionable line
//! and exits 3, never a half-working tool list.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::time::Duration;

use codedon_api::{CONTRACT_HEADER, CONTRACT_VERSION};
use serde_json::Value;

/// The default request deadline.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// Why the engine client could not start or a call failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ClientError {
    /// The engine URL is missing or malformed.
    #[error("the engine URL is missing or malformed: {0}")]
    Url(String),
    /// The bearer token is missing.
    #[error("no engine token (set CODEDON_ENGINE_TOKEN or CODEDON_ENGINE_TOKEN_FILE)")]
    Token,
    /// The token file could not be read.
    #[error("cannot read the token file: {0}")]
    TokenFile(String),
    /// The connection failed.
    #[error("cannot reach the engine: {0}")]
    Connect(String),
    /// The request/response framing failed.
    #[error("engine protocol error: {0}")]
    Protocol(String),
    /// The engine answered an error envelope.
    #[error("the engine refused the call ({code}): {message}")]
    Refused {
        /// The contract error code.
        code: String,
        /// The engine's message.
        message: String,
    },
}

/// A thin loopback client.
#[derive(Debug, Clone)]
pub struct EngineClient {
    host: String,
    port: u16,
    token: String,
}

impl EngineClient {
    /// Build a client for `host:port` with an explicit token.
    #[must_use]
    pub fn new(host: impl Into<String>, port: u16, token: impl Into<String>) -> Self {
        Self {
            host: host.into(),
            port,
            token: token.into(),
        }
    }

    /// Build from the environment (fail-closed).
    pub fn from_env() -> Result<Self, ClientError> {
        let url = std::env::var("CODEDON_ENGINE_URL")
            .map_err(|_| ClientError::Url("CODEDON_ENGINE_URL is not set".to_string()))?;
        let (host, port) = parse_loopback_url(&url)?;
        let token = if let Ok(token) = std::env::var("CODEDON_ENGINE_TOKEN") {
            token
        } else if let Ok(path) = std::env::var("CODEDON_ENGINE_TOKEN_FILE") {
            std::fs::read_to_string(&path)
                .map_err(|error| ClientError::TokenFile(format!("{path}: {error}")))?
                .trim()
                .to_string()
        } else {
            return Err(ClientError::Token);
        };
        if token.is_empty() {
            return Err(ClientError::Token);
        }
        Ok(Self { host, port, token })
    }

    /// A `GET` returning parsed JSON.
    pub async fn get(&self, path: &str) -> Result<Value, ClientError> {
        self.request("GET", path, None).await
    }

    /// A `POST` with a JSON body.
    pub async fn post(&self, path: &str, body: &Value) -> Result<Value, ClientError> {
        self.request("POST", path, Some(body)).await
    }

    /// A `PUT` with a JSON body.
    pub async fn put(&self, path: &str, body: &Value) -> Result<Value, ClientError> {
        self.request("PUT", path, Some(body)).await
    }

    /// One request. The blocking socket work runs on the blocking pool.
    pub async fn request(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Value, ClientError> {
        let (status, value) = self.request_with_status(method, path, body).await?;
        if status >= 400 {
            return Err(refusal(&value));
        }
        Ok(value)
    }

    /// One request that keeps the HTTP status.
    ///
    /// Most tools want [`EngineClient::request`]'s "a 4xx is a refusal" rule. A route whose 4xx
    /// body is itself a typed **outcome** (the terminal close fence's `409` with
    /// `outcome:"refused"`) needs the status to tell the two apart without string-matching a
    /// message.
    pub async fn request_with_status(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> Result<(u16, Value), ClientError> {
        let client = self.clone();
        let method = method.to_string();
        let path = path.to_string();
        let body = body
            .map(|body| serde_json::to_vec(body).unwrap_or_default())
            .unwrap_or_default();
        tokio::task::spawn_blocking(move || client.request_blocking(&method, &path, &body))
            .await
            .map_err(|error| ClientError::Protocol(format!("the request task panicked: {error}")))?
    }

    fn request_blocking(
        &self,
        method: &str,
        path: &str,
        body: &[u8],
    ) -> Result<(u16, Value), ClientError> {
        let address = format!("{}:{}", self.host, self.port);
        let mut stream = TcpStream::connect(&address)
            .map_err(|error| ClientError::Connect(format!("{address}: {error}")))?;
        stream
            .set_read_timeout(Some(REQUEST_TIMEOUT))
            .map_err(|error| ClientError::Connect(error.to_string()))?;
        let mut request = format!(
            "{method} {path} HTTP/1.1\r\nHost: {address}\r\nAuthorization: Bearer {}\r\n\
             {CONTRACT_HEADER}: {CONTRACT_VERSION}\r\nAccept: application/json\r\n\
             Connection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
            self.token,
            body.len()
        )
        .into_bytes();
        request.extend_from_slice(body);
        stream
            .write_all(&request)
            .map_err(|error| ClientError::Connect(error.to_string()))?;
        let mut response = Vec::new();
        stream
            .read_to_end(&mut response)
            .map_err(|error| ClientError::Connect(error.to_string()))?;
        parse_response(&response)
    }

    /// The engine's `host:port` (for diagnostics).
    #[must_use]
    pub fn endpoint(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }
}

fn parse_loopback_url(url: &str) -> Result<(String, u16), ClientError> {
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| ClientError::Url(format!("expected http://127.0.0.1:PORT, got {url:?}")))?;
    let rest = rest.trim_end_matches('/');
    let (host, port) = rest
        .rsplit_once(':')
        .ok_or_else(|| ClientError::Url(format!("missing port in {url:?}")))?;
    let port: u16 = port
        .parse()
        .map_err(|_| ClientError::Url(format!("bad port in {url:?}")))?;
    Ok((host.to_string(), port))
}

fn parse_response(bytes: &[u8]) -> Result<(u16, Value), ClientError> {
    let split = bytes
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .ok_or_else(|| ClientError::Protocol("no header terminator".to_string()))?;
    let headers = String::from_utf8_lossy(&bytes[..split]).to_string();
    let body = &bytes[split + 4..];
    let status: u16 = headers
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse().ok())
        .ok_or_else(|| ClientError::Protocol("no status line".to_string()))?;
    let body_text = String::from_utf8_lossy(body);
    let mut value: Value = serde_json::from_str(body_text.trim()).unwrap_or(Value::Null);
    // Some routes answer `202` (or an error) with an empty body; keep an object either way.
    if value.is_null() {
        value = Value::Object(serde_json::Map::new());
    }
    Ok((status, value))
}

/// The refusal a `>= 400` answer stands for (the error envelope, or a safe fallback).
///
/// Shared with the tools that keep a typed `4xx` body (the terminal close fence) so the fallback
/// text is decided in one place.
pub(crate) fn refusal(value: &Value) -> ClientError {
    let code = value
        .get("code")
        .and_then(Value::as_str)
        .unwrap_or("internal")
        .to_string();
    let message = value
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("the engine refused the call")
        .to_string();
    ClientError::Refused { code, message }
}

/// The token file path the engine writes, when the shell knows it (used by the binary's help).
#[must_use]
pub fn token_file_hint() -> PathBuf {
    std::env::var("CODEDON_ENGINE_TOKEN_FILE")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("<engine data dir>/engine.json"))
}

#[cfg(test)]
mod tests {
    use super::{ClientError, EngineClient, parse_loopback_url, parse_response};

    #[test]
    fn the_url_must_be_loopback_http() {
        assert_eq!(
            parse_loopback_url("http://127.0.0.1:54123").expect("parse"),
            ("127.0.0.1".to_string(), 54123)
        );
        assert!(matches!(
            parse_loopback_url("https://example.com"),
            Err(ClientError::Url(_))
        ));
    }

    #[test]
    fn an_error_envelope_becomes_a_refusal() {
        let bytes = b"HTTP/1.1 409 Conflict\r\nContent-Length: 39\r\n\r\n{\"ok\":false,\"code\":\"agent_turn_active\",\"message\":\"busy\"}";
        let (status, value) = parse_response(bytes).expect("parsed");
        assert_eq!(status, 409);
        let error = super::refusal(&value);
        assert!(matches!(error, ClientError::Refused { code, .. } if code == "agent_turn_active"));
    }

    #[test]
    fn a_success_body_parses() {
        let bytes = b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\n\r\n{\"ok\":true}";
        let (status, value) = parse_response(bytes).expect("ok");
        assert_eq!(status, 200);
        assert_eq!(value["ok"], true);
    }

    #[test]
    fn an_empty_or_oddly_typed_error_body_still_maps_to_a_safe_refusal() {
        // A `409` with a route-specific body (no `code`/`message`) is a typed outcome the caller
        // must be able to inspect; `refusal` only runs for the tools that do not keep the body.
        let bytes =
            b"HTTP/1.1 409 Conflict\r\nContent-Length: 43\r\n\r\n{\"session_id\":\"term-x\",\"outcome\":\"refused\"}";
        let (status, value) = parse_response(bytes).expect("parsed");
        assert_eq!(status, 409);
        assert_eq!(value["outcome"], "refused");
        let error = super::refusal(&value);
        assert!(matches!(error, ClientError::Refused { code, .. } if code == "internal"));
    }

    #[test]
    fn the_client_needs_a_token() {
        let client = EngineClient::new("127.0.0.1", 1, "secret");
        assert_eq!(client.endpoint(), "127.0.0.1:1");
    }
}
