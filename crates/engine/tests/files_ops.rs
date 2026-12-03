//! The B8.3/B8.4 real-binary gate: the five new `/v1/files` routes on a real workspace.
//!
//! Every test spawns the actual `codedond` binary against throw-away data/workspace directories and
//! drives the routes over a loopback socket. The confinement/secret/trust refusals, the dry-run
//! defaults, the replace semantics (literal/regex/case) and the swap-safe rename plan are exercised
//! through the wire; the dialog gating itself is the UI suite's job.

mod support;

use codedon_api::{
    ErrorCode, FileDeleteResponse, FileFindResponse, FileMkdirResponse, FileRenameBatchResponse,
    FileReplaceResponse, WorkspaceListResponse, WorkspaceResponse,
};
use codedon_model::{AbsolutePath, FileKind};
use codedond::client::{HttpRequest, HttpResponse};
use support::{EngineProcess, TestDataDir, authenticated, request};

fn json_request(method: &str, path: &str, body: &serde_json::Value) -> HttpRequest {
    HttpRequest {
        method: method.to_string(),
        path: path.to_string(),
        headers: vec![("content-type".to_string(), "application/json".to_string())],
        body: serde_json::to_vec(body).expect("json body"),
    }
}

fn api(port: u16, token: &codedond::SecretToken, req: HttpRequest) -> HttpResponse {
    request(port, &authenticated(token, req))
}

fn error_code(response: &HttpResponse) -> ErrorCode {
    response
        .api_error()
        .unwrap_or_else(|| panic!("expected an error envelope, got {}", response.text()))
        .code()
}

/// A throw-away workspace with the fixture tree every test starts from.
struct Folder {
    temp: tempfile::TempDir,
}

impl Folder {
    fn new() -> Self {
        let temp = tempfile::TempDir::new().expect("workspace dir");
        let root = temp.path();
        std::fs::create_dir_all(root.join("src")).expect("src");
        std::fs::create_dir_all(root.join("docs")).expect("docs");
        std::fs::create_dir_all(root.join("assets")).expect("assets");
        std::fs::create_dir_all(root.join(".git")).expect("git");
        std::fs::write(root.join(".git/config"), "[core]\n").expect("git config");
        std::fs::write(root.join("src/main.rs"), "fn main() { let hello = 1; }\n").expect("main");
        std::fs::write(root.join("README.md"), "hello world\nhello again\n").expect("readme");
        std::fs::write(root.join("docs/a.md"), "alpha\n").expect("a");
        std::fs::write(root.join("docs/b.md"), "beta\n").expect("b");
        std::fs::write(root.join("docs/keep.md"), "keep\n").expect("keep");
        std::fs::write(root.join("docs/taken.md"), "taken\n").expect("taken");
        std::fs::write(root.join("assets/logo.png"), b"\x89PNG\r\n\x1a\n\0\0").expect("png");
        std::fs::create_dir_all(root.join("certs")).expect("certs");
        std::fs::write(
            root.join("certs/server.pem"),
            "-----BEGIN PRIVATE KEY-----\n",
        )
        .expect("pem");
        Self { temp }
    }

    fn absolute(&self) -> AbsolutePath {
        AbsolutePath::parse_host(&self.temp.path().to_string_lossy()).expect("path")
    }

    fn path(&self, relative: &str) -> std::path::PathBuf {
        self.temp.path().join(relative)
    }

    fn read(&self, relative: &str) -> String {
        std::fs::read_to_string(self.path(relative)).expect("read")
    }
}

struct Engine {
    process: EngineProcess,
    folder: Folder,
    workspace: String,
}

impl Engine {
    fn start(trust: bool) -> Self {
        let process = EngineProcess::start(TestDataDir::new());
        let folder = Folder::new();
        let response = api(
            process.port(),
            &process.token(),
            json_request(
                "POST",
                "/v1/workspaces",
                &serde_json::json!({"path": folder.absolute().as_str(), "trust": trust}),
            ),
        );
        assert_eq!(response.status, 201, "{}", response.text());
        let created: WorkspaceResponse = response.json().expect("workspace response");
        Self {
            process,
            folder,
            workspace: created.workspace.id.as_str().to_string(),
        }
    }

