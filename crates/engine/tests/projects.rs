//! Phase B8.7 engine gate: projects, clones/repos and scrapbooks over a real socket, the compiled
//! `codedond` binary, a generated library root and a real `git` child.
//!
//! The tests assert the B8.7 gates that only the mounted engine can prove:
//!
//! * a project build is a **durable job** that runs the real library scaffold, records the artifact
//!   SHA-256, and answers the definition, the artifact zip and the licence bundle;
//! * every write requires `confirm: "call"` and a registered, trusted workspace; `..` names and
//!   paths are refused before any filesystem write;
//! * a clone is a real `git clone` below the data directory; pull/checkout round-trip; `/v1/repos`
//!   chains clone → project build in one job;
//! * a scrapbook is a native catalogue: create/get/report/bundle/import/remove/delete, with the
//!   detected licence and the deterministic STORE zip.

#![cfg(feature = "library")]

mod support;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use codedon_api::{
    CloneCheckoutResponse, CloneJobResponse, CloneListResponse, JobView, ProjectBuildResponse,
    ProjectDeleteResponse, ProjectLicenceBundleResponse, ProjectListResponse, ProjectSpecResponse,
    ProjectView, RepoImportResponse, ScrapbookGetResponse, ScrapbookListResponse,
};
use codedond::client::{HttpRequest, HttpResponse};
use serde_json::{Value, json};
use support::library_fixture::LibraryFixture;
use support::{EngineProcess, TestDataDir, authenticated, request as send_request};

struct Fixture {
    engine: EngineProcess,
    _workspace: tempfile::TempDir,
    root: PathBuf,
    workspace_id: String,
    token: codedond::token::SecretToken,
}

impl Fixture {
    fn start(library: Option<&LibraryFixture>) -> Self {
        let data = TestDataDir::new();
        let engine = match library {
            Some(library) => EngineProcess::spawn(
                data,
                &[("CODEDON_LIBRARY_ROOT", &library.env_value())],
                false,
            ),
            None => EngineProcess::start(data),
        };
        let token = engine.token();
        let workspace = tempfile::TempDir::new().expect("workspace");
        let root = workspace.path().to_path_buf();
        let mut this = Self {
            engine,
            _workspace: workspace,
            root: root.clone(),
            workspace_id: String::new(),
            token,
        };
        let path = root.to_string_lossy().to_string();
        let response = this.post(
            "/v1/workspaces",
            &json!({"path": path, "name": "b8.7-gate", "trust": true}),
        );
        assert!(
            matches!(response.status, 200 | 201),
            "workspace registration: {}",
            response.text()
        );
        this.workspace_id = response.json::<Value>().expect("workspace json")["workspace"]["id"]
            .as_str()
            .expect("workspace id")
            .to_string();
        this
    }

    fn api(&self, request: HttpRequest) -> HttpResponse {
        send_request(self.engine.port(), &authenticated(&self.token, request))
    }

    fn get(&self, path: &str) -> HttpResponse {
        self.api(HttpRequest::get(path))
    }

    fn post(&self, path: &str, body: &Value) -> HttpResponse {
        self.api(
            HttpRequest::post(path)
                .with_header("Content-Type", "application/json")
                .with_body(serde_json::to_vec(body).expect("body")),
        )
    }

    fn delete(&self, path: &str) -> HttpResponse {
        let mut request = HttpRequest::get(path);
        request.method = "DELETE".to_string();
        self.api(request)
    }

    fn expect_json<T: serde::de::DeserializeOwned>(&self, response: &HttpResponse) -> T {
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
            let job: JobView = self.expect_json(&response);
            if matches!(job.phase.as_str(), "succeeded" | "failed" | "cancelled") {
                return job;
            }
            assert!(Instant::now() < deadline, "timed out waiting for job {id}");
            std::thread::sleep(Duration::from_millis(25));
        }
    }
}

fn error_code(response: &HttpResponse) -> String {
    let body: Value = serde_json::from_slice(&response.body).expect("error body is JSON");
    body["code"].as_str().unwrap_or_default().to_string()
}

