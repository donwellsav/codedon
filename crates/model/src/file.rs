//! File entries and metadata.
//!
//! These are the summary shapes a directory listing, a stat and a write response carry. They
//! never contain a file body: bodies move through `codedon-document`'s read/write contract.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::path::RootRelativePath;
use crate::time::Timestamp;

/// A content digest: 64 lowercase hex characters (SHA-256).
///
/// The model does not hash anything (that would be IO or a crypto dependency); it validates
/// and carries the digest the engine computed. Comparison is exact: a digest is an identity,
/// not a path, so no case folding.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FileDigest(String);

/// The number of hex characters in a SHA-256 digest.
const DIGEST_HEX_LEN: usize = 64;

/// Why a string is not a valid content digest.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DigestError {
    /// The digest is not 64 hex characters.
    #[error("a content digest must be 64 hex characters (SHA-256), found {found:?}")]
    Invalid {
        /// The input, truncated for display.
        found: String,
    },
}

impl FileDigest {
    /// Parse a digest. Uppercase hex is accepted and normalised to lowercase.
    pub fn parse(text: &str) -> Result<Self, DigestError> {
        let valid =
            text.len() == DIGEST_HEX_LEN && text.bytes().all(|byte| byte.is_ascii_hexdigit());
        if !valid {
            return Err(DigestError::Invalid {
                found: truncate_for_error(text),
            });
        }
        Ok(Self(text.to_ascii_lowercase()))
    }

    /// The lowercase hex form.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

fn truncate_for_error(value: &str) -> String {
    let mut truncated: String = value.chars().take(48).collect();
    if value.chars().count() > 48 {
        truncated.push('…');
    }
    truncated
}

impl fmt::Display for FileDigest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl fmt::Debug for FileDigest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "FileDigest({:?})", self.0)
    }
}

impl FromStr for FileDigest {
    type Err = DigestError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value)
    }
}

impl TryFrom<&str> for FileDigest {
    type Error = DigestError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::parse(value)
    }
}

impl Serialize for FileDigest {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for FileDigest {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = <String as Deserialize>::deserialize(deserializer)?;
        Self::parse(&raw).map_err(serde::de::Error::custom)
    }
}

/// What a directory entry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileKind {
    /// A regular file.
    File,
    /// A directory.
    Directory,
    /// A symbolic link (reported, never followed for mutations).
    Symlink,
    /// Something else the platform reports (socket, fifo, device).
    Other,
}

impl FileKind {
    /// The wire string for this kind.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Directory => "directory",
            Self::Symlink => "symlink",
            Self::Other => "other",
        }
    }

    /// Parse a wire string; unknown kinds fail closed.
    pub fn parse(text: &str) -> Result<Self, FileKindError> {
        match text {
            "file" => Ok(Self::File),
            "directory" => Ok(Self::Directory),
            "symlink" => Ok(Self::Symlink),
            "other" => Ok(Self::Other),
            other => Err(FileKindError {
                value: other.to_string(),
            }),
        }
    }
}

/// Why a file kind string is not one this model knows.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown file kind {value:?}")]
pub struct FileKindError {
    /// The unknown value.
    pub value: String,
}

impl fmt::Display for FileKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for FileKind {
    type Err = FileKindError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value)
    }
}

/// File metadata. Every field that is not universally available is optional.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileMeta {
    /// Size in bytes (0 for directories and for entries the platform could not stat).
    pub size: u64,
    /// Last modification time, when the platform reports one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified: Option<Timestamp>,
    /// POSIX permission bits; `None` on Windows (where the concept does not map).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<u32>,
    /// Content digest when the engine computed one (reads and writes always do; a listing
    /// usually does not, because hashing every file is IO the listing is not allowed to block on).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<FileDigest>,
    /// True when the engine's secret classifier matched this entry (filename or content class).
    ///
    /// Additive contract field (schema revision 3): absent means `false`. It is a **warning flag
    /// for the UI**, never a refusal of the user's own read/write — the agent fs gate is a separate
    /// policy surface (§7.4 of the step-5 research).
    #[serde(default, skip_serializing_if = "is_false")]
    pub sensitive: bool,
}

/// `skip_serializing_if` helper: omit `false`, so the additive field does not churn existing
/// goldens and older clients see exactly the shape they already understand.
fn is_false(value: &bool) -> bool {
    !*value
}

impl FileMeta {
    /// Metadata carrying only a size.
    #[must_use]
    pub fn sized(size: u64) -> Self {
        Self {
            size,
            ..Self::default()
        }
    }

    /// Set the modification time.
    #[must_use]
    pub fn with_modified(mut self, modified: Timestamp) -> Self {
        self.modified = Some(modified);
        self
    }

    /// Set the POSIX mode bits.
    #[must_use]
    pub fn with_mode(mut self, mode: u32) -> Self {
        self.mode = Some(mode);
        self
    }

    /// Set the content digest.
    #[must_use]
    pub fn with_digest(mut self, digest: FileDigest) -> Self {
        self.digest = Some(digest);
        self
    }

    /// Mark the entry as matched by the secret classifier.
    #[must_use]
    pub fn with_sensitive(mut self, sensitive: bool) -> Self {
        self.sensitive = sensitive;
        self
    }
}

/// One entry in a workspace listing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    /// Path relative to the workspace root.
    pub path: RootRelativePath,
    /// What the entry is.
    pub kind: FileKind,
    /// Size, times, mode and (optionally) digest.
    pub meta: FileMeta,
    /// True when the workspace's ignore rules (gitignore semantics) exclude this entry.
    ///
    /// Additive contract field (schema revision 3): absent means `false`. A listing still *shows*
    /// ignored entries (the UI dims them); hiding them is a UI decision, not an engine one.
    #[serde(default, skip_serializing_if = "is_false")]
    pub ignored: bool,
}

