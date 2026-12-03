//! The loopback HTTP/SSE client — hop 2 of the two the architecture defines (§2.3).
//!
//! One `EngineClient` is built from a validated [`EngineRecord`](super::EngineRecord) plus the
//! [`EngineToken`](super::EngineToken); it holds the token in memory and sends:
//!
//! - `Authorization: Bearer <token>` on every route (the engine's `/v1/health` is unauthenticated,
//!   but sending it is harmless and keeps one code path),
//! - `x-codedon-contract: v1` (the engine refuses a mismatched client with `426`),
//! - **no `Origin` header** — the CSRF rule's "both absent" case is the normal case for the shell
//!   (architecture §2.3).
//!
//! Errors are mapped mechanically: a non-2xx body is parsed as the engine's `ApiErrorBody` and
//! becomes [`EngineError::Api`] carrying the engine's own code, so the UI has one vocabulary.
//! Transport failures are retryable; a deserialization failure is not.
//!
//! SSE: [`EngineClient::open_events`] returns an [`EventStream`] that parses `text/event-stream`
//! frames incrementally (id / event / data, keep-alive comments, `retry:`). Gap frames are parsed
//! as [`SseGapView`]; everything else as [`EngineEventView`]. The shell never re-parses raw SSE in
//! TypeScript (architecture §14 step 6).

use std::sync::Arc;
use std::time::Duration;

use codedon_api::{ApiErrorBody, CONTRACT_HEADER, CONTRACT_VERSION, HealthResponse};
use serde::Serialize;
use serde::de::DeserializeOwned;

use super::event_view::{EngineEventFrame, EngineEventView, SseGapView};
use super::{EngineError, EngineRecord, EngineToken};

/// Default per-request timeout. The engine's own deadline is 30 s; the shell picks a shorter
/// request budget so a wedged engine becomes a visible "restarting" state instead of a hung UI.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// The health probe timeout: it must be short, it runs every couple of seconds.
pub const HEALTH_TIMEOUT: Duration = Duration::from_secs(2);

/// A typed client for one running engine.
#[derive(Clone)]
pub struct EngineClient {
    http: reqwest::Client,
    endpoint: Arc<str>,
    token: Arc<EngineToken>,
}

impl EngineClient {
    /// Build a client from a discovery record and its token.
    pub fn from_record(record: &EngineRecord, token: EngineToken) -> Result<Self, EngineError> {
        // The updater plugin's rustls dependency makes reqwest require a provider even for this
        // loopback HTTP client (feature unification); install it before the first client is built.
        crate::platform::install_crypto_provider();
        let http = reqwest::Client::builder()
            // No proxy: this client only ever talks to 127.0.0.1, and an inherited proxy setting
            // would send a bearer token to it.
            .no_proxy()
            .timeout(REQUEST_TIMEOUT)
            .build()
            .map_err(|error| EngineError::Transport {
                message: error.to_string(),
                retryable: false,
            })?;
        Ok(Self {
            http,
            endpoint: Arc::from(format!("http://127.0.0.1:{}", record.port).as_str()),
            token: Arc::new(token),
        })
    }

    /// The loopback endpoint this client addresses (`http://127.0.0.1:<port>`).
    #[must_use]
    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    /// `GET /v1/health`, with the short health timeout.
    pub async fn health(&self) -> Result<HealthResponse, EngineError> {
        let response = self
            .authorize(self.http.get(format!("{}/v1/health", self.endpoint)))
            .timeout(HEALTH_TIMEOUT)
            .send()
            .await
            .map_err(transport_error)?;
        self.parse(response).await
    }

