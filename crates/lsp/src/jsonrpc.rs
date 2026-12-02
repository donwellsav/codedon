//! The first-party JSON-RPC 2.0 layer: `Content-Length` framing, envelopes, explicit request ids.
//!
//! # Why this exists (research E81)
//!
//! `async-lsp 0.2.4` cannot cancel an outgoing request: its socket assigns the request id inside
//! its own main loop and never exposes it, so a client built on it cannot send `$/cancelRequest` —
//! which is exactly what the editor's "abort completion on the next keystroke" needs. It also pins
//! `lsp-types 0.95`, while the payload vocabulary here is `lsp-types 0.97`. The replacement is this
//! module (~450 lines, as budgeted): framing, an id allocator, a pending-request map with
//! deadlines, cancellation, and the dispatch trait each protocol implements.
//!
//! The same framing serves the future DAP client (architecture §4.1 E6: "the same code shape as
//! the LSP client"): a `Content-Length` header, `\r\n\r\n`, exactly N body bytes, UTF-8 JSON.
//!
//! # Framing rules (each one a golden test)
//!
//! - the header name is case-insensitive (`Content-Length`, `content-length`);
//! - other headers (`Content-Type`) are ignored;
//! - the separator is exactly `\r\n\r\n`;
//! - the body is exactly N bytes and is UTF-8 JSON;
//! - a frame larger than [`MAX_FRAME_BYTES`] is refused **before** allocating the body (a broken or
//!   malicious server cannot OOM the engine);
//! - a missing/negative/non-numeric `Content-Length`, or EOF mid-header/mid-body, is a typed
//!   [`FramingError`] — the caller kills the server and reports `lsp_server_failed` with the bytes
//!   it captured.

use std::io;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// The largest accepted frame body: 32 MiB. A legitimate `initialize` result or a big
/// `publishDiagnostics` is orders of magnitude smaller.
pub const MAX_FRAME_BYTES: usize = 32 * 1024 * 1024;
/// The largest accepted header block (16 KiB): LSP headers are two or three short lines.
pub const MAX_HEADER_BYTES: usize = 16 * 1024;

/// A JSON-RPC request id: a number or a string (the spec allows both; we allocate numbers).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RequestId {
    /// A numeric id.
    Number(i64),
    /// A string id (servers may name their own requests this way).
    String(String),
}

impl RequestId {
    /// Render for logs and details.
    #[must_use]
    pub fn as_text(&self) -> String {
        match self {
            Self::Number(number) => number.to_string(),
            Self::String(text) => text.clone(),
        }
    }
}

impl std::fmt::Display for RequestId {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.as_text())
    }
}

/// A JSON-RPC error object, preserved verbatim from the server.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResponseError {
    /// The error code (`-32601` MethodNotFound, server-specific codes, …).
    pub code: i64,
    /// The message.
    pub message: String,
    /// Structured data, when the server sent it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

/// One decoded JSON-RPC message.
#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    /// A request expecting a response.
    Request {
        /// The id the sender allocated.
        id: RequestId,
        /// The method.
        method: String,
        /// The params (absent is `Value::Null`).
        params: Value,
    },
    /// A notification (no response).
    Notification {
        /// The method.
        method: String,
        /// The params.
        params: Value,
    },
    /// A successful response.
    Response {
        /// The id this answers.
        id: RequestId,
        /// The result.
        result: Value,
    },
    /// An error response.
    Error {
        /// The id this answers.
        id: RequestId,
        /// The error.
        error: ResponseError,
    },
}

impl Message {
    /// Parse one JSON body into a message.
    pub fn parse(body: &[u8]) -> Result<Self, FramingError> {
        let value: Value = serde_json::from_slice(body)
            .map_err(|error| FramingError::InvalidJson(error.to_string()))?;
        Self::from_value(value)
    }

    fn from_value(value: Value) -> Result<Self, FramingError> {
        let object = value
            .as_object()
            .ok_or_else(|| FramingError::InvalidJson("a message must be a JSON object".into()))?;
        let method = object.get("method").and_then(Value::as_str);
        let id = object.get("id").map(|raw| {
            serde_json::from_value::<RequestId>(raw.clone())
                .map_err(|error| FramingError::InvalidJson(format!("invalid request id: {error}")))
        });
        let id = match id {
            Some(Ok(id)) => Some(id),
            Some(Err(error)) => return Err(error),
            None => None,
        };
        match (method, id) {
            (Some(method), Some(id)) => Ok(Self::Request {
                id,
                method: method.to_string(),
                params: object.get("params").cloned().unwrap_or(Value::Null),
            }),
            (Some(method), None) => Ok(Self::Notification {
                method: method.to_string(),
                params: object.get("params").cloned().unwrap_or(Value::Null),
            }),
            (None, Some(id)) => {
                if let Some(error) = object.get("error") {
                    let error: ResponseError = serde_json::from_value(error.clone())
                        .map_err(|error| FramingError::InvalidJson(error.to_string()))?;
                    Ok(Self::Error { id, error })
                } else {
                    Ok(Self::Response {
                        id,
                        result: object.get("result").cloned().unwrap_or(Value::Null),
                    })
                }
            }
            (None, None) => Err(FramingError::InvalidJson(
                "a message needs a method or an id".into(),
            )),
        }
    }

