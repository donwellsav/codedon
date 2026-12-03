//! Phase B1 engine gate: the `/v1/library` routes through the real `codedond` binary.
//!
//! The fixture root is a small generated library tree (`support/library_fixture.rs`); the routes,
//! the envelope, the licence gates, the report artifacts and the no-write property are exercised
//! over a real loopback socket. `CODEDON_LIBRARY_ROOT` is the only configuration input (never a
//! guessed default), which the last test also proves.

#![cfg(feature = "library")]

mod support;

use std::time::Duration;

use codedon_api::{
    ErrorCode, LibraryBundlesResponse, LibraryClaimsResponse, LibraryContextResponse,
    LibraryCopyResponse, LibraryEvidenceResponse, LibraryFileResponse, LibraryFormatsResponse,
    LibraryLicenceBundleResponse, LibraryRecordResponse, LibraryReportResponse,
    LibrarySearchResponse, LibraryStatusResponse, LibraryVerifyResponse,
};
use codedond::client::{HttpRequest, HttpResponse};
use support::EngineProcess;
use support::TestDataDir;
use support::library_fixture::{LibraryFixture, tree_manifest};

fn engine_with(root: &LibraryFixture) -> EngineProcess {
    EngineProcess::spawn(
        TestDataDir::new(),
        &[("CODEDON_LIBRARY_ROOT", &root.env_value())],
        false,
    )
}

fn get(engine: &EngineProcess, path: &str) -> HttpResponse {
    let token = engine.token();
    let request = support::authenticated(&token, HttpRequest::get(path));
    support::request(engine.port(), &request)
}

fn post(engine: &EngineProcess, path: &str, body: &serde_json::Value) -> HttpResponse {
    let token = engine.token();
    let request = support::authenticated(
        &token,
        HttpRequest::post(path)
            .with_header("Content-Type", "application/json")
            .with_body(serde_json::to_vec(body).expect("json")),
    );
    support::request(engine.port(), &request)
}

fn json<T: serde::de::DeserializeOwned>(response: &HttpResponse) -> T {
    serde_json::from_slice(&response.body).unwrap_or_else(|error| {
        panic!(
            "response is not the expected type ({error}): {}",
            String::from_utf8_lossy(&response.body)
        )
    })
}

fn error_code(response: &HttpResponse) -> String {
    let body: serde_json::Value =
        serde_json::from_slice(&response.body).expect("error body is JSON");
    body["code"].as_str().unwrap_or_default().to_string()
}

#[test]
fn status_counts_and_licence_split_come_from_the_root() {
    let fixture = LibraryFixture::build();
    let engine = engine_with(&fixture);
    let response = get(&engine, "/v1/library/status");
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let status: LibraryStatusResponse = json(&response);
    assert!(status.configured);
    assert_eq!(
        status.root.as_deref(),
        Some(fixture.path().to_str().unwrap())
    );
    assert_eq!(status.catalog_digest.as_deref().map(str::len), Some(64));
    let entries = status.entries.expect("counts");
    assert_eq!(entries.total, 2);
    assert_eq!(entries.crates, 1);
    assert_eq!(entries.parts, 1);
    let licence = status.licence.expect("licence split");
    assert_eq!(licence.backed, 1);
    assert_eq!(licence.noassertion, 1);
    assert!(status.report.expect("report status").pdf_available);
}

