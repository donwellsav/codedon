//! `/v1/files` — list, stat, read, write and rename inside a workspace root.
//!
//! Every request names `(workspace, path)` and the path is a [`RootRelativePath`], so a
//! request cannot even *express* an absolute path or a `..` traversal: those are rejected at
//! the contract boundary, before core's confined-filesystem code runs. The confinement check
//! itself (symlinks, credential files, VCS internals, size caps) is core's job (step 5); the
//! error codes it reports are stable here.
//!
//! Write is conditional on the client's `base_digest` when supplied: the engine refuses with
//! [`crate::ErrorCode::FileConflict`] instead of overwriting a file that changed since the
//! client read it (the save/conflict protocol of §8 and step 7).

use serde::{Deserialize, Serialize};

use codedon_model::{FileDigest, FileEntry, FileKind, RootRelativePath, WorkspaceId};

/// `GET /v1/files` — one directory level.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileListQuery {
    /// The workspace to list.
    pub workspace: WorkspaceId,
    /// The directory, relative to the root (empty = the root itself).
    #[serde(default)]
    pub path: RootRelativePath,
    /// Maximum entries to return (server caps it to its own limit).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_entries: Option<u32>,
}

/// `GET /v1/files` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileListResponse {
    /// The workspace that was listed.
    pub workspace: WorkspaceId,
    /// The directory that was listed.
    pub path: RootRelativePath,
    /// The entries, directories and files together, name-sorted by the engine.
    pub entries: Vec<FileEntry>,
    /// True when the listing was cut at the entry cap (`max_entries`/server limit).
    pub truncated: bool,
}

/// `GET /v1/files/stat` — metadata for one entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileStatQuery {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The entry, relative to the root.
    pub path: RootRelativePath,
}

/// `GET /v1/files/stat` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileStatResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The entry with its metadata.
    pub entry: FileEntry,
}

/// `GET /v1/files/read` — a UTF-8 text body (use documents/download for anything else).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileReadQuery {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The file, relative to the root.
    pub path: RootRelativePath,
    /// Maximum bytes to return; the engine applies its own cap and sets `truncated`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_bytes: Option<u32>,
}

/// `GET /v1/files/read` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileReadResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The entry with its metadata (including the digest of the content returned).
    pub entry: FileEntry,
    /// The text content (UTF-8; the engine refuses binary/unsupported encodings).
    pub content: String,
    /// True when `content` is a prefix of the file.
    pub truncated: bool,
}

/// `PUT /v1/files/write` — create or replace a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileWriteRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The file, relative to the root.
    pub path: RootRelativePath,
    /// The full new content.
    pub content: String,
    /// Digest the client believes the file has now (`None` = unconditional create/overwrite).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_digest: Option<FileDigest>,
    /// Must be `true` to create a file that does not exist; avoids typo-creates.
    #[serde(default)]
    pub create: bool,
}

/// `PUT /v1/files/write` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileWriteResponse {
    /// The entry after the write (path, kind and metadata including the new digest).
    pub entry: FileEntry,
    /// True when the write created the file.
    pub created: bool,
    /// False when the content already equalled the requested content (the engine skips the
    /// write and keeps the mtime); the digest is still reported.
    pub changed: bool,
}

/// `POST /v1/files/rename` — rename or move within the root.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileRenameRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The current path, relative to the root.
    pub from: RootRelativePath,
    /// The new path, relative to the root.
    pub to: RootRelativePath,
    /// Must be `true` to replace an existing target.
    #[serde(default)]
    pub overwrite: bool,
}

/// `POST /v1/files/rename` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileRenameResponse {
    /// The old path.
    pub from: RootRelativePath,
    /// The new path.
    pub to: RootRelativePath,
    /// The entry at the new path.
    pub entry: FileEntry,
}

// ── phase B8.3: mkdir / delete / replace / rename_batch / find (schema revision 16) ─────────

/// `POST /v1/files/mkdir` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileMkdirRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The directory to create, relative to the root.
    pub path: RootRelativePath,
    /// Create missing ancestors (`create_dir_all`); false refuses a missing parent.
    #[serde(default)]
    pub parents: bool,
}

/// `POST /v1/files/mkdir` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileMkdirResponse {
    /// The new directory's entry.
    pub entry: FileEntry,
}

/// `POST /v1/files/delete` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileDeleteRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The file or directory to delete.
    pub path: RootRelativePath,
    /// Delete a directory and its contents. A populated directory without this is `file_not_empty`.
    #[serde(default)]
    pub recursive: bool,
}

