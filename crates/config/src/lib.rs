//! # codedon-config
//!
//! Settings, keymap and the command vocabulary — the phase B6 (PARITY.md) configuration stack.
//!
//! The decision this crate implements (research `docs/research/phase-b6-settings.md` §4.1) is that
//! settings and keymap are **files on disk** and the shell is their only writer: the Settings surface
//! must work when the engine does not, so no settings route exists. This crate is the shell's shared
//! implementation and the engine's future reader:
//!
//! | module | contents |
//! | --- | --- |
//! | [`settings`] | the typed `Settings` model, the exported JSON Schema, the JSONC parse/validate policy, the layered resolution with per-leaf provenance |
//! | [`catalog`] | the authored row catalog (section/label/description/keywords/scope/control/status) the Settings UI and its search paint |
//! | [`keymap`] | `keymap.json` parse, default table, resolution with contexts/precedence, conflict detection, the "which command runs here?" inspector |
//! | [`chord`] | the chord grammar, `Mod` resolution, the W3C physical code, and the cross-language vectors |
//! | [`command`] | [`CommandId`], the single intent vocabulary the palette/menu/keymap share |
//! | [`menu`] | the native menu as a table over [`CommandId`] |
//! | [`write`] | CST edit (comments survive), validate-before-write, digest conflict, atomic replace |
//! | [`migrate`] | the one-time, non-destructive import of the old product's `desktop.json`/`keymap.json` |
//!
//! The generated artifacts pin the boundaries between Rust and TypeScript: `contract/settings.schema.json`,
//! `contract/default-keymap.json`, `contract/commands.json` and `contract/keymap-vectors.json` are
//! produced by this crate and drift-gated by `tests/artifacts.rs` plus the Vitest conformance test.

#![forbid(unsafe_code)]

pub mod catalog;
pub mod chord;
pub mod command;
pub mod error;
pub mod keymap;
pub mod menu;
pub mod migrate;
pub mod settings;
pub mod write;

pub use catalog::{CATALOG, Control, RowStatus, Scope, Section, SettingSpec};
pub use chord::{
    Chord, ChordVector, Key, Mods, NamedKey, Platform, Sequence, parse_chord, parse_sequence,
};
pub use command::CommandId;
pub use error::{ConfigError, Issue};
pub use keymap::{
    BindingSource, Context, KeymapConflict, KeymapInspection, KeymapProblem, KeymapSnapshot,
    KeymapSource, ResolvedBinding, Severity, resolve as resolve_keymap,
};
pub use settings::{
    Appearance, Density, Diagnostics, EditorSettings, FileState, Layer, LayersInput,
    MigrationRecord, Motion, Onboarding, ParsedSettings, Provenance, SessionSettings, Settings,
    SettingsSnapshot, Theme, WorkspaceSettings, load_layers, parse_settings_file, settings_schema,
};

/// The user settings file name inside the data directory.
pub const SETTINGS_FILE: &str = "settings.json";
/// The user keymap file name inside the data directory.
pub const KEYMAP_FILE: &str = "keymap.json";
/// The workspace-scoped settings file, relative to the workspace root.
pub const WORKSPACE_SETTINGS_REL: &str = ".codedon/settings.json";
/// The generated JSON Schema artifact.
pub const ARTIFACT_SETTINGS_SCHEMA: &str = "contract/settings.schema.json";
/// The generated default keymap artifact.
pub const ARTIFACT_DEFAULT_KEYMAP: &str = "contract/default-keymap.json";
/// The generated command inventory artifact.
pub const ARTIFACT_COMMANDS: &str = "contract/commands.json";
/// The generated cross-language keymap vectors.
pub const ARTIFACT_KEYMAP_VECTORS: &str = "contract/keymap-vectors.json";

/// The JSONC parse policy shared by settings and keymap (comments and trailing commas only).
#[must_use]
pub fn jsonc_options() -> jsonc_parser::ParseOptions {
    jsonc_parser::ParseOptions {
        allow_comments: true,
        allow_trailing_commas: true,
        allow_loose_object_property_names: false,
        allow_missing_commas: false,
        allow_single_quoted_strings: false,
        allow_hexadecimal_numbers: false,
        allow_unary_plus_numbers: false,
        allow_bare_decimal_point_numbers: false,
        allow_non_finite_numbers: false,
        allow_extended_string_escapes: false,
    }
}