#[test]
fn search_record_file_context_and_evidence_match_the_model() {
    let fixture = LibraryFixture::build();
    let engine = engine_with(&fixture);
    let response = get(&engine, "/v1/library/entries?q=alpha&kind=crate&limit=24");
    assert_eq!(response.status, 200);
    let page: LibrarySearchResponse = json(&response);
    assert_eq!(page.total, 1);
    assert_eq!(page.entries[0].id, "alpha-crate");
    assert_eq!(page.entries[0].build, "pass");
    assert!(page.entries[0].matched.contains(&"alpha".to_string()));

    let response = get(&engine, "/v1/library/entries/alpha-crate");
    assert_eq!(response.status, 200);
    let record: LibraryRecordResponse = json(&response);
    assert_eq!(record.entry.title, "Alpha parser");
    assert_eq!(record.build.status, "pass");
    assert_eq!(record.license, "MIT OR Apache-2.0");
    assert!(record.license_evidence.is_some());
    assert_eq!(record.payload.files, 1);
    assert!(record.scrap_md.is_some());

    let response = get(
        &engine,
        "/v1/library/entries/alpha-crate/file?path=payload/lib.rs",
    );
    assert_eq!(response.status, 200);
    let file: LibraryFileResponse = json(&response);
    assert!(file.content.contains("pub fn parse"));
    assert_eq!(file.line_count, 1);

    let response = get(&engine, "/v1/library/entries/alpha-crate/context");
    assert_eq!(response.status, 200);
    let context: LibraryContextResponse = json(&response);
    assert!(context.markdown.contains("Scrap context pack"));
    assert_eq!(context.bytes as usize, context.markdown.len());

    let response = get(
        &engine,
        "/v1/library/evidence?ids=alpha-crate,beta-part,nope",
    );
    assert_eq!(response.status, 200);
    let evidence: LibraryEvidenceResponse = json(&response);
    assert_eq!(evidence.picks.len(), 2);
    assert_eq!(evidence.unknown, vec!["nope"]);

    // The plan route projects a need onto candidates and the nearest starter bundle.
    let response = get(&engine, "/v1/library/plan?need=alpha&limit=5");
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let plan: codedon_api::LibraryPlanResponse = json(&response);
    assert_eq!(plan.need, "alpha");
    assert!(!plan.candidates.is_empty());
    assert!(plan.note.contains("no model"));
    let response = get(&engine, "/v1/library/plan?need=");
    assert_eq!(response.status, 400);
    assert_eq!(error_code(&response), "invalid_query");

    // The record errors use the closed vocabulary.
    let response = get(&engine, "/v1/library/entries/nope");
    assert_eq!(response.status, 404);
    assert_eq!(error_code(&response), "unknown_scrap");
    let response = get(&engine, "/v1/library/entries/Not%20An%20Id");
    assert_eq!(
        response.status,
        422,
        "body: {}",
        String::from_utf8_lossy(&response.body)
    );
    assert_eq!(error_code(&response), "invalid_scrap_id");
    let response = get(
        &engine,
        "/v1/library/entries/alpha-crate/file?path=../../manifest.json",
    );
    assert_eq!(
        response.status,
        400,
        "body: {}",
        String::from_utf8_lossy(&response.body)
    );
    assert_eq!(error_code(&response), "invalid_path");
}

#[test]
fn bundles_formats_claims_and_attribution_are_served() {
    let fixture = LibraryFixture::build();
    let engine = engine_with(&fixture);
    let bundles: LibraryBundlesResponse = json(&get(&engine, "/v1/library/bundles"));
    assert_eq!(bundles.total, 1);
    assert_eq!(bundles.bundles[0].known_pick_count, 1);
    assert!(!bundles.bundles[0].picks[1].resolved);

    let formats: LibraryFormatsResponse = json(&get(&engine, "/v1/library/formats?q=demo"));
    assert_eq!(formats.total, 1);

    let claims: LibraryClaimsResponse = json(&get(&engine, "/v1/library/claims"));
    assert_eq!(claims.claims.len(), 2);
    assert!(claims.rechecked.contains(&"counts".to_string()));

    let attribution: codedon_api::LibraryAttributionResponse =
        json(&get(&engine, "/v1/library/attribution"));
    assert_eq!(attribution.repositories.len(), 1);
    assert_eq!(attribution.noassertion.len(), 1);
    assert!(attribution.licence_files.contains(&"MIT.txt".to_string()));
}

