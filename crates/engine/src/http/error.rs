//! Response helpers that keep **one** error envelope on the wire.
//!
//! Every refusal this crate produces (host guard, token guard, contract guard, CSRF, 404, 405, panic)
//! goes through [`error_response`], so the shell and the CLI parse one shape:
//! `{"ok":false,"code":<closed vocabulary>,"message":<prose>,"details":{…}}` (architecture §2.3).
//!
//! The HTTP status is a projection of the [`ErrorCode`], not an independent decision — that is what
//! [`ErrorCode::http_status`] is for, and the step-3 gate asserts the projection for every refusal.

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use codedon_api::{ApiErrorBody, ErrorCode};
use codedon_core::CoreError;
use serde::Serialize;
use serde_json::{Value, json};

/// Map a `codedon-core` failure to the **one** wire envelope (research §11.2).
///
/// This is the only place the two vocabularies meet: core may not depend on `codedon-api`, so the
/// mapping is mechanical and exhaustive here. Detail fields carry ids, rule names and counts —
/// never file content and never a secret value.
pub fn core_error(error: CoreError) -> Response {
    let code = match &error {
        CoreError::UnknownWorkspace { .. } => ErrorCode::WorkspaceNotFound,
        CoreError::DuplicateRoot { .. } => ErrorCode::WorkspaceExists,
        CoreError::RootMissing { .. } => ErrorCode::WorkspacePathMissing,
        CoreError::RootNotDir { .. } => ErrorCode::WorkspacePathNotDirectory,
        CoreError::RootForbidden { .. } => ErrorCode::WorkspacePathForbidden,
        CoreError::WorkspaceNotTrusted { .. } => ErrorCode::WorkspaceNotTrusted,
        CoreError::Limit { .. } => ErrorCode::WorkspaceLimit,
        CoreError::PathEscapes { .. } => ErrorCode::PathEscapesRoot,
        CoreError::LeafIsSymlink { .. } => ErrorCode::SymlinkRefused,
        CoreError::VcsInternal { .. } => ErrorCode::WorkspacePathForbidden,
        CoreError::SecretRefused { .. } => ErrorCode::FileSecretRefused,
        CoreError::NotFound { .. } => ErrorCode::FileNotFound,
        CoreError::Exists { .. } => ErrorCode::FileExists,
        CoreError::IsDirectory { .. } => ErrorCode::FileIsDirectory,
        CoreError::NotDirectory { .. } => ErrorCode::FileNotDirectory,
        CoreError::NotEmpty { .. } => ErrorCode::FileNotEmpty,
        CoreError::DigestConflict { .. } => ErrorCode::FileConflict,
        CoreError::TooLarge { .. } => ErrorCode::FileTooLarge,
        CoreError::Binary { .. } => ErrorCode::FileBinary,
        CoreError::EncodingUnsupported { .. } => ErrorCode::FileEncodingUnsupported,
        CoreError::CrossDevice | CoreError::InvalidRequest { .. } => ErrorCode::InvalidRequest,
        CoreError::InvalidPath { .. } => ErrorCode::InvalidPath,
        CoreError::EventCursorInvalid { .. } => ErrorCode::EventCursorInvalid,
        CoreError::EventTooLarge { .. } => ErrorCode::PayloadTooLarge,
        CoreError::Unavailable { .. } | CoreError::WatcherUnavailable { .. } => {
            ErrorCode::Unavailable
        }
        CoreError::Clock { .. } | CoreError::Io { .. } => ErrorCode::Internal,
    };
    let body = ApiErrorBody::new(code, error.to_string());
    let body = match &error {
        CoreError::DuplicateRoot {
            existing,
            requested,
        } => body
            .with_detail("existing", json!(existing))
            .with_detail("requested", json!(requested)),
        CoreError::RootForbidden { path, reason } => body
            .with_detail("path", json!(path))
            .with_detail("reason", json!(reason.as_str())),
        CoreError::Limit {
            limit,
            current,
            max,
        } => body
            .with_detail("limit", json!(limit.as_str()))
            .with_detail("current", json!(current))
            .with_detail("max", json!(max)),
        CoreError::VcsInternal { path } => body
            .with_detail("path", json!(path))
            .with_detail("reason", json!("vcs_internal")),
        CoreError::SecretRefused { rule, path } => body
            .with_detail("rule", json!(rule))
            .with_detail("path", json!(path)),
        CoreError::DigestConflict { path, current } => {
            body.with_detail("path", json!(path)).with_detail(
                "current",
                json!(current.as_ref().map(codedon_model::FileDigest::as_str)),
            )
        }
        CoreError::TooLarge { size, limit } => body
            .with_detail("size", json!(size))
            .with_detail("limit", json!(limit)),
        CoreError::CrossDevice => body.with_detail("reason", json!("cross_device")),
        CoreError::EventCursorInvalid { cursor } => body.with_detail("cursor", json!(cursor)),
        CoreError::EventTooLarge { bytes, limit } => body
            .with_detail("bytes", json!(bytes))
            .with_detail("limit", json!(limit)),
        CoreError::PathEscapes { path } | CoreError::LeafIsSymlink { path } => {
            body.with_detail("path", json!(path))
        }
        _ => body,
    };
    if matches!(code, ErrorCode::Internal) {
        tracing::error!(
            code = error.code(),
            error = %error,
            "core.internal_error"
        );
    } else {
        tracing::info!(
            code = error.code(),
            error = %error,
            "core.request_refused"
        );
    }
    let status =
        StatusCode::from_u16(code.http_status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    (status, Json(body)).into_response()
}

/// Map a workspace-service failure (index/lsp) onto the one wire envelope.
///
/// Core refusals keep their existing mapping (the service wraps them when the failure happened
/// inside an index/lsp call, so `codedon-core`'s vocabulary still decides the code).
pub fn service_error(error: crate::services::ServiceError) -> Response {
    if let crate::services::ServiceError::Core(core_failure) = error {
        return core_error(core_failure);
    }
    let code = error.code();
    let message = error.message();
    let details = error.details();
    tracing::info!(code = %code, error = %message, "service.request_refused");
    error_response_details(code, message, details)
}

/// Map a debugger-service failure onto the one wire envelope.
///
/// Core refusals (unknown/untrusted workspace) keep their existing mapping: the DAP service wraps
/// them when the failure happened inside a debug call, and the workspace vocabulary decides the
/// code. Every other variant has its own closed `dap_*` code, so the client can choose (install
/// hint, trust prompt, elevation, refresh, disable).
pub fn dap_error(error: crate::dap::DapServiceError) -> Response {
    if let crate::dap::DapServiceError::Core(core_failure) = error {
        return core_error(core_failure);
    }
    let code = error.code();
    let message = error.to_string();
    let mut details: std::collections::BTreeMap<String, Value> = std::collections::BTreeMap::new();
    match &error {
        crate::dap::DapServiceError::AdapterNotFound { adapter, reason } => {
            details.insert("adapter".to_string(), json!(adapter));
            details.insert("reason".to_string(), json!(reason));
        }
        crate::dap::DapServiceError::StaleReference
        | crate::dap::DapServiceError::InvalidState(_) => {
            details.insert("reason".to_string(), json!("stale_or_invalid_state"));
        }
        crate::dap::DapServiceError::AttachDenied(_) => {
            details.insert("reason".to_string(), json!("attach_denied"));
        }
        _ => {}
    }
    if matches!(code, ErrorCode::Internal) {
        tracing::error!(code = %code, error = %message, "dap.internal_error");
    } else {
        tracing::info!(code = %code, error = %message, "dap.request_refused");
    }
    error_response_details(code, message, details)
}

/// A JSON response with an explicit status.
pub fn json_response<T: Serialize>(status: StatusCode, body: &T) -> Response {
    (status, Json(body)).into_response()
}

/// The standard error envelope for `code`, with a human message.
pub fn error_response(code: ErrorCode, message: impl Into<String>) -> Response {
    error_response_with(code, message, None)
}

/// The standard error envelope with one code-specific detail field.
pub fn error_response_with(
    code: ErrorCode,
    message: impl Into<String>,
    detail: Option<(&str, Value)>,
) -> Response {
    let mut details: std::collections::BTreeMap<String, Value> = std::collections::BTreeMap::new();
    if let Some((key, value)) = detail {
        details.insert(key.to_string(), value);
    }
    error_response_details(code, message, details)
}

/// The standard error envelope with a full code-specific detail map.
///
/// The document routes need several details at once (a conflict's `kind`, `disk_digest`,
/// `disk_mtime`, `served_digest`; an encoding refusal's `encoding`, `offset`), which is why this
/// exists next to the one-field helper.
pub fn error_response_details(
    code: ErrorCode,
    message: impl Into<String>,
    details: std::collections::BTreeMap<String, Value>,
) -> Response {
    let mut body = ApiErrorBody::new(code, message);
    for (key, value) in details {
        body = body.with_detail(key, value);
    }
    let status =
        StatusCode::from_u16(code.http_status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    (status, Json(body)).into_response()
}

/// The route fallback: an unknown path is the error envelope, not axum's empty 404.
pub async fn not_found() -> Response {
    error_response(
        ErrorCode::NotFound,
        "no such route; see GET /v1/health and the /v1 contract",
    )
}

/// The method fallback: a known path with the wrong method is `405 method_not_allowed`.
pub async fn method_not_allowed() -> Response {
    error_response(
        ErrorCode::MethodNotAllowed,
        "this route exists but not for that HTTP method",
    )
}

#[cfg(test)]
mod tests {
    use axum::body::to_bytes;
    use axum::http::StatusCode;

    use super::{error_response, json_response, method_not_allowed, not_found};
    use codedon_api::{ApiErrorBody, ErrorCode};

    async fn body_json(response: axum::response::Response) -> serde_json::Value {
        let bytes = to_bytes(response.into_body(), 64 * 1024)
            .await
            .expect("body");
        serde_json::from_slice(&bytes).expect("json")
    }

    #[tokio::test]
    async fn the_error_envelope_is_the_api_shape() {
        let response = error_response(ErrorCode::Unauthorized, "missing bearer token");
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        let bytes = to_bytes(response.into_body(), 64 * 1024)
            .await
            .expect("body");
        let parsed: ApiErrorBody = serde_json::from_slice(&bytes).expect("error envelope");
        assert_eq!(parsed.code(), ErrorCode::Unauthorized);
        assert_eq!(parsed.message(), "missing bearer token");
        assert_eq!(parsed.http_status(), 401);
    }

    #[tokio::test]
    async fn details_are_carried_and_status_is_projected() {
        let response = super::error_response_with(
            ErrorCode::ContractMismatch,
            "contract mismatch",
            Some(("expected", serde_json::json!("v1"))),
        );
        assert_eq!(response.status(), StatusCode::UPGRADE_REQUIRED);
        let json = body_json(response).await;
        assert_eq!(json["code"], "contract_mismatch");
        assert_eq!(json["details"]["expected"], "v1");
    }

    #[tokio::test]
    async fn the_fallbacks_are_envelopes() {
        let response = not_found().await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert_eq!(body_json(response).await["code"], "not_found");

        let response = method_not_allowed().await;
        assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED);
        assert_eq!(body_json(response).await["code"], "method_not_allowed");
    }

    #[tokio::test]
    async fn json_response_sets_the_content_type() {
        let response = json_response(StatusCode::OK, &serde_json::json!({"ok": true}));
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response
                .headers()
                .get(axum::http::header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok()),
            Some("application/json")
        );
    }
}
