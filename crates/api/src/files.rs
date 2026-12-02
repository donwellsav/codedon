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

use codedon_model::{FileDigest, FileEntry, RootRelativePath, WorkspaceId};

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
