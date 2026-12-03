//! The write path: CST edit (comments and formatting survive), validate-before-write, file-digest
//! precondition (a concurrent external edit is a conflict, never an overwrite), atomic replace.
//!
//! The shell is the **only writer** (research §4.7). Nothing here rewrites a file that failed to
//! parse: a malformed file is the user's, and the snapshot reports it instead.

use std::io::Write;
use std::path::{Path, PathBuf};

use atomic_write_file::AtomicWriteFile;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::error::ConfigError;
use crate::settings::{self, parse_settings_file};

/// SHA-256 hex of these bytes (also the conflict precondition).
#[must_use]
pub fn digest(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

/// The result of a successful write.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct WriteOutcome {
    /// SHA-256 hex of the new file bytes.
    pub digest: String,
    /// Bytes written.
    pub bytes: usize,
    /// Whether the file was created (it did not exist before).
    pub created: bool,
}

fn io(error: impl std::fmt::Display) -> ConfigError {
    ConfigError::Io(error.to_string())
}

fn read_optional(path: &Path) -> Result<Option<Vec<u8>>, ConfigError> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(io(format!("cannot read {}: {error}", path.display()))),
    }
}

/// The digest of a file, or `None` when it does not exist / is empty.
pub fn digest_of_file(path: &Path) -> Result<Option<String>, ConfigError> {
    Ok(read_optional(path)?.and_then(|bytes| {
        if bytes.is_empty() {
            None
        } else {
            Some(digest(&bytes))
        }
    }))
}

fn write_atomic(path: &Path, text: &str) -> Result<(), ConfigError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| io(format!("cannot create {}: {error}", parent.display())))?;
    }
    let mut file = AtomicWriteFile::options().open(path).map_err(|error| {
        io(format!(
            "cannot open {} for writing: {error}",
            path.display()
        ))
    })?;
    file.write_all(text.as_bytes())
        .map_err(|error| io(format!("cannot write {}: {error}", path.display())))?;
    file.commit()
        .map_err(|error| io(format!("cannot commit {}: {error}", path.display())))?;
    Ok(())
}

fn conflict(path: &Path, expected: Option<&str>, current: Option<&str>) -> ConfigError {
    ConfigError::Conflict(format!(
        "{} changed on disk between read and write (expected {}, found {})",
        path.display(),
        expected.unwrap_or("no file"),
        current.unwrap_or("no file")
    ))
}

/// Write the whole settings document (used by migration/reset); validates first.
pub fn write_settings_document(path: &Path, value: &Value) -> Result<WriteOutcome, ConfigError> {
    let errors = settings::validate_document(value);
    if !errors.is_empty() {
        return Err(ConfigError::InvalidSetting(format!(
            "refusing to write: {} schema problem(s), first: {}",
            errors.len(),
            errors[0].message
        )));
    }
    let text = format!("{}\n", serde_json::to_string_pretty(value).map_err(io)?);
    let created = !path.exists();
    write_atomic(path, &text)?;
    Ok(WriteOutcome {
        bytes: text.len(),
        digest: digest(text.as_bytes()),
        created,
    })
}

/// Reset the settings file to an empty overlay (`{}` = every default), atomically.
pub fn reset_settings(path: &Path) -> Result<WriteOutcome, ConfigError> {
    let text = "{\n}\n";
    let created = !path.exists();
    write_atomic(path, text)?;
    Ok(WriteOutcome {
        bytes: text.len(),
        digest: digest(text.as_bytes()),
        created,
    })
}

fn to_cst(value: &Value) -> jsonc_parser::cst::CstInputValue {
    use jsonc_parser::cst::CstInputValue;
    match value {
        Value::Null => CstInputValue::Null,
        Value::Bool(flag) => CstInputValue::Bool(*flag),
        Value::Number(number) => CstInputValue::Number(number.to_string()),
        Value::String(text) => CstInputValue::String(text.clone()),
        Value::Array(items) => CstInputValue::Array(items.iter().map(to_cst).collect()),
        Value::Object(object) => CstInputValue::Object(
            object
                .iter()
                .map(|(key, value)| (key.clone(), to_cst(value)))
                .collect(),
        ),
    }
}

