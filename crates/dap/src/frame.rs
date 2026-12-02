//! The DAP frame layer: `Content-Length` framing reused from `codedon-lsp`, DAP envelope on top.
//!
//! Only the frame half of `codedon_lsp::jsonrpc` is shared (research phase B4 §4.2): the header
//! grammar is identical (`Content-Length: N\r\n\r\n` + exactly N UTF-8 bytes, case-insensitive header
//! name, extra headers ignored) and the 32 MiB cap is the same DoS guard the LSP client already
//! proves byte-at-a-time. The JSON-RPC *envelope* is deliberately not reused: DAP messages have no
//! `jsonrpc`/`method`/`params` and correlation is keyed on `request_seq`.

use std::io;

use tokio::io::{AsyncRead, AsyncWrite};

use crate::types::{EnvelopeError, Message};

pub use codedon_lsp::jsonrpc::{
    FramingError, MAX_FRAME_BYTES, MAX_HEADER_BYTES, encode_frame, parse_headers, read_frame,
    write_frame,
};

/// A frame/envelope failure. The session classifies it as an adapter failure and kills the tree.
#[derive(Debug, thiserror::Error)]
pub enum FrameError {
    /// The transport ended or violated the framing rules.
    #[error(transparent)]
    Framing(#[from] FramingError),
    /// The body was framed correctly but is not a DAP envelope message.
    #[error(transparent)]
    Envelope(#[from] EnvelopeError),
    /// The body could not be encoded for writing.
    #[error("cannot encode a DAP message: {0}")]
    Encode(String),
}

impl FrameError {
    /// The wire error code the engine maps this failure onto.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        "dap_adapter_failed"
    }
}

/// Read one DAP message. `Ok(None)` is a clean EOF between frames.
pub async fn read_message<R>(reader: &mut R) -> Result<Option<Message>, FrameError>
where
    R: AsyncRead + Unpin,
{
    let Some(body) = read_frame(reader).await? else {
        return Ok(None);
    };
    Ok(Some(Message::parse(&body)?))
}

/// Write one DAP message with its frame header.
pub async fn write_message<W>(writer: &mut W, message: &Message) -> Result<(), FrameError>
where
    W: AsyncWrite + Unpin,
{
    let body = message
        .to_body()
        .map_err(|error| FrameError::Encode(error.to_string()))?;
    write_frame(writer, &body).await?;
    Ok(())
}

/// The DAP base protocol is the same frame grammar as LSP; this is the byte-level proof that the
/// shared implementation carries DAP bodies unchanged (G-B4-1).
pub fn frame_message(message: &Message) -> Result<Vec<u8>, FrameError> {
    let body = message
        .to_body()
        .map_err(|error| FrameError::Encode(error.to_string()))?;
    Ok(encode_frame(&body))
}

impl From<io::Error> for FrameError {
    fn from(error: io::Error) -> Self {
        Self::Framing(FramingError::Io(error))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Message;
    use serde_json::json;

    #[test]
    fn a_dap_request_frames_as_content_length_then_crlfcrlf_then_json() {
        let message = Message::Request {
            seq: 1,
            command: "initialize".into(),
            arguments: json!({"clientID": "codedon"}),
        };
        let body = message.to_body().expect("body");
        let frame = frame_message(&message).expect("frame");
        let mut expected = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
        expected.extend_from_slice(&body);
        assert_eq!(frame, expected);
    }

    #[tokio::test]
    async fn messages_round_trip_through_the_shared_framing() {
        let (mut client, mut server) = tokio::io::duplex(8192);
        let message = Message::Event {
            seq: 7,
            event: "output".into(),
            body: json!({"category": "stdout", "output": "hi\n"}),
        };
        write_message(&mut client, &message).await.expect("write");
        let decoded = read_message(&mut server)
            .await
            .expect("read")
            .expect("message");
        assert_eq!(decoded, message);
    }

    #[tokio::test]
    async fn a_frame_over_the_cap_is_refused_on_the_header_alone() {
        let mut reader = tokio::io::BufReader::new(&b"Content-Length: 41943040\r\n\r\n"[..]);
        let error = read_message(&mut reader).await.expect_err("refused");
        assert!(matches!(
            error,
            FrameError::Framing(FramingError::FrameTooLarge { .. })
        ));
    }

    #[tokio::test]
    async fn a_framed_body_that_is_not_dap_is_a_typed_envelope_error() {
        let body = br#"{"jsonrpc":"2.0","id":1,"method":"x"}"#;
        let frame = encode_frame(body);
        let mut reader = tokio::io::BufReader::new(&frame[..]);
        let error = read_message(&mut reader).await.expect_err("refused");
        assert!(
            matches!(
                error,
                FrameError::Envelope(EnvelopeError::InvalidJson(_))
                    | FrameError::Envelope(EnvelopeError::UnknownType(_))
            ),
            "a JSON-RPC body must be refused by the DAP envelope"
        );
    }
}
