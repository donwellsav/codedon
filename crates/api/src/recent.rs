//! `/v1/recent/files` — the recency feed quick open and Home read (schema revision 13, phase B6).
//!
//! The old product kept recent files in its own `desktop.json`; the rebuild already has a
//! `recent_files` table (migration 0001) written on `POST /v1/documents/open` but had **no read
//! route** (research §6.4/§10.2 — the gap this revision closes). The response reports its own
//! honesty: `stale` is the number of rows dropped because the path is no longer readable, and
//! `truncated` says the store held more rows than the page returned.
//!
//! No events and no new error codes: this is a read, so the closed vocabularies stay closed.

use serde::{Deserialize, Serialize};

use codedon_model::{RootRelativePath, Timestamp, WorkspaceId};

/// `GET /v1/recent/files` query.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecentFilesQuery {
    /// The workspace whose recent files are reported.
    pub workspace: WorkspaceId,
    /// Page size (1–100; the server clamps and reports `truncated`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

/// One recently opened file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecentFileView {
    /// Root-relative path.
    pub path: RootRelativePath,
    /// When it was last opened.
    pub opened_at: Timestamp,
}

/// `GET /v1/recent/files` — the rows, newest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecentFilesResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The recent files, newest first.
    pub files: Vec<RecentFileView>,
    /// Rows dropped because the path is no longer readable (deleted/renamed/moved).
    pub stale: u32,
    /// The store held more rows than this page returned.
    pub truncated: bool,
}

impl RecentFilesResponse {
    /// An empty page (a workspace with no history).
    #[must_use]
    pub fn empty(workspace: WorkspaceId) -> Self {
        Self {
            workspace,
            files: Vec::new(),
            stale: 0,
            truncated: false,
        }
    }
}