    /// `GET` a JSON route with query parameters.
    pub async fn get_json<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(String, String)],
    ) -> Result<T, EngineError> {
        let response = self
            .authorize(self.http.get(format!("{}{}", self.endpoint, path)))
            .query(query)
            .send()
            .await
            .map_err(transport_error)?;
        self.parse(response).await
    }

    /// `POST` a JSON body and parse a JSON response.
    pub async fn post_json<B: Serialize, T: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<T, EngineError> {
        let response = self
            .authorize(self.http.post(format!("{}{}", self.endpoint, path)))
            .json(body)
            .send()
            .await
            .map_err(transport_error)?;
        self.parse(response).await
    }

    /// `POST` a JSON body that answers `204 No Content` (the LSP document-sync routes).
    pub async fn post_unit<B: Serialize>(&self, path: &str, body: &B) -> Result<(), EngineError> {
        let response = self
            .authorize(self.http.post(format!("{}{}", self.endpoint, path)))
            .json(body)
            .send()
            .await
            .map_err(transport_error)?;
        if response.status().is_success() {
            return Ok(());
        }
        Err(self.api_error(response).await)
    }

    /// `PUT` a JSON body and parse a JSON response.
    pub async fn put_json<B: Serialize, T: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<T, EngineError> {
        let response = self
            .authorize(self.http.put(format!("{}{}", self.endpoint, path)))
            .json(body)
            .send()
            .await
            .map_err(transport_error)?;
        self.parse(response).await
    }

    /// `PATCH` a JSON body and parse a JSON response (the queue-edit route).
    pub async fn patch_json<B: Serialize, T: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<T, EngineError> {
        let response = self
            .authorize(self.http.patch(format!("{}{}", self.endpoint, path)))
            .json(body)
            .send()
            .await
            .map_err(transport_error)?;
        self.parse(response).await
    }

    /// `DELETE` and parse a JSON response (close a session, remove a queue row, clear the queue).
    pub async fn delete_json<T: DeserializeOwned>(&self, path: &str) -> Result<T, EngineError> {
        let response = self
            .authorize(self.http.delete(format!("{}{}", self.endpoint, path)))
            .send()
            .await
            .map_err(transport_error)?;
        self.parse(response).await
    }

    /// `GET` a byte artifact (a generated report): the body, its `Content-Type` and its `ETag`.
    ///
    /// The report routes answer the artifact's SHA-256 as the `ETag`; the caller publishes it with
    /// the bytes so a saved file keeps the identity the engine reported. A non-2xx answer is the
    /// engine's typed error envelope, exactly like the JSON routes.
    pub async fn get_bytes(
        &self,
        path: &str,
    ) -> Result<(Vec<u8>, Option<String>, Option<String>), EngineError> {
        let response = self
            .authorize(self.http.get(format!("{}{}", self.endpoint, path)))
            .send()
            .await
            .map_err(transport_error)?;
        if !response.status().is_success() {
            return Err(self.api_error(response).await);
        }
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .map(str::to_string);
        let etag = response
            .headers()
            .get(reqwest::header::ETAG)
            .and_then(|value| value.to_str().ok())
            .map(str::to_string);
        let bytes = response.bytes().await.map_err(transport_error)?.to_vec();
        Ok((bytes, content_type, etag))
    }

    /// `POST /v1/shutdown` (never a pid signal — architecture §2.5).
    pub async fn shutdown(&self) -> Result<(), EngineError> {
        let response = self
            .authorize(self.http.post(format!("{}/v1/shutdown", self.endpoint)))
            .send()
            .await
            .map_err(transport_error)?;
        if response.status().is_success() {
            Ok(())
        } else {
            Err(self.api_error(response).await)
        }
    }

    /// `GET /v1/events` — the SSE stream, resumed from `after` when supplied.
    pub async fn open_events(
        &self,
        query: &[(String, String)],
        after: Option<&str>,
    ) -> Result<EventStream, EngineError> {
        let mut request = self.authorize(self.http.get(format!("{}/v1/events", self.endpoint)));
        if !query.is_empty() {
            request = request.query(query);
        }
        if let Some(cursor) = after {
            request = request.header("last-event-id", cursor);
        }
        let response = request.send().await.map_err(transport_error)?;
        if !response.status().is_success() {
            return Err(self.api_error(response).await);
        }
        Ok(EventStream {
            response,
            buffer: String::new(),
            finished: false,
        })
    }

    fn authorize(&self, request: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        let authorization = self.token.authorization_value();
        request
            .header(CONTRACT_HEADER, CONTRACT_VERSION)
            .header("authorization", authorization.as_str())
    }

    async fn parse<T: DeserializeOwned>(
        &self,
        response: reqwest::Response,
    ) -> Result<T, EngineError> {
        if !response.status().is_success() {
            return Err(self.api_error(response).await);
        }
        response
            .json::<T>()
            .await
            .map_err(|error| EngineError::Transport {
                message: format!("the engine response did not match the contract: {error}"),
                retryable: false,
            })
    }

    async fn api_error(&self, response: reqwest::Response) -> EngineError {
        let status = response.status().as_u16();
        let body = response.text().await.unwrap_or_default();
        match serde_json::from_str::<ApiErrorBody>(&body) {
            Ok(error) => EngineError::Api {
                status,
                code: error.code().as_str().to_string(),
                message: error.message().to_string(),
                retryable: error.code().retryable(),
                details: serde_json::from_str::<serde_json::Value>(&body)
                    .ok()
                    .and_then(|value| value.get("details").cloned()),
            },
            Err(_) => EngineError::Api {
                status,
                code: crate::error::codes::ENGINE_UNAVAILABLE.to_string(),
                message: format!("the engine returned {status} without its error envelope"),
                retryable: status >= 500,
                details: None,
            },
        }
    }
}

