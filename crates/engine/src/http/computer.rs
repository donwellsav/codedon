//! `/v1/computer` handlers (schema revision 22).
//!
//! Every route is a bounded call into [`crate::computer::ComputerService`]: the service owns the
//! driver and the audit log, and it re-checks the target policy before the driver runs. The
//! handlers add the wire mapping, the per-call T2 consent check and the key-vocabulary preflight,
//! then append a receipt for every mutation.
//!
//! The blocking driver calls run on `spawn_blocking` because UI Automation and GDI are synchronous
//! and can take hundreds of milliseconds; a handler task must never block the runtime.

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use base64::Engine as _;
use codedon_api::{
    ComputerActionRequest, ComputerActionResponse, ComputerAppsResponse, ComputerAuditQuery,
    ComputerAuditResponse, ComputerKeyRequest, ComputerKeyResponse, ComputerNodeView,
    ComputerReceiptView, ComputerScreenshotQuery, ComputerScreenshotResponse,
    ComputerStatusResponse, ComputerTreeQuery, ComputerTreeResponse, ComputerTypeRequest,
    ComputerTypeResponse, ComputerWaitRequest, ComputerWaitResponse, ComputerWindowView,
    ComputerWindowsResponse, ErrorCode,
};
use codedon_computer::{ActionRequest, KeyRequest, Modifier, TextRequest, WaitFor, WaitRequest};

use crate::computer::{ComputerService, action_from_wire, bounds_view, driver_error};
use crate::http::AppState;
use crate::http::error;
use crate::http::extract::{ApiJson, ApiQuery};

/// `GET /v1/computer/status`.
pub const STATUS_PATH: &str = "/v1/computer/status";
/// `GET /v1/computer/apps`.
pub const APPS_PATH: &str = "/v1/computer/apps";
/// `GET /v1/computer/windows`.
pub const WINDOWS_PATH: &str = "/v1/computer/windows";
/// `POST /v1/computer/tree`.
pub const TREE_PATH: &str = "/v1/computer/tree";
/// `GET /v1/computer/screenshot`.
pub const SCREENSHOT_PATH: &str = "/v1/computer/screenshot";
/// `POST /v1/computer/action`.
pub const ACTION_PATH: &str = "/v1/computer/action";
/// `POST /v1/computer/type`.
pub const TYPE_PATH: &str = "/v1/computer/type";
/// `POST /v1/computer/key`.
pub const KEY_PATH: &str = "/v1/computer/key";
/// `POST /v1/computer/wait`.
pub const WAIT_PATH: &str = "/v1/computer/wait";
/// `GET /v1/computer/audit`.
pub const AUDIT_PATH: &str = "/v1/computer/audit";

/// Run one blocking service call on the blocking pool, mapping a join failure to `500`.
async fn blocking<T, F>(work: F) -> Result<T, Response>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, Response> + Send + 'static,
{
    match tokio::task::spawn_blocking(work).await {
        Ok(result) => result,
        Err(join) => Err(error::error_response(
            ErrorCode::Internal,
            format!("the computer-use task failed: {join}"),
        )),
    }
}

fn service(state: &AppState) -> Arc<ComputerService> {
    Arc::clone(&state.computer)
}

fn window_view(window: codedon_computer::WindowInfo) -> ComputerWindowView {
    ComputerWindowView {
        window_id: window.window_id,
        pid: window.pid,
        process_name: window.process_name,
        title: window.title,
        class_name: window.class_name,
        bounds: bounds_view(window.bounds),
        visible: window.visible,
        elevated: window.elevated,
        accessible: window.accessible,
        password_manager: window.password_manager,
    }
}

fn node_view(node: &codedon_computer::Node) -> ComputerNodeView {
    ComputerNodeView {
        id: node.id.clone(),
        role: node.role.clone(),
        name: node.name.clone(),
        value: node.value.clone(),
        enabled: node.enabled,
        offscreen: node.offscreen,
        patterns: node.patterns.clone(),
        bounds: node.bounds.map(bounds_view),
        children: node.children.iter().map(node_view).collect(),
    }
}