#[test]
fn the_report_metadata_and_three_artifacts_render() {
    let fixture = LibraryFixture::build();
    let engine = engine_with(&fixture);
    let before = tree_manifest(fixture.path());
    let response = get(&engine, "/v1/library/report");
    assert_eq!(response.status, 200);
    let report: LibraryReportResponse = json(&response);
    assert_eq!(report.digest.len(), 64);
    assert!(report.pdf_available);
    assert!(report.sections.contains(&"Catalog".to_string()));

    let pdf = get(&engine, "/v1/library/report.pdf");
    assert_eq!(pdf.status, 200);
    assert_eq!(&pdf.body[..4], b"%PDF");
    assert!(
        pdf.headers
            .iter()
            .any(|(name, value)| name == "etag" && value.contains(&report.digest)),
        "the report digest is the ETag"
    );
    let html = get(&engine, "/v1/library/report.html");
    assert_eq!(html.status, 200);
    let html = String::from_utf8(html.body).expect("html utf-8");
    assert!(html.contains("codedon library report"));
    assert!(html.contains("alpha-crate"));
    let markdown = get(&engine, "/v1/library/report.md");
    assert_eq!(markdown.status, 200);
    let markdown = String::from_utf8(markdown.body).expect("markdown utf-8");
    assert!(markdown.contains("## Catalog"));
    // A second render is byte-identical (the server caches the artifact; the digest is stable).
    assert_eq!(get(&engine, "/v1/library/report.pdf").body, pdf.body);

    let after = tree_manifest(fixture.path());
    assert_eq!(before, after, "the report must not write the library root");
}

#[test]
fn verify_rehashes_and_reports_clean() {
    let fixture = LibraryFixture::build();
    let engine = engine_with(&fixture);
    let response = post(&engine, "/v1/library/verify", &serde_json::json!({}));
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let verify: LibraryVerifyResponse = json(&response);
    assert!(verify.ok, "problems: {:?}", verify.problems);
    assert_eq!(verify.files, 2);
    assert_eq!(verify.entries, 2);
    let status: LibraryStatusResponse = json(&get(&engine, "/v1/library/status"));
    assert_eq!(status.last_verified.expect("cached verify").files, 2);
}