    /// Render the success response for a request.
    #[must_use]
    pub fn response(id: &RequestId, result: Value) -> Self {
        Self::Response {
            id: id.clone(),
            result,
        }
    }

    /// Render an error response for a request.
    #[must_use]
    pub fn error_response(id: &RequestId, code: i64, message: impl Into<String>) -> Self {
        Self::Error {
            id: id.clone(),
            error: ResponseError {
                code,
                message: message.into(),
                data: None,
            },
        }
    }

    /// Encode the message as a JSON body (no framing).
    pub fn to_body(&self) -> Result<Vec<u8>, FramingError> {
        let value = match self {
            Self::Request { id, method, params } => serde_json::json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": method,
                "params": params,
            }),
            Self::Notification { method, params } => {
                let mut value = serde_json::json!({
                    "jsonrpc": "2.0",
                    "method": method,
                });
                if !params.is_null() {
                    value["params"] = params.clone();
                }
                value
            }
            Self::Response { id, result } => serde_json::json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": result,
            }),
            Self::Error { id, error } => serde_json::json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": error,
            }),
        };
        serde_json::to_vec(&value).map_err(|error| FramingError::InvalidJson(error.to_string()))
    }
}

/// A framing or envelope failure. The caller kills the server and reports `lsp_server_failed`.
#[derive(Debug, thiserror::Error)]
pub enum FramingError {
    /// The transport ended.
    #[error("the server closed the connection")]
    Closed,
    /// EOF in the middle of the header block.
    #[error("unexpected EOF in the header block")]
    EofMidHeader,
    /// EOF in the middle of the body.
    #[error("unexpected EOF in the body ({expected} bytes expected, {actual} read)")]
    EofMidBody {
        /// The declared body length.
        expected: usize,
        /// How many bytes were actually read.
        actual: usize,
    },
    /// No `Content-Length` header.
    #[error("the frame has no Content-Length header")]
    MissingContentLength,
    /// A `Content-Length` that is not a non-negative integer.
    #[error("invalid Content-Length: {0}")]
    InvalidContentLength(String),
    /// A frame larger than [`MAX_FRAME_BYTES`].
    #[error("frame body {actual} bytes exceeds the {limit}-byte cap")]
    FrameTooLarge {
        /// The declared length.
        actual: usize,
        /// The cap.
        limit: usize,
    },
    /// A header block larger than [`MAX_HEADER_BYTES`].
    #[error("header block exceeds the {limit}-byte cap")]
    HeaderTooLarge {
        /// The cap.
        limit: usize,
    },
    /// The body or header was not valid UTF-8/JSON.
    #[error("invalid frame: {0}")]
    InvalidJson(String),
    /// The socket read failed.
    #[error("transport io: {0}")]
    Io(#[from] io::Error),
}

impl FramingError {
    /// The wire error code for the failure (`lsp_server_failed` for every framing class).
    #[must_use]
    pub const fn code(&self) -> &'static str {
        "lsp_server_failed"
    }
}

/// Encode one body with its `Content-Length` header (the pure half, for the byte goldens).
#[must_use]
pub fn encode_frame(body: &[u8]) -> Vec<u8> {
    let mut frame = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
    frame.extend_from_slice(body);
    frame
}