/// A snapshot id is opaque to the route, but it must be a non-empty token: an empty one is a
/// client bug that would otherwise act on whatever the driver last saw.
fn snapshot_token(snapshot: &str) -> Result<(), Response> {
    if snapshot.is_empty() || snapshot.len() > 128 {
        return Err(error::error_response(
            ErrorCode::ComputerSnapshotStale,
            "the request names no usable snapshot id; take a fresh tree snapshot",
        ));
    }
    Ok(())
}

/// An element id is a tree path (`0`, `0.2`, `0.2.1`). Refuse anything else before the driver sees
/// it: the driver resolves by path, so this is also the injection boundary.
fn element_path(element: &str) -> Result<(), Response> {
    let valid = !element.is_empty()
        && element.len() <= 128
        && element
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()));
    if valid {
        Ok(())
    } else {
        Err(error::error_response(
            ErrorCode::ComputerInvalidAction,
            format!("`{element}` is not an element path (`0`, `0.2`, `0.2.1`)"),
        ))
    }
}

#[allow(clippy::too_many_arguments)] // the receipt's field identity is the point
fn receipt_view(
    service: &ComputerService,
    driver: &str,
    tier: &str,
    action: &str,
    window: i64,
    element: Option<String>,
    snapshot_before: Option<String>,
    outcome: &codedon_computer::Outcome,
) -> ComputerReceiptView {
    let (audit_id, at) = service.record(
        tier_tier(tier),
        action,
        window,
        element.clone(),
        snapshot_before.clone(),
        outcome,
    );
    ComputerReceiptView {
        driver: driver.to_string(),
        tier: tier.to_string(),
        action: action.to_string(),
        window,
        element,
        snapshot_before,
        snapshot_after: outcome.snapshot_after.clone(),
        screenshot_sha256: outcome.screenshot_sha256.clone(),
        sent: outcome.sent,
        effect_verified: outcome.effect_verified,
        detail: outcome.detail.clone(),
        at,
        audit_id,
    }
}

fn tier_tier(tier: &str) -> codedon_computer::Tier {
    if tier == "t2" {
        codedon_computer::Tier::RawInput
    } else {
        codedon_computer::Tier::Semantic
    }
}

/// `GET /v1/computer/status`.
pub async fn status(State(state): State<Arc<AppState>>) -> Response {
    let body: ComputerStatusResponse = state.computer.status();
    error::json_response(StatusCode::OK, &body)
}

/// `GET /v1/computer/apps`.
pub async fn apps(State(state): State<Arc<AppState>>) -> Response {
    let computer = service(&state);
    let result = blocking(move || {
        computer
            .driver()
            .list_apps()
            .map(|apps| ComputerAppsResponse {
                apps: apps
                    .into_iter()
                    .map(|app| codedon_api::ComputerAppView {
                        pid: app.pid,
                        name: app.name,
                        window_count: app.window_count,
                        elevated: app.elevated,
                        password_manager: app.password_manager,
                    })
                    .collect(),
            })
            .map_err(driver_error)
    })
    .await;
    match result {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(response) => response,
    }
}

/// `GET /v1/computer/windows`.
pub async fn windows(State(state): State<Arc<AppState>>) -> Response {
    let computer = service(&state);
    let result = blocking(move || {
        computer
            .driver()
            .list_windows()
            .map(|windows| ComputerWindowsResponse {
                windows: windows.into_iter().map(window_view).collect(),
                truncated: false,
            })
            .map_err(driver_error)
    })
    .await;
    match result {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(response) => response,
    }
}

/// `POST /v1/computer/tree`.
pub async fn tree(
    State(state): State<Arc<AppState>>,
    ApiJson(query): ApiJson<ComputerTreeQuery>,
) -> Response {
    let computer = service(&state);
    let result = blocking(move || {
        // The engine re-checks the target policy before the driver reads the tree: a password
        // manager or elevated window is refused even if a route bug skipped the check.
        computer.find_window(query.window)?;
        let limits = codedon_computer::SnapshotLimits::bounded(query.max_depth, query.max_nodes);
        let snapshot = computer
            .driver()
            .snapshot(query.window, limits)
            .map_err(driver_error)?;
        Ok(ComputerTreeResponse {
            snapshot: snapshot.snapshot_id,
            window: window_view(snapshot.window),
            root: node_view(&snapshot.root),
            node_count: snapshot.node_count,
            truncated: snapshot.truncated,
            depth_truncated: snapshot.depth_truncated,
        })
    })
    .await;
    match result {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(response) => response,
    }
}

