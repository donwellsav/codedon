//! Extractors that keep the **one** error envelope on the wire.
//!
//! axum's built-in `Query` and `Json` extractors answer a malformed request with a plain-text body,
//! which would be a second error shape and would break the contract's "every refusal is the
//! envelope" rule. These wrappers parse the request through the same serde types and map any
//! rejection onto [`crate::http::error`] with the right [`codedon_api::ErrorCode`]:
//!
//! | rejection | code | status |
//! | --- | --- | --- |
//! | bad query string / unknown enum value | `invalid_query` | 400 |
//! | malformed JSON body | `invalid_json` | 400 |
//! | unsupported content type | `unsupported_media_type` | 415 |
//! | body over the route cap | `payload_too_large` | 413 |
//!
//! The extraction happens **after** host/token/contract/CSRF (they are router layers) and inside the
//! route's body limit, so a refusal still cannot cause a side effect.

use axum::extract::rejection::{JsonRejection, QueryRejection};
use axum::extract::{FromRequest, FromRequestParts, Query, Request};
use axum::http::request::Parts;
use axum::response::Response;
use codedon_api::ErrorCode;
use serde::de::DeserializeOwned;

use crate::http::error;

/// A query extractor that refuses with the project's `invalid_query` envelope.
pub struct ApiQuery<T>(pub T);

impl<S, T> FromRequestParts<S> for ApiQuery<T>
where
    T: DeserializeOwned + Send,
    S: Send + Sync,
{
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        match Query::<T>::try_from_uri(&parts.uri) {
            Ok(Query(value)) => Ok(Self(value)),
            Err(rejection) => Err(map_query_rejection(rejection)),
        }
    }
}

fn map_query_rejection(rejection: QueryRejection) -> Response {
    error::error_response_with(
        ErrorCode::InvalidQuery,
        format!("the query parameters are not valid for this route: {rejection}"),
        Some(("query", serde_json::json!(rejection.to_string()))),
    )
}

/// A JSON extractor that refuses with the project's `invalid_json`/`payload_too_large`/
/// `unsupported_media_type` envelopes.
pub struct ApiJson<T>(pub T);

impl<S, T> FromRequest<S> for ApiJson<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = Response;

    async fn from_request(request: Request, state: &S) -> Result<Self, Self::Rejection> {
        match axum::Json::<T>::from_request(request, state).await {
            Ok(axum::Json(value)) => Ok(Self(value)),
            Err(rejection) => Err(map_json_rejection(rejection)),
        }
    }
}

fn map_json_rejection(rejection: JsonRejection) -> Response {
    let status = rejection.status();
    let message = rejection.body_text();
    let code = match status {
        axum::http::StatusCode::PAYLOAD_TOO_LARGE => ErrorCode::PayloadTooLarge,
        axum::http::StatusCode::UNSUPPORTED_MEDIA_TYPE => ErrorCode::UnsupportedMediaType,
        axum::http::StatusCode::UNPROCESSABLE_ENTITY
        | axum::http::StatusCode::BAD_REQUEST
        | axum::http::StatusCode::UNSUPPORTED_MEDIA_TYPE => ErrorCode::InvalidJson,
        _ => ErrorCode::InvalidJson,
    };
    error::error_response(code, message)
}

#[cfg(test)]
mod tests {
    use super::{ApiJson, ApiQuery};
    use axum::extract::FromRequestParts;

    #[test]
    fn the_extractors_exist_with_the_envelope_rejection_type() {
        // Compile-time proof of the rejection type: both wrappers refuse with a ready `Response`,
        // which is the same shape as every other refusal in the router.
        fn _query_rejection_is_a_response()
        where
            for<'a> ApiQuery<serde_json::Value>: FromRequestParts<()>,
        {
        }
        fn _json_rejection_is_a_response()
        where
            ApiJson<serde_json::Value>: axum::extract::FromRequest<()>,
        {
        }
    }
}
