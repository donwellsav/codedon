//! The stdio transport against a real wire: a fake MCP server binary, and the real fmtmcp sidecar
//! when this checkout has built one (`tools/fmt`).
//!
//! The rule from the repo's V3 gate: the fake speaks the real protocol (JSON-RPC over the child's
//! stdin/stdout), so these tests prove framing, the handshake, the call path, the caps and the
//! child-death behaviour — not a mocked transport.

use std::path::PathBuf;
use std::time::Duration;

use codedon_mcp_host::fmt::{FORMAT_TOOLS, FmtSidecar, SidecarConfig};
use codedon_mcp_host::spawn::ChildSpec;
use codedon_mcp_host::stdio::StdioConnection;
use codedon_mcp_host::{Era, HostError, MAX_TEXT_ITEM};

fn fake_binary() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_codedon-fake-mcp"))
}

fn spec(extra: &[&str]) -> ChildSpec {
    let mut argv = vec![fake_binary().display().to_string()];
    argv.extend(extra.iter().map(|value| value.to_string()));
    ChildSpec::new(argv, std::env::temp_dir())
}

#[tokio::test]
async fn the_handshake_lists_tools_and_calls_one() {
    let connection = StdioConnection::connect(spec(&["--echo"]), Era::Legacy)
        .await
        .expect("connect");
    let identity = connection.identity();
    assert_eq!(identity.name.as_deref(), Some("codedon-fake-mcp"));
    assert!(identity.tools);
    let tools = connection.list_tools().await.expect("list");
    assert_eq!(tools.len(), 5);
    assert_eq!(tools[0].name, "fake_tool_0");
    let mut arguments = rmcp::model::JsonObject::new();
    arguments.insert(
        "path".to_string(),
        serde_json::Value::String("C:/notes.md".to_string()),
    );
    let result = connection
        .call_tool("fake_tool_1", Some(arguments))
        .await
        .expect("call");
    assert!(!result.is_error);
    let json = result.json().expect("json text");
    assert_eq!(json["echoed"], "fake_tool_1");
    assert_eq!(json["arguments"]["path"], "C:/notes.md");
    connection.close().await;
}

#[tokio::test]
async fn an_tool_error_result_is_marked_and_require_ok_refuses() {
    let connection = StdioConnection::connect(spec(&["--error"]), Era::Legacy)
        .await
        .expect("connect");
    let result = connection
        .call_tool("fake_tool_0", None)
        .await
        .expect("the call itself completes");
    assert!(result.is_error);
    let error = result.require_ok().expect_err("isError");
    assert!(matches!(error, HostError::ToolFailed { .. }));
    assert_eq!(error.code(), "rea_mcp_error");
    connection.close().await;
}

#[tokio::test]
async fn a_large_result_is_capped_and_marked_truncated() {
    let connection = StdioConnection::connect(spec(&["--big"]), Era::Legacy)
        .await
        .expect("connect");
    let result = connection
        .call_tool("fake_tool_0", None)
        .await
        .expect("call");
    assert!(result.truncated);
    assert!(
        result.text.len() <= MAX_TEXT_ITEM + 32,
        "{}",
        result.text.len()
    );
    connection.close().await;
}

#[tokio::test]
async fn a_child_that_exits_is_a_typed_error_not_a_hang() {
    let connection = StdioConnection::connect(spec(&["--die-after-init"]), Era::Legacy)
        .await
        .expect("connect");
    // The child exits immediately after the initialize response. The next call fails — the exact
    // error is transport-flavoured, but it must be a typed HostError rather than a hang.
    let result = tokio::time::timeout(
        Duration::from_secs(10),
        connection.call_tool("fake_tool_0", None),
    )
    .await
    .expect("no hang");
    let error = result.expect_err("the child is gone");
    assert!(
        matches!(
            error,
            HostError::Closed | HostError::Protocol(_) | HostError::Transport(_)
        ),
        "{error:?}"
    );
}

#[tokio::test]
async fn restart_replaces_a_dead_session() {
    let mut connection = StdioConnection::connect(spec(&[]), Era::Legacy)
        .await
        .expect("connect");
    connection.restart().await.expect("restart");
    let tools = connection.list_tools().await.expect("list after restart");
    assert_eq!(tools.len(), 5);
    connection.close().await;
}

/// The real sidecar: run this test only when `CODEDON_FMTMCP_BIN` points at a built `fmtmcp`.
#[tokio::test]
async fn the_real_fmtmcp_sidecar_declares_the_five_tools() {
    let Some(program) = std::env::var_os("CODEDON_FMTMCP_BIN") else {
        return;
    };
    let roots = tempfile::tempdir().expect("temp");
    let config = SidecarConfig::new(
        PathBuf::from(program),
        roots.path(),
        roots.path(),
        roots.path(),
    );
    if !config.present() {
        return;
    }
    let sidecar = FmtSidecar::new(config);
    let capabilities = sidecar.capabilities().await.expect("capabilities");
    let value = capabilities.json().expect("capabilities JSON");
    assert_eq!(value["server"]["name"], "fmtmcp");
    let identity = sidecar.identity().await.expect("identity");
    assert!(identity.tools);
    // The five-tool surface is the server's own declaration.
    let guard_tools = [
        "fmt_detect",
        "fmt_inspect",
        "fmt_extract_text",
        "fmt_convert",
        "fmt_capabilities",
    ];
    let text = serde_json::to_string(&value).unwrap_or_default();
    for tool in guard_tools {
        assert!(text.contains(tool), "missing {tool}");
    }
    assert_eq!(FORMAT_TOOLS.len(), 5);
    sidecar.close().await;
}