/// Set one dotted settings id in a JSONC document through the CST (comments/formatting survive).
///
/// Returns the new text. A file that does not parse is **refused**, never rewritten.
pub fn apply_setting_text(text: &str, id: &str, value: &Value) -> Result<String, ConfigError> {
    use jsonc_parser::cst::CstRootNode;
    if !crate::catalog::is_schema_id(id) {
        return Err(ConfigError::UnknownSetting(id.to_string()));
    }
    let options = settings::parse_options();
    let source = if text.trim().is_empty() { "{}" } else { text };
    // Refuse a malformed document rather than replacing it.
    let parsed = parse_settings_file(source.as_bytes());
    if !parsed.errors.is_empty() {
        return Err(ConfigError::Parse {
            message: parsed.errors[0].message.clone(),
            line: parsed.errors[0].line,
            column: parsed.errors[0].column,
        });
    }
    let root = CstRootNode::parse(source, &options).map_err(|error| ConfigError::Parse {
        message: format!("settings.json: {error}"),
        line: None,
        column: None,
    })?;
    let mut object = root.object_value_or_set();
    let segments: Vec<&str> = id.split('.').collect();
    for segment in &segments[..segments.len() - 1] {
        object = object.object_value_or_set(segment);
    }
    let leaf = segments[segments.len() - 1];
    let cst_value = to_cst(value);
    let mut replaced = false;
    if let Some(property) = object.get(leaf) {
        if let Some(node) = property.value() {
            replaced = set_scalar(&node, value);
        }
        if !replaced {
            property.remove();
        }
    }
    if !replaced {
        object.append(leaf, cst_value);
    }
    let new_text = root.to_string();
    // Validate the *new document* before it can touch disk.
    let validated = parse_settings_file(new_text.as_bytes());
    if !validated.errors.is_empty() {
        return Err(ConfigError::InvalidSetting(format!(
            "refusing to write: {} problem(s), first: {}",
            validated.errors.len(),
            validated.errors[0].message
        )));
    }
    if validated
        .warnings
        .iter()
        .any(|issue| issue.code == "duplicate_key")
    {
        return Err(ConfigError::InvalidSetting(
            "refusing to write: the edit would create a duplicate key".to_string(),
        ));
    }
    Ok(new_text)
}

/// Replace a scalar node's value in place when the shapes match (keeps the property, its position
/// and its trailing comment). Returns false when the node must be replaced wholesale.
fn set_scalar(node: &jsonc_parser::cst::CstNode, value: &Value) -> bool {
    use jsonc_parser::cst::{CstLeafNode, CstNode};
    match (node, value) {
        (CstNode::Leaf(CstLeafNode::BooleanLit(literal)), Value::Bool(flag)) => {
            literal.set_value(*flag);
            true
        }
        (CstNode::Leaf(CstLeafNode::StringLit(literal)), Value::String(text)) => {
            let raw = serde_json::to_string(text).unwrap_or_else(|_| "\"\"".to_string());
            literal.set_raw_value(raw);
            true
        }
        (CstNode::Leaf(CstLeafNode::NumberLit(literal)), Value::Number(number)) => {
            literal.set_raw_value(number.to_string());
            true
        }
        (CstNode::Leaf(CstLeafNode::NullKeyword(_)), Value::Null) => true,
        _ => false,
    }
}

/// Set one dotted settings id in the user settings file.
pub fn write_setting(
    path: &Path,
    id: &str,
    value: &Value,
    expected_digest: Option<&str>,
) -> Result<WriteOutcome, ConfigError> {
    let current_bytes = read_optional(path)?.unwrap_or_default();
    let current_digest = if current_bytes.is_empty() {
        None
    } else {
        Some(digest(&current_bytes))
    };
    let expected = expected_digest.filter(|value| !value.is_empty());
    if expected != current_digest.as_deref() {
        return Err(conflict(path, expected, current_digest.as_deref()));
    }
    let text = match std::str::from_utf8(&current_bytes) {
        Ok(text) => text.to_string(),
        Err(_) => return Err(ConfigError::NotUtf8),
    };
    let new_text = apply_setting_text(&text, id, value)?;
    let created = !path.exists();
    write_atomic(path, &new_text)?;
    Ok(WriteOutcome {
        bytes: new_text.len(),
        digest: digest(new_text.as_bytes()),
        created,
    })
}

/// Remove one key from the user file (per-row reset removes an override rather than writing the
/// default, so the provenance genuinely returns to `default`). Returns the new digest.
pub fn remove_setting(
    path: &Path,
    id: &str,
    expected_digest: Option<&str>,
) -> Result<WriteOutcome, ConfigError> {
    use jsonc_parser::cst::CstRootNode;
    let current_bytes = read_optional(path)?.unwrap_or_default();
    let current_digest = if current_bytes.is_empty() {
        None
    } else {
        Some(digest(&current_bytes))
    };
    let expected = expected_digest.filter(|value| !value.is_empty());
    if expected != current_digest.as_deref() {
        return Err(conflict(path, expected, current_digest.as_deref()));
    }
    if current_bytes.is_empty() {
        // Nothing to remove.
        return Ok(WriteOutcome {
            digest: String::new(),
            bytes: 0,
            created: false,
        });
    }
    let text = std::str::from_utf8(&current_bytes).map_err(|_| ConfigError::NotUtf8)?;
    let options = settings::parse_options();
    let root = CstRootNode::parse(text, &options).map_err(|error| ConfigError::Parse {
        message: format!("settings.json: {error}"),
        line: None,
        column: None,
    })?;
    let segments: Vec<&str> = id.split('.').collect();
    if let Some(mut object) = root.object_value() {
        for segment in &segments[..segments.len() - 1] {
            match object.object_value(segment) {
                Some(next) => object = next,
                None => {
                    return Ok(WriteOutcome {
                        digest: digest(text.as_bytes()),
                        bytes: text.len(),
                        created: false,
                    });
                }
            }
        }
        if let Some(property) = object.get(segments[segments.len() - 1]) {
            property.remove();
        }
    }
    // An empty object is fine (`{}` means defaults).
    let new_text = root.to_string();
    write_atomic(path, &new_text)?;
    Ok(WriteOutcome {
        bytes: new_text.len(),
        digest: digest(new_text.as_bytes()),
        created: false,
    })
}