/// The first entry's detected licence (the root licence every entry carries).
fn first_licence(response: &ScrapbookGetResponse) -> Option<&str> {
    response
        .entries
        .iter()
        .find_map(|entry| entry.licence.as_deref())
}

fn git(path: &Path, arguments: &[&str]) {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(path)
        .args(arguments)
        .output()
        .expect("git");
    assert!(
        output.status.success(),
        "git {:?} failed: {}",
        arguments,
        String::from_utf8_lossy(&output.stderr)
    );
}

/// A local repository with one commit on `main`, cloned over `file://`.
fn local_repository() -> (tempfile::TempDir, String) {
    let directory = tempfile::TempDir::new().expect("repo dir");
    let path = directory.path().to_path_buf();
    git(&path, &["init", "-q", "-b", "main"]);
    std::fs::write(path.join("README.md"), "# b8.7 clone\n").expect("README");
    git(&path, &["add", "README.md"]);
    git(
        &path,
        &[
            "-c",
            "user.email=gate@codedon.dev",
            "-c",
            "user.name=codedon gate",
            "commit",
            "-q",
            "-m",
            "init",
        ],
    );
    let url = format!("file:///{}", path.display().to_string().replace('\\', "/"));
    (directory, url)
}

#[test]
fn project_build_is_a_durable_job_with_an_artifact_and_a_licence_bundle() {
    let library = LibraryFixture::build();
    let fixture = Fixture::start(Some(&library));

    // Refusals first: no confirm, then an escaping name, then a bad pick.
    let missing_confirm = fixture.post(
        "/v1/projects",
        &json!({"root": fixture.workspace_id, "name": "app", "picks": ["alpha-crate"]}),
    );
    assert_eq!(missing_confirm.status, 409);
    assert_eq!(error_code(&missing_confirm), "confirmation_required");
    let escaping = fixture.post(
        "/v1/projects",
        &json!({
            "root": fixture.workspace_id,
            "name": "../escape",
            "picks": ["alpha-crate"],
            "confirm": "call",
        }),
    );
    assert_eq!(escaping.status, 400);
    assert_eq!(error_code(&escaping), "invalid_request");
    let bad_pick = fixture.post(
        "/v1/projects",
        &json!({
            "root": fixture.workspace_id,
            "name": "app",
            "picks": ["../etc"],
            "confirm": "call",
        }),
    );
    assert_eq!(bad_pick.status, 400);
    assert!(
        !fixture.root.join("app").exists(),
        "a refused request wrote nothing"
    );

    let start = fixture.post(
        "/v1/projects",
        &json!({
            "root": fixture.workspace_id,
            "name": "app",
            "picks": ["alpha-crate"],
            "ci": true,
            "confirm": "call",
        }),
    );
    assert_eq!(start.status, 202, "{}", start.text());
    let created: ProjectBuildResponse = fixture.expect_json(&start);
    assert_eq!(created.project.status, "building");
    assert_eq!(created.project.spec.picks, vec!["alpha-crate".to_string()]);
    assert!(
        created
            .project
            .build
            .as_ref()
            .is_some_and(|build| build.job == created.job.id)
    );
    let id = created.project.id.clone();

    let job = fixture.wait_job(&created.job.id, Duration::from_secs(120));
    assert_eq!(
        job.phase,
        "succeeded",
        "build job failed: {} {:?}",
        job.error.clone().unwrap_or_default(),
        job.result
    );

    let response = fixture.get(&format!("/v1/projects/{id}"));
    assert_eq!(response.status, 200);
    let project: ProjectView = fixture.expect_json(&response);
    assert_eq!(project.status, "ready");
    let build = project.build.clone().expect("build row");
    assert_eq!(build.status, "ok");
    let sha = build.artifact_sha256.clone().expect("artifact sha");
    assert_eq!(sha.len(), 64);
    assert!(build.files > 0, "the scaffold wrote files");
    let artifact = project
        .artifacts
        .iter()
        .find(|artifact| artifact.name == "bundle.zip")
        .expect("bundle artifact");
    assert_eq!(artifact.sha256, sha);
    assert!(Path::new(&artifact.path).is_file());
    assert!(fixture.root.join("app").join("Cargo.toml").is_file());

    // The artifact download is the stored zip; the spec route reads/writes the definition.
    let download = fixture.get(&format!("/v1/projects/{id}/download"));
    assert_eq!(download.status, 200);
    assert_eq!(&download.body[..2], b"PK");
    let spec = fixture.get(&format!("/v1/projects/{id}/spec"));
    assert_eq!(spec.status, 200);
    let spec: ProjectSpecResponse = fixture.expect_json(&spec);
    assert!(spec.spec.ci);

    // The licence bundle is the library's attribution zip with the project's picks.
    let licence = fixture.post(
        &format!("/v1/projects/{id}/licence-bundle"),
        &json!({"confirm": "call"}),
    );
    assert_eq!(licence.status, 200, "{}", licence.text());
    let licence: ProjectLicenceBundleResponse = fixture.expect_json(&licence);
    assert_eq!(licence.project, id);
    assert_eq!(licence.ids, vec!["alpha-crate".to_string()]);
    assert_eq!(licence.digest.len(), 64);
    assert!(Path::new(&licence.target).is_file());
    let bundle = fixture.get(&format!("/v1/projects/{id}/bundle"));
    assert_eq!(bundle.status, 200);
    assert_eq!(&bundle.body[..2], b"PK");

    // The list carries the project; DELETE removes the tree and the row.
    let list: ProjectListResponse = fixture.expect_json(&fixture.get("/v1/projects"));
    assert_eq!(list.total, 1);
    let removed: ProjectDeleteResponse =
        fixture.expect_json(&fixture.delete(&format!("/v1/projects/{id}")));
    assert!(
        removed
            .removed
            .iter()
            .any(|row| row == &format!("project:{id}"))
    );
    assert!(!fixture.root.join("app").exists());
    assert_eq!(fixture.get(&format!("/v1/projects/{id}")).status, 404);
    assert_eq!(
        error_code(&fixture.get("/v1/projects/nope")),
        "project_not_found"
    );
}

