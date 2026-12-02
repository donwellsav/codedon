//! The streamable HTTP transport against a real loopback server (axum) that speaks MCP JSON-RPC.
//!
//! This proves the first-party hyper backend: request framing, the bearer header, JSON replies, the
//! loopback refusal (before any socket) and the unreachable case. It is the fake for REA's endpoint.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::post;
use codedon_mcp_host::http::{HttpConnection, loopback_target};
use codedon_mcp_host::{Era, HostError};

#[derive(Clone, Default)]
struct Seen {
    authorization: Arc<std::sync::Mutex<Option<String>>>,
}

async fn mcp(
    State(seen): State<Seen>,
    headers: HeaderMap,
    body: String,
) -> axum::response::Response {
    if let Some(value) = headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
    {
        *seen.authorization.lock().expect("lock") = Some(value.to_string());
    }
    let message: serde_json::Value = match serde_json::from_str(&body) {
        Ok(message) => message,
        Err(_) => return (StatusCode::BAD_REQUEST, String::new()).into_response(),
    };
    // Notifications have no id → 202 Accepted.
    let Some(id) = message.get("id").cloned() else {
        return (StatusCode::ACCEPTED, String::new()).into_response();
    };
    let method = message
        .get("method")
        .and_then(|value| value.as_str())
        .unwrap_or("");
    let response = match method {
        "initialize" => serde_json::json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "protocolVersion": "2025-11-25",
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "fake-rea", "version": "6.9.0"}
            }
        }),
        "tools/list" => serde_json::json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {"tools": [
                {"name": "inspect_metadata", "description": "read metadata",
                 "inputSchema": {"type": "object"}},
                {"name": "apply_patch", "description": "write",
                 "inputSchema": {"type": "object"}}
            ]}
        }),
        "tools/call" => serde_json::json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {"content": [{"type": "text", "text": "{\"ok\":true}"}], "isError": false}
        }),
        _ => serde_json::json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {"code": -32601, "message": "method not found"}
        }),
    };
    (StatusCode::OK, axum::Json(response)).into_response()
}

async fn serve() -> (SocketAddr, Seen) {
    let seen = Seen::default();
    let app = Router::new()
        .route("/mcp", post(mcp))
        .with_state(seen.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let address = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        axum::serve(listener, app).await.expect("serve");
    });
    (address, seen)
}

#[test]
fn the_loopback_rule_is_checked_before_any_socket() {
    assert!(loopback_target("http://127.0.0.1:7799/mcp").is_ok());
    assert!(loopback_target("http://localhost:7799/mcp").is_ok());
    assert!(loopback_target("http://[::1]:7799/mcp").is_ok());
    for refused in [
        "http://10.0.0.5:7799/mcp",
        "https://127.0.0.1:7799/mcp",
        "http://example.test/mcp",
        "not a url",
    ] {
        let error = loopback_target(refused).expect_err(refused);
        assert!(matches!(error, HostError::LoopbackRequired(_)), "{error:?}");
        assert_eq!(error.code(), "tool_protocol_mismatch");
    }
}

#[tokio::test]
async fn the_http_backend_initializes_lists_and_calls() {
    let (address, seen) = serve().await;
    let url = format!("http://{address}/mcp");
    let connection = HttpConnection::connect(
        &url,
        Some("test-token"),
        Era::Legacy,
        Duration::from_secs(10),
    )
    .await
    .expect("connect");
    assert_eq!(connection.identity().name.as_deref(), Some("fake-rea"));
    assert_eq!(connection.identity().version.as_deref(), Some("6.9.0"));
    assert!(connection.identity().tools);
    assert_eq!(
        seen.authorization.lock().expect("lock").as_deref(),
        Some("Bearer test-token"),
        "the bearer header is sent"
    );
    let tools = connection.list_tools().await.expect("list");
    assert_eq!(tools.len(), 2);
    assert_eq!(tools[0].name, "inspect_metadata");
    let result = connection
        .call_tool(
            "inspect_metadata",
            Some(rmcp::model::JsonObject::new()),
            Duration::from_secs(10),
        )
        .await
        .expect("call");
    assert!(!result.is_error);
    assert_eq!(result.json().expect("json")["ok"], true);
    connection.close().await;
}

#[tokio::test]
async fn a_non_loopback_url_is_refused_without_a_socket() {
    let error = HttpConnection::connect(
        "http://192.0.2.10:7799/mcp",
        None,
        Era::Legacy,
        Duration::from_secs(2),
    )
    .await
    .expect_err("non-loopback");
    assert!(matches!(error, HostError::LoopbackRequired(_)));
}

#[tokio::test]
async fn a_closed_port_is_unreachable_not_a_timeout() {
    // Bind and drop to get an almost-certainly-free loopback port.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let address = listener.local_addr().expect("addr");
    drop(listener);
    let error = HttpConnection::connect(
        &format!("http://{address}/mcp"),
        None,
        Era::Legacy,
        Duration::from_secs(5),
    )
    .await
    .expect_err("closed port");
    assert!(
        matches!(
            error,
            HostError::Unreachable(_) | HostError::Protocol(_) | HostError::Transport(_)
        ),
        "{error:?}"
    );
}