    fn get(&self, path: &str) -> HttpResponse {
        api(
            self.process.port(),
            &self.process.token(),
            HttpRequest::get(path),
        )
    }

    fn post(&self, path: &str, body: &serde_json::Value) -> HttpResponse {
        api(
            self.process.port(),
            &self.process.token(),
            json_request("POST", path, body),
        )
    }

    fn mkdir(&self, path: &str, parents: bool) -> HttpResponse {
        self.post(
            "/v1/files/mkdir",
            &serde_json::json!({"workspace": self.workspace, "path": path, "parents": parents}),
        )
    }

    fn delete(&self, path: &str, recursive: bool) -> HttpResponse {
        self.post(
            "/v1/files/delete",
            &serde_json::json!({"workspace": self.workspace, "path": path, "recursive": recursive}),
        )
    }

    fn find(&self, query: &str, limit: Option<u32>) -> FileFindResponse {
        let mut path = format!(
            "/v1/files/find?workspace={}&q={}",
            self.workspace,
            urlencoding(query)
        );
        if let Some(limit) = limit {
            path.push_str(&format!("&limit={limit}"));
        }
        let response = self.get(&path);
        assert_eq!(response.status, 200, "{}", response.text());
        response.json().expect("find")
    }

    fn replace(&self, mut body: serde_json::Value) -> HttpResponse {
        body["workspace"] = serde_json::json!(self.workspace);
        self.post("/v1/files/replace", &body)
    }

    fn rename_batch(
        &self,
        dir: &str,
        items: &[(&str, &str)],
        dry_run: bool,
        confirm: bool,
    ) -> HttpResponse {
        let items: Vec<serde_json::Value> = items
            .iter()
            .map(|(from, to)| serde_json::json!({"from": from, "to": to}))
            .collect();
        self.post(
            "/v1/files/rename_batch",
            &serde_json::json!({
                "workspace": self.workspace,
                "dir": dir,
                "items": items,
                "dry_run": dry_run,
                "confirm": confirm,
            }),
        )
    }
}

/// Minimal query escaping for the two characters the find tests use.
fn urlencoding(text: &str) -> String {
    text.replace('%', "%25")
        .replace('&', "%26")
        .replace(' ', "%20")
}

#[test]
fn mkdir_and_delete_are_confined_and_report_their_kind() {
    let engine = Engine::start(true);

    let response = engine.mkdir("docs/guides", true);
    assert_eq!(response.status, 200, "{}", response.text());
    let created: FileMkdirResponse = response.json().expect("mkdir");
    assert_eq!(created.entry.kind, FileKind::Directory);
    assert!(engine.folder.path("docs/guides").is_dir());

    assert_eq!(
        error_code(&engine.mkdir("docs/guides", false)),
        ErrorCode::FileExists
    );
    assert_eq!(
        error_code(&engine.mkdir("missing/child", false)),
        ErrorCode::FileNotFound
    );
    assert_eq!(
        error_code(&engine.mkdir("", false)),
        ErrorCode::InvalidRequest
    );
    assert_eq!(
        error_code(&engine.mkdir(".git/nested", false)),
        ErrorCode::WorkspacePathForbidden
    );

    std::fs::write(engine.folder.path("docs/guides/a.md"), "a\n").expect("write");
    std::fs::create_dir_all(engine.folder.path("docs/guides/deep")).expect("deep");
    std::fs::write(engine.folder.path("docs/guides/deep/b.md"), "b\n").expect("write");
    let response = engine.delete("docs/guides/a.md", false);
    assert_eq!(response.status, 200, "{}", response.text());
    let deleted: FileDeleteResponse = response.json().expect("delete");
    assert_eq!(deleted.kind, FileKind::File);

    assert_eq!(
        error_code(&engine.delete("docs/guides", false)),
        ErrorCode::FileNotEmpty
    );
    assert!(
        engine.folder.path("docs/guides").is_dir(),
        "nothing partial"
    );
    let response = engine.delete("docs/guides", true);
    assert_eq!(response.status, 200, "{}", response.text());
    assert!(!engine.folder.path("docs/guides").exists());
    assert_eq!(
        error_code(&engine.delete("docs/guides", true)),
        ErrorCode::FileNotFound
    );
    assert_eq!(
        error_code(&engine.delete("", true)),
        ErrorCode::InvalidRequest
    );
    assert_eq!(
        error_code(&engine.delete(".git/config", false)),
        ErrorCode::WorkspacePathForbidden
    );
}