/// `GET /v1/computer/screenshot`.
pub async fn screenshot(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<ComputerScreenshotQuery>,
) -> Response {
    let computer = service(&state);
    let result = blocking(move || {
        computer.find_window(query.window)?;
        let shot = computer
            .driver()
            .screenshot(query.window)
            .map_err(driver_error)?;
        Ok(ComputerScreenshotResponse {
            window: shot.window,
            width: shot.width,
            height: shot.height,
            sha256: shot.sha256,
            bounds: bounds_view(shot.bounds),
            png_base64: base64::engine::general_purpose::STANDARD.encode(&shot.png),
        })
    })
    .await;
    match result {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(response) => response,
    }
}

/// `POST /v1/computer/action` (tier T1).
pub async fn action(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<ComputerActionRequest>,
) -> Response {
    if let Err(response) = snapshot_token(&request.snapshot) {
        return response;
    }
    if let Err(response) = element_path(&request.element) {
        return response;
    }
    let action = match action_from_wire(
        request.action,
        request.value,
        request.horizontal,
        request.vertical,
    ) {
        Ok(action) => action,
        Err(response) => return response,
    };
    let computer = service(&state);
    let result = blocking(move || {
        computer.find_window(request.window)?;
        let driver_request = ActionRequest {
            window: request.window,
            snapshot: request.snapshot.clone(),
            element: request.element.clone(),
            action,
        };
        let outcome = computer
            .driver()
            .action(&driver_request)
            .map_err(driver_error)?;
        let driver = computer.capabilities_view().driver;
        let receipt = receipt_view(
            &computer,
            &driver,
            "t1",
            driver_request.action.as_str(),
            request.window,
            Some(request.element),
            Some(request.snapshot),
            &outcome,
        );
        Ok(ComputerActionResponse { receipt })
    })
    .await;
    match result {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(response) => response,
    }
}

/// `POST /v1/computer/type` (tier T2; requires `consent:true`).
pub async fn type_text(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<ComputerTypeRequest>,
) -> Response {
    if !request.consent {
        return error::error_response(
            ErrorCode::ComputerConsentRequired,
            "tier T2 text input requires an explicit per-call consent (body `consent:true`)",
        );
    }
    if request.text.len() > codedon_computer::MAX_TEXT_BYTES {
        return error::error_response(
            ErrorCode::ComputerInvalidAction,
            format!(
                "`text` is {} bytes; one type request is capped at {} bytes",
                request.text.len(),
                codedon_computer::MAX_TEXT_BYTES
            ),
        );
    }
    if let Some(element) = &request.element
        && let Err(response) = element_path(element)
    {
        return response;
    }
    let computer = service(&state);
    let result = blocking(move || {
        computer.find_window(request.window)?;
        let driver_request = TextRequest {
            window: request.window,
            text: request.text.clone(),
            element: request.element.clone(),
            submit: request.submit,
            consent: true,
        };
        let outcome = computer
            .driver()
            .type_text(&driver_request)
            .map_err(driver_error)?;
        let driver = computer.capabilities_view().driver;
        let receipt = receipt_view(
            &computer,
            &driver,
            "t2",
            "type",
            request.window,
            request.element,
            None,
            &outcome,
        );
        Ok(ComputerTypeResponse { receipt })
    })
    .await;
    match result {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(response) => response,
    }
}

