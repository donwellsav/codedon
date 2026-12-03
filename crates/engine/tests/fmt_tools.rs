//! Phase B1b engine gate: the remaining `fmt_*` sidecar tools through the real engine + sidecar.
//!
//! B5 wired the capability document and the content conversion; B1b adds the path-based
//! `fmt_detect` / `fmt_inspect` / `fmt_extract_text` and `fmt_convert` routes so the MCP server can
//! declare the whole family. These tests drive the **real `fmtmcp` binary** when this host has one
//! built (`tools/fmt/target/{release,debug}` or `CODEDON_FMTMCP_BIN`); without it they skip with the
//! exact reason rather than pretending.

mod support;

use std::path::{Path, PathBuf};

use codedon_api::ConvertToolResponse;
use codedon_model::AbsolutePath;
use codedond::client::{HttpRequest, HttpResponse};
use support::{EngineProcess, TestDataDir, authenticated, request as send_request};

/// The real sidecar this host has built, if any.
fn sidecar() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("CODEDON_FMTMCP_BIN") {
        let path = PathBuf::from(path);
        return path.is_file().then_some(path);
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)?;
    let exe = if cfg!(windows) {
        "fmtmcp.exe"
    } else {
        "fmtmcp"
    };
    ["release", "debug"].iter().find_map(|profile| {
        let candidate = root.join("tools/fmt/target").join(profile).join(exe);
        candidate.is_file().then_some(candidate)
    })
}

struct Fixture {
    engine: EngineProcess,
    _workspace: tempfile::TempDir,
    workspace_id: String,
}

impl Fixture {
    fn start(sidecar: &Path) -> Self {
        let data = TestDataDir::new();
        let workspace = tempfile::TempDir::new().expect("workspace");
        std::fs::write(
            workspace.path().join("notes.md"),
            "# Notes\n\nA paragraph of text.\n",
        )
        .expect("write md");
        let engine = EngineProcess::spawn(
            data,
            &[("CODEDON_FMTMCP_BIN", &sidecar.to_string_lossy())],
            false,
        );
        let mut fixture = Self {
            engine,
            _workspace: workspace,
            workspace_id: String::new(),
        };
        let root = fixture._workspace.path().to_string_lossy().to_string();
        let path = AbsolutePath::parse_host(&root).expect("absolute root");
        let response = fixture.post(
            "/v1/workspaces",
            &serde_json::json!({"path": path.as_str(), "name": "fmt", "trust": true}),
        );
        assert!(matches!(response.status, 200 | 201), "workspace");
        fixture.workspace_id = serde_json::from_slice::<serde_json::Value>(&response.body)
            .expect("json")["workspace"]["id"]
            .as_str()
            .expect("workspace id")
            .to_string();
        fixture
    }

    fn root_label(&self) -> String {
        format!("workspace:{}", self.workspace_id)
    }

    fn post(&self, path: &str, body: &serde_json::Value) -> HttpResponse {
        let request = authenticated(
            &self.engine.token(),
            HttpRequest::post(path)
                .with_header("Content-Type", "application/json")
                .with_body(serde_json::to_vec(body).expect("json")),
        );
        send_request(self.engine.port(), &request)
    }
}

fn error_code(response: &HttpResponse) -> String {
    let body: serde_json::Value =
        serde_json::from_slice(&response.body).expect("error body is JSON");
    body["code"].as_str().unwrap_or_default().to_string()
}

#[test]
fn detect_inspect_extract_and_convert_run_through_the_real_sidecar() {
    let Some(sidecar) = sidecar() else {
        eprintln!("SKIP: no fmtmcp sidecar is built on this host");
        return;
    };
    let fixture = Fixture::start(&sidecar);
    let body = serde_json::json!({"root": fixture.root_label(), "path": "notes.md"});

    for (route, tool) in [
        ("/v1/convert/detect", "fmt_detect"),
        ("/v1/convert/inspect", "fmt_inspect"),
    ] {
        let response = fixture.post(route, &body);
        assert_eq!(
            response.status,
            200,
            "{tool}: {}",
            String::from_utf8_lossy(&response.body)
        );
        let result: ConvertToolResponse =
            serde_json::from_slice(&response.body).expect("typed result");
        assert_eq!(result.tool, tool);
        assert_eq!(result.path, "notes.md");
        assert!(!result.result.is_null(), "{tool} returned no document");
    }

    let response = fixture.post(
        "/v1/convert/extract",
        &serde_json::json!({"root": fixture.root_label(), "path": "notes.md", "max_chars": 4096}),
    );
    assert_eq!(
        response.status,
        200,
        "extract: {}",
        String::from_utf8_lossy(&response.body)
    );
    let extracted: ConvertToolResponse =
        serde_json::from_slice(&response.body).expect("typed extract");
    assert_eq!(extracted.tool, "fmt_extract_text");
    assert!(
        extracted.text.contains("Notes"),
        "extracted text: {:?}",
        extracted.text
    );

    let response = fixture.post(
        "/v1/convert/file",
        &serde_json::json!({
            "root": fixture.root_label(),
            "path": "notes.md",
            "target": "html",
        }),
    );
    assert_eq!(
        response.status,
        200,
        "convert: {}",
        String::from_utf8_lossy(&response.body)
    );
    let converted: serde_json::Value = serde_json::from_slice(&response.body).expect("convert");
    assert_eq!(converted["target"], "html");
    assert_eq!(converted["filename"], "notes.html");
    assert!(
        converted["content"]
            .as_str()
            .is_some_and(|text| text.contains("Notes"))
    );
}

#[test]
fn a_path_outside_the_workspace_is_refused_before_the_sidecar() {
    let Some(sidecar) = sidecar() else {
        eprintln!("SKIP: no fmtmcp sidecar is built on this host");
        return;
    };
    let fixture = Fixture::start(&sidecar);
    let response = fixture.post(
        "/v1/convert/detect",
        &serde_json::json!({"root": fixture.root_label(), "path": "../escape.md"}),
    );
    assert_eq!(response.status, 400);
    assert_eq!(error_code(&response), "invalid_path");

    let response = fixture.post(
        "/v1/convert/detect",
        &serde_json::json!({"root": fixture.root_label(), "path": "missing.md"}),
    );
    assert_eq!(response.status, 404);
    assert_eq!(error_code(&response), "file_not_found");

    let response = fixture.post(
        "/v1/convert/file",
        &serde_json::json!({
            "root": fixture.root_label(),
            "path": "notes.md",
            "target": "pdf",
        }),
    );
    assert_eq!(response.status, 422);
    assert_eq!(error_code(&response), "convert_unsupported_pair");
}