/// Validate and atomically write a keymap file. Reserved/invalid bindings are refused before disk.
pub fn write_keymap(
    path: &Path,
    text: &str,
    expected_digest: Option<&str>,
) -> Result<WriteOutcome, ConfigError> {
    let current_bytes = read_optional(path)?.unwrap_or_default();
    let current_digest = if current_bytes.is_empty() {
        None
    } else {
        Some(digest(&current_bytes))
    };
    let expected = expected_digest.filter(|value| !value.is_empty());
    if expected != current_digest.as_deref() {
        return Err(conflict(path, expected, current_digest.as_deref()));
    }
    let snapshot = crate::keymap::resolve(Some(text), crate::chord::Platform::current())?;
    let errors: Vec<_> = snapshot
        .problems
        .iter()
        .filter(|problem| problem.severity == crate::keymap::Severity::Error)
        .collect();
    if !errors.is_empty() {
        return Err(ConfigError::Keymap(format!(
            "refusing to write: {}",
            errors[0].message
        )));
    }
    let created = !path.exists();
    write_atomic(path, text)?;
    Ok(WriteOutcome {
        bytes: text.len(),
        digest: digest(text.as_bytes()),
        created,
    })
}

/// Create the commented starter keymap when the file does not exist (first open).
pub fn ensure_keymap(path: &Path) -> Result<bool, ConfigError> {
    if path.exists() {
        return Ok(false);
    }
    write_atomic(path, &crate::keymap::keymap_starter())?;
    Ok(true)
}

/// Copy a file into a backup directory, preserving the name.
pub fn backup_file(source: &Path, backup_dir: &Path) -> Result<Option<PathBuf>, ConfigError> {
    if !source.is_file() {
        return Ok(None);
    }
    std::fs::create_dir_all(backup_dir)
        .map_err(|error| io(format!("cannot create {}: {error}", backup_dir.display())))?;
    let name = source.file_name().map_or_else(
        || "backup.bin".to_string(),
        |name| name.to_string_lossy().to_string(),
    );
    let destination = backup_dir.join(name);
    std::fs::copy(source, &destination).map_err(|error| {
        io(format!(
            "cannot back up {} to {}: {error}",
            source.display(),
            destination.display()
        ))
    })?;
    Ok(Some(destination))
}

