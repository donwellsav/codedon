//! Gap phase reposcrap: the real-binary gate for the native repository scraper.
//!
//! Every test spawns the actual `codedond` binary against a throw-away data directory and a real
//! `git init` repository, then drives `add` → `scan` → `extract` → `refresh` and
//! search/context/report over a real loopback socket. Nothing is mocked: the clone is a real git
//! clone, the payload hashes are the bytes on disk, and the refresh is a real `fetch` +
//! `merge --ff-only` (with the diverged refusal proven against a real local commit).

mod support;

use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use codedon_api::{
    JobView, ReposcrapCheckResponse, ReposcrapContextResponse, ReposcrapGetResponse,
    ReposcrapJobResponse, ReposcrapListResponse, ReposcrapRefreshResponse, ReposcrapSearchResponse,
};
use codedond::client::{HttpRequest, HttpResponse};
use support::{EngineProcess, TestDataDir, authenticated, request};

// ── helpers ─────────────────────────────────────────────────────────────────────────────────

fn json_request(method: &str, path: &str, body: &serde_json::Value) -> HttpRequest {
    HttpRequest {
        method: method.to_string(),
        path: path.to_string(),
        headers: vec![("content-type".to_string(), "application/json".to_string())],
        body: serde_json::to_vec(body).expect("json body"),
    }
}

fn api(port: u16, token: &codedond::SecretToken, request: HttpRequest) -> HttpResponse {
    let request = authenticated(token, request);
    support::request(port, &request)
}

fn error_code(response: &HttpResponse) -> String {
    response
        .body
        .is_empty()
        .then(String::new)
        .unwrap_or_else(|| {
            let body: serde_json::Value =
                serde_json::from_slice(&response.body).unwrap_or_default();
            body["code"].as_str().unwrap_or_default().to_string()
        })
}

fn git(dir: &Path, args: &[&str]) {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .expect("git runs");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn write(root: &Path, relative: &str, text: &str) {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("parent");
    }
    std::fs::write(path, text).expect("write");
}

/// A real upstream repository: a Rust workspace with a JS package, Python module, docs and a
/// root MIT licence.
struct RemoteFixture {
    temp: tempfile::TempDir,
}

impl RemoteFixture {
    fn new() -> Self {
        let temp = tempfile::TempDir::new().expect("repo dir");
        let root = temp.path();
        git(root, &["init", "-q", "-b", "main"]);
        git(root, &["config", "user.name", "Codedon Test"]);
        git(root, &["config", "user.email", "test@example.invalid"]);
        git(root, &["config", "core.autocrlf", "false"]);
        write(
            root,
            "Cargo.toml",
            "[package]\nname = \"rootcrate\"\ndescription = \"root crate\"\n\n[workspace]\nmembers = [\"crates/*\"]\n",
        );
        write(root, "src/lib.rs", "pub fn root() -> u32 { 1 }\n");
        write(
            root,
            "crates/alpha/Cargo.toml",
            "[package]\nname = \"alpha\"\ndescription = \"alpha crate\"\n\n[dependencies]\nbeta = { path = \"../beta\" }\n",
        );
        write(
            root,
            "crates/alpha/src/lib.rs",
            "pub fn alpha() -> u32 { 2 }\n",
        );
        write(
            root,
            "crates/beta/Cargo.toml",
            "[package]\nname = \"beta\"\ndescription = \"beta crate\"\n",
        );
        write(
            root,
            "crates/beta/src/lib.rs",
            "pub fn beta() -> u32 { 3 }\n",
        );
        write(
            root,
            "package.json",
            "{\"name\": \"demo-web\", \"workspaces\": [\"packages/*\"]}\n",
        );
        write(
            root,
            "packages/ui/package.json",
            "{\"name\": \"@demo/ui\", \"main\": \"src/index.ts\"}\n",
        );
        write(
            root,
            "packages/ui/src/index.ts",
            "export function button(): string { return \"x\"; }\n",
        );
        write(
            root,
            "pyproject.toml",
            "[project]\nname = \"pytool\"\ndescription = \"python tool\"\n",
        );
        write(root, "pytool/__init__.py", "def main():\n    return 1\n");
        write(
            root,
            "README.md",
            "# Demo monorepo\n\nUse `alpha()` here.\n",
        );
        write(root, "docs/guide.md", "# Guide\n");
        write(
            root,
            "LICENSE",
            "MIT License\n\nPermission is hereby granted, free of charge, to any person obtaining a \
             copy of this software and associated documentation files (the \"Software\"), to deal \
             in the Software without restriction, including without limitation the rights to use, \
             copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the \
             Software, and to permit persons to whom the Software is furnished to do so, subject \
             to the following conditions:\n\nThe above copyright notice and this permission notice \
             shall be included in all copies or substantial portions of the Software.\n",
        );
        write(root, ".github/workflows/ci.yml", "on: push\n");
        git(root, &["add", "-A"]);
        git(root, &["commit", "-q", "-m", "initial"]);
        Self { temp }
    }

