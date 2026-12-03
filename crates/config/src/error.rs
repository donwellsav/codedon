//! One error type for the settings/keymap file layer.
//!
//! The variants are the *typed* failures the shell commands return to the webview, so the UI can
//! name the fix ("the file changed on disk — reload", "this chord is reserved by the window") instead
//! of a generic string. The shell maps `code()` onto its `ShellError` envelope.

use serde::Serialize;

/// A resolved-file failure or refusal.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// The file could not be read or written.
    #[error("settings_io: {0}")]
    Io(String),
    /// The file is not valid UTF-8 (a UTF-16 BOM is refused with `settings_must_be_utf8`).
    #[error("settings_must_be_utf8: the file is not UTF-8")]
    NotUtf8,
    /// The file did not parse as JSONC under the explicit policy.
    #[error("settings_parse: {message}")]
    Parse {
        /// The parser's message (line/column are carried separately when known).
        message: String,
        /// 1-based line, when the parser reported one.
        line: Option<u32>,
        /// 1-based column, when the parser reported one.
        column: Option<u32>,
    },
    /// The document parsed but does not satisfy the schema.
    #[error("settings_schema: {0}")]
    Schema(String),
    /// A key path does not exist in the settings schema (or is internal).
    #[error("unknown_setting: {0}")]
    UnknownSetting(String),
    /// A value is out of the documented range/one of the documented options.
    #[error("invalid_setting: {0}")]
    InvalidSetting(String),
    /// The file changed between read and write (both digests are reported by the caller).
    #[error("settings_conflict: {0}")]
    Conflict(String),
    /// The keymap text did not parse or violated a keymap rule.
    #[error("keymap_parse: {0}")]
    Keymap(String),
    /// A chord the webview/OS reserves (macOS `Cmd+W` and friends).
    #[error("reserved_chord: {0}")]
    ReservedChord(String),
    /// The keymap names a command id this build does not know.
    #[error("unknown_command: {0}")]
    UnknownCommand(String),
    /// The one-time migration could not be completed; nothing was written.
    #[error("migration_failed: {0}")]
    Migration(String),
    /// The artifact export/parse failed (only the artifact tests).
    #[error("artifact: {0}")]
    Artifact(String),
}

impl ConfigError {
    /// The stable code the shell returns to the webview.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Io(_) => "settings_io",
            Self::NotUtf8 => "settings_must_be_utf8",
            Self::Parse { .. } => "settings_parse",
            Self::Schema(_) => "settings_schema",
            Self::UnknownSetting(_) => "unknown_setting",
            Self::InvalidSetting(_) => "invalid_setting",
            Self::Conflict(_) => "settings_conflict",
            Self::Keymap(_) => "keymap_parse",
            Self::ReservedChord(_) => "reserved_chord",
            Self::UnknownCommand(_) => "unknown_command",
            Self::Migration(_) => "migration_failed",
            Self::Artifact(_) => "artifact",
        }
    }
}

/// One issue (error or warning) about a settings/keymap file.
///
/// `pointer` is a JSON Pointer into the file (`""` is the document root, `/editor/tabSize` a leaf);
/// `line`/`column` are 1-based when the parser or the duplicate-key scan could attribute a position.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Issue {
    /// Stable machine code (`unknown_key`, `duplicate_key`, `schema`, `reserved_chord`, …).
    pub code: String,
    /// Human sentence, shown next to the pointer.
    pub message: String,
    /// JSON Pointer (RFC 6901) for a structural issue; empty for a whole-file issue.
    pub pointer: String,
    /// 1-based line, when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    /// 1-based column, when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column: Option<u32>,
}

impl Issue {
    /// A whole-file issue.
    #[must_use]
    pub fn file(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.to_string(),
            message: message.into(),
            pointer: String::new(),
            line: None,
            column: None,
        }
    }

    /// A structural issue at `pointer`.
    #[must_use]
    pub fn at(code: &str, pointer: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.to_string(),
            message: message.into(),
            pointer: pointer.into(),
            line: None,
            column: None,
        }
    }

    /// Attach a 1-based position.
    #[must_use]
    pub fn with_position(mut self, line: u32, column: u32) -> Self {
        self.line = Some(line);
        self.column = Some(column);
        self
    }
}