fn transport_error(error: reqwest::Error) -> EngineError {
    EngineError::Transport {
        message: error.to_string(),
        // Connection refused / timeout / reset: the engine may be restarting, so a retry can work.
        retryable: true,
    }
}

/// An incremental `text/event-stream` reader.
pub struct EventStream {
    response: reqwest::Response,
    buffer: String,
    finished: bool,
}

impl EventStream {
    /// Read the next frame, or `None` when the stream ended.
    ///
    /// A stream end is explicit (`None`), never inferred from a resolved promise — the shell's
    /// supervisor treats `None` as "the engine went away and restarts".
    pub async fn next(&mut self) -> Result<Option<EngineEventFrame>, EngineError> {
        loop {
            if let Some(frame) = take_frame(&mut self.buffer) {
                if let Some(frame) = parse_frame(&frame)? {
                    return Ok(Some(frame));
                }
                continue;
            }
            if self.finished {
                return Ok(None);
            }
            match self.response.chunk().await {
                Ok(Some(bytes)) => {
                    self.buffer.push_str(&String::from_utf8_lossy(&bytes));
                }
                Ok(None) => {
                    self.finished = true;
                    if self.buffer.trim().is_empty() {
                        return Ok(None);
                    }
                    // A final frame without the closing blank line still counts.
                    if let Some(frame) = take_frame(&mut self.buffer)
                        && let Some(frame) = parse_frame(&frame)?
                    {
                        return Ok(Some(frame));
                    }
                    return Ok(None);
                }
                Err(error) => return Err(transport_error(error)),
            }
        }
    }
}

/// Split one SSE frame (up to a blank line) off the buffer.
fn take_frame(buffer: &mut String) -> Option<String> {
    loop {
        let index = buffer.find("\n\n");
        let index = match index {
            Some(index) => Some((index, 2)),
            None => buffer.find("\r\n\r\n").map(|index| (index, 4)),
        };
        match index {
            Some((index, skip)) => {
                let frame = buffer[..index].to_string();
                buffer.drain(..index + skip);
                if frame.trim().is_empty() {
                    continue;
                }
                return Some(frame);
            }
            None => return None,
        }
    }
}

