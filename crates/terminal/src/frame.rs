//! The `binary-v1` stream frame decoder.
//!
//! The daemon's stream is push-only: a 5-byte big-endian header (`u8` kind, `u32` body length)
//! followed by the body. A **data** body is `u16` metadata length + JSON metadata + raw UTF-8
//! bytes; an **event** body is JSON.
//!
//! This module is the only place in the shell that touches those bytes. It returns typed
//! [`StreamFrame`] values, so the Tauri command layer cannot accidentally forward the metadata
//! JSON to the webview, and it enforces the 16 MiB frame bound before allocating.
//!
//! Ported from the previous implementation's `decode_stream_frame` (terminald.md §5.2) — same wire
//! contract, now shared by the CLI, the shell and the tests.

use std::io::{self, Read};

use serde_json::Value;

use crate::{Result, TerminalError};

/// Header length of a `binary-v1` frame (`u8` kind + `u32` body length).
pub const FRAME_HEADER_LEN: usize = 5;
/// Frame kind for a JSON event body.
pub const FRAME_KIND_EVENT: u8 = 1;
/// Frame kind for a data body.
pub const FRAME_KIND_DATA: u8 = 2;
/// The daemon's maximum frame body (`MAX_FRAME_BYTES` in the vendored crate).
pub const MAX_FRAME_BODY: usize = 16 * 1024 * 1024;

/// One decoded data frame: metadata plus the raw output bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataFrame {
    /// The session the bytes belong to.
    pub session_id: String,
    /// The per-session output sequence (UTF-16 code units) the snapshot watermark uses.
    pub sequence: u64,
    /// Length of the output in UTF-16 code units (the daemon's `outputSequence` unit).
    pub utf16_len: usize,
    /// The exact output bytes; never lossy-decoded before the renderer.
    pub bytes: Vec<u8>,
}

/// One decoded stream frame.
#[derive(Debug, Clone, PartialEq)]
pub enum StreamFrame {
    /// A structured event (`exit`, `sessionBackgroundMarker`, …). Only this variant may carry JSON.
    Event(Value),
    /// Terminal output bytes.
    Data(DataFrame),
}

impl StreamFrame {
    /// The event name, for control events the shell reacts to (`exit`, `sessionBackgroundMarker`).
    #[must_use]
    pub fn event_name(&self) -> Option<&str> {
        match self {
            Self::Event(value) => value["event"].as_str(),
            Self::Data(_) => None,
        }
    }

    /// The session id the frame belongs to, for a data frame or a session-scoped event.
    #[must_use]
    pub fn session_id(&self) -> Option<&str> {
        match self {
            Self::Data(data) => Some(data.session_id.as_str()),
            Self::Event(value) => value["sessionId"].as_str(),
        }
    }
}

/// Decode one frame body from its header kind. Pure, so the wire contract can be tested with
/// recorded bytes.
pub fn decode_stream_frame(kind: u8, body: &[u8]) -> Result<StreamFrame> {
    match kind {
        FRAME_KIND_EVENT => {
            let value: Value = serde_json::from_slice(body).map_err(|err| {
                TerminalError::Protocol(format!("invalid event frame JSON: {err}"))
            })?;
            Ok(StreamFrame::Event(value))
        }
        FRAME_KIND_DATA => {
            if body.len() < 2 {
                return Err(TerminalError::Protocol(
                    "data frame body shorter than its u16 metadata length".into(),
                ));
            }
            let meta_len = usize::from(u16::from_be_bytes([body[0], body[1]]));
            let data_start = 2usize
                .checked_add(meta_len)
                .filter(|start| *start <= body.len())
                .ok_or_else(|| {
                    TerminalError::Protocol(format!(
                        "data frame metadata length {meta_len} exceeds body {}",
                        body.len()
                    ))
                })?;
            let metadata: Value = serde_json::from_slice(&body[2..data_start]).map_err(|err| {
                TerminalError::Protocol(format!("invalid data frame metadata JSON: {err}"))
            })?;
            let session_id = metadata["sessionId"]
                .as_str()
                .ok_or_else(|| {
                    TerminalError::Protocol("data frame metadata has no sessionId".into())
                })?
                .to_string();
            let sequence = metadata["payload"]["seq"].as_u64().ok_or_else(|| {
                TerminalError::Protocol("data frame metadata has no payload.seq".into())
            })?;
            let utf16_len = metadata["payload"]["rawLength"]
                .as_u64()
                .or_else(|| metadata["payload"]["sequenceChars"].as_u64())
                .unwrap_or(0) as usize;
            Ok(StreamFrame::Data(DataFrame {
                session_id,
                sequence,
                utf16_len,
                bytes: body[data_start..].to_vec(),
            }))
        }
        other => Err(TerminalError::Protocol(format!(
            "unknown stream frame kind {other}"
        ))),
    }
}

/// Read exactly one frame from a stream. Returns `Ok(None)` on a clean EOF at a frame boundary;
/// a partial header is a protocol error (a truncated stream is not a clean close).
pub fn read_stream_frame<R: Read>(reader: &mut R) -> Result<Option<StreamFrame>> {
    let mut header = [0u8; FRAME_HEADER_LEN];
    if !read_exact_or_eof(reader, &mut header)? {
        return Ok(None);
    }
    let kind = header[0];
    let body_len = u32::from_be_bytes([header[1], header[2], header[3], header[4]]) as usize;
    if body_len > MAX_FRAME_BODY {
        return Err(TerminalError::Protocol(format!(
            "stream frame body {body_len} exceeds the {MAX_FRAME_BODY}-byte maximum"
        )));
    }
    let mut body = vec![0u8; body_len];
    reader.read_exact(&mut body).map_err(|err| {
        TerminalError::Protocol(format!(
            "stream closed mid-frame (kind {kind}, {body_len} bytes promised): {err}"
        ))
    })?;
    decode_stream_frame(kind, &body).map(Some)
}

