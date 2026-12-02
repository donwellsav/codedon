//! The contract gate integration test (scaffold step 2 gate).
//!
//! §14 step 2 requires "a schema-diff test that fails on an unannounced breaking change".
//! This file is that test, and it is also the *demonstration* of it:
//!
//! | test | what it proves |
//! | --- | --- |
//! | [`goldens_are_current`] | every golden file equals the live canonical JSON of its type, and there are no orphan files |
//! | [`manifest_and_version_are_consistent`] | `schema.json`, `VERSION` and [`codedon_api::SCHEMA_REVISION`] agree; the changelog documents the current revision |
//! | [`the_gate_accepts_the_committed_contract`] | the committed files pass the real gate (no false positive) |
//! | [`every_golden_round_trips_through_serde`] | the goldens deserialize back to the fixture values (serde round-trip goldens) |
//! | [`unknown_error_codes_fail_closed`] | an error code the vocabulary does not know is a hard error |
//! | [`unknown_event_types_fail_closed`] | an event type the vocabulary does not know is a hard error |
//! | [`breaking_change_fails_without_a_version_bump`] | mutating a type's golden and keeping `VERSION` unchanged is refused |
//! | [`breaking_change_passes_once_announced`] | the same mutation passes once `schema_revision` is bumped, the digest recomputed and the changelog extended |
//!
//! Re-blessing after an intentional contract change:
//!
//! ```text
//! cargo test -p codedon-api --test contract -- --ignored bless_contract --nocapture
//! ```
//!
//! then copy the printed digest into `contract/v1/VERSION`, bump `schema_revision` there and in
//! [`codedon_api::SCHEMA_REVISION`], and add the CHANGELOG section. See `contract/v1/README.md`.

#[path = "support/fixtures.rs"]
mod fixtures;

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use codedon_api::contract::{
    CHANGELOG_FILE, CONTRACT_VERSION, ContractManifest, ContractVersion, GOLDEN_DIR, GateOutcome,
    MANIFEST_FILE, SCHEMA_REVISION, VERSION_FILE, changelog_documents, compare, digest_of,
    digest_of_case, gate, valid_digest,
};
use codedon_api::{ApiErrorBody, ErrorCode};
use codedon_model::EventEnvelope;

fn repo_root() -> PathBuf {
    // CARGO_MANIFEST_DIR = <repo>/crates/api
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest_dir
        .parent()
        .expect("crates/")
        .parent()
        .expect("repository root")
        .to_path_buf()
}

fn read_contract_file(relative: &str) -> String {
    let path = repo_root().join(relative);
    fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()))
}

fn live_cases() -> Vec<codedon_api::GoldenCase> {
    fixtures::fixtures().cases()
}

fn committed_manifest() -> ContractManifest {
    serde_json::from_str(&read_contract_file(MANIFEST_FILE))
        .unwrap_or_else(|error| panic!("{MANIFEST_FILE} is not a valid contract manifest: {error}"))
}

fn committed_version() -> ContractVersion {
    ContractVersion::parse(&read_contract_file(VERSION_FILE))
        .unwrap_or_else(|error| panic!("{VERSION_FILE} is not a valid version stamp: {error}"))
}

// ------------------------------------------------------------------------------------------
// 1. Goldens
// ------------------------------------------------------------------------------------------

#[test]
fn goldens_are_current() {
    let fixtures = fixtures::fixtures();
    assert_eq!(
        fixtures.cases.len(),
        fixtures::EXPECTED_CASE_COUNT,
        "the fixture registry shrank or grew without updating EXPECTED_CASE_COUNT; \
         a removed case is a contract change"
    );
    assert_eq!(fixtures.cases.len(), fixtures.checks.len());

    let directory = repo_root().join(GOLDEN_DIR);
    let committed: BTreeSet<String> = fs::read_dir(&directory)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", directory.display()))
        .map(|entry| {
            entry
                .expect("readable directory entry")
                .file_name()
                .to_string_lossy()
                .to_string()
        })
        .filter(|name| name.ends_with(".json"))
        .collect();

    let expected: BTreeSet<String> = fixtures
        .cases
        .iter()
        .map(|case| format!("{}.json", case.name))
        .collect();
    let orphan: Vec<&String> = committed.difference(&expected).collect();
    let missing: Vec<&String> = expected.difference(&committed).collect();
    assert!(
        orphan.is_empty() && missing.is_empty(),
        "golden set drift: orphan files {orphan:?}, missing files {missing:?}; \
         run `cargo test -p codedon-api --test contract -- --ignored bless_contract --nocapture`"
    );

    for case in &fixtures.cases {
        let path = repo_root().join(case.file_path());
        let committed_bytes = fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
        let committed_canonical = committed_bytes.trim_end_matches('\n');
        assert!(
            committed_canonical == case.canonical,
            "golden drift in {}:\n  committed: {committed_canonical}\n  live:      {}\n\
             If this change is intended, re-bless the contract and bump the schema revision \
             (contract/v1/README.md).",
            case.name,
            case.canonical
        );
    }
}