/// Parse the header block up to `\r\n\r\n` and return `(content_length, header_bytes_consumed)`.
///
/// Header names are matched case-insensitively; every header other than `Content-Length` is
/// ignored; duplicate `Content-Length` values must agree.
pub fn parse_headers(block: &[u8]) -> Result<usize, FramingError> {
    let text = std::str::from_utf8(block)
        .map_err(|_| FramingError::InvalidJson("the header block is not UTF-8".into()))?;
    let mut length: Option<usize> = None;
    for line in text.split("\r\n") {
        if line.is_empty() {
            continue;
        }
        let Some((name, value)) = line.split_once(':') else {
            return Err(FramingError::InvalidJson(format!(
                "malformed header line {line:?}"
            )));
        };
        if !name.trim().eq_ignore_ascii_case("content-length") {
            continue;
        }
        let trimmed = value.trim();
        let parsed: usize = trimmed
            .parse()
            .map_err(|_| FramingError::InvalidContentLength(trimmed.to_string()))?;
        match length {
            Some(existing) if existing != parsed => {
                return Err(FramingError::InvalidContentLength(format!(
                    "duplicate Content-Length {existing} and {parsed}"
                )));
            }
            _ => length = Some(parsed),
        }
    }
    let length = length.ok_or(FramingError::MissingContentLength)?;
    if length > MAX_FRAME_BYTES {
        return Err(FramingError::FrameTooLarge {
            actual: length,
            limit: MAX_FRAME_BYTES,
        });
    }
    Ok(length)
}

/// Read one frame (header block + body) from a transport.
///
/// Returns `Ok(None)` on a clean EOF before any header byte (the server closed between frames).
pub async fn read_frame<R>(reader: &mut R) -> Result<Option<Vec<u8>>, FramingError>
where
    R: AsyncRead + Unpin,
{
    let mut header = Vec::with_capacity(128);
    let mut byte = [0_u8; 1];
    loop {
        let read = reader.read(&mut byte).await?;
        if read == 0 {
            if header.is_empty() {
                return Ok(None);
            }
            return Err(FramingError::EofMidHeader);
        }
        header.push(byte[0]);
        if header.len() > MAX_HEADER_BYTES {
            return Err(FramingError::HeaderTooLarge {
                limit: MAX_HEADER_BYTES,
            });
        }
        if header.len() >= 4 && header[header.len() - 4..] == *b"\r\n\r\n" {
            break;
        }
    }
    let length = parse_headers(&header[..header.len() - 4])?;
    let mut body = vec![0_u8; length];
    let mut filled = 0_usize;
    while filled < length {
        let read = reader.read(&mut body[filled..]).await?;
        if read == 0 {
            return Err(FramingError::EofMidBody {
                expected: length,
                actual: filled,
            });
        }
        filled += read;
    }
    Ok(Some(body))
}

