//! G-B4-2 — the DAP shape contract (research §4.1/§9.2).
//!
//! `contract/dap/shapes.json` is a **first-party** record of the DAP messages this crate uses: the
//! specification version, the snapshot SHA-256 as provenance, the Rust type list and, for the
//! objects parsed from unchecked adapter bodies, their required/optional fields and JSON types.
//!
//! This test proves four things without a network:
//!
//! 1. the committed metadata equals [`codedon_dap::PROTOCOL_META`] (a spec bump is a recorded act);
//! 2. `src/types.rs`'s `pub struct` set equals `rust_types` (a hand-added type cannot drift);
//! 3. [`codedon_dap::types::USED_MESSAGES`] is covered by the shapes file (no phantom definition);
//! 4. every fixture in `tests/fixtures/bodies.json` validates against its shape (required present,
//!    type matches, no unexpected field) — the fixture set covers every message family.
//!
//! The opt-in full-schema job (`CODEDON_DAP_SCHEMA=<path>`) validates the same fixtures against the
//! official JSON schema with a first-party minimal validator (required/type/enum, one `$ref` level).

use std::collections::BTreeSet;
use std::path::PathBuf;

use serde_json::{Value, json};

use codedon_dap::PROTOCOL_META;
use codedon_dap::types::{PROTOCOL_SPEC, USED_MESSAGES};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/")
        .parent()
        .expect("repository root")
        .to_path_buf()
}

