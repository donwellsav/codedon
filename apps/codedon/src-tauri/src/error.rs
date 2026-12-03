//! The shell's error envelope — the engine's envelope plus the one field the UI needs.
//!
//! The engine's HTTP error body is `{ "ok": false, "code", "message", "details"? }` with a closed
//! `codedon-api::ErrorCode` vocabulary (`crates/api/src/error.rs`). The shell returns **the same
//! keys** so the UI never branches on transport (research §10.2), and adds `retryable` — which the
//! engine derives from the code but does not put on the wire — so a view-model can decide whether
//! to offer "Retry" without duplicating the engine's retryability table in TypeScript.
//!
//! This type is `ts-rs`-generated (`ShellError` in the bindings): the webview's rejection value.

use serde::Serialize;
use serde_json::Value;

/// The stable shell-side error codes (engine codes pass through unchanged).
pub mod codes {
    /// The engine record/token could not be read or the daemon is not reachable.
    pub const ENGINE_UNAVAILABLE: &str = "engine_unavailable";
    /// The engine is reachable but not in the `ready` state.
    pub const ENGINE_NOT_READY: &str = "engine_not_ready";
    /// The engine binary could not be found or could not be spawned.
    pub const ENGINE_SPAWN_FAILED: &str = "engine_spawn_failed";
    /// The engine speaks a different contract version than this shell.
    pub const ENGINE_CONTRACT_MISMATCH: &str = "engine_contract_mismatch";
    /// A restart was requested while the idle gate is closed.
    pub const RESTART_DEFERRED: &str = "restart_deferred";
    /// A command argument did not validate (the shell's own validation, before the engine).
    pub const INVALID_ARGUMENT: &str = "invalid_argument";
    /// The shell could not complete an internal step (a bug, not a user error).
    pub const INTERNAL: &str = "internal";
    /// The engine's discovery/token files are stale or malformed.
    pub const ENGINE_RECORD_INVALID: &str = "engine_record_invalid";
    /// No engine is supervised in this window.
    pub const ENGINE_NOT_SUPERVISED: &str = "engine_not_supervised";
    /// An event subscription with this id does not exist.
    pub const EVENT_SUBSCRIPTION_UNKNOWN: &str = "event_subscription_unknown";
    /// An update install was refused because the app is busy (engine work or live terminal
    /// sessions); the details name what is running and that `force` is available.
    pub const UPDATE_INSTALL_DEFERRED: &str = "update_install_deferred";
}

/// The one error shape every command returns on failure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ShellError {
    /// Always `false` (the engine's envelope carries the same field).
    pub ok: bool,
    /// Stable machine code; engine codes are the closed `codedon-api::ErrorCode` vocabulary.
    pub code: String,
    /// Human-readable message (safe to show; never contains a token or a secret).
    pub message: String,
    /// Whether retrying the same call may succeed.
    pub retryable: bool,
    /// Optional structured detail (field names, engine status code, …).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    #[ts(type = "unknown")]
    pub details: Option<Value>,
}

impl From<codedon_config::ConfigError> for ShellError {
    fn from(error: codedon_config::ConfigError) -> Self {
        Self::new(error.code(), error.to_string())
    }
}

impl From<serde_json::Error> for ShellError {
    fn from(error: serde_json::Error) -> Self {
        Self::new(
            codes::INTERNAL,
            format!("cannot serialize the payload: {error}"),
        )
    }
}

impl ShellError {
    /// Build an error from a code and message.
    #[must_use]
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            ok: false,
            code: code.into(),
            message: message.into(),
            retryable: false,
            details: None,
        }
    }

    /// Mark the error retryable.
    #[must_use]
    pub fn retryable(mut self) -> Self {
        self.retryable = true;
        self
    }

    /// Attach structured details.
    #[must_use]
    pub fn with_details(mut self, details: Value) -> Self {
        self.details = Some(details);
        self
    }

    /// The code.
    #[must_use]
    pub fn code(&self) -> &str {
        &self.code
    }

    /// The message.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }

    /// True when retrying may succeed.
    #[must_use]
    pub fn is_retryable(&self) -> bool {
        self.retryable
    }

    /// An invalid-argument error naming the offending field.
    #[must_use]
    pub fn invalid_argument(field: &str, message: impl Into<String>) -> Self {
        Self::new(
            codes::INVALID_ARGUMENT,
            format!("`{field}`: {}", message.into()),
        )
        .with_details(serde_json::json!({ "field": field }))
    }

    /// An internal error (never the user's fault; always reported).
    #[must_use]
    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(codes::INTERNAL, message)
    }
}

impl std::fmt::Display for ShellError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for ShellError {}

impl From<crate::engine::EngineError> for ShellError {
    fn from(error: crate::engine::EngineError) -> Self {
        error.into_shell_error()
    }
}

#[cfg(test)]
mod tests {
    use super::{ShellError, codes};

    #[test]
    fn the_envelope_has_the_engine_keys_plus_retryable() {
        let error = ShellError::new(codes::ENGINE_UNAVAILABLE, "the engine is not running")
            .retryable()
            .with_details(serde_json::json!({"attempt": 2}));
        let json = serde_json::to_value(&error).expect("json");
        assert_eq!(json["ok"], false);
        assert_eq!(json["code"], "engine_unavailable");
        assert_eq!(json["message"], "the engine is not running");
        assert_eq!(json["retryable"], true);
        assert_eq!(json["details"]["attempt"], 2);
    }

    #[test]
    fn details_are_omitted_when_absent() {
        let json = serde_json::to_value(ShellError::internal("boom")).expect("json");
        assert!(json.get("details").is_none());
    }

    #[test]
    fn shell_codes_are_snake_case_and_distinct() {
        let mut seen = std::collections::BTreeSet::new();
        for code in [
            codes::ENGINE_UNAVAILABLE,
            codes::ENGINE_NOT_READY,
            codes::ENGINE_SPAWN_FAILED,
            codes::ENGINE_CONTRACT_MISMATCH,
            codes::RESTART_DEFERRED,
            codes::INVALID_ARGUMENT,
            codes::INTERNAL,
            codes::ENGINE_RECORD_INVALID,
            codes::ENGINE_NOT_SUPERVISED,
            codes::EVENT_SUBSCRIPTION_UNKNOWN,
        ] {
            assert!(
                code.chars().all(|character| character.is_ascii_lowercase()
                    || character.is_ascii_digit()
                    || character == '_'),
                "{code}"
            );
            assert!(seen.insert(code), "duplicate shell code {code}");
        }
    }
}