/// Parse one SSE frame into the shell's typed frame.
fn parse_frame(frame: &str) -> Result<Option<EngineEventFrame>, EngineError> {
    // The frame id also lives inside the envelope/gap JSON (`id` is part of the wire type), so the
    // SSE `id:` line is not needed separately: the view carries it.
    let mut event_name: Option<String> = None;
    let mut data = String::new();
    for line in frame.lines() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() || line.starts_with(':') {
            // Blank separators and keep-alive comments.
            continue;
        }
        let (field, value) = match line.split_once(':') {
            Some((field, value)) => (field, value.strip_prefix(' ').unwrap_or(value)),
            None => (line, ""),
        };
        match field {
            "id" => {}
            "event" => event_name = Some(value.to_string()),
            "data" => {
                if !data.is_empty() {
                    data.push('\n');
                }
                data.push_str(value);
            }
            // `retry:` and unknown fields are advisory; the shell owns reconnection timing.
            _ => {}
        }
    }
    if data.is_empty() {
        return Ok(None);
    }
    match event_name.as_deref() {
        Some("gap") => {
            let gap: SseGapView =
                serde_json::from_str(&data).map_err(|error| EngineError::InvalidRecord {
                    message: format!(
                        "the engine sent a gap frame this shell cannot parse: {error}"
                    ),
                })?;
            Ok(Some(EngineEventFrame::Gap { gap }))
        }
        _ => {
            let event: EngineEventView =
                serde_json::from_str(&data).map_err(|error| EngineError::InvalidRecord {
                    message: format!("the engine sent an event this shell cannot parse: {error}"),
                })?;
            Ok(Some(EngineEventFrame::Event { event }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::parse_frame;
    use crate::engine::EngineEventFrame;

    #[test]
    fn an_event_frame_parses() {
        let frame = "id: evt_1\nevent: file.changed\ndata: {\"id\":\"evt_1\",\"seq\":3,\"type\":\"file.changed\",\"ts\":\"2026-12-02T11:41:42.000Z\",\"payload\":{}}";
        let parsed = parse_frame(frame).expect("parse").expect("frame");
        match parsed {
            EngineEventFrame::Event { event } => {
                assert_eq!(event.id, "evt_1");
                assert_eq!(event.event_type, "file.changed");
            }
            EngineEventFrame::Gap { .. } => panic!("expected an event"),
        }
    }

    #[test]
    fn a_gap_frame_parses() {
        let frame =
            "id: evt_2\nevent: gap\ndata: {\"id\":\"evt_2\",\"reason\":\"engine_restarted\"}";
        let parsed = parse_frame(frame).expect("parse").expect("frame");
        match parsed {
            EngineEventFrame::Gap { gap } => {
                assert_eq!(gap.reason, "engine_restarted");
                assert!(gap.requires_resync());
            }
            EngineEventFrame::Event { .. } => panic!("expected a gap"),
        }
    }

    #[test]
    fn keep_alive_comments_and_retry_fields_are_ignored() {
        let frame = ": keep-alive\nretry: 3000\nid: evt_3\ndata: {\"id\":\"evt_3\",\"seq\":1,\"type\":\"engine.ready\",\"ts\":\"2026-12-02T11:41:42.000Z\",\"payload\":{}}";
        let parsed = parse_frame(frame).expect("parse").expect("frame");
        assert!(matches!(parsed, EngineEventFrame::Event { .. }));
    }

    #[test]
    fn a_frame_without_data_is_not_a_frame() {
        assert!(parse_frame(": keep-alive").expect("parse").is_none());
    }

    #[test]
    fn multiple_data_lines_are_joined() {
        let frame = "data: {\"id\":\"evt_4\",\ndata: \"seq\":1,\"type\":\"engine.ready\",\"ts\":\"2026-12-02T11:41:42.000Z\",\"payload\":{}}";
        let parsed = parse_frame(frame).expect("parse").expect("frame");
        assert!(matches!(parsed, EngineEventFrame::Event { .. }));
    }
}
