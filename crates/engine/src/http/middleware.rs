//! The two hand-written guards (Host allow-list, bearer token) and the contract guard.
//!
//! These live here rather than in a dependency because tower-http has no equivalent:
//!
//! - `Host` must be exactly one of the bound loopback forms. This is a **DNS-rebinding** guard, not
//!   a CSRF one, which is why it sits outside both the CSRF layer (whose own docs warn that it
//!   trusts the `Host` it is given) and the token check;
//! - the bearer check needs this crate's [`SecretToken`] (constant-time, redacted, never logged) and
//!   a security audit log, which no generic layer can provide.
//!
//! Each guard answers with the standard [`crate::http::error`] envelope and **before** the handler,
//! which is what makes "refused before any side effect" true by construction. The integration gate
//! (`tests/lifecycle.rs`) proves it with the test-only effect route.

use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::header::HOST;
use axum::middleware::Next;
use axum::response::Response;
use codedon_api::{CONTRACT_HEADER, CONTRACT_VERSION, ErrorCode};
use serde_json::json;

use crate::AUTHORIZATION_HEADER;
use crate::http::AppState;
use crate::http::error;

/// The `Host` guard: only the loopback aliases for the port we are actually listening on.
///
/// Rejections use [`ErrorCode::ForbiddenOrigin`] (403): the vocabulary has no separate `host` code
/// and inventing one would be a wire contract change for a refusal the shell and CLI never trigger.
pub async fn host_guard(
    State(state): State<Arc<AppState>>,
    request: Request,
    next: Next,
) -> Response {
    let host = request
        .headers()
        .get(HOST)
        .and_then(|value| value.to_str().ok());
    if is_allowed_host(host, state.port) {
        next.run(request).await
    } else {
        let observed = host.unwrap_or("<absent>");
        tracing::warn!(
            security = "host_rejected",
            host = observed,
            expected_port = state.port,
            "security.host_rejected"
        );
        error::error_response_with(
            ErrorCode::ForbiddenOrigin,
            "the Host header is not a loopback alias for this engine (DNS rebinding guard)",
            Some(("host", json!(observed))),
        )
    }
}

/// True when `host` is `127.0.0.1:<port>` or `localhost:<port>` (host case-insensitive, port exact).
///
/// `localhost` is accepted only with the *listening* port, and the engine never binds `localhost`
/// itself (it may resolve to `::1`). A missing `Host` (HTTP/1.0) is refused: fail closed.
#[must_use]
pub fn is_allowed_host(host: Option<&str>, port: u16) -> bool {
    let Some(host) = host else {
        return false;
    };
    let host = host.trim();
    let Some((name, host_port)) = host.rsplit_once(':') else {
        return false;
    };
    let Ok(host_port) = host_port.parse::<u16>() else {
        return false;
    };
    if host_port != port {
        return false;
    }
    name.eq_ignore_ascii_case("localhost") || name == "127.0.0.1"
}

/// The bearer-token guard: `Authorization: Bearer <64 hex chars>`, compared in constant time.
pub async fn token_guard(
    State(state): State<Arc<AppState>>,
    request: Request,
    next: Next,
) -> Response {
    let presented = request
        .headers()
        .get(AUTHORIZATION_HEADER)
        .and_then(|value| value.to_str().ok())
        .and_then(bearer_token);
    match presented {
        Some(candidate) if state.token.verify_hex(candidate) => next.run(request).await,
        Some(_) => {
            // Never log the credential; the fact of the failure is enough for the audit trail.
            tracing::warn!(security = "auth_failed", "security.auth_failed");
            error::error_response(
                ErrorCode::Unauthorized,
                "a valid Authorization: Bearer token is required (the token is in engine.json's \
                 token_path)",
            )
        }
        None => {
            tracing::warn!(security = "auth_failed", "security.auth_failed");
            error::error_response(
                ErrorCode::Unauthorized,
                "the Authorization: Bearer header is missing or malformed",
            )
        }
    }
}

/// Extract the credential from `Bearer <token>` (scheme case-insensitive per RFC 7235).
#[must_use]
pub fn bearer_token(header: &str) -> Option<&str> {
    let (scheme, token) = header.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    let token = token.trim();
    if token.is_empty() || token.contains(' ') {
        return None;
    }
    Some(token)
}