// ------------------------------------------------------------------------------------------
// 2. Manifest + VERSION consistency
// ------------------------------------------------------------------------------------------

#[test]
fn manifest_and_version_are_consistent() {
    let cases = live_cases();
    let manifest = committed_manifest();
    let version = committed_version();
    let changelog = read_contract_file(CHANGELOG_FILE);

    let live_digest = digest_of(&cases);
    assert_eq!(
        manifest.digest, live_digest,
        "{MANIFEST_FILE} digest is stale; re-bless the contract"
    );
    assert_eq!(
        manifest.types.len(),
        cases.len(),
        "{MANIFEST_FILE} does not list every live case"
    );
    for case in &cases {
        let entry = manifest
            .entry(&case.name)
            .unwrap_or_else(|| panic!("{} is missing from {}", case.name, MANIFEST_FILE));
        assert_eq!(entry.file, case.file_path(), "{} file path", case.name);
        assert_eq!(
            entry.digest,
            digest_of_case(case),
            "{} digest is stale",
            case.name
        );
    }
    for entry in &manifest.types {
        assert!(
            cases.iter().any(|case| case.name == entry.name),
            "{} is in the manifest but not in the live golden set",
            entry.name
        );
    }

    assert_eq!(version.contract, "codedon-api");
    assert_eq!(version.version, CONTRACT_VERSION);
    assert_eq!(
        version.schema_revision, SCHEMA_REVISION,
        "{VERSION_FILE} revision and codedon_api::SCHEMA_REVISION disagree"
    );
    assert_eq!(
        version.schema_digest, live_digest,
        "{VERSION_FILE} digest is stale; copy it from the bless output"
    );
    assert!(
        valid_digest(&version.schema_digest),
        "{VERSION_FILE} digest has the wrong shape"
    );
    assert!(
        changelog_documents(&changelog, SCHEMA_REVISION),
        "{CHANGELOG_FILE} has no `## schema_revision {SCHEMA_REVISION}` section"
    );
}

#[test]
fn the_gate_accepts_the_committed_contract() {
    let cases = live_cases();
    let manifest = committed_manifest();
    let version = committed_version();
    let changelog = read_contract_file(CHANGELOG_FILE);
    let outcome = gate(
        &manifest,
        version.schema_revision,
        &cases,
        &version,
        &changelog,
    )
    .expect("the committed contract must pass its own gate");
    assert_eq!(outcome, GateOutcome::Unchanged);
}

// ------------------------------------------------------------------------------------------
// 3. Serde round-trip goldens
// ------------------------------------------------------------------------------------------

#[test]
fn every_golden_round_trips_through_serde() {
    for (name, check) in fixtures::fixtures().checks {
        let path = repo_root().join(format!("{GOLDEN_DIR}/{name}.json"));
        let committed = fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
        check(committed.trim_end_matches('\n'))
            .unwrap_or_else(|error| panic!("{name} round-trip failed: {error}"));
    }
}

// ------------------------------------------------------------------------------------------
// 4. Fail-closed behaviour
// ------------------------------------------------------------------------------------------

#[test]
fn unknown_error_codes_fail_closed() {
    assert!(ErrorCode::parse("future_code").is_err());
    assert!(
        serde_json::from_str::<ErrorCode>("\"future_code\"").is_err(),
        "an unknown error code must not deserialize"
    );
    let envelope = r#"{"ok":false,"code":"future_code","message":"from a newer engine"}"#;
    assert!(
        serde_json::from_str::<ApiErrorBody>(envelope).is_err(),
        "an error envelope with an unknown code must not deserialize"
    );
}

#[test]
fn unknown_event_types_fail_closed() {
    let golden = read_contract_file(&format!("{GOLDEN_DIR}/EventEnvelope.json"));
    assert!(serde_json::from_str::<EventEnvelope>(&golden).is_ok());
    let unknown = golden.replace("file.changed", "file.exploded");
    assert!(
        serde_json::from_str::<EventEnvelope>(&unknown).is_err(),
        "an unknown event type must not deserialize"
    );
}

// ------------------------------------------------------------------------------------------
// 5. The schema-diff gate bites: a breaking change fails unless VERSION is bumped
// ------------------------------------------------------------------------------------------

/// Simulate a real breaking change: rename a field inside one type's canonical JSON.
fn mutate_breaking_change() -> Vec<codedon_api::GoldenCase> {
    let mut cases = live_cases();
    let case = cases
        .iter_mut()
        .find(|case| case.name == "ApiErrorBody")
        .expect("ApiErrorBody fixture");
    assert!(
        case.canonical.contains("\"message\":"),
        "fixture shape changed; update the mutation"
    );
    case.canonical = case.canonical.replace("\"message\":", "\"msg\":");
    cases
}

