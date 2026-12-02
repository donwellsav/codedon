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
use serde::Serialize;
use serde_json::Value;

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
    let mut body = ApiErrorBody::new(code, message);
    if let Some((key, value)) = detail {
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