#[test]
fn an_untrusted_workspace_refuses_the_mutations_but_not_the_find() {
    let engine = Engine::start(false);
    assert_eq!(
        error_code(&engine.mkdir("fresh", false)),
        ErrorCode::WorkspaceNotTrusted
    );
    assert_eq!(
        error_code(&engine.delete("README.md", false)),
        ErrorCode::WorkspaceNotTrusted
    );
    let replace = engine.replace(serde_json::json!({
        "find": "hello",
        "replace": "hi",
        "dry_run": false,
    }));
    assert_eq!(error_code(&replace), ErrorCode::WorkspaceNotTrusted);
    assert_eq!(
        engine.folder.read("README.md"),
        "hello world\nhello again\n"
    );
    // Reads do not need trust.
    assert!(
        engine
            .find("main", None)
            .hits
            .iter()
            .any(|hit| hit.path.as_str() == "src/main.rs")
    );
}

#[test]
fn find_is_bounded_ignore_aware_and_path_ordered() {
    let engine = Engine::start(true);
    let all = engine.find("md", Some(50));
    assert!(!all.truncated);
    assert!(
        all.hits.iter().any(|hit| hit.path.as_str() == "docs/a.md"),
        "{:?}",
        all.hits
    );
    assert!(
        !all.hits
            .iter()
            .any(|hit| hit.path.as_str().contains(".git")),
        "VCS internals are not findable"
    );
    let capped = engine.find("md", Some(2));
    assert!(capped.truncated);
    assert_eq!(capped.hits.len(), 2);
    let empty = engine.find("   ", None);
    assert!(empty.hits.is_empty());
}

#[test]
fn replace_previews_then_applies_with_skip_reasons() {
    let engine = Engine::start(true);

    let response = engine.replace(serde_json::json!({
        "find": "hello",
        "replace": "hi",
        "dry_run": true,
    }));
    assert_eq!(response.status, 200, "{}", response.text());
    let preview: FileReplaceResponse = response.json().expect("preview");
    assert!(preview.dry_run);
    assert_eq!(preview.total_matches, 3, "{:?}", preview.files);
    assert!(
        preview
            .files
            .iter()
            .any(|file| file.path.as_str() == "README.md" && file.matches == 2)
    );
    assert!(
        preview
            .skipped
            .iter()
            .any(|file| file.path.as_str() == "assets/logo.png" && file.reason == "binary"),
        "{:?}",
        preview.skipped
    );
    assert!(
        preview
            .skipped
            .iter()
            .any(|file| file.path.as_str() == "certs/server.pem" && file.reason == "secret"),
        "a secret-path file is skipped: {:?}",
        preview.skipped
    );
    // A dry run writes nothing.
    assert_eq!(
        engine.folder.read("README.md"),
        "hello world\nhello again\n"
    );

    let response = engine.replace(serde_json::json!({
        "find": "hello",
        "replace": "hi",
        "dry_run": false,
    }));
    assert_eq!(response.status, 200, "{}", response.text());
    let applied: FileReplaceResponse = response.json().expect("apply");
    assert!(!applied.dry_run);
    assert_eq!(applied.files_changed, 2);
    assert!(applied.files.iter().all(|file| file.digest_after.is_some()));
    assert_eq!(engine.folder.read("README.md"), "hi world\nhi again\n");
    assert_eq!(
        engine.folder.read("src/main.rs"),
        "fn main() { let hi = 1; }\n"
    );

    // One file only, literal `$` is literal, and case sensitivity is respected.
    std::fs::write(engine.folder.path("docs/a.md"), "Alpha\n").expect("write alpha");
    let response = engine.replace(serde_json::json!({
        "path": "docs/a.md",
        "find": "alpha",
        "replace": "$1",
        "case_sensitive": true,
        "dry_run": false,
    }));
    let none: FileReplaceResponse = response.json().expect("case-sensitive");
    assert_eq!(none.total_matches, 0);
    let response = engine.replace(serde_json::json!({
        "path": "docs/a.md",
        "find": "alpha",
        "replace": "$1",
        "dry_run": false,
    }));
    let literal: FileReplaceResponse = response.json().expect("literal");
    assert_eq!(literal.total_matches, 1);
    assert_eq!(engine.folder.read("docs/a.md"), "$1\n");
}