impl FileEntry {
    /// Build an entry summary.
    #[must_use]
    pub fn new(path: RootRelativePath, kind: FileKind, meta: FileMeta) -> Self {
        Self {
            path,
            kind,
            meta,
            ignored: false,
        }
    }

    /// Build a regular-file entry with only a size.
    #[must_use]
    pub fn file(path: RootRelativePath, size: u64) -> Self {
        Self::new(path, FileKind::File, FileMeta::sized(size))
    }

    /// Build a directory entry.
    #[must_use]
    pub fn directory(path: RootRelativePath) -> Self {
        Self::new(path, FileKind::Directory, FileMeta::default())
    }

    /// Mark the entry as excluded by the workspace's ignore rules.
    #[must_use]
    pub fn with_ignored(mut self, ignored: bool) -> Self {
        self.ignored = ignored;
        self
    }

    /// The entry's final path component.
    #[must_use]
    pub fn name(&self) -> Option<&str> {
        self.path.file_name()
    }
}

#[cfg(test)]
mod tests {
    use super::{DigestError, FileDigest, FileEntry, FileKind, FileKindError, FileMeta};
    use crate::path::RootRelativePath;

    const DIGEST: &str = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";

    #[test]
    fn digest_validation_accepts_lowercase_and_normalises_uppercase() {
        assert_eq!(FileDigest::parse(DIGEST).expect("digest").as_str(), DIGEST);
        assert_eq!(
            FileDigest::parse(&DIGEST.to_uppercase())
                .expect("digest")
                .as_str(),
            DIGEST
        );
        assert!(matches!(
            FileDigest::parse("abc"),
            Err(DigestError::Invalid { .. })
        ));
        assert!(FileDigest::parse(&DIGEST[..63]).is_err());
        assert!(FileDigest::parse(&format!("{DIGEST}g")).is_err());
    }

    #[test]
    fn digest_serde_round_trips() {
        let digest = FileDigest::parse(DIGEST).expect("digest");
        let json = serde_json::to_string(&digest).expect("serialise");
        assert_eq!(json, format!("\"{DIGEST}\""));
        let parsed: FileDigest = serde_json::from_str(&json).expect("deserialise");
        assert_eq!(parsed, digest);
        assert!(serde_json::from_str::<FileDigest>("\"zz\"").is_err());
    }

    #[test]
    fn file_kinds_are_a_closed_vocabulary() {
        for (text, kind) in [
            ("file", FileKind::File),
            ("directory", FileKind::Directory),
            ("symlink", FileKind::Symlink),
            ("other", FileKind::Other),
        ] {
            assert_eq!(FileKind::parse(text), Ok(kind));
            assert_eq!(kind.as_str(), text);
            assert_eq!(
                serde_json::to_string(&kind).expect("serialise"),
                format!("\"{text}\"")
            );
        }
        assert!(matches!(FileKind::parse("dir"), Err(FileKindError { .. })));
        assert!(serde_json::from_str::<FileKind>("\"dir\"").is_err());
    }

    #[test]
    fn optional_metadata_is_omitted_from_json() {
        let json = serde_json::to_string(&FileMeta::sized(12)).expect("serialise");
        assert_eq!(json, "{\"size\":12}");
        let digest = FileDigest::parse(DIGEST).expect("digest");
        let full = FileMeta::sized(12).with_mode(0o644).with_digest(digest);
        let parsed: FileMeta = serde_json::from_str(&serde_json::to_string(&full).expect("json"))
            .expect("deserialise");
        assert_eq!(parsed, full);
        let absent: FileMeta = serde_json::from_str("{\"size\":3}").expect("deserialise");
        assert_eq!(absent, FileMeta::sized(3));
    }

    #[test]
    fn entries_report_their_name() {
        let entry = FileEntry::file(RootRelativePath::parse("src/main.rs").expect("path"), 42);
        assert_eq!(entry.name(), Some("main.rs"));
        assert_eq!(entry.meta.size, 42);
        assert_eq!(entry.kind, FileKind::File);
    }

    #[test]
    fn additive_flags_are_absent_when_false_and_round_trip_when_set() {
        // Existing shape: neither flag serialises (older clients see the v1/v2 shape).
        let entry = FileEntry::file(RootRelativePath::parse("src/main.rs").expect("path"), 42);
        let json = serde_json::to_string(&entry).expect("serialise");
        assert!(!json.contains("sensitive"));
        assert!(!json.contains("ignored"));

        let flagged = FileEntry::new(
            RootRelativePath::parse(".env").expect("path"),
            FileKind::File,
            FileMeta::sized(10).with_sensitive(true),
        )
        .with_ignored(true);
        let json = serde_json::to_string(&flagged).expect("serialise");
        assert!(json.contains("\"sensitive\":true"), "{json}");
        assert!(json.contains("\"ignored\":true"), "{json}");
        assert_eq!(
            serde_json::from_str::<FileEntry>(&json).expect("deserialise"),
            flagged
        );

        // Absent on the wire means false, not an error (additive-field rule).
        let parsed: FileEntry =
            serde_json::from_str(&serde_json::to_string(&entry).expect("json")).expect("parse");
        assert!(!parsed.meta.sensitive);
        assert!(!parsed.ignored);
    }
}
