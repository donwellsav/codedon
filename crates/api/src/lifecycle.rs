//! `POST /v1/shutdown` — the lifecycle route the CLI and the Tauri shell use to stop the engine.
//!
//! `stop` is an **authenticated HTTP request**, never a signal or a pid kill: the engine runs the
//! graceful-shutdown sequence and exits `0` (research `docs/research/step-3-engine-stack.md` §7.1,
//! architecture §2.5 / E6). The response is returned *before* the server finishes draining, so the
//! caller always learns that the request was accepted rather than seeing a dropped connection.
//!
//! This route is part of the `/v1` contract (it appears in [`crate::ROUTES`]) even though it is a
//! daemon-lifecycle route rather than a workspace route: the shell and the CLI both speak the same
//! handshake (contract header + bearer token), and a second lifecycle transport would be a second
//! auth path.

use serde::{Deserialize, Serialize};

use crate::health::EngineState;

/// The `POST /v1/shutdown` response: the request was accepted and shutdown has begun.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShutdownResponse {
    /// Always `true`; a refusal is the error envelope, never `ok: false` here.
    pub ok: bool,
    /// The engine state this response was produced in (`stopping`).
    pub state: EngineState,
}

impl ShutdownResponse {
    /// The response for an accepted shutdown request.
    #[must_use]
    pub fn accepted() -> Self {
        Self {
            ok: true,
            state: EngineState::Stopping,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{EngineState, ShutdownResponse};

    #[test]
    fn the_accepted_response_is_stopping() {
        let response = ShutdownResponse::accepted();
        assert!(response.ok);
        assert_eq!(response.state, EngineState::Stopping);
    }

    #[test]
    fn it_round_trips() {
        let response = ShutdownResponse::accepted();
        let json = serde_json::to_string(&response).expect("json");
        assert_eq!(json, "{\"ok\":true,\"state\":\"stopping\"}");
        let parsed: ShutdownResponse = serde_json::from_str(&json).expect("parse");
        assert_eq!(parsed, response);
    }
}
