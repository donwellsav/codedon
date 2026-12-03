//! The generated-artifact drift gate (phase B6).
//!
//! `cargo test -p codedon-config --test artifacts -- --ignored export_artifacts` regenerates the four
//! committed artifacts; the normal test run asserts the committed bytes equal the live ones, so a
//! schema/keymap/command change is always an explicit, reviewable act (mirrors the contract golden
//! gate).
//!
//! ```text
//! contract/settings.schema.json   the Settings JSON Schema (schemars, `required` stripped)
//! contract/default-keymap.json    the compiled default bindings + the reserved-chord list
//! contract/commands.json          the CommandId inventory + menu membership + default sequence
//! contract/keymap-vectors.json    the cross-language vectors the Vitest matcher replays
//! ```

use std::fs;
use std::path::PathBuf;

use codedon_config::{
    ARTIFACT_COMMANDS, ARTIFACT_DEFAULT_KEYMAP, ARTIFACT_KEYMAP_VECTORS, ARTIFACT_SETTINGS_SCHEMA,
};

fn repo_root() -> PathBuf {
    codedon_config::repo_root()
}

fn read(relative: &str) -> String {
    let path = repo_root().join(relative);
    fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()))
}

fn assert_artifact_matches(relative: &str) {
    let live = codedon_config::artifact_documents()
        .into_iter()
        .find(|(path, _)| *path == relative)
        .map(|(_, document)| codedon_config::render_artifact(&document).expect("render"))
        .unwrap_or_else(|| panic!("{relative} is not a declared artifact"));
    let committed = read(relative);
    assert_eq!(
        committed.trim_end_matches('\n'),
        live.trim_end_matches('\n'),
        "{relative} drifted; run \
         `cargo test -p codedon-config --test artifacts -- --ignored export_artifacts`"
    );
}

#[test]
fn the_committed_settings_schema_matches_the_generated_one() {
    assert_artifact_matches(ARTIFACT_SETTINGS_SCHEMA);
}

#[test]
fn the_committed_default_keymap_matches_the_compiled_table() {
    assert_artifact_matches(ARTIFACT_DEFAULT_KEYMAP);
}

#[test]
fn the_committed_command_inventory_matches_the_enum() {
    assert_artifact_matches(ARTIFACT_COMMANDS);
}

#[test]
fn the_committed_keymap_vectors_match_the_resolver() {
    assert_artifact_matches(ARTIFACT_KEYMAP_VECTORS);
}

#[test]
fn the_schema_describes_every_catalog_id_and_no_required_list() {
    let schema: serde_json::Value =
        serde_json::from_str(&read(ARTIFACT_SETTINGS_SCHEMA)).expect("json");
    let text = schema.to_string();
    for id in codedon_config::catalog::schema_ids() {
        let last = id.rsplit('.').next().expect("segment");
        assert!(text.contains(&format!("\"{last}\"")), "schema misses {id}");
    }
    assert!(
        schema.get("required").is_none(),
        "a settings overlay must not require fields"
    );
}

#[test]
fn the_default_keymap_and_the_command_inventory_agree() {
    let keymap: serde_json::Value =
        serde_json::from_str(&read(ARTIFACT_DEFAULT_KEYMAP)).expect("keymap");
    let commands: serde_json::Value =
        serde_json::from_str(&read(ARTIFACT_COMMANDS)).expect("commands");
    let inventory: std::collections::BTreeMap<String, (bool, Option<String>)> =
        commands["commands"]
            .as_array()
            .expect("commands")
            .iter()
            .map(|row| {
                (
                    row["id"].as_str().expect("id").to_string(),
                    (
                        row["menu"].as_bool().expect("menu"),
                        row["default_sequence"].as_str().map(str::to_string),
                    ),
                )
            })
            .collect();
    for row in keymap["bindings"].as_array().expect("bindings") {
        let command = row["command"].as_str().expect("command");
        assert!(
            inventory.contains_key(command),
            "{command} is bound but not in the command inventory"
        );
        assert_eq!(
            inventory[command].0,
            row["menu"].as_bool().expect("menu"),
            "{command} disagrees about menu membership"
        );
        let sequences: Vec<&str> = keymap["bindings"]
            .as_array()
            .expect("bindings")
            .iter()
            .filter(|candidate| candidate["command"].as_str() == Some(command))
            .map(|candidate| candidate["sequence"].as_str().expect("sequence"))
            .collect();
        if let Some(default) = inventory[command].1.as_deref() {
            assert!(
                sequences.contains(&default),
                "{command} default sequence {default} is not bound (bindings: {sequences:?})"
            );
        }
    }
    for (id, (menu, default)) in &inventory {
        let _ = menu;
        if let Some(sequence) = default {
            assert!(
                keymap["reserved"]
                    .as_array()
                    .expect("reserved")
                    .iter()
                    .all(|row| row["sequence"].as_str() != Some(sequence)),
                "{id} binds a reserved chord"
            );
        }
    }
}

#[test]
fn the_vectors_cover_every_key_class() {
    let vectors: serde_json::Value =
        serde_json::from_str(&read(ARTIFACT_KEYMAP_VECTORS)).expect("vectors");
    let chords = vectors["chords"].as_array().expect("chords");
    for kind in ["char", "named", "function", "code"] {
        assert!(
            chords.iter().any(|vector| vector["key"]["kind"] == kind),
            "the vectors miss the {kind} key class"
        );
    }
    assert!(chords.iter().any(|vector| vector["strokes"] == 2));
    assert!(
        !vectors["conflicts"]
            .as_array()
            .expect("conflicts")
            .is_empty()
    );
    assert!(!vectors["reserved"].as_array().expect("reserved").is_empty());
}

/// Re-bless the artifacts (intentional contract changes only).
#[test]
#[ignore = "writes the committed artifacts; run with --ignored after an intentional change"]
fn export_artifacts() {
    for (relative, document) in codedon_config::artifact_documents() {
        let text = codedon_config::render_artifact(&document).expect("render");
        let path = repo_root().join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create dir");
        }
        fs::write(&path, &text)
            .unwrap_or_else(|error| panic!("cannot write {}: {error}", path.display()));
        println!("wrote {relative} ({} bytes)", text.len());
    }
}