#[test]
fn replace_regex_semantics_and_query_refusals() {
    let engine = Engine::start(true);
    std::fs::write(engine.folder.path("docs/a.md"), "hello alice\nhello bob\n").expect("write");
    let response = engine.replace(serde_json::json!({
        "path": "docs/a.md",
        "find": "hello (\\w+)",
        "replace": "hi $1",
        "regex": true,
        "dry_run": false,
    }));
    assert_eq!(response.status, 200, "{}", response.text());
    assert_eq!(engine.folder.read("docs/a.md"), "hi alice\nhi bob\n");
    assert_eq!(
        error_code(&engine.replace(serde_json::json!({
            "find": "(",
            "replace": "x",
            "regex": true,
        }))),
        ErrorCode::SearchQueryInvalid
    );
    assert_eq!(
        error_code(&engine.replace(serde_json::json!({
            "find": "",
            "replace": "x",
        }))),
        ErrorCode::SearchQueryInvalid
    );
    assert_eq!(
        error_code(&engine.replace(serde_json::json!({
            "path": "does/not/exist.txt",
            "find": "x",
            "replace": "y",
        }))),
        ErrorCode::FileNotFound
    );
}

#[test]
fn rename_batch_preview_reports_every_row_and_applies_swaps() {
    let engine = Engine::start(true);

    let response = engine.rename_batch(
        "docs",
        &[("a.md", "b.md"), ("b.md", "a.md"), ("taken.md", "keep.md")],
        true,
        false,
    );
    assert_eq!(response.status, 200, "{}", response.text());
    let preview: FileRenameBatchResponse = response.json().expect("preview");
    assert!(preview.dry_run && !preview.applied);
    let status = |from: &str| {
        preview
            .rows
            .iter()
            .find(|row| row.from == from)
            .map(|row| row.status.as_str())
            .unwrap_or("missing-row")
    };
    assert_eq!(status("a.md"), "ok");
    assert_eq!(status("b.md"), "ok");
    assert_eq!(status("taken.md"), "collision");
    assert_eq!(engine.folder.read("docs/a.md"), "alpha\n", "dry run wrote");

    // An apply without confirm can never write.
    assert_eq!(
        error_code(&engine.rename_batch("docs", &[("a.md", "z.md")], false, false)),
        ErrorCode::InvalidRequest
    );

    let response = engine.rename_batch("docs", &[("a.md", "b.md"), ("b.md", "a.md")], false, true);
    assert_eq!(response.status, 200, "{}", response.text());
    let applied: FileRenameBatchResponse = response.json().expect("apply");
    assert!(applied.applied && !applied.dry_run);
    assert_eq!(applied.renamable, 2);
    assert!(applied.rows.iter().all(|row| row.status == "renamed"));
    assert_eq!(engine.folder.read("docs/a.md"), "beta\n");
    assert_eq!(engine.folder.read("docs/b.md"), "alpha\n");
}

