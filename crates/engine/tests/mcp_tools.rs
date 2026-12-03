//! Phase B1b MCP gate: real `codedon-mcp` stdio process → real engine → real sidecar.
//!
//! The server is spawned exactly as an agent would spawn it (`CODEDON_ENGINE_URL` +
//! `CODEDON_ENGINE_TOKEN`) and driven over JSON-RPC. The tools called here are the new B1b ones:
//! `fmt_capabilities` / `fmt_detect` (the sidecar family that was previously refused),
//! `library_extras` and `repo_index_search`. The engine runs with the library fixture and the real
//! `fmtmcp` binary; without the binaries the test skips with the exact reason.

mod support;

use std::path::PathBuf;

use codedon_model::AbsolutePath;
use codedond::client::HttpRequest;
use serde_json::{Value, json};
use support::library_fixture::LibraryFixture;
use support::mcp::{McpChild, find_mcp_binary, repo_root};
use support::{EngineProcess, TestDataDir, authenticated, request as send_request};

fn find_sidecar() -> Option<PathBuf> {
    if let Some(value) = std::env::var_os("CODEDON_FMTMCP_BIN") {
        let path = PathBuf::from(value);
        return path.is_file().then_some(path);
    }
    let exe = if cfg!(windows) {
        "fmtmcp.exe"
    } else {
        "fmtmcp"
    };
    ["release", "debug"].iter().find_map(|profile| {
        let path = repo_root().join("tools/fmt/target").join(profile).join(exe);
        path.is_file().then_some(path)
    })
}

#[test]
fn the_new_tools_round_trip_through_the_real_mcp_server() {
    let Some(mcp_binary) = find_mcp_binary() else {
        eprintln!("SKIP: no codedon-mcp binary is built on this host");
        return;
    };
    let Some(sidecar) = find_sidecar() else {
        eprintln!("SKIP: no fmtmcp sidecar is built on this host");
        return;
    };
    let library = LibraryFixture::build();
    let data = TestDataDir::new();
    let workspace = tempfile::TempDir::new().expect("workspace");
    std::fs::write(workspace.path().join("notes.md"), "# Notes\n\nBody.\n").expect("write");
    let engine = EngineProcess::spawn(
        data,
        &[
            ("CODEDON_LIBRARY_ROOT", &library.env_value()),
            ("CODEDON_FMTMCP_BIN", &sidecar.to_string_lossy()),
            ("CODEDON_MCP_BIN", &mcp_binary.to_string_lossy()),
        ],
        false,
    );
    // Register one trusted workspace for the path-based fmt tools.
    let root_path = AbsolutePath::parse_host(&workspace.path().to_string_lossy()).expect("path");
    let request = authenticated(
        &engine.token(),
        HttpRequest::post("/v1/workspaces")
            .with_header("Content-Type", "application/json")
            .with_body(
                serde_json::to_vec(&json!({
                    "path": root_path.as_str(), "name": "mcp", "trust": true
                }))
                .expect("body"),
            ),
    );
    let response = send_request(engine.port(), &request);
    assert!(matches!(response.status, 200 | 201));
    let workspace_id = serde_json::from_slice::<Value>(&response.body).expect("json")["workspace"]
        ["id"]
        .as_str()
        .expect("workspace id")
        .to_string();

    let mut mcp = McpChild::spawn(&mcp_binary, engine.port(), &engine.token().to_hex());
    mcp.initialize();

    // The surface count is the pinned digest count, and the previously refused family is present.
    let names = mcp.tools();
    for expected in [
        "fmt_capabilities",
        "fmt_detect",
        "fmt_inspect",
        "fmt_extract_text",
        "fmt_convert",
        "library_extras",
        "repo_index",
        "repo_index_search",
    ] {
        assert!(
            names.iter().any(|name| name == expected),
            "{expected} is not declared: {names:?}"
        );
    }
    assert_eq!(names.len(), 62);

    let capabilities = mcp.call("fmt_capabilities", json!({}));
    assert!(
        capabilities.to_string().contains("fmt_detect"),
        "capabilities: {capabilities}"
    );
    let detect = mcp.call(
        "fmt_detect",
        json!({"root": format!("workspace:{workspace_id}"), "path": "notes.md"}),
    );
    assert!(
        detect.to_string().contains("fmt_detect"),
        "detect: {detect}"
    );
    let extras = mcp.call("library_extras", json!({}));
    assert!(extras.to_string().contains("wiki"), "extras: {extras}");
    let page = mcp.call("library_extras", json!({"extra": "wiki"}));
    assert!(page.to_string().contains("Open"), "wiki page: {page}");
    let indexes = mcp.call("repo_index_search", json!({}));
    assert!(indexes.to_string().contains("repos"), "indexes: {indexes}");
}