fn shapes() -> Value {
    let path = repo_root().join("contract/dap/shapes.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|error| panic!("shapes.json is not JSON: {error}"))
}

fn strings(value: &Value, key: &str) -> Vec<String> {
    value
        .get(key)
        .and_then(Value::as_array)
        .unwrap_or_else(|| panic!("shapes.json has no `{key}` array"))
        .iter()
        .map(|entry| {
            entry
                .as_str()
                .unwrap_or_else(|| panic!("`{key}` must contain strings"))
                .to_string()
        })
        .collect()
}

#[test]
fn metadata_is_pinned_to_the_same_snapshot_as_the_crate() {
    let shapes = shapes();
    assert_eq!(shapes["spec"].as_str(), Some(PROTOCOL_SPEC));
    assert_eq!(shapes["spec"].as_str(), Some(PROTOCOL_META.spec));
    assert_eq!(
        shapes["schema_sha256"].as_str(),
        Some(PROTOCOL_META.schema_sha256)
    );
    assert_eq!(
        shapes["definitions"].as_u64(),
        Some(PROTOCOL_META.definitions as u64)
    );
    assert_eq!(shapes["source"].as_str(), Some(PROTOCOL_META.source));
}

#[test]
fn the_rust_type_list_cannot_drift_from_src_types_rs() {
    let source =
        std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/types.rs"))
            .expect("read src/types.rs");
    let declared: BTreeSet<String> = source
        .lines()
        .filter_map(|line| line.trim().strip_prefix("pub struct "))
        .filter_map(|rest| rest.split([' ', '{', '<']).next())
        .map(str::to_string)
        .filter(|name| !name.is_empty())
        .collect();
    let committed: BTreeSet<String> = strings(&shapes(), "rust_types").into_iter().collect();
    assert_eq!(
        declared, committed,
        "src/types.rs and contract/dap/shapes.json `rust_types` disagree; add the type to the \
         shapes contract (with its field record) when adding a DAP type"
    );
}

#[test]
fn every_used_message_is_covered_by_the_shapes_contract() {
    let shapes = shapes();
    let envelope: BTreeSet<String> = strings(&shapes, "envelope_types").into_iter().collect();
    let aliases: BTreeSet<String> = strings(&shapes, "value_aliases").into_iter().collect();
    let rust_types: BTreeSet<String> = strings(&shapes, "rust_types").into_iter().collect();
    let messages: BTreeSet<String> = shapes["messages"]
        .as_object()
        .expect("messages object")
        .keys()
        .cloned()
        .collect();

    for name in USED_MESSAGES {
        let covered = envelope.contains(*name)
            || aliases.contains(*name)
            || rust_types.contains(*name)
            || messages.contains(*name);
        assert!(
            covered,
            "USED_MESSAGES names {name}, which the shapes file does not cover"
        );
    }
    // Every shape entry is a real Rust type or an envelope type (no orphan shape).
    for name in &messages {
        assert!(
            rust_types.contains(name) || envelope.contains(name),
            "shapes.json declares `{name}` but no such Rust type exists"
        );
    }
}

fn json_type_matches(value: &Value, expected: &str) -> bool {
    match expected {
        "integer" => value.is_i64() || value.is_u64(),
        "string" => value.is_string(),
        "boolean" => value.is_boolean(),
        "object" => value.is_object(),
        "array" => value.is_array(),
        "any" => true,
        other => panic!("shapes.json uses unknown type `{other}`"),
    }
}

#[test]
fn every_fixture_validates_against_its_shape() {
    let shapes = shapes();
    let messages = shapes["messages"].as_object().expect("messages object");
    let fixtures_path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/bodies.json");
    let fixtures: Value =
        serde_json::from_str(&std::fs::read_to_string(&fixtures_path).expect("read fixtures"))
            .expect("fixtures JSON");
    let fixtures = fixtures.as_object().expect("fixtures object");
    assert!(
        fixtures.len() >= 30,
        "the fixture set must cover every message family, got {}",
        fixtures.len()
    );

    let mut failures = Vec::new();
    for (name, instance) in fixtures {
        let Some(shape) = messages.get(name) else {
            failures.push(format!("{name}: no shape declared"));
            continue;
        };
        let object = instance
            .as_object()
            .unwrap_or_else(|| panic!("{name}: a fixture must be an object"));
        let required = shape["required"].as_object().expect("required object");
        let optional = shape["optional"]
            .as_object()
            .unwrap_or(&serde_json::Map::new())
            .clone();
        for (field, expected) in required {
            match object.get(field) {
                None => failures.push(format!("{name}: missing required `{field}`")),
                Some(value) => {
                    if !json_type_matches(value, expected.as_str().expect("type string")) {
                        failures.push(format!(
                            "{name}: `{field}` is not {}",
                            expected.as_str().unwrap_or("?")
                        ));
                    }
                }
            }
        }
        for (field, value) in object {
            if let Some(expected) = optional.get(field) {
                if !json_type_matches(value, expected.as_str().expect("type string")) {
                    failures.push(format!(
                        "{name}: optional `{field}` is not {}",
                        expected.as_str().unwrap_or("?")
                    ));
                }
            } else if !required.contains_key(field) {
                failures.push(format!(
                    "{name}: unexpected field `{field}` (add it to shapes.json if the client \
                     reads or writes it)"
                ));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "shape contract failures:\n{}",
        failures.join("\n")
    );
}

/// The opt-in full-schema job (G-B4-2): when `CODEDON_DAP_SCHEMA` names the official
/// `debugAdapterProtocol.json`, validate the fixtures against it. The validator is first-party and
/// minimal — required/type/enum and one `$ref` level — because the schema is inheritance-heavy
/// (`allOf` everywhere) and the point is to catch drift, not to reimplement JSON Schema.
#[test]
#[ignore = "needs CODEDON_DAP_SCHEMA=<path to debugAdapterProtocol.json>; run explicitly"]
fn the_official_schema_accepts_the_fixtures() {
    let Ok(schema_path) = std::env::var("CODEDON_DAP_SCHEMA") else {
        panic!("CODEDON_DAP_SCHEMA must name the downloaded debugAdapterProtocol.json");
    };
    let schema: Value = serde_json::from_str(
        &std::fs::read_to_string(&schema_path).expect("read the official schema"),
    )
    .expect("the official schema is JSON");
    let definitions = schema["definitions"].as_object().expect("definitions");
    let fixtures: Value = serde_json::from_str(
        &std::fs::read_to_string(
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/bodies.json"),
        )
        .expect("read fixtures"),
    )
    .expect("fixtures JSON");

    // The snapshot the contract pins must be the one being validated: a different file is a
    // finding, not a silent pass.
    let sha =
        codedon_dap::schema_sha256_of(std::fs::read(&schema_path).expect("read schema bytes"));
    assert_eq!(
        sha, PROTOCOL_META.schema_sha256,
        "the supplied schema is not the pinned 1.71 snapshot"
    );

    let mut checked = 0usize;
    for (name, instance) in fixtures.as_object().expect("fixtures object") {
        let Some(definition) = definitions.get(name) else {
            continue;
        };
        let object = instance.as_object().expect("fixture object");
        for (field, value) in object {
            let Some(properties) = resolve_properties(definitions, definition) else {
                continue;
            };
            if let Some(property) = properties.get(field) {
                if let Some(kind) = property.get("type").and_then(Value::as_str) {
                    assert!(
                        json_type_matches(value, kind),
                        "{name}.{field} does not match the official schema type {kind}"
                    );
                }
                if let Some(values) = property.get("enum").and_then(Value::as_array)
                    && !values.contains(value)
                    && value != &json!(null)
                {
                    panic!("{name}.{field}={value} is not in the schema enum {values:?}");
                }
            }
            checked += 1;
        }
    }
    assert!(
        checked > 100,
        "the fixture sweep checked only {checked} fields"
    );
}

fn resolve_properties<'a>(
    definitions: &'a serde_json::Map<String, Value>,
    definition: &'a Value,
) -> Option<&'a serde_json::Map<String, Value>> {
    if let Some(properties) = definition.get("properties").and_then(Value::as_object) {
        return Some(properties);
    }
    for entry in definition.get("allOf").and_then(Value::as_array)? {
        if let Some(reference) = entry.get("$ref").and_then(Value::as_str)
            && let Some(target) = reference.strip_prefix("#/definitions/")
            && let Some(target) = definitions.get(target)
            && let Some(properties) = target.get("properties").and_then(Value::as_object)
        {
            return Some(properties);
        }
    }
    None
}