#[test]
fn project_refuses_an_untrusted_workspace() {
    let library = LibraryFixture::build();
    let fixture = Fixture::start(Some(&library));
    std::fs::create_dir_all(fixture.root.join("untrusted")).expect("untrusted dir");
    let registered: Value = fixture.expect_json(&fixture.post(
        "/v1/workspaces",
        &json!({"path": fixture.root.join("untrusted").to_string_lossy(), "name": "untrusted"}),
    ));
    let id = registered["workspace"]["id"]
        .as_str()
        .expect("workspace id");
    let response = fixture.post(
        "/v1/projects",
        &json!({
            "root": id,
            "name": "app",
            "picks": ["alpha-crate"],
            "confirm": "call",
        }),
    );
    assert_eq!(response.status, 409);
    assert_eq!(error_code(&response), "workspace_not_trusted");
}

#[test]
fn clones_pull_checkout_and_repo_import_chain() {
    let library = LibraryFixture::build();
    let fixture = Fixture::start(Some(&library));
    let (repository, url) = local_repository();
    let first_revision = std::process::Command::new("git")
        .arg("-C")
        .arg(repository.path())
        .args(["rev-parse", "HEAD"])
        .output()
        .expect("rev-parse");
    let first_revision = String::from_utf8_lossy(&first_revision.stdout)
        .trim()
        .to_string();

    let create = fixture.post(
        "/v1/clones",
        &json!({"url": url, "name": "demo", "confirm": "call"}),
    );
    assert_eq!(create.status, 202, "{}", create.text());
    let created: CloneJobResponse = fixture.expect_json(&create);
    assert_eq!(created.clone.name, "demo");
    let job = fixture.wait_job(&created.job.id, Duration::from_secs(60));
    assert_eq!(job.phase, "succeeded", "clone failed: {:?}", job.error);
    let list: CloneListResponse = fixture.expect_json(&fixture.get("/v1/clones"));
    assert_eq!(list.clones.len(), 1);
    let clone = &list.clones[0];
    assert_eq!(clone.status, "ready");
    assert_eq!(clone.revision.as_deref(), Some(first_revision.as_str()));
    assert!(Path::new(&clone.path).join("README.md").is_file());

    // Pull with no upstream change is a fast-forward no-op; checkout moves the ref.
    let pull = fixture.post("/v1/clones/demo/pull", &json!({"confirm": "call"}));
    assert_eq!(pull.status, 202, "{}", pull.text());
    let pull: CloneJobResponse = fixture.expect_json(&pull);
    assert_eq!(
        fixture
            .wait_job(&pull.job.id, Duration::from_secs(60))
            .phase,
        "succeeded"
    );
    let checkout = fixture.post(
        "/v1/clones/demo/checkout",
        &json!({"revision": first_revision, "confirm": "call"}),
    );
    assert_eq!(checkout.status, 200, "{}", checkout.text());
    let checkout: CloneCheckoutResponse = fixture.expect_json(&checkout);
    assert_eq!(
        checkout.clone.revision.as_deref(),
        Some(first_revision.as_str())
    );

    // `/v1/repos` chains clone → project build in one durable job.
    let (second_repository, second_url) = local_repository();
    let import = fixture.post(
        "/v1/repos",
        &json!({
            "url": second_url,
            "name": "imported",
            "root": fixture.workspace_id,
            "project": "imported-app",
            "picks": ["alpha-crate"],
            "confirm": "call",
        }),
    );
    assert_eq!(import.status, 202, "{}", import.text());
    let import: RepoImportResponse = fixture.expect_json(&import);
    assert!(import.chained);
    let project = import.project.clone().expect("chained project row");
    assert_eq!(project.status, "building");
    let job = fixture.wait_job(&import.job.id, Duration::from_secs(120));
    assert_eq!(
        job.phase, "succeeded",
        "repo import failed: {:?}",
        job.error
    );
    let ready: ProjectView =
        fixture.expect_json(&fixture.get(&format!("/v1/projects/{}", project.id)));
    assert_eq!(ready.status, "ready");
    assert!(
        ready
            .build
            .as_ref()
            .is_some_and(|build| build.status == "ok")
    );
    drop(second_repository);

    let removed: Value = fixture.expect_json(&fixture.delete("/v1/clones/imported"));
    assert!(
        removed["removed"]
            .as_array()
            .is_some_and(|rows| !rows.is_empty())
    );
    assert_eq!(fixture.get("/v1/clones").status, 200);
    assert_eq!(
        error_code(&fixture.delete("/v1/clones/imported")),
        "clone_not_found"
    );
    assert_eq!(
        error_code(&fixture.post("/v1/clones/never/pull", &json!({"confirm": "call"}),)),
        "clone_not_found"
    );
}