#[test]
fn copy_and_licence_bundle_write_only_inside_a_trusted_workspace() {
    let fixture = LibraryFixture::build();
    let engine = engine_with(&fixture);
    let workspace = tempfile::TempDir::new().expect("workspace");
    let create = post(
        &engine,
        "/v1/workspaces",
        &serde_json::json!({
            "path": workspace.path().to_string_lossy(),
            "name": "library-target",
            "trust": true
        }),
    );
    assert_eq!(
        create.status,
        201,
        "{}",
        String::from_utf8_lossy(&create.body)
    );
    let created: codedon_api::WorkspaceResponse = json(&create);
    let workspace_id = created.workspace.id;

    let response = post(
        &engine,
        "/v1/library/entries/alpha-crate/copy",
        &serde_json::json!({"workspace": workspace_id, "path": "vendor/alpha-crate"}),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let copied: LibraryCopyResponse = json(&response);
    assert_eq!(copied.file_count, 1);
    assert!(copied.licence.permitted);
    let copied_file = workspace.path().join("vendor/alpha-crate/lib.rs");
    assert!(copied_file.is_file(), "{}", copied_file.display());
    assert_eq!(
        std::fs::read(&copied_file).expect("copied file"),
        b"pub fn parse(input: &[u8]) -> usize { input.len() }\n"
    );
    // NOASSERTION is refused with its note, and nothing is written.
    let response = post(
        &engine,
        "/v1/library/entries/beta-part/copy",
        &serde_json::json!({"workspace": workspace_id, "path": "vendor/beta-part"}),
    );
    assert_eq!(response.status, 403);
    assert_eq!(error_code(&response), "licence_not_permitted");
    assert!(!workspace.path().join("vendor/beta-part").exists());
    // A target outside the workspace is refused before any write.
    let response = post(
        &engine,
        "/v1/library/entries/alpha-crate/copy",
        &serde_json::json!({"workspace": workspace_id, "path": "../escape"}),
    );
    assert_eq!(
        response.status,
        400,
        "body: {}",
        String::from_utf8_lossy(&response.body)
    );
    assert_eq!(error_code(&response), "invalid_path");

    let response = post(
        &engine,
        "/v1/library/licence-bundle",
        &serde_json::json!({
            "workspace": workspace_id,
            "path": "LICENCES.zip",
            "ids": ["alpha-crate"]
        }),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let bundle: LibraryLicenceBundleResponse = json(&response);
    assert_eq!(bundle.ids, vec!["alpha-crate"]);
    assert!(workspace.path().join("LICENCES.zip").is_file());
    let response = post(
        &engine,
        "/v1/library/licence-bundle",
        &serde_json::json!({
            "workspace": workspace_id,
            "path": "BAD.zip",
            "ids": ["beta-part"]
        }),
    );
    assert_eq!(response.status, 403);
    assert_eq!(error_code(&response), "licence_not_permitted");
}

#[test]
fn extras_indexes_and_record_snippets_are_served() {
    use codedon_api::{LibraryExtraResponse, LibraryExtrasResponse};
    let fixture = LibraryFixture::build();
    let engine = engine_with(&fixture);

    let response = get(&engine, "/v1/library/extras");
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let extras: LibraryExtrasResponse = json(&response);
    let ids: Vec<&str> = extras
        .extras
        .iter()
        .map(|extra| extra.id.as_str())
        .collect();
    assert_eq!(
        ids,
        vec![
            "wiki",
            "workflows",
            "corpora",
            "tools",
            "dependencies",
            "app-docs",
            "languages"
        ]
    );
    assert!(extras.extras.iter().all(|extra| extra.available));
    assert!(
        extras
            .extras
            .iter()
            .find(|extra| extra.id == "wiki")
            .and_then(|extra| extra.note.as_deref())
            .is_some_and(|note| note.contains("no licence file"))
    );

    let response = get(&engine, "/v1/library/extras/wiki?q=%3Cscript%3E");
    assert_eq!(response.status, 200);
    let page: LibraryExtraResponse = json(&response);
    assert_eq!(page.total, 0);
    assert!(page.rows.is_empty());
    let response = get(&engine, "/v1/library/extras/wiki");
    let page: LibraryExtraResponse = json(&response);
    assert_eq!(page.total, 1);
    assert_eq!(
        page.rows[0].values.get("app").map(String::as_str),
        Some("demo")
    );

    let response = get(&engine, "/v1/library/extras/not-an-extra");
    assert_eq!(response.status, 400);
    assert_eq!(error_code(&response), "invalid_path");

    // The record carries the generated usage sites and the README example.
    let record: LibraryRecordResponse = json(&get(&engine, "/v1/library/entries/alpha-crate"));
    assert_eq!(record.snippet_total, 2);
    assert!(!record.snippets_truncated);
    assert_eq!(record.snippets[0].kind, "call-site");
    assert_eq!(record.snippets[0].app, "demo-app");
    assert_eq!(record.snippets[0].line, 7);
    assert!(
        record
            .snippets
            .iter()
            .any(|snippet| snippet.kind == "example" && snippet.origin == "README")
    );
}

#[test]
fn an_unconfigured_library_is_honest_not_empty() {
    let engine = EngineProcess::spawn(TestDataDir::new(), &[("CODEDON_LIBRARY_ROOT", "")], false);
    let status: LibraryStatusResponse = json(&get(&engine, "/v1/library/status"));
    assert!(!status.configured);
    assert!(status.entries.is_none());
    assert!(status.detail.is_some());
    let response = get(&engine, "/v1/library/entries");
    assert_eq!(response.status, 503);
    assert_eq!(error_code(&response), "library_not_configured");
    let response = get(&engine, "/v1/library/bundles");
    assert_eq!(response.status, 503);
    assert_eq!(error_code(&response), "library_not_configured");
}

#[test]
fn an_unreadable_root_is_reported_with_a_code() {
    let missing = tempfile::TempDir::new().expect("temp");
    let path = missing.path().join("not-a-library");
    let engine = EngineProcess::spawn(
        TestDataDir::new(),
        &[("CODEDON_LIBRARY_ROOT", &path.to_string_lossy())],
        false,
    );
    let status: LibraryStatusResponse = json(&get(&engine, "/v1/library/status"));
    assert!(status.configured);
    assert!(status.entries.is_none());
    assert!(status.detail.unwrap().contains("cannot be read"));
    let response = get(&engine, "/v1/library/entries");
    assert_eq!(error_code(&response), "library_unreadable");
    assert_eq!(response.status, 500);
}

/// Silence unused imports for the enum set used by the type assertions above.
#[allow(dead_code)]
fn error_vocabulary_is_used(code: ErrorCode) -> ErrorCode {
    code
}

/// The unused duration import keeps the test helpers' deadlines visible in one place.
#[allow(dead_code)]
const _REQUEST_DEADLINE: Duration = Duration::from_secs(2);
