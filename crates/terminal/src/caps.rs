//! Protocol capability negotiation (vendored patch P7, client half).
//!
//! The wire **generation** is frozen at 67: a major mismatch stays a hard refusal. The **minor** is
//! an additive capability number so a new UI can talk to a daemon left over from the previous app
//! version during an update window:
//!
//! - a client that omits `protocolMinor` is exactly today's minor-0 peer (old client / new daemon);
//! - an old daemon ignores the unknown field and answers without `protocolMinor`, which this module
//!   reads as minor 0 (new client / old daemon);
//! - a request that needs a newer feature than the negotiated minor fails with
//!   [`TerminalError::UnsupportedInMinor`] naming the feature and both numbers.

use codedon_terminald::protocol::{
    PROTOCOL_MINOR, PROTOCOL_VERSION, daemon_features, feature_minor,
};
use serde_json::{Value, json};

use crate::{Result, TerminalError};

/// What a daemon declared in its Hello response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DaemonCaps {
    /// The wire generation (must be 67).
    pub protocol_version: u32,
    /// The negotiated minor: `min(client minor, daemon minor)`.
    pub minor: u32,
    /// The daemon's advertised feature vocabulary (closed set).
    pub features: Vec<String>,
    /// Windows only: `conpty-viewport-v1`, used for the xterm `windowsPty` hint.
    pub resize_model: Option<String>,
    /// The daemon pid, for the fallback/diagnostics line.
    pub daemon_pid: Option<u32>,
}