/// `POST /v1/files/delete` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileDeleteResponse {
    /// The path that was deleted.
    pub path: RootRelativePath,
    /// What was deleted (the entry's kind before the delete).
    pub kind: FileKind,
}

/// One match location inside a replace preview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileReplaceMatchView {
    /// One-based line number.
    pub line: u32,
    /// One-based character column (Unicode scalar values, matching the old Python positions).
    pub column: u32,
    /// The matching line, bounded.
    pub text: String,
}

/// One file's replace result (a dry run returns the same shape without writing).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileReplaceFileView {
    /// The file.
    pub path: RootRelativePath,
    /// Matches found in this file.
    pub matches: u32,
    /// True when the rewrite changed the file's text.
    pub changed: bool,
    /// The digest of the file before the replace (the stale-guard base).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest_before: Option<FileDigest>,
    /// The digest after an applied replace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest_after: Option<FileDigest>,
    /// The bounded preview rows (line, column, matching line).
    pub preview: Vec<FileReplaceMatchView>,
}

/// One skipped file with the honest reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileReplaceSkipView {
    /// The skipped path.
    pub path: RootRelativePath,
    /// `binary` | `secret` | `too_large` | `not_utf8` | `unreadable`.
    pub reason: String,
}

/// `POST /v1/files/replace` request: a dry run by default, across the workspace or one file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileReplaceRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// Restrict the replace to one file (the Explorer's "Replace in file"); omitted = walk the
    /// workspace with [`Self::include`] as the optional path glob.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<RootRelativePath>,
    /// The search text (literal, or a regex when [`Self::regex`] is true).
    pub find: String,
    /// The replacement. A regex replacement uses Rust's `$1`/`${name}` syntax.
    pub replace: String,
    /// Case-sensitive matching (default: insensitive for literals; a regex keeps its own inline
    /// flags unless this is true).
    #[serde(default)]
    pub case_sensitive: bool,
    /// Treat [`Self::find`] as a regex.
    #[serde(default)]
    pub regex: bool,
    /// A workspace-relative glob (`src/**/*.rs`) restricting the walk; ignored when `path` is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub include: Option<String>,
    /// True to write; false (the default) only reports.
    #[serde(default = "default_true")]
    pub dry_run: bool,
    /// Maximum files to inspect (clamped by the engine: 1..=2,000, default 200).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_files: Option<u32>,
    /// Maximum matches reported per file (clamped: 1..=1,000, default 1,000).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_matches_per_file: Option<u32>,
}

/// `POST /v1/files/replace` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileReplaceResponse {
    /// The files that matched (or were inspected and matched zero — omitted).
    pub files: Vec<FileReplaceFileView>,
    /// The files skipped, with their reasons.
    pub skipped: Vec<FileReplaceSkipView>,
    /// Total matches across every returned file.
    pub total_matches: u64,
    /// Files whose text changed (or would change in a dry run).
    pub files_changed: u64,
    /// True when this call did not write.
    pub dry_run: bool,
    /// True when the file cap cut the walk or the preview rows were cut.
    pub truncated: bool,
}

/// One rename in a batch (names only, no separators).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileRenameBatchItem {
    /// The current name.
    pub from: String,
    /// The requested new name.
    pub to: String,
}

/// `POST /v1/files/rename_batch` request: validate/preview by default, apply with `dry_run:false`
/// **and** `confirm:true`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileRenameBatchRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The directory whose children are being renamed (empty = the root).
    #[serde(default)]
    pub dir: RootRelativePath,
    /// The batch, in display order.
    pub items: Vec<FileRenameBatchItem>,
    /// True (the default) only validates and previews.
    #[serde(default = "default_true")]
    pub dry_run: bool,
    /// Must be true for an apply; a missing confirm can never write.
    #[serde(default)]
    pub confirm: bool,
}

const fn default_true() -> bool {
    true
}

/// One row's outcome.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileRenameBatchRow {
    /// The current name.
    pub from: String,
    /// The requested new name.
    pub to: String,
    /// `ok` | `unchanged` | `invalid` | `collision` | `duplicate` | `duplicate_target` |
    /// `renamed`.
    pub status: String,
    /// Why the row is not `ok`, when it is not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// `POST /v1/files/rename_batch` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileRenameBatchResponse {
    /// The directory the plan applies to.
    pub dir: RootRelativePath,
    /// Per-row outcomes, in request order.
    pub rows: Vec<FileRenameBatchRow>,
    /// Rows that can be (or were) renamed.
    pub renamable: u32,
    /// Rows with an error.
    pub errors: u32,
    /// True when this call did not write.
    pub dry_run: bool,
    /// True when the batch was applied.
    pub applied: bool,
}