/// The contract guard: `x-codedon-contract: v1` is required on every protected request.
///
/// A missing header is a mismatch too (`426 upgrade_required`): a client that does not declare the
/// contract it speaks cannot be trusted to understand the response. `GET /v1/health` is the
/// negotiation surface and is exempt because it is on the public router.
pub async fn contract_guard(request: Request, next: Next) -> Response {
    let received = request
        .headers()
        .get(CONTRACT_HEADER)
        .and_then(|value| value.to_str().ok());
    match received {
        Some(value) if value == CONTRACT_VERSION => next.run(request).await,
        other => {
            tracing::warn!(
                security = "contract_mismatch",
                received = other.unwrap_or("<absent>"),
                expected = CONTRACT_VERSION,
                "security.contract_mismatch"
            );
            error::error_response_with(
                ErrorCode::ContractMismatch,
                format!(
                    "this engine speaks contract {CONTRACT_VERSION}; send it in the {CONTRACT_HEADER} header"
                ),
                Some((
                    "received",
                    other.map_or(serde_json::Value::Null, |value| json!(value)),
                )),
            )
        }
    }
}

/// The rejection response for `tower_http::csrf`, in the standard envelope.
#[must_use]
pub fn cross_origin_rejection() -> Response {
    tracing::warn!(
        security = "cross_origin_rejected",
        "security.cross_origin_rejected"
    );
    error::error_response(
        ErrorCode::ForbiddenOrigin,
        "cross-origin request refused: the Origin or Sec-Fetch-Site header did not match this engine",
    )
}

/// The `CatchPanicLayer` response: a panicking handler becomes a 500 envelope, and the engine keeps
/// running (the whole reason `panic = "unwind"` replaced `panic = "abort"` — architecture E8).
///
/// The panic payload is logged (it is the diagnostic) but never echoed to the client (it can contain
/// paths or data from the failing request).
pub fn panic_response(payload: Box<dyn std::any::Any + Send + 'static>) -> Response {
    let message = payload
        .downcast_ref::<&str>()
        .map(|text| (*text).to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "non-string panic payload".to_string());
    tracing::error!(
        security = "handler_panicked",
        panic = %message,
        "engine_panicked"
    );
    error::error_response(
        ErrorCode::Internal,
        "the engine hit an internal error while handling this request; it is still running",
    )
}

#[cfg(test)]
mod tests {
    use super::{bearer_token, is_allowed_host};

    #[test]
    fn the_host_allow_list_is_exact() {
        assert!(is_allowed_host(Some("127.0.0.1:51892"), 51892));
        assert!(is_allowed_host(Some("localhost:51892"), 51892));
        assert!(is_allowed_host(Some("LOCALHOST:51892"), 51892));
        assert!(is_allowed_host(Some(" 127.0.0.1:51892 "), 51892));

        // Wrong port (a second engine, a proxy, a rebinding attempt).
        assert!(!is_allowed_host(Some("127.0.0.1:51893"), 51892));
        assert!(!is_allowed_host(Some("localhost:80"), 51892));
        // Not a loopback alias.
        assert!(!is_allowed_host(Some("evil.example:51892"), 51892));
        assert!(!is_allowed_host(Some("127.0.0.2:51892"), 51892));
        assert!(!is_allowed_host(Some("[::1]:51892"), 51892));
        // Malformed / absent.
        assert!(!is_allowed_host(None, 51892));
        assert!(!is_allowed_host(Some(""), 51892));
        assert!(!is_allowed_host(Some("127.0.0.1"), 51892));
        assert!(!is_allowed_host(Some("127.0.0.1:"), 51892));
        assert!(!is_allowed_host(Some("127.0.0.1:notaport"), 51892));
    }

    #[test]
    fn the_bearer_scheme_is_case_insensitive_and_the_shape_is_strict() {
        assert_eq!(bearer_token("Bearer abc123"), Some("abc123"));
        assert_eq!(bearer_token("bearer abc123"), Some("abc123"));
        assert_eq!(bearer_token("BEARER   abc123 "), Some("abc123"));
        assert_eq!(bearer_token("Bearer"), None);
        assert_eq!(bearer_token("Basic abc123"), None);
        assert_eq!(bearer_token("Bearer "), None);
        assert_eq!(bearer_token("Bearer abc 123"), None);
        assert_eq!(bearer_token(""), None);
        assert_eq!(bearer_token("Token abc123"), None);
    }
}
