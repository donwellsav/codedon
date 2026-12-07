//! `/v1/egress` handlers: the mode toggle, status card and ledger page.

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use codedon_api::{EgressLedgerQuery, EgressModeRequest};

use crate::http::AppState;
use crate::http::error;
use crate::http::extract::{ApiJson, ApiQuery};

/// `GET/PUT /v1/egress`.
pub const EGRESS_PATH: &str = "/v1/egress";
/// `GET /v1/egress/ledger`.
pub const EGRESS_LEDGER_PATH: &str = "/v1/egress/ledger";

/// `GET /v1/egress`.
pub async fn status(State(state): State<Arc<AppState>>) -> Response {
    error::json_response(StatusCode::OK, &state.egress.status(50))
}

/// `PUT /v1/egress`.
pub async fn set_mode(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<EgressModeRequest>,
) -> Response {
    error::json_response(StatusCode::OK, &state.egress.set_offline(request.offline))
}

/// `GET /v1/egress/ledger`.
pub async fn ledger(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<EgressLedgerQuery>,
) -> Response {
    error::json_response(StatusCode::OK, &state.egress.ledger(&query))
}

#[cfg(test)]
mod tests {
    use codedon_api::ROUTES;

    #[test]
    fn every_egress_route_is_in_the_contract_table() {
        for path in [super::EGRESS_PATH, super::EGRESS_LEDGER_PATH] {
            assert!(
                ROUTES.iter().any(|route| route.path == path),
                "{path} is not a contract route"
            );
        }
    }
}