#[test]
fn scrapbooks_index_report_bundle_import_and_delete() {
    let fixture = Fixture::start(None);
    std::fs::write(
        fixture.root.join("LICENSE"),
        "MIT License\n\nCopyright (c) demo\n",
    )
    .expect("LICENSE");
    std::fs::create_dir_all(fixture.root.join("src")).expect("src");
    std::fs::write(
        fixture.root.join("src/lib.rs"),
        "pub fn answer() -> u8 { 42 }\n",
    )
    .expect("lib.rs");
    std::fs::write(fixture.root.join("README.md"), "# demo\n").expect("README");

    // Refusals: no confirm, and a path that leaves the workspace.
    let missing_confirm = fixture.post(
        "/v1/scrapbooks",
        &json!({"name": "demo", "root": fixture.workspace_id}),
    );
    assert_eq!(missing_confirm.status, 409);
    assert_eq!(error_code(&missing_confirm), "confirmation_required");
    let escaping = fixture.post(
        "/v1/scrapbooks",
        &json!({
            "name": "demo",
            "root": fixture.workspace_id,
            "path": "../outside",
            "confirm": "call",
        }),
    );
    assert_eq!(escaping.status, 400);
    assert_eq!(error_code(&escaping), "path_escapes_root");

    let created = fixture.post(
        "/v1/scrapbooks",
        &json!({"name": "demo", "root": fixture.workspace_id, "confirm": "call"}),
    );
    assert_eq!(created.status, 201, "{}", created.text());
    let created: ScrapbookGetResponse = fixture.expect_json(&created);
    let id = created.scrapbook.id.clone();
    assert_eq!(created.scrapbook.files, 3);
    assert!(created.scrapbook.report_bytes.is_some());
    assert!(
        created
            .entries
            .iter()
            .any(|entry| entry.path == "src/lib.rs" && entry.language.as_deref() == Some("rust"))
    );
    assert_eq!(
        first_licence(&created),
        Some("MIT"),
        "the root licence is detected"
    );

    let get = fixture.get(&format!("/v1/scrapbooks/{id}"));
    assert_eq!(get.status, 200);
    let report = fixture.get(&format!("/v1/scrapbooks/{id}/report.md"));
    assert_eq!(report.status, 200);
    let report_text = String::from_utf8_lossy(&report.body);
    assert!(report_text.starts_with("# Scrapbook: demo"));
    assert!(report_text.contains("src/lib.rs"));
    let bundle = fixture.get(&format!("/v1/scrapbooks/{id}/bundle.zip"));
    assert_eq!(bundle.status, 200);
    assert_eq!(&bundle.body[..2], b"PK");
    // The PDF route is the one dated refusal: contract-shaped, never silently missing.
    let pdf = fixture.get(&format!("/v1/scrapbooks/{id}/report.pdf"));
    assert_eq!(pdf.status, 501);
    assert_eq!(error_code(&pdf), "report_pdf_unavailable");

    // Export the catalogue, then import it into a second scrapbook (the additive route).
    let exported = std::fs::read_to_string(
        fixture
            .engine
            .data_dir
            .native()
            .join("b8")
            .join("scrapbooks")
            .join(&id)
            .join("catalogue.json"),
    )
    .expect("catalogue export");
    std::fs::write(fixture.root.join("export.json"), exported).expect("export file");
    let second = fixture.post(
        "/v1/scrapbooks",
        &json!({"name": "second", "root": fixture.workspace_id, "path": "src", "confirm": "call"}),
    );
    assert_eq!(second.status, 201);
    let second: ScrapbookGetResponse = fixture.expect_json(&second);
    assert_eq!(second.scrapbook.files, 1);
    let imported = fixture.post(
        &format!("/v1/scrapbooks/{}/import", second.scrapbook.id),
        &json!({"root": fixture.workspace_id, "path": "export.json", "confirm": "call"}),
    );
    assert_eq!(imported.status, 200, "{}", imported.text());
    let imported: ScrapbookGetResponse = fixture.expect_json(&imported);
    assert_eq!(imported.scrapbook.files, 4, "the merge kept the union");

    let removed = fixture.post(
        &format!("/v1/scrapbooks/{id}/remove"),
        &json!({"entries": ["README.md"], "confirm": "call"}),
    );
    assert_eq!(removed.status, 200);
    let removed: ScrapbookGetResponse = fixture.expect_json(&removed);
    assert_eq!(removed.scrapbook.files, 2);
    assert!(
        !removed
            .entries
            .iter()
            .any(|entry| entry.path == "README.md")
    );

    let list: ScrapbookListResponse = fixture.expect_json(&fixture.get("/v1/scrapbooks"));
    assert_eq!(list.total, 2);
    let deleted: Value = fixture.expect_json(&fixture.delete(&format!("/v1/scrapbooks/{id}")));
    assert_eq!(deleted["id"], id);
    assert_eq!(fixture.get(&format!("/v1/scrapbooks/{id}")).status, 404);
    assert_eq!(
        error_code(&fixture.get("/v1/scrapbooks/nope/report.md")),
        "scrapbook_not_found"
    );
}