/// `POST /v1/computer/key` (tier T2; requires `consent:true`).
pub async fn key(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<ComputerKeyRequest>,
) -> Response {
    if !request.consent {
        return error::error_response(
            ErrorCode::ComputerConsentRequired,
            "tier T2 key input requires an explicit per-call consent (body `consent:true`)",
        );
    }
    let modifiers: Vec<Modifier> = request
        .modifiers
        .iter()
        .map(|modifier| match modifier {
            codedon_api::ComputerKeyModifier::Shift => Modifier::Shift,
            codedon_api::ComputerKeyModifier::Control => Modifier::Control,
            codedon_api::ComputerKeyModifier::Alt => Modifier::Alt,
        })
        .collect();
    let driver_request = KeyRequest {
        window: request.window,
        modifiers,
        keys: request.keys.clone(),
        consent: true,
    };
    // The engine checks the closed vocabulary and the system-shortcut policy *before* the driver:
    // this is the policy enforcement point the route contract promises.
    match codedon_computer::safety::validate_keys(&driver_request) {
        Ok(()) => {}
        Err(codedon_computer::safety::KeyRefusal::SystemShortcut { shortcut }) => {
            return error::error_response_details(
                ErrorCode::ComputerRefused,
                format!("`{shortcut}` is a system shortcut and is refused"),
                [("refusal".to_string(), serde_json::json!("system_shortcut"))]
                    .into_iter()
                    .collect(),
            );
        }
        Err(refusal) => {
            return error::error_response(ErrorCode::ComputerInvalidAction, refusal.reason());
        }
    }
    let computer = service(&state);
    let result = blocking(move || {
        computer.find_window(driver_request.window)?;
        let outcome = computer
            .driver()
            .press_keys(&driver_request)
            .map_err(driver_error)?;
        let driver = computer.capabilities_view().driver;
        let receipt = receipt_view(
            &computer,
            &driver,
            "t2",
            "key",
            driver_request.window,
            None,
            None,
            &outcome,
        );
        Ok(ComputerKeyResponse { receipt })
    })
    .await;
    match result {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(response) => response,
    }
}

/// `POST /v1/computer/wait` (tier T0).
pub async fn wait(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<ComputerWaitRequest>,
) -> Response {
    if request.text.is_empty() || request.text.len() > 512 {
        return error::error_response(
            ErrorCode::InvalidRequest,
            "`text` must be a non-empty string of at most 512 bytes",
        );
    }
    let timeout_ms = request
        .timeout_ms
        .unwrap_or(codedon_computer::DEFAULT_WAIT_MS)
        .clamp(1, codedon_computer::MAX_WAIT_MS);
    let wait_for = match request.kind {
        codedon_api::ComputerWaitKind::Text => WaitFor::Text(request.text.clone()),
        codedon_api::ComputerWaitKind::Enabled => WaitFor::Enabled(request.text.clone()),
        codedon_api::ComputerWaitKind::WindowTitle => WaitFor::WindowTitle(request.text.clone()),
    };
    let computer = service(&state);
    let result = blocking(move || {
        computer.find_window(request.window)?;
        let outcome = computer
            .driver()
            .wait(&WaitRequest {
                window: request.window,
                wait_for,
                timeout_ms,
            })
            .map_err(driver_error)?;
        Ok(ComputerWaitResponse {
            matched: outcome.matched,
            waited_ms: outcome.waited_ms,
            snapshot: outcome.snapshot_after,
            node_count: outcome.node_count,
        })
    })
    .await;
    match result {
        Ok(body) => error::json_response(StatusCode::OK, &body),
        Err(response) => response,
    }
}

/// `GET /v1/computer/audit`.
pub async fn audit(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<ComputerAuditQuery>,
) -> Response {
    let body: ComputerAuditResponse = state.computer.audit(&query);
    error::json_response(StatusCode::OK, &body)
}

#[cfg(test)]
mod tests {
    use super::{ACTION_PATH, AUDIT_PATH, STATUS_PATH, element_path, snapshot_token};

    #[test]
    fn the_element_path_rule_is_the_injection_boundary() {
        assert!(element_path("0").is_ok());
        assert!(element_path("0.2.1").is_ok());
        for invalid in ["", ".", "0..1", "a", "0.a", "-1", "0. 1", "0/1"] {
            assert!(
                element_path(invalid).is_err(),
                "{invalid:?} must be refused"
            );
        }
        assert!(snapshot_token("snap-win-1").is_ok());
        assert!(snapshot_token("").is_err());
    }

    #[test]
    fn the_route_constants_match_the_contract() {
        for (method, path) in [
            ("GET", STATUS_PATH),
            ("POST", ACTION_PATH),
            ("GET", AUDIT_PATH),
        ] {
            assert!(
                codedon_api::ROUTES
                    .iter()
                    .any(|route| route.path == path && route.method.as_str() == method),
                "{method} {path} is not in the contract route table"
            );
        }
    }
}