/// `GET /v1/files/find` query: a bounded, ignore-aware path finder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileFindQuery {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The path fragment (case-insensitive substring).
    pub q: String,
    /// Maximum hits (clamped: 1..=200, default 50).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

/// One path find hit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileFindHit {
    /// The root-relative path.
    pub path: RootRelativePath,
    /// The entry's kind.
    pub kind: FileKind,
    /// The last path segment (the display name).
    pub name: String,
}

/// `GET /v1/files/find` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileFindResponse {
    /// The hits, path-ordered.
    pub hits: Vec<FileFindHit>,
    /// True when the hit cap cut the walk.
    pub truncated: bool,
}

#[cfg(test)]
mod tests {
    use super::{
        FileListQuery, FileListResponse, FileRenameRequest, FileRenameResponse, FileStatQuery,
        FileStatResponse, FileWriteRequest, FileWriteResponse,
    };
    use codedon_model::{FileDigest, FileEntry, FileKind, FileMeta, RootRelativePath, WorkspaceId};

    fn workspace() -> WorkspaceId {
        WorkspaceId::parse("ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6").expect("id")
    }

    fn path(text: &str) -> RootRelativePath {
        RootRelativePath::parse(text).expect("path")
    }

    fn digest() -> FileDigest {
        FileDigest::parse("9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08")
            .expect("digest")
    }

    fn entry() -> FileEntry {
        FileEntry::new(
            path("src/main.rs"),
            FileKind::File,
            FileMeta::sized(11).with_digest(digest()),
        )
    }

    #[test]
    fn list_query_defaults_the_path_to_the_root() {
        let json = format!("{{\"workspace\":\"{}\"}}", workspace());
        let query: FileListQuery = serde_json::from_str(&json).expect("parse");
        assert!(query.path.is_root());
        assert_eq!(query.max_entries, None);
        let response = FileListResponse {
            workspace: workspace(),
            path: RootRelativePath::root(),
            entries: vec![entry()],
            truncated: false,
        };
        let json = serde_json::to_string(&response).expect("json");
        let parsed: FileListResponse = serde_json::from_str(&json).expect("parse");
        assert_eq!(parsed, response);
    }

    #[test]
    fn absolute_paths_cannot_be_expressed_in_queries() {
        for json in [
            format!(
                "{{\"workspace\":\"{}\",\"path\":\"/etc/passwd\"}}",
                workspace()
            ),
            format!(
                "{{\"workspace\":\"{}\",\"path\":\"../escape\"}}",
                workspace()
            ),
        ] {
            assert!(serde_json::from_str::<FileListQuery>(&json).is_err());
        }
    }

    #[test]
    fn write_request_carries_an_optional_base_digest() {
        let request = FileWriteRequest {
            workspace: workspace(),
            path: path("src/main.rs"),
            content: "fn main() {}".to_string(),
            base_digest: Some(digest()),
            create: false,
        };
        let json = serde_json::to_string(&request).expect("json");
        assert!(json.contains("base_digest"));
        assert_eq!(
            serde_json::from_str::<FileWriteRequest>(&json).expect("parse"),
            request
        );
        let unconditional = FileWriteRequest {
            base_digest: None,
            ..request
        };
        let json = serde_json::to_string(&unconditional).expect("json");
        assert!(!json.contains("base_digest"));
    }

    #[test]
    fn responses_round_trip() {
        let responses = [
            serde_json::to_string(&FileStatResponse {
                workspace: workspace(),
                entry: entry(),
            })
            .expect("json"),
            serde_json::to_string(&FileWriteResponse {
                entry: entry(),
                created: true,
                changed: true,
            })
            .expect("json"),
            serde_json::to_string(&FileRenameResponse {
                from: path("src/main.rs"),
                to: path("src/lib.rs"),
                entry: entry(),
            })
            .expect("json"),
        ];
        for json in responses {
            assert!(serde_json::from_str::<serde_json::Value>(&json).is_ok());
        }
        let rename = FileRenameRequest {
            workspace: workspace(),
            from: path("src/main.rs"),
            to: path("src/lib.rs"),
            overwrite: false,
        };
        assert_eq!(
            serde_json::from_str::<FileRenameRequest>(
                &serde_json::to_string(&rename).expect("json")
            )
            .expect("parse"),
            rename
        );
        let stat: FileStatQuery = serde_json::from_str(&format!(
            "{{\"workspace\":\"{}\",\"path\":\"src/main.rs\"}}",
            workspace()
        ))
        .expect("parse");
        assert_eq!(stat.path, path("src/main.rs"));
    }
}