/// Read a settings file into a parse result (a missing file is "no settings").
///
/// # Errors
/// Only an IO failure other than "not found" (permissions, a directory in the way).
pub fn read_settings(path: &Path) -> Result<settings::ParsedSettings, ConfigError> {
    match read_optional(path)? {
        Some(bytes) => Ok(parse_settings_file(&bytes)),
        None => Ok(parse_settings_file(&[])),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        apply_setting_text, digest_of_file, read_settings, remove_setting, reset_settings,
        write_keymap, write_setting,
    };
    use crate::error::ConfigError;

    fn temp() -> tempfile::TempDir {
        tempfile::tempdir().expect("tempdir")
    }

    #[test]
    fn a_cst_edit_preserves_comments_and_other_keys() {
        let text = "{\n  // my favourite theme\n  \"appearance\": {\n    \"theme\": \"light\" // keep me\n  },\n  \"editor\": {\"tabSize\": 4}\n}\n";
        let new_text =
            apply_setting_text(text, "appearance.theme", &serde_json::json!("dark")).expect("edit");
        assert!(new_text.contains("// my favourite theme"), "{new_text}");
        assert!(new_text.contains("// keep me"), "{new_text}");
        assert!(new_text.contains("\"tabSize\": 4"), "{new_text}");
        assert!(new_text.contains("\"dark\""), "{new_text}");
    }

    #[test]
    fn a_new_nested_key_is_created_without_reformatting_the_file() {
        let text = "{\n  \"appearance\": {\"theme\": \"light\"}\n}\n";
        let new_text =
            apply_setting_text(text, "editor.wordWrap", &serde_json::json!(true)).expect("edit");
        assert!(new_text.contains("\"editor\""), "{new_text}");
        assert!(new_text.contains("\"wordWrap\": true"), "{new_text}");
    }

    #[test]
    fn an_edit_that_would_break_the_schema_is_refused() {
        let text = "{}";
        let error =
            apply_setting_text(text, "editor.tabSize", &serde_json::json!(6)).expect_err("refused");
        assert!(matches!(error, ConfigError::InvalidSetting(_)), "{error}");
        let error = apply_setting_text(text, "editor.tabSize", &serde_json::json!("two"))
            .expect_err("refused");
        assert!(matches!(error, ConfigError::InvalidSetting(_)));
    }

    #[test]
    fn an_unknown_id_is_refused() {
        let error =
            apply_setting_text("{}", "editor.nope", &serde_json::json!(1)).expect_err("refused");
        assert!(matches!(error, ConfigError::UnknownSetting(_)));
    }

    #[test]
    fn a_malformed_file_is_never_rewritten() {
        let text = "{ this is not jsonc ";
        let error = apply_setting_text(text, "editor.wordWrap", &serde_json::json!(true))
            .expect_err("refused");
        assert!(matches!(error, ConfigError::Parse { .. }));
    }

    #[test]
    fn the_write_precondition_detects_an_external_edit() {
        let dir = temp();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, "{\n}\n").expect("seed");
        let old_digest = digest_of_file(&path).expect("digest").expect("file");
        std::fs::write(&path, "{\n  \"editor\": {\"wordWrap\": true}\n}\n").expect("external edit");
        let error = write_setting(
            &path,
            "appearance.theme",
            &serde_json::json!("light"),
            Some(&old_digest),
        )
        .expect_err("conflict");
        assert!(matches!(error, ConfigError::Conflict(_)), "{error}");
        // The external edit is intact.
        assert!(
            std::fs::read_to_string(&path)
                .expect("read")
                .contains("wordWrap")
        );
    }

    #[test]
    fn a_normal_write_round_trips_through_the_reader() {
        let dir = temp();
        let path = dir.path().join("settings.json");
        let created = write_setting(&path, "appearance.theme", &serde_json::json!("light"), None)
            .expect("write");
        assert!(created.created);
        let parsed = read_settings(&path).expect("read");
        assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
        assert_eq!(
            parsed
                .value
                .as_ref()
                .and_then(|value| value.pointer("/appearance/theme")),
            Some(&serde_json::json!("light"))
        );
        // A second write uses the digest from the first.
        write_setting(
            &path,
            "editor.tabSize",
            &serde_json::json!(8),
            Some(&created.digest),
        )
        .expect("write 2");
        let parsed = read_settings(&path).expect("read");
        assert_eq!(
            parsed
                .value
                .as_ref()
                .and_then(|value| value.pointer("/editor/tabSize")),
            Some(&serde_json::json!(8))
        );
    }

    #[test]
    fn removing_a_key_restores_the_default_provenance() {
        let dir = temp();
        let path = dir.path().join("settings.json");
        std::fs::write(
            &path,
            "{\n  \"editor\": {\n    \"wordWrap\": true,\n    \"tabSize\": 4\n  }\n}\n",
        )
        .expect("seed");
        let digest = digest_of_file(&path).expect("digest").expect("file");
        remove_setting(&path, "editor.wordWrap", Some(&digest)).expect("remove");
        let parsed = read_settings(&path).expect("read");
        assert_eq!(
            parsed
                .value
                .as_ref()
                .and_then(|value| value.pointer("/editor/wordWrap")),
            None
        );
        assert_eq!(
            parsed
                .value
                .as_ref()
                .and_then(|value| value.pointer("/editor/tabSize")),
            Some(&serde_json::json!(4))
        );
    }

    #[test]
    fn reset_writes_an_empty_overlay() {
        let dir = temp();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, "{\"editor\": {\"tabSize\": 4}}").expect("seed");
        reset_settings(&path).expect("reset");
        let parsed = read_settings(&path).expect("read");
        assert!(parsed.errors.is_empty());
        assert_eq!(parsed.value, Some(serde_json::json!({})));
    }

    #[test]
    fn a_keymap_write_is_refused_when_it_would_be_invalid() {
        let dir = temp();
        let path = dir.path().join("keymap.json");
        let error = write_keymap(
            &path,
            r#"{"groups":[{"context":"global","bindings":{"Mod+W":"tab.close"}}]}"#,
            None,
        )
        .expect_err("reserved");
        assert!(matches!(error, ConfigError::Keymap(_)), "{error}");
        assert!(!path.exists(), "nothing was written");
        write_keymap(
            &path,
            r#"{"groups":[{"context":"global","bindings":{"Mod+Alt+P":"command.palette"}}]}"#,
            None,
        )
        .expect("valid keymap");
    }
}