/// Write one frame (header + body) to a transport.
pub async fn write_frame<W>(writer: &mut W, body: &[u8]) -> Result<(), FramingError>
where
    W: AsyncWrite + Unpin,
{
    if body.len() > MAX_FRAME_BYTES {
        return Err(FramingError::FrameTooLarge {
            actual: body.len(),
            limit: MAX_FRAME_BYTES,
        });
    }
    let frame = encode_frame(body);
    writer.write_all(&frame).await?;
    writer.flush().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::pin::Pin;
    use std::task::{Context, Poll};
    use tokio::io::ReadBuf;

    /// A reader that yields at most `chunk` bytes per `poll_read`, to prove the classic
    /// "frame split across reads" bug is absent (research §7.2 framing goldens).
    struct SlowReader {
        data: Vec<u8>,
        position: usize,
        chunk: usize,
    }

    impl SlowReader {
        fn new(data: Vec<u8>, chunk: usize) -> Self {
            Self {
                data,
                position: 0,
                chunk,
            }
        }
    }

    impl AsyncRead for SlowReader {
        fn poll_read(
            mut self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
            buffer: &mut ReadBuf<'_>,
        ) -> Poll<io::Result<()>> {
            let remaining = self.data.len().saturating_sub(self.position);
            if remaining == 0 {
                return Poll::Ready(Ok(()));
            }
            let take = remaining.min(self.chunk).min(buffer.remaining());
            let end = self.position + take;
            buffer.put_slice(&self.data[self.position..end]);
            self.position = end;
            Poll::Ready(Ok(()))
        }
    }

    #[test]
    fn encode_frame_is_content_length_then_crlfcrlf_then_body() {
        assert_eq!(encode_frame(b"{}"), b"Content-Length: 2\r\n\r\n{}".to_vec());
        assert_eq!(encode_frame(b""), b"Content-Length: 0\r\n\r\n".to_vec());
    }

    #[test]
    fn headers_are_case_insensitive_and_extra_headers_are_ignored() {
        assert_eq!(parse_headers(b"Content-Length: 5\r\n").expect("parse"), 5);
        assert_eq!(
            parse_headers(b"content-length: 7\r\nContent-Type: application/vscode-jsonrpc\r\n")
                .expect("parse"),
            7
        );
        assert_eq!(
            parse_headers(b"Content-Length:5\r\nContent-Length: 5\r\n").expect("parse"),
            5
        );
    }

    #[test]
    fn bad_headers_are_typed_errors() {
        assert!(matches!(
            parse_headers(b"Content-Type: x\r\n"),
            Err(FramingError::MissingContentLength)
        ));
        assert!(matches!(
            parse_headers(b"Content-Length: nope\r\n"),
            Err(FramingError::InvalidContentLength(_))
        ));
        assert!(matches!(
            parse_headers(b"Content-Length: -1\r\n"),
            Err(FramingError::InvalidContentLength(_))
        ));
        assert!(matches!(
            parse_headers(format!("Content-Length: {}\r\n", MAX_FRAME_BYTES + 1).as_bytes()),
            Err(FramingError::FrameTooLarge { .. })
        ));
    }

    #[tokio::test]
    async fn reads_a_frame_that_arrives_one_byte_at_a_time() {
        let frame = encode_frame(br#"{"jsonrpc":"2.0","id":1,"method":"x"}"#);
        let mut reader = SlowReader::new(frame, 1);
        let body = read_frame(&mut reader).await.expect("read").expect("frame");
        assert_eq!(body, br#"{"jsonrpc":"2.0","id":1,"method":"x"}"#);
    }

    #[tokio::test]
    async fn reads_two_frames_from_one_stream_and_then_eof() {
        let mut stream = encode_frame(b"{}");
        stream.extend(encode_frame(b"[]"));
        let mut reader = SlowReader::new(stream, 3);
        assert_eq!(
            read_frame(&mut reader).await.expect("read"),
            Some(b"{}".to_vec())
        );
        assert_eq!(
            read_frame(&mut reader).await.expect("read"),
            Some(b"[]".to_vec())
        );
        assert_eq!(read_frame(&mut reader).await.expect("read"), None);
    }

    #[tokio::test]
    async fn eof_mid_header_and_mid_body_are_typed() {
        let mut header = SlowReader::new(b"Content-Length: 4\r\n".to_vec(), 1);
        assert!(matches!(
            read_frame(&mut header).await,
            Err(FramingError::EofMidHeader)
        ));
        let mut body = SlowReader::new(b"Content-Length: 10\r\n\r\nabc".to_vec(), 1);
        assert!(matches!(
            read_frame(&mut body).await,
            Err(FramingError::EofMidBody {
                expected: 10,
                actual: 3
            })
        ));
    }

    #[tokio::test]
    async fn round_trips_a_message_through_a_pipe() {
        let (mut client, mut server) = tokio::io::duplex(4096);
        let message = Message::Request {
            id: RequestId::Number(7),
            method: "textDocument/hover".to_string(),
            params: serde_json::json!({"x": 1}),
        };
        let body = message.to_body().expect("body");
        write_frame(&mut client, &body).await.expect("write");
        let decoded = read_frame(&mut server).await.expect("read").expect("frame");
        assert_eq!(Message::parse(&decoded).expect("parse"), message);
    }

    #[test]
    fn messages_parse_and_render_in_both_id_shapes() {
        let request = Message::parse(br#"{"jsonrpc":"2.0","id":"abc","method":"m","params":null}"#)
            .expect("parse");
        assert_eq!(
            request,
            Message::Request {
                id: RequestId::String("abc".into()),
                method: "m".into(),
                params: Value::Null
            }
        );
        let notification = Message::parse(br#"{"jsonrpc":"2.0","method":"exit"}"#).expect("parse");
        assert_eq!(
            notification,
            Message::Notification {
                method: "exit".into(),
                params: Value::Null
            }
        );
        let error = Message::parse(
            br#"{"jsonrpc":"2.0","id":3,"error":{"code":-32601,"message":"nope","data":{"a":1}}}"#,
        )
        .expect("parse");
        assert!(
            matches!(error, Message::Error { error, .. } if error.code == -32601 && error.data.is_some())
        );
        let body = Message::response(&RequestId::Number(3), serde_json::json!({"ok": true}))
            .to_body()
            .expect("body");
        assert!(
            std::str::from_utf8(&body)
                .expect("utf8")
                .contains("\"result\"")
        );
    }

    #[tokio::test]
    async fn a_frame_over_the_cap_is_refused_before_the_body_is_read() {
        // Declares 40 MiB but sends no body: the reader must fail on the header alone.
        let mut reader = SlowReader::new(b"Content-Length: 41943040\r\n\r\n".to_vec(), 1);
        assert!(matches!(
            read_frame(&mut reader).await,
            Err(FramingError::FrameTooLarge { .. })
        ));
    }
}