impl DaemonCaps {
    /// Parse the Hello response line.
    ///
    /// Fails closed: `ok:false`, a wrong generation, or a malformed body is an error, never a
    /// silent "assume newest".
    pub fn from_hello(reply: &Value) -> Result<Self> {
        if reply["ok"] != Value::Bool(true) {
            let message = reply["error"]
                .as_str()
                .unwrap_or("daemon refused the hello without a reason");
            return Err(TerminalError::DaemonUnavailable(message.to_string()));
        }
        let version = reply["version"]
            .as_u64()
            .unwrap_or(u64::from(PROTOCOL_VERSION)) as u32;
        if version != PROTOCOL_VERSION {
            return Err(TerminalError::Protocol(format!(
                "protocol generation mismatch: expected {PROTOCOL_VERSION}, daemon answered {version}"
            )));
        }
        let daemon_minor = reply["protocolMinor"]
            .as_u64()
            .map(|minor| minor.min(u64::from(PROTOCOL_MINOR)) as u32)
            .unwrap_or(0);
        let features = reply["features"]
            .as_array()
            .map(|rows| {
                rows.iter()
                    .filter_map(|value| value.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let resize_model = reply["resizeModel"].as_str().map(str::to_string);
        let daemon_pid = reply["daemonIdentity"]["pid"]
            .as_u64()
            .map(|pid| pid as u32);
        Ok(Self {
            protocol_version: version,
            minor: daemon_minor,
            features,
            resize_model,
            daemon_pid,
        })
    }

    /// Build the capability set a *client* expects from a daemon that did not answer with a minor
    /// (the tests and the compatibility matrix use this to simulate the previous daemon build).
    #[must_use]
    pub fn legacy_minor_zero() -> Self {
        Self {
            protocol_version: PROTOCOL_VERSION,
            minor: 0,
            features: Vec::new(),
            resize_model: None,
            daemon_pid: None,
        }
    }

    /// Whether the negotiated minor is at least the feature's minor.
    #[must_use]
    pub fn supports(&self, feature: &str) -> bool {
        feature_minor(feature).is_some_and(|required| self.minor >= required)
    }

    /// Require a feature, returning the typed newer-only error otherwise.
    pub fn require(&self, feature: &str) -> Result<()> {
        let required = feature_minor(feature).ok_or_else(|| {
            TerminalError::Invalid(format!("unknown terminal feature `{feature}`"))
        })?;
        if self.minor >= required {
            Ok(())
        } else {
            Err(TerminalError::UnsupportedInMinor {
                feature: feature.to_string(),
                required,
                negotiated: self.minor,
            })
        }
    }

    /// The daemon's feature vocabulary as a stable, comma-separated diagnostic string.
    #[must_use]
    pub fn features_label(&self) -> String {
        if self.features.is_empty() {
            "none".to_string()
        } else {
            self.features.join(",")
        }
    }

    /// Why a capability is missing, ready for a status line. `None` when it is present.
    #[must_use]
    pub fn missing_reason(&self, feature: &str) -> Option<String> {
        let required = feature_minor(feature)?;
        if self.minor >= required {
            return None;
        }
        Some(format!(
            "protocol minor {required} needed for {feature}, daemon negotiated {}",
            self.minor
        ))
    }
}

/// The Hello line this client sends. `protocolMinor` is always present: an old daemon ignores it,
/// and a new daemon must know what the client can handle.
#[must_use]
pub fn hello_message(client_id: &str, token: &str, role: &str, framing: Option<&str>) -> Value {
    let mut hello = json!({
        "type": "hello",
        "version": PROTOCOL_VERSION,
        "protocolMinor": PROTOCOL_MINOR,
        "token": token,
        "clientId": client_id,
        "role": role,
    });
    if let Some(framing) = framing {
        hello["streamFraming"] = Value::String(framing.to_string());
    }
    hello
}

/// The daemon's advertised vocabulary, re-exported for diagnostics and tests.
#[must_use]
pub fn advertised_features() -> &'static [&'static str] {
    daemon_features()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn hello_reply(minor: Option<u64>, features: Option<Vec<&str>>) -> Value {
        let mut reply = json!({
            "type": "hello",
            "ok": true,
            "daemonIdentity": { "pid": 4242 },
            "resizeModel": null,
        });
        if let Some(minor) = minor {
            reply["protocolMinor"] = json!(minor);
        }
        if let Some(features) = features {
            reply["features"] = json!(features);
        }
        reply
    }

    #[test]
    fn hello_carries_the_minor_and_the_generation() {
        let hello = hello_message("shell-01", "secret", "control", None);
        assert_eq!(hello["version"], 67);
        assert_eq!(hello["protocolMinor"], PROTOCOL_MINOR);
        assert_eq!(hello["role"], "control");
        assert!(hello.get("streamFraming").is_none());
        let stream = hello_message("shell-01", "secret", "stream", Some("binary-v1"));
        assert_eq!(stream["streamFraming"], "binary-v1");
    }

    #[test]
    fn a_new_client_reading_an_old_daemon_gets_minor_zero_and_gates_capabilities() {
        // The previous daemon build does not know the field at all.
        let caps = DaemonCaps::from_hello(&hello_reply(None, None)).expect("legacy hello");
        assert_eq!(caps.minor, 0);
        assert!(!caps.supports("workspace-tag"));
        let error = caps.require("workspace-tag").expect_err("must refuse");
        assert!(error.is_unsupported_in_minor());
        let message = error.to_string();
        assert!(message.starts_with("unsupported_in_protocol_minor:"));
        assert!(message.contains("feature=workspace-tag"));
        assert!(message.contains("requires minor 2"));
        assert!(message.contains("negotiated 0"));
        // The status line explains *why* rather than failing at the call site.
        assert!(caps.missing_reason("workspace-tag").is_some());
        assert!(caps.missing_reason("transcript").is_some());
    }

    #[test]
    fn a_new_client_and_new_daemon_negotiate_the_newest_minor() {
        let caps = DaemonCaps::from_hello(&hello_reply(
            Some(u64::from(PROTOCOL_MINOR)),
            Some(advertised_features().to_vec()),
        ))
        .expect("hello");
        assert_eq!(caps.minor, PROTOCOL_MINOR);
        for feature in advertised_features() {
            assert!(caps.supports(feature), "{feature} should be supported");
            assert!(caps.missing_reason(feature).is_none());
        }
        assert_eq!(caps.daemon_pid, Some(4242));
        assert!(caps.features_label().contains("workspace-tag"));
    }

    #[test]
    fn a_daemon_claiming_a_newer_minor_is_negotiated_down() {
        let caps = DaemonCaps::from_hello(&hello_reply(Some(999), None)).expect("hello");
        assert_eq!(
            caps.minor, PROTOCOL_MINOR,
            "we cannot use a minor we do not know"
        );
    }

    #[test]
    fn hello_fails_closed() {
        let refused =
            json!({ "type": "hello", "ok": false, "error": "Invalid authentication token" });
        let error = DaemonCaps::from_hello(&refused).expect_err("refused");
        assert!(error.is_daemon_unavailable());
        let wrong_generation = json!({ "type": "hello", "ok": true, "version": 66 });
        let error = DaemonCaps::from_hello(&wrong_generation).expect_err("wrong generation");
        assert!(matches!(error, TerminalError::Protocol(_)));
        let unknown_feature = DaemonCaps::from_hello(&hello_reply(Some(3), None)).expect("hello");
        assert!(unknown_feature.require("not-a-feature").is_err());
    }

    #[test]
    fn the_legacy_caps_helper_is_honest_about_zero() {
        let caps = DaemonCaps::legacy_minor_zero();
        assert_eq!(caps.minor, 0);
        assert!(!caps.supports("workspace-tag"));
        assert_eq!(caps.features_label(), "none");
    }

    /// Phase B4: `runInTerminal` needs `exec-argv-v1` (minor 4). A daemon from the previous app
    /// version negotiates it away, and the client refuses with the typed error the Debug panel turns
    /// into "restart the terminal daemon" — never a silent shell fallback.
    #[test]
    fn exec_argv_requires_minor_four_and_fails_typed_on_an_older_daemon() {
        let legacy = DaemonCaps::from_hello(&hello_reply(Some(3), None)).expect("hello");
        assert_eq!(legacy.minor, 3);
        assert!(!legacy.supports("exec-argv-v1"));
        let error = legacy.require("exec-argv-v1").expect_err("must refuse");
        assert!(error.is_unsupported_in_minor());
        assert!(error.to_string().contains("feature=exec-argv-v1"));
        assert!(error.to_string().contains("requires minor 4"));

        let current = DaemonCaps::from_hello(&hello_reply(
            Some(u64::from(PROTOCOL_MINOR)),
            Some(vec!["exec-argv-v1"]),
        ))
        .expect("hello");
        assert!(current.supports("exec-argv-v1"));
        assert!(current.require("exec-argv-v1").is_ok());
        assert!(current.features_label().contains("exec-argv-v1"));
    }
}