#[test]
fn breaking_change_fails_without_a_version_bump() {
    let manifest = committed_manifest();
    let version = committed_version();
    let changelog = read_contract_file(CHANGELOG_FILE);
    let mutated = mutate_breaking_change();

    // The mutation is visible as a change to exactly the affected type.
    let changes = compare(&manifest, &mutated);
    assert!(
        changes.iter().any(|change| change.name() == "ApiErrorBody"),
        "the mutation must be detected: {changes:?}"
    );

    // Keeping VERSION unchanged (revision and digest of the old contract) is refused, with the
    // changed type named in the violation.
    let violation = gate(
        &manifest,
        version.schema_revision,
        &mutated,
        &version,
        &changelog,
    )
    .expect_err("an unannounced breaking change must be refused");
    let rendered = violation.to_string();
    assert!(
        rendered.contains("unannounced") && rendered.contains("ApiErrorBody"),
        "violation must name the change: {rendered}"
    );

    // Updating only the digest (the tempting shortcut) is still refused: the revision must move.
    let mut digest_only = version.clone();
    digest_only.schema_digest = digest_of(&mutated);
    let violation = gate(
        &manifest,
        version.schema_revision,
        &mutated,
        &digest_only,
        &changelog,
    )
    .expect_err("a digest update without a revision bump must be refused");
    assert!(violation.to_string().contains("unannounced"), "{violation}");
}

#[test]
fn breaking_change_passes_once_announced() {
    let manifest = committed_manifest();
    let version = committed_version();
    let changelog = read_contract_file(CHANGELOG_FILE);
    let mutated = mutate_breaking_change();
    let next_revision = version.schema_revision + 1;

    let announced = ContractVersion {
        contract: version.contract.clone(),
        version: version.version.clone(),
        schema_revision: next_revision,
        schema_digest: digest_of(&mutated),
    };
    let extended_changelog = format!(
        "{changelog}\n## schema_revision {next_revision}\n\n- renamed `ApiErrorBody.message` to `msg` (simulated)\n"
    );

    let outcome = gate(
        &manifest,
        version.schema_revision,
        &mutated,
        &announced,
        &extended_changelog,
    )
    .expect("an announced breaking change must pass the gate");
    assert!(matches!(
        outcome,
        GateOutcome::Announced { schema_revision, changes }
            if schema_revision == next_revision
                && changes.iter().any(|change| change.name() == "ApiErrorBody")
    ));

    // A bump without the changelog section is still refused.
    let violation = gate(
        &manifest,
        version.schema_revision,
        &mutated,
        &announced,
        &changelog,
    )
    .expect_err("a revision with no changelog entry must be refused");
    assert!(
        violation.to_string().contains("CHANGELOG.md"),
        "{violation}"
    );
}

// ------------------------------------------------------------------------------------------
// 6. Bless (explicit, ignored by default)
// ------------------------------------------------------------------------------------------

/// Re-generate `contract/v1/golden/*.json` and `contract/v1/schema.json` from the fixtures.
///
/// Deliberately does **not** touch `VERSION` or `CHANGELOG.md`: the author must do that by hand
/// (`VERSION` digest/revision from the printed output, a new CHANGELOG section), which is what
/// makes a contract change an announced act rather than a side effect of running a test.
#[test]
#[ignore = "regenerates contract/v1 goldens and schema.json; run explicitly"]
fn bless_contract() {
    let fixtures = fixtures::fixtures();
    let root = repo_root();
    let directory = root.join(GOLDEN_DIR);
    fs::create_dir_all(&directory).expect("create golden directory");

    let keep: BTreeSet<String> = fixtures
        .cases
        .iter()
        .map(|case| format!("{}.json", case.name))
        .collect();
    for entry in fs::read_dir(&directory).expect("read golden directory") {
        let path = entry.expect("readable entry").path();
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        if name.ends_with(".json") && !keep.contains(&name) {
            fs::remove_file(&path)
                .unwrap_or_else(|error| panic!("cannot remove {}: {error}", path.display()));
            println!("removed orphan golden {name}");
        }
    }

    for case in &fixtures.cases {
        let path = root.join(case.file_path());
        fs::write(&path, format!("{}\n", case.canonical))
            .unwrap_or_else(|error| panic!("cannot write {}: {error}", path.display()));
    }

    let manifest = ContractManifest::from_cases(&fixtures.cases);
    let manifest_text =
        serde_json::to_string_pretty(&manifest).expect("manifest serialises") + "\n";
    fs::write(root.join(MANIFEST_FILE), manifest_text)
        .unwrap_or_else(|error| panic!("cannot write {MANIFEST_FILE}: {error}"));

    println!("blessed {} golden cases", fixtures.cases.len());
    println!("manifest digest: {}", manifest.digest);
    println!(
        "next: set `schema_digest={}` in {VERSION_FILE} and bump `schema_revision` (and \
         codedon_api::SCHEMA_REVISION), then add a CHANGELOG section",
        manifest.digest
    );
}