/// `read_exact` that distinguishes "clean EOF before any byte" from a partial read.
fn read_exact_or_eof<R: Read>(reader: &mut R, buffer: &mut [u8]) -> Result<bool> {
    let mut filled = 0usize;
    while filled < buffer.len() {
        match reader.read(&mut buffer[filled..]) {
            Ok(0) => {
                if filled == 0 {
                    return Ok(false);
                }
                return Err(TerminalError::Protocol(
                    "stream ended inside a frame header".into(),
                ));
            }
            Ok(n) => filled += n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(TerminalError::Io(err)),
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use codedon_terminald::framing::{StreamFraming, encode_stream_data, encode_stream_event};
    use serde_json::json;
    use std::io::Cursor;

    #[test]
    fn a_daemon_data_frame_decodes_to_typed_bytes_and_metadata() {
        let encoded = encode_stream_data(StreamFraming::BinaryV1, "term-1", "hello\r\n", 42, 7)
            .expect("encode");
        let kind = encoded[0];
        assert_eq!(kind, FRAME_KIND_DATA);
        let frame = decode_stream_frame(kind, &encoded[FRAME_HEADER_LEN..]).expect("decode");
        let StreamFrame::Data(data) = frame else {
            panic!("expected a data frame");
        };
        assert_eq!(data.session_id, "term-1");
        assert_eq!(data.sequence, 42);
        assert_eq!(data.utf16_len, 7);
        assert_eq!(data.bytes, b"hello\r\n");
    }

    #[test]
    fn an_event_frame_is_the_only_json_variant() {
        let event = json!({
            "type": "event",
            "event": "exit",
            "sessionId": "term-1",
            "payload": { "code": 0, "incarnationId": "inc-1" }
        });
        let encoded = encode_stream_event(StreamFraming::BinaryV1, &event).expect("encode");
        let frame = decode_stream_frame(encoded[0], &encoded[FRAME_HEADER_LEN..]).expect("decode");
        assert_eq!(frame.event_name(), Some("exit"));
        assert_eq!(frame.session_id(), Some("term-1"));
        assert!(matches!(frame, StreamFrame::Event(_)));
    }

    #[test]
    fn reading_a_stream_handles_chunked_io_and_clean_eof() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(
            &encode_stream_data(StreamFraming::BinaryV1, "term-1", "abc", 1, 3).expect("frame"),
        );
        bytes.extend_from_slice(
            &encode_stream_data(StreamFraming::BinaryV1, "term-1", "def", 2, 3).expect("frame"),
        );
        // A reader that yields one byte at a time still reassembles whole frames.
        struct Dribble<'a>(&'a [u8]);
        impl Read for Dribble<'_> {
            fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
                if self.0.is_empty() || out.is_empty() {
                    return Ok(0);
                }
                out[0] = self.0[0];
                self.0 = &self.0[1..];
                Ok(1)
            }
        }
        let mut reader = Dribble(&bytes);
        let first = read_stream_frame(&mut reader)
            .expect("first")
            .expect("frame");
        assert_eq!(first.session_id(), Some("term-1"));
        let second = read_stream_frame(&mut reader)
            .expect("second")
            .expect("frame");
        assert_eq!(second.session_id(), Some("term-1"));
        assert!(read_stream_frame(&mut reader).expect("eof").is_none());
    }

    #[test]
    fn malformed_frames_are_protocol_errors() {
        assert!(decode_stream_frame(FRAME_KIND_DATA, &[]).is_err());
        assert!(decode_stream_frame(FRAME_KIND_DATA, &[0xff, 0xff]).is_err());
        assert!(decode_stream_frame(FRAME_KIND_EVENT, b"not json").is_err());
        assert!(decode_stream_frame(7, b"x").is_err());
        // A metadata body that promises more than it carries.
        let mut body = Vec::new();
        body.extend_from_slice(&8u16.to_be_bytes());
        body.extend_from_slice(b"{}");
        assert!(decode_stream_frame(FRAME_KIND_DATA, &body).is_err());
        // Metadata without a sessionId/seq is not a terminal frame.
        let metadata = json!({ "event": "data", "payload": {} }).to_string();
        let mut body = Vec::new();
        body.extend_from_slice(&(metadata.len() as u16).to_be_bytes());
        body.extend_from_slice(metadata.as_bytes());
        assert!(decode_stream_frame(FRAME_KIND_DATA, &body).is_err());
    }

    #[test]
    fn an_oversized_or_truncated_frame_is_refused_without_allocating_it() {
        let mut huge = Vec::new();
        huge.push(FRAME_KIND_DATA);
        huge.extend_from_slice(&(u32::MAX).to_be_bytes());
        let mut reader = Cursor::new(huge);
        let error = read_stream_frame(&mut reader).expect_err("oversized");
        assert!(matches!(error, TerminalError::Protocol(_)));

        let mut truncated = Vec::new();
        truncated.push(FRAME_KIND_DATA);
        truncated.extend_from_slice(&16u32.to_be_bytes());
        truncated.extend_from_slice(b"only-four");
        let mut reader = Cursor::new(truncated);
        let error = read_stream_frame(&mut reader).expect_err("truncated");
        assert!(error.to_string().contains("mid-frame"));
    }

    #[test]
    fn the_wire_frame_kinds_are_the_contract_values() {
        assert_eq!(FRAME_KIND_EVENT, 1);
        assert_eq!(FRAME_KIND_DATA, 2);
        assert_eq!(FRAME_HEADER_LEN, 5);
        assert_eq!(MAX_FRAME_BODY, 16 * 1024 * 1024);
    }
}