/// Parse a JSONC document under the explicit policy (the shell's keymap editor uses it).
///
/// # Errors
/// A parse failure is a typed [`ConfigError::Parse`].
pub fn parse_jsonc_value(text: &str) -> Result<serde_json::Value, ConfigError> {
    jsonc_parser::parse_to_serde_value::<serde_json::Value>(text, &jsonc_options()).map_err(
        |error| ConfigError::Parse {
            message: format!("JSONC: {error}"),
            line: None,
            column: None,
        },
    )
}

/// The current time as an RFC 3339 UTC string (the settings record format).
#[must_use]
pub fn now_rfc3339() -> String {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| i64::try_from(duration.as_millis()).unwrap_or(0))
        .unwrap_or(0);
    codedon_model::Timestamp::from_unix_millis(millis)
        .map(|timestamp| timestamp.to_string())
        .unwrap_or_default()
}

/// The repository root (for the artifact tests and the shell's contract paths).
#[must_use]
pub fn repo_root() -> std::path::PathBuf {
    let manifest = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    match manifest.parent().and_then(std::path::Path::parent) {
        Some(root) => root.to_path_buf(),
        None => manifest,
    }
}

/// Every generated artifact and its document, in a stable order.
#[must_use]
pub fn artifact_documents() -> Vec<(&'static str, serde_json::Value)> {
    vec![
        (ARTIFACT_SETTINGS_SCHEMA, settings::settings_schema()),
        (ARTIFACT_DEFAULT_KEYMAP, keymap::default_keymap_artifact()),
        (ARTIFACT_COMMANDS, keymap::command_inventory_artifact()),
        (ARTIFACT_KEYMAP_VECTORS, keymap::keymap_vectors_artifact()),
    ]
}

/// Recursively order object keys, so the rendered artifact never depends on whether
/// `serde_json/preserve_order` happens to be unified on in a given build (`cargo test` alone vs
/// `cargo test --workspace`). The artifact bytes must be identical in both.
fn sorted_value(value: &serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(object) => {
            let mut keys: Vec<&String> = object.keys().collect();
            keys.sort();
            let mut sorted = serde_json::Map::new();
            for key in keys {
                if let Some(child) = object.get(key) {
                    sorted.insert(key.clone(), sorted_value(child));
                }
            }
            serde_json::Value::Object(sorted)
        }
        serde_json::Value::Array(items) => {
            serde_json::Value::Array(items.iter().map(sorted_value).collect())
        }
        other => other.clone(),
    }
}

/// Serialize an artifact document the way the committed file is written (pretty + trailing newline),
/// with object keys in a canonical order (see [`sorted_value`]).
///
/// # Errors
/// Only a serialization failure (impossible for these documents) is an error.
pub fn render_artifact(value: &serde_json::Value) -> Result<String, ConfigError> {
    serde_json::to_string_pretty(&sorted_value(value))
        .map(|text| format!("{text}\n"))
        .map_err(|error| ConfigError::Artifact(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::{artifact_documents, jsonc_options, now_rfc3339, repo_root};

    #[test]
    fn every_artifact_renders_deterministically() {
        for (path, document) in artifact_documents() {
            let first = super::render_artifact(&document).expect("render");
            let second = super::render_artifact(&document).expect("render");
            assert_eq!(first, second, "{path} is not deterministic");
            assert!(first.ends_with('\n'));
        }
    }

    #[test]
    fn the_jsonc_policy_is_explicit() {
        let options = jsonc_options();
        assert!(options.allow_comments);
        assert!(options.allow_trailing_commas);
        assert!(!options.allow_single_quoted_strings);
        assert!(!options.allow_hexadecimal_numbers);
        assert!(!options.allow_non_finite_numbers);
    }

    #[test]
    fn the_timestamp_is_rfc3339() {
        let now = now_rfc3339();
        assert!(now.ends_with('Z'), "{now}");
        assert_eq!(now.len(), 24, "{now}");
    }

    #[test]
    fn the_repository_root_contains_the_contract() {
        assert!(repo_root().join("contract").is_dir());
    }
}