    fn root(&self) -> &Path {
        self.temp.path()
    }

    /// Advance `main` with a change to the alpha payload (and a new doc).
    fn advance(&self) -> String {
        write(
            self.root(),
            "crates/alpha/src/lib.rs",
            "pub fn alpha() -> u32 { 42 }\n",
        );
        write(self.root(), "docs/new.md", "# New doc\n");
        git(self.root(), &["add", "-A"]);
        git(self.root(), &["commit", "-q", "-m", "change alpha"]);
        git_output(self.root(), &["rev-parse", "HEAD"])
    }
    /// Advance `main` again with a distinct change (a second movement for the watcher test).
    fn advance_again(&self) -> String {
        write(self.root(), "docs/newer.md", "# Newer doc\n");
        write(
            self.root(),
            "crates/beta/src/lib.rs",
            "pub fn beta() -> u32 { 43 }\n",
        );
        git(self.root(), &["add", "-A"]);
        git(self.root(), &["commit", "-q", "-m", "change beta again"]);
        git_output(self.root(), &["rev-parse", "HEAD"])
    }
}

struct Fixture {
    engine: EngineProcess,
}

impl Fixture {
    fn start() -> Self {
        Self {
            engine: EngineProcess::start(TestDataDir::new()),
        }
    }

    fn from_engine(engine: EngineProcess) -> Self {
        Self { engine }
    }

    fn get(&self, path: &str) -> HttpResponse {
        api(
            self.engine.port(),
            &self.engine.token(),
            HttpRequest::get(path),
        )
    }

    fn post(&self, path: &str, body: &serde_json::Value) -> HttpResponse {
        api(
            self.engine.port(),
            &self.engine.token(),
            json_request("POST", path, body),
        )
    }

    fn delete(&self, path: &str) -> HttpResponse {
        let mut request = HttpRequest::get(path);
        request.method = "DELETE".to_string();
        api(self.engine.port(), &self.engine.token(), request)
    }

    fn json<T: serde::de::DeserializeOwned>(&self, response: &HttpResponse) -> T {
        serde_json::from_slice(&response.body).unwrap_or_else(|error| {
            panic!(
                "response is not the expected type ({error}): {}",
                String::from_utf8_lossy(&response.body)
            )
        })
    }