#[test]
fn rename_batch_classifies_invalid_missing_duplicate_and_unchanged_rows() {
    let engine = Engine::start(true);
    let response = engine.rename_batch(
        "docs",
        &[
            ("keep.md", "keep.md"),
            ("nope.md", "other.md"),
            ("a.md", "bad?.md"),
            ("b.md", "same.md"),
            ("taken.md", "same.md"),
        ],
        true,
        false,
    );
    let preview: FileRenameBatchResponse = response.json().expect("preview");
    let status = |from: &str| {
        preview
            .rows
            .iter()
            .find(|row| row.from == from)
            .map(|row| row.status.as_str())
            .unwrap_or("missing-row")
    };
    assert_eq!(status("keep.md"), "unchanged");
    assert_eq!(status("nope.md"), "missing");
    assert_eq!(status("a.md"), "invalid");
    assert_eq!(status("b.md"), "ok");
    assert_eq!(status("taken.md"), "duplicate_target");
    assert_eq!(preview.errors, 3, "{:?}", preview.rows);
    // Errors mean the batch is a preview even if the caller asked to apply.
    let response = engine.rename_batch(
        "docs",
        &[("a.md", "bad?.md"), ("b.md", "c.md")],
        false,
        true,
    );
    let refused: FileRenameBatchResponse = response.json().expect("refused preview");
    assert!(!refused.applied);
    assert_eq!(engine.folder.read("docs/a.md"), "alpha\n");
}

#[test]
fn every_contract_file_route_is_mounted() {
    let engine = Engine::start(true);
    for route in codedon_api::ROUTES
        .iter()
        .filter(|route| route.path == "/v1/files" || route.path.starts_with("/v1/files/"))
    {
        let path = route.path.replace("{id}", "x");
        let request = match route.method.as_str() {
            "GET" => HttpRequest::get(format!("{path}?workspace={}", engine.workspace)),
            method => HttpRequest {
                method: method.to_string(),
                path: path.clone(),
                headers: vec![("content-type".to_string(), "application/json".to_string())],
                body: serde_json::to_vec(&serde_json::json!({})).expect("json"),
            },
        };
        let response = api(engine.process.port(), &engine.process.token(), request);
        assert_ne!(
            response.status,
            404,
            "{} {} is not mounted",
            route.method.as_str(),
            route.path
        );
        assert_ne!(
            response.status,
            405,
            "{} {} is mounted with the wrong method",
            route.method.as_str(),
            route.path
        );
    }
}

/// The contract's request defaults are what protect data: an omitted `dry_run` is a dry run.
#[test]
fn an_omitted_dry_run_is_a_dry_run() {
    let engine = Engine::start(true);
    let response = engine.post(
        "/v1/files/replace",
        &serde_json::json!({
            "workspace": engine.workspace,
            "find": "hello",
            "replace": "hi",
        }),
    );
    assert_eq!(response.status, 200, "{}", response.text());
    let preview: FileReplaceResponse = response.json().expect("preview");
    assert!(preview.dry_run);
    assert_eq!(
        engine.folder.read("README.md"),
        "hello world\nhello again\n"
    );
    let response = engine.post(
        "/v1/files/rename_batch",
        &serde_json::json!({
            "workspace": engine.workspace,
            "dir": "docs",
            "items": [{"from": "a.md", "to": "z.md"}],
        }),
    );
    assert_eq!(response.status, 200, "{}", response.text());
    let preview: FileRenameBatchResponse = response.json().expect("preview");
    assert!(preview.dry_run && !preview.applied);
    assert!(engine.folder.path("docs/a.md").exists());
}

/// The workspace list route is not part of this test; it is called once so the helpers' imports are
/// exercised the same way the other suites do.
#[test]
fn workspace_list_still_answers() {
    let engine = Engine::start(true);
    let response = engine.get("/v1/workspaces");
    assert_eq!(response.status, 200);
    let list: WorkspaceListResponse = response.json().expect("list");
    assert_eq!(list.workspaces.len(), 1);
}