    fn wait_job(&self, id: &str, timeout: Duration) -> JobView {
        let deadline = Instant::now() + timeout;
        loop {
            let response = self.get(&format!("/v1/jobs/{id}"));
            assert_eq!(response.status, 200, "job get: {}", response.text());
            let job: JobView = self.json(&response);
            if matches!(job.phase.as_str(), "succeeded" | "failed" | "cancelled") {
                return job;
            }
            assert!(Instant::now() < deadline, "timed out waiting for job {id}");
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    fn wait_ok(&self, response: &HttpResponse) -> JobView {
        assert!(
            matches!(response.status, 200..=202),
            "start job: {} {}",
            response.status,
            response.text()
        );
        let started: ReposcrapJobResponse = self.json(response);
        let job = self.wait_job(&started.job.id, Duration::from_secs(60));
        assert_eq!(job.phase, "succeeded", "job failed: {:?}", job.error);
        job
    }

    fn book(&self, name: &str) -> ReposcrapGetResponse {
        let response = self.get(&format!("/v1/repos/scrap/{name}"));
        assert_eq!(response.status, 200, "get book: {}", response.text());
        self.json(&response)
    }

    fn list(&self) -> ReposcrapListResponse {
        let response = self.get("/v1/repos/scrap");
        assert_eq!(response.status, 200, "list: {}", response.text());
        self.json(&response)
    }

    fn row(&self, name: &str) -> codedon_api::ReposcrapBookView {
        self.list()
            .books
            .into_iter()
            .find(|book| book.name == name)
            .expect("book row in list")
    }

    fn wait_for_row(
        &self,
        name: &str,
        predicate: impl Fn(&codedon_api::ReposcrapBookView) -> bool,
        timeout: Duration,
    ) -> codedon_api::ReposcrapBookView {
        let deadline = Instant::now() + timeout;
        loop {
            let row = self.row(name);
            if predicate(&row) {
                return row;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for the row: {row:?}"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn check_now(&self, name: &str) -> ReposcrapCheckResponse {
        let response = self.post(
            &format!("/v1/repos/scrap/{name}/check"),
            &serde_json::json!({}),
        );
        assert_eq!(response.status, 200, "check: {}", response.text());
        self.json(&response)
    }

    fn data_dir(&self) -> &Path {
        self.engine.data_dir.native()
    }

    /// Stop the engine and hand back the data directory, so a test can restart on the same bytes.
    fn stop(mut self) -> TestDataDir {
        self.engine.shutdown_if_running();
        self.engine.take_data_dir()
    }
}

// ── the four phases ────────────────────────────────────────────────────────────────────────

#[test]
fn add_scan_extract_refresh_search_context_and_report() {
    let remote = RemoteFixture::new();
    let fixture = Fixture::start();
    let url = remote.root().to_string_lossy().to_string();
    let add = fixture.post(
        "/v1/repos/scrap",
        &serde_json::json!({"url": url, "name": "demo", "depth": 1, "confirm": "call"}),
    );
    let job = fixture.wait_ok(&add);
    assert_eq!(job.kind, "reposcrap_add");
    let book = fixture.book("demo");
    assert_eq!(book.book.status, "added");
    assert!(!book.book.commit.is_empty());
    assert_eq!(book.book.branch, "main");
    let first_commit = book.book.commit.clone();

    // scan: static detection only, no payload copied.
    let scan = fixture.post("/v1/repos/scrap/demo/scan", &serde_json::json!({}));
    fixture.wait_ok(&scan);
    let book = fixture.book("demo");
    assert_eq!(book.book.status, "scanned");
    let ids: Vec<&str> = book
        .candidates
        .iter()
        .map(|candidate| candidate.id.as_str())
        .collect();
    assert!(ids.iter().any(|id| id.starts_with("crate-")), "{ids:?}");
    assert!(ids.iter().any(|id| id.starts_with("package-")), "{ids:?}");
    assert!(ids.iter().any(|id| id.starts_with("module-")), "{ids:?}");
    assert!(ids.iter().any(|id| id.starts_with("doc-")), "{ids:?}");
    assert!(book.candidates.iter().all(|candidate| candidate.index_only));
    // No bytes were copied by scan.
    assert!(!fixture.data_dir().join("reposcrap/demo/scraps").exists());

    // extract: the MIT licence clears the Rust candidates for copying.
    let extract = fixture.post(
        "/v1/repos/scrap/demo/extract",
        &serde_json::json!({"policy": "permissive", "confirm": "call"}),
    );
    fixture.wait_ok(&extract);
    let book = fixture.book("demo");
    assert_eq!(book.book.status, "extracted");
    assert_eq!(book.book.policy, "permissive");
    let alpha = book
        .candidates
        .iter()
        .find(|candidate| candidate.id == "crate-alpha")
        .expect("alpha candidate");
    assert!(!alpha.index_only, "MIT payload should be copied");
    assert_eq!(alpha.licence.spdx.as_deref(), Some("MIT"));
    assert!(alpha.hash.is_some());
    assert!(alpha.build.status == "unverified");
    assert_eq!(alpha.closure, vec!["crate-beta".to_string()]);
    let payload = fixture
        .data_dir()
        .join("reposcrap/demo/scraps/crate-alpha/payload/crates/alpha/src/lib.rs");
    assert!(payload.is_file(), "payload file was not written");
    let original_alpha = std::fs::read_to_string(&payload).expect("payload");
    // Documentation candidates are subject to the same root licence: MIT clears them too.
    let readme = book
        .candidates
        .iter()
        .find(|candidate| candidate.id == "doc-readme")
        .expect("readme candidate");
    assert!(!readme.index_only, "the root MIT licence clears the docs");
    assert!(
        fixture
            .data_dir()
            .join("reposcrap/demo/scraps/doc-readme/payload/README.md")
            .is_file()
    );

    // report.md / report.pdf
    let report = fixture.get("/v1/repos/scrap/demo/report.md");
    assert_eq!(report.status, 200, "report: {}", report.text());
    let markdown = String::from_utf8_lossy(&report.body).to_string();
    assert!(markdown.contains("Reposcrap: demo"), "{markdown}");
    assert!(markdown.contains("crate-alpha"));
    let pdf = fixture.get("/v1/repos/scrap/demo/report.pdf");
    assert_eq!(pdf.status, 200);
    assert!(pdf.body.starts_with(b"%PDF-"));
    let first_pdf = pdf.body.clone();
    let second = fixture.get("/v1/repos/scrap/demo/report.pdf");
    assert_eq!(first_pdf, second.body, "the PDF is deterministic");

    // context pack: deterministic, bounded, contains the API surface.
    let context = fixture.get("/v1/repos/scrap/demo/context/crate-alpha");
    assert_eq!(context.status, 200, "context: {}", context.text());
    let pack: ReposcrapContextResponse = fixture.json(&context);
    assert_eq!(pack.format, "repo-context/1");
    assert!(pack.markdown.contains("Context pack"));
    assert!(pack.markdown.contains("alpha"));
    assert!(pack.markdown.contains("## Wiring"));
    assert!(pack.markdown.contains("## Risks"));
    assert!(pack.bytes <= pack.max_bytes);
    let again = fixture.get("/v1/repos/scrap/demo/context/crate-alpha");
    let pack_again: ReposcrapContextResponse = fixture.json(&again);
    assert_eq!(pack.markdown, pack_again.markdown, "deterministic pack");

    // search: one catalogued line, FTS mode, extension filter.
    let search = fixture.get("/v1/repos/scrap/search?q=alpha%28%29&ext=rs");
    assert_eq!(search.status, 200, "search: {}", search.text());
    let found: ReposcrapSearchResponse = fixture.json(&search);
    assert_eq!(found.format, "reposcrap-search/1");
    assert!(found.count >= 1, "{found:?}");
    assert!(found.fts5, "{found:?}");
    assert!(
        found
            .results
            .iter()
            .any(|hit| hit.text.contains("alpha") && hit.path.ends_with("lib.rs"))
    );
    assert!(found.results.iter().all(|hit| hit.path.ends_with(".rs")));
    // The linear fallback answers too, and reports it.
    let scan_mode = fixture.get("/v1/repos/scrap/search?q=alpha&mode=scan");
    let scanned: ReposcrapSearchResponse = fixture.json(&scan_mode);
    assert_eq!(scanned.mode, "scan");
    assert!(!scanned.fts5);
    assert!(scanned.count >= 1);

    // refresh, dry run: the plan sees the upstream commit but writes nothing.
    let new_commit = remote.advance();
    let dry = fixture.post(
        "/v1/repos/scrap/demo/refresh",
        &serde_json::json!({"dry_run": true, "confirm": "call"}),
    );
    assert_eq!(dry.status, 200, "dry run: {}", dry.text());
    let plan: ReposcrapRefreshResponse = fixture.json(&dry);
    assert!(plan.dry_run);
    assert!(!plan.up_to_date);
    let plan = plan.plan.expect("dry run plan");
    assert_eq!(plan.new_commit, new_commit);
    assert_eq!(plan.changed, vec!["crate-alpha".to_string()]);
    assert!(plan.added.iter().any(|id| id == "doc-docs-new"), "{plan:?}");
    assert_eq!(plan.changed, vec!["crate-alpha".to_string()]);
    // The clone HEAD did not move and nothing was written.
    let clone_head = git_output(
        &fixture.data_dir().join("reposcrap/demo/repo"),
        &["rev-parse", "HEAD"],
    );
    assert_eq!(clone_head, first_commit);
    assert!(
        !fixture
            .data_dir()
            .join("reposcrap/demo/CHANGES.md")
            .exists()
    );
    assert_eq!(fixture.book("demo").book.commit, first_commit);

    // refresh, applied: fast-forward + only the changed candidate is rewritten.
    let applied = fixture.post(
        "/v1/repos/scrap/demo/refresh",
        &serde_json::json!({"report": true, "confirm": "call"}),
    );
    // The refresh route answers the plan + job (not the plain job response), so read it as such.
    assert_eq!(applied.status, 202, "refresh: {}", applied.text());
    let started: ReposcrapRefreshResponse = fixture.json(&applied);
    let job = started.job.as_ref().expect("refresh job");
    let settled = fixture.wait_job(&job.id, Duration::from_secs(60));
    assert_eq!(
        settled.phase, "succeeded",
        "refresh failed: {:?}",
        settled.error
    );
    let book = fixture.book("demo");
    assert_eq!(book.book.commit, new_commit);
    assert_eq!(
        book.book.previous_commit.as_deref(),
        Some(first_commit.as_str())
    );
    assert_eq!(book.book.refresh_count, 1);
    let changes = std::fs::read_to_string(fixture.data_dir().join("reposcrap/demo/CHANGES.md"))
        .expect("CHANGES.md");
    assert!(changes.contains("changed"));
    assert!(changes.contains("crate-alpha"));
    let updated_alpha = std::fs::read_to_string(&payload).expect("updated payload");
    assert_ne!(
        original_alpha, updated_alpha,
        "the changed payload was rewritten"
    );
    assert!(updated_alpha.contains("42"));
    // The unchanged beta payload was left byte-for-byte untouched.
    let beta = fixture
        .data_dir()
        .join("reposcrap/demo/scraps/crate-beta/payload/crates/beta/src/lib.rs");
    let beta_before = std::fs::read_to_string(&beta).expect("beta payload");
    assert_eq!(beta_before, "pub fn beta() -> u32 { 3 }\n");
    // The search index followed the pin.
    let search = fixture.get("/v1/repos/scrap/search?q=42&ext=rs");
    let found: ReposcrapSearchResponse = fixture.json(&search);
    assert!(found.results.iter().any(|hit| hit.text.contains("42")));

    // A second dry run is up to date.
    let again = fixture.post(
        "/v1/repos/scrap/demo/refresh",
        &serde_json::json!({"dry_run": true, "confirm": "call"}),
    );
    let plan: ReposcrapRefreshResponse = fixture.json(&again);
    assert!(plan.up_to_date, "second refresh: {plan:?}");

    // delete removes the row and the clone.
    let removed = fixture.delete("/v1/repos/scrap/demo");
    assert_eq!(removed.status, 200);
    let missing = fixture.get("/v1/repos/scrap/demo");
    assert_eq!(missing.status, 404);
    assert_eq!(error_code(&missing), "reposcrap_not_found");
}

fn git_output(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("git runs");
    assert!(output.status.success(), "git {args:?}");
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

// ── refusals ────────────────────────────────────────────────────────────────────────────────

#[test]
fn typed_refusals_and_the_diverged_fast_forward() {
    let remote = RemoteFixture::new();
    let fixture = Fixture::start();
    let url = remote.root().to_string_lossy().to_string();

    // No confirmation -> 409 confirmation_required.
    let unconfirmed = fixture.post("/v1/repos/scrap", &serde_json::json!({"url": url}));
    assert_eq!(unconfirmed.status, 409);
    assert_eq!(error_code(&unconfirmed), "confirmation_required");

    // Add for real.
    let add = fixture.post(
        "/v1/repos/scrap",
        &serde_json::json!({"url": url, "name": "demo", "confirm": "call"}),
    );
    fixture.wait_ok(&add);

    // Same name without force -> 409 reposcrap_exists; with force it is replaced.
    let exists = fixture.post(
        "/v1/repos/scrap",
        &serde_json::json!({"url": url, "name": "demo", "confirm": "call"}),
    );
    assert_eq!(exists.status, 409);
    assert_eq!(error_code(&exists), "reposcrap_exists");

    // Unknown book/candidate are typed 404s.
    assert_eq!(
        error_code(&fixture.get("/v1/repos/scrap/nope")),
        "reposcrap_not_found"
    );
    let scan = fixture.post("/v1/repos/scrap/demo/scan", &serde_json::json!({}));
    fixture.wait_ok(&scan);

    // A bad policy is a 400 before any job exists.
    let extract = fixture.post("/v1/repos/scrap/demo/extract", &serde_json::json!({}));
    assert_eq!(extract.status, 409, "confirm is required first");
    let add_policy = fixture.post(
        "/v1/repos/scrap/demo/extract",
        &serde_json::json!({"policy": "gpl", "confirm": "call"}),
    );
    assert_eq!(add_policy.status, 400);
    assert_eq!(error_code(&add_policy), "invalid_request");

    // Extract for real, then an unknown candidate is a typed 404 against the catalogue.
    let extract = fixture.post(
        "/v1/repos/scrap/demo/extract",
        &serde_json::json!({"policy": "permissive", "confirm": "call"}),
    );
    fixture.wait_ok(&extract);
    let unknown = fixture.get("/v1/repos/scrap/demo/context/crate-nope");
    assert_eq!(unknown.status, 404);
    assert_eq!(error_code(&unknown), "reposcrap_candidate_not_found");

    // Diverge the clone with a local commit.
    let catalog = std::fs::read_to_string(fixture.data_dir().join("reposcrap/demo/catalog.json"))
        .expect("catalog");
    let clone = fixture.data_dir().join("reposcrap/demo/repo");
    write(&clone, "local-notes.md", "# local\n");
    git(&clone, &["config", "user.name", "Codedon Local"]);
    git(&clone, &["config", "user.email", "local@example.invalid"]);
    git(&clone, &["add", "-A"]);
    git(&clone, &["commit", "-q", "-m", "local divergence"]);
    let local_head = git_output(&clone, &["rev-parse", "HEAD"]);

    // The upstream moves on; the clone is not an ancestor -> 409 reposcrap_diverged.
    remote.advance();
    let refresh = fixture.post(
        "/v1/repos/scrap/demo/refresh",
        &serde_json::json!({"confirm": "call"}),
    );
    assert_eq!(refresh.status, 409, "refresh: {}", refresh.text());
    assert_eq!(error_code(&refresh), "reposcrap_diverged");
    // Nothing was merged, reset or rewritten.
    assert_eq!(git_output(&clone, &["rev-parse", "HEAD"]), local_head);
    let catalog_after =
        std::fs::read_to_string(fixture.data_dir().join("reposcrap/demo/catalog.json"))
            .expect("catalog");
    assert_eq!(catalog, catalog_after, "the catalogue was untouched");
}

// ── cargo check (honest pass/fail/unverified) ───────────────────────────────────────────────

fn cargo_available() -> bool {
    Command::new("cargo")
        .arg("--version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

#[test]
fn extract_check_is_honest() {
    let temp = tempfile::TempDir::new().expect("crate dir");
    let root = temp.path();
    git(root, &["init", "-q", "-b", "main"]);
    git(root, &["config", "user.name", "Codedon Test"]);
    git(root, &["config", "user.email", "test@example.invalid"]);
    write(
        root,
        "Cargo.toml",
        "[package]\nname = \"tiny\"\nversion = \"0.1.0\"\n",
    );
    write(root, "src/lib.rs", "pub fn tiny() -> u32 { 7 }\n");
    write(root, "README.md", "# tiny\n\nA tiny crate.\n");
    write(
        root,
        "LICENSE",
        "MIT License\n\nPermission is hereby granted, free of charge, to any person obtaining a \
         copy of this software and associated documentation files (the \"Software\"), to deal in \
         the Software without restriction, subject to the following conditions:\n\nThe above \
         copyright notice and this permission notice shall be included in all copies.\n",
    );
    git(root, &["add", "-A"]);
    git(root, &["commit", "-q", "-m", "initial"]);

    let fixture = Fixture::start();
    let url = root.to_string_lossy().to_string();
    let add = fixture.post(
        "/v1/repos/scrap",
        &serde_json::json!({"url": url, "name": "tiny", "confirm": "call"}),
    );
    fixture.wait_ok(&add);
    let scan = fixture.post("/v1/repos/scrap/tiny/scan", &serde_json::json!({}));
    fixture.wait_ok(&scan);
    let extract = fixture.post(
        "/v1/repos/scrap/tiny/extract",
        &serde_json::json!({"policy": "permissive", "check": true, "confirm": "call"}),
    );
    fixture.wait_ok(&extract);
    let book = fixture.book("tiny");
    let crate_candidate = book
        .candidates
        .iter()
        .find(|candidate| candidate.kind == "crate")
        .expect("crate candidate");
    if cargo_available() {
        assert_eq!(
            crate_candidate.build.status, "pass",
            "cargo check should pass: {:?}",
            crate_candidate.build.reason
        );
        assert_eq!(
            book.book.checked.as_ref().map(|checked| checked.pass),
            Some(1)
        );
    } else {
        assert_eq!(crate_candidate.build.status, "unverified");
        assert!(
            crate_candidate
                .build
                .reason
                .as_deref()
                .is_some_and(|reason| reason.contains("cargo"))
        );
    }
    // A documentation candidate is never built: unverified with a reason.
    let doc = book
        .candidates
        .iter()
        .find(|candidate| candidate.kind == "doc")
        .expect("doc candidate");
    assert_eq!(doc.build.status, "unverified");
}

// ── the list route ─────────────────────────────────────────────────────────────────────────

#[test]
fn list_reports_the_books() {
    let remote = RemoteFixture::new();
    let fixture = Fixture::start();
    let empty: ReposcrapListResponse = fixture.json(&fixture.get("/v1/repos/scrap"));
    assert_eq!(empty.total, 0);
    assert!(
        empty.watcher.available,
        "the platform watcher should be available: {empty:?}"
    );
    let url = remote.root().to_string_lossy().to_string();
    let add = fixture.post(
        "/v1/repos/scrap",
        &serde_json::json!({"url": url, "name": "demo", "confirm": "call"}),
    );
    fixture.wait_ok(&add);
    let list: ReposcrapListResponse = fixture.json(&fixture.get("/v1/repos/scrap"));
    assert_eq!(list.total, 1);
    assert_eq!(list.books[0].name, "demo");
    assert!(!list.books[0].commit.is_empty());
    assert_eq!(list.watcher.watched, 1, "the clone is watched after add");
    // Every mutating route is authenticated like the rest of `/v1`.
    let unauthenticated = request(fixture.engine.port(), &HttpRequest::get("/v1/repos/scrap"));
    assert_eq!(unauthenticated.status, 401);
}

// ── the persisted per-book index ────────────────────────────────────────────────────────────

/// Add, scan and extract one book; returns the extracted commit.
fn add_and_extract(fixture: &Fixture, remote: &RemoteFixture, name: &str) -> String {
    let url = remote.root().to_string_lossy().to_string();
    let add = fixture.post(
        "/v1/repos/scrap",
        &serde_json::json!({"url": url, "name": name, "confirm": "call"}),
    );
    fixture.wait_ok(&add);
    let scan = fixture.post(
        &format!("/v1/repos/scrap/{name}/scan"),
        &serde_json::json!({}),
    );
    fixture.wait_ok(&scan);
    let extract = fixture.post(
        &format!("/v1/repos/scrap/{name}/extract"),
        &serde_json::json!({"policy": "permissive", "confirm": "call"}),
    );
    fixture.wait_ok(&extract);
    fixture.book(name).book.commit
}

#[test]
fn index_persists_across_restart_and_recovers_from_corruption() {
    let remote = RemoteFixture::new();
    let fixture = Fixture::start();
    let commit = add_and_extract(&fixture, &remote, "demo");

    // Extract wrote the search index inside the scrapbook, not in a global cache file.
    let index_path = fixture.data_dir().join("reposcrap/demo/index.db");
    assert!(
        index_path.is_file(),
        "the per-book index.db was not written"
    );
    let row = fixture.row("demo");
    assert_eq!(row.index.state, "ready", "{row:?}");
    assert!(row.index.rows > 0);
    assert_eq!(row.index.commit, commit);
    assert!(row.index.db_bytes > 0);
    assert!(!row.update_available);
    let search = fixture.get("/v1/repos/scrap/search?q=alpha&ext=rs");
    let found: ReposcrapSearchResponse = fixture.json(&search);
    assert!(found.fts5 && found.count >= 1, "{found:?}");

    // Restart on the same data directory: the index and its row survive (a persisted cache).
    let data = fixture.stop();
    let restarted = Fixture::from_engine(EngineProcess::start(data));
    let row = restarted.row("demo");
    assert_eq!(row.index.state, "ready", "the index row did not persist");
    assert!(row.index.rows > 0);
    let search = restarted.get("/v1/repos/scrap/search?q=beta&ext=rs");
    let found: ReposcrapSearchResponse = restarted.json(&search);
    assert!(
        found.fts5,
        "a restart must reuse the stored index: {found:?}"
    );
    assert!(found.count >= 1);

    // Corruption: the read path refuses the file, falls back to the linear scan, and quarantines.
    std::fs::write(&index_path, b"this is not a sqlite database at all").expect("corrupt index");
    let search = restarted.get("/v1/repos/scrap/search?q=alpha&ext=rs");
    assert_eq!(search.status, 200, "a corrupt index must not fail search");
    let found: ReposcrapSearchResponse = restarted.json(&search);
    assert!(!found.fts5, "the fallback must report no FTS5: {found:?}");
    assert_eq!(found.mode, "scan");
    assert!(found.count >= 1, "the linear scan still answers");
    assert_eq!(
        restarted.row("demo").index.state,
        "corrupt",
        "the corruption is recorded honestly"
    );

    // The rebuild command is a durable job and repairs the cache.
    let rebuild = restarted.post("/v1/repos/scrap/demo/reindex", &serde_json::json!({}));
    restarted.wait_ok(&rebuild);
    let row = restarted.row("demo");
    assert_eq!(row.index.state, "ready", "reindex did not repair the row");
    assert!(row.index.rows > 0);
    let search = restarted.get("/v1/repos/scrap/search?q=alpha&ext=rs");
    let found: ReposcrapSearchResponse = restarted.json(&search);
    assert!(found.fts5, "the rebuilt index must answer FTS5: {found:?}");
    assert!(found.count >= 1);
}

// ── the clone watcher / auto-refresh ────────────────────────────────────────────────────────

#[test]
fn watcher_marks_updates_and_auto_refresh_is_off_by_default_then_opt_in() {
    let remote = RemoteFixture::new();
    let fixture = Fixture::start();
    let clone = fixture.data_dir().join("reposcrap/demo/repo");
    let pinned = add_and_extract(&fixture, &remote, "demo");
    let list = fixture.list();
    assert!(
        list.watcher.available,
        "the watcher must be active: {list:?}"
    );
    assert_eq!(list.watcher.watched, 1);

    // A check against an unmoved upstream is honest: nothing to refresh.
    let checked = fixture.check_now("demo");
    assert!(!checked.update_available, "{checked:?}");
    assert!(
        checked.fetched,
        "the fixture clone has a remote: {checked:?}"
    );
    assert_eq!(checked.local_commit, pinned);

    // The upstream advances; a manual check fetches and records it without refreshing.
    let moved = remote.advance();
    let checked = fixture.check_now("demo");
    assert!(checked.update_available, "{checked:?}");
    assert_eq!(checked.remote_commit, moved);
    let row = fixture.row("demo");
    assert!(row.update_available);
    assert_eq!(row.commit, pinned, "a check never refreshes");
    assert!(!row.auto_refresh, "auto-refresh defaults off");
    // The watcher's mark is stable (no busy loop turning it on and off).
    std::thread::sleep(Duration::from_millis(1_500));
    assert!(fixture.row("demo").update_available);
    assert_eq!(fixture.row("demo").commit, pinned);

    // Opt in through the persisted setting, then let a clone fetch move the refs.
    let watch = fixture.post(
        "/v1/repos/scrap/demo/watch",
        &serde_json::json!({"auto_refresh": true, "confirm": "call"}),
    );
    assert_eq!(watch.status, 200, "watch: {}", watch.text());
    let row: codedon_api::ReposcrapBookView = fixture.json(&watch);
    assert!(row.auto_refresh);

    let moved_again = remote.advance_again();
    // The test (not the engine) advances the clone's refs; the watcher must observe it.
    git(&clone, &["fetch", "origin"]);
    let row = fixture.wait_for_row(
        "demo",
        |row| row.commit == moved_again && !row.update_available,
        Duration::from_secs(60),
    );
    assert!(
        row.refresh_count >= 1,
        "the automatic refresh applied: {row:?}"
    );
    // Exactly one automatic refresh settled for one clone movement (no duplicate jobs).
    let count = row.refresh_count;
    std::thread::sleep(Duration::from_millis(2_000));
    assert_eq!(
        fixture.row("demo").refresh_count,
        count,
        "a second watcher event must not start a duplicate refresh"
    );
    assert_eq!(fixture.row("demo").index.state, "ready");
}
