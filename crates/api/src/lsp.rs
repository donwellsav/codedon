//! `/v1/lsp/*` wire types (contract schema revision 5, scaffold step 8).
//!
//! The types here are the engine's LSP surface: server status, one request/response hop, document
//! synchronisation, and the edit preview/apply plan. **Positions on this wire are always UTF-16**
//! (the editor's vocabulary); the engine translates a server's encoding at the boundary
//! (`codedon-lsp`), so the UI never sees a non-UTF-16 position.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use codedon_model::{RootRelativePath, WorkspaceId};

/// One UTF-16 position (0-based line and column), matching LSP and CodeMirror.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspPosition {
    /// 0-based line.
    pub line: u32,
    /// 0-based UTF-16 column.
    pub character: u32,
}

/// One UTF-16 range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspRange {
    /// The start position.
    pub start: LspPosition,
    /// The end position.
    pub end: LspPosition,
}

/// `GET /v1/lsp/servers` query.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspServersQuery {
    /// The workspace whose pool is reported.
    pub workspace: WorkspaceId,
    /// Only servers for this language, when filtering.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
}

/// One server's state (`LspServerEntry` on the wire).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspServerEntryView {
    /// The registry id.
    pub id: String,
    /// The languages it serves.
    pub languages: Vec<String>,
    /// `not_installed` | `available` | `starting` | `ready` | `failed` | `reaped`.
    pub state: String,
    /// The probed version line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// The OS pid while running.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    /// What to install when nothing usable was detected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install_hint: Option<String>,
    /// The last failure/refusal reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    /// The negotiated position encoding while ready (`utf-16` in the UI's vocabulary).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position_encoding: Option<String>,
}

/// `GET /v1/lsp/servers` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspServersResponse {
    /// The servers that serve this workspace.
    pub servers: Vec<LspServerEntryView>,
}

/// `POST /v1/lsp/servers/{id}/restart` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspRestartResponse {
    /// The entry after the restart.
    pub server: LspServerEntryView,
}

/// `POST /v1/lsp/did_open` request: tell the server about a document (the editor's open).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspDidOpenRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The document path.
    pub path: RootRelativePath,
    /// The index language id (`rust`, `typescript`, …).
    pub language: String,
    /// The document version (monotonic per document).
    pub version: i64,
    /// The full text.
    pub text: String,
}

/// `POST /v1/lsp/did_change` request: coalesced full-document change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspDidChangeRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The document path.
    pub path: RootRelativePath,
    /// The new version (must be greater than the previous one).
    pub version: i64,
    /// The full text (the engine coalesces keystrokes before sending).
    pub text: String,
}

/// `POST /v1/lsp/did_close` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspDidCloseRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The document path.
    pub path: RootRelativePath,
}

/// One LSP request from the editor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The document path.
    pub path: RootRelativePath,
    /// `hover` | `completion` | `signature` | `definition` | `references` | `documentSymbol` |
    /// `formatting`.
    pub method: String,
    /// The document version the UI built the request against (`None` for document-wide methods).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<i64>,
    /// The editor's position, for position-bearing methods.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<LspPosition>,
    /// The method's context/params passthrough (the server's schema, not ours).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<Value>,
    /// The document text the UI currently holds; the engine lazily `didOpen`s with it when the
    /// document is not open on the server yet (so a request can never arrive before its document).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// `POST /v1/lsp/request` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspRequestResponse {
    /// The server's result, with UTF-16 positions.
    pub result: Value,
    /// True when the request was cancelled before it completed.
    pub cancelled: bool,
    /// How long the hop took, in milliseconds.
    pub duration_ms: u64,
}

/// The action an edit preview is for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspEditPreviewRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// `rename` | `code_action` | `format`.
    pub action: String,
    /// The document path.
    pub path: RootRelativePath,
    /// The position (rename/code action).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<LspPosition>,
    /// The new name (rename only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_name: Option<String>,
    /// The selected range (code action / format).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<LspRange>,
    /// The code-action index from a previous `codeAction` result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<u32>,
    /// The code-action context passthrough.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<Value>,
}

/// One file in an edit plan (the preview's honest summary: no file content on the wire).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspPlannedFileView {
    /// The target path.
    pub path: RootRelativePath,
    /// The SHA-256 the plan was computed against.
    pub base_sha256: String,
    /// The number of byte-range edits in the file.
    pub edits: u32,
    /// True when the file's content actually changes.
    pub changed: bool,
}

/// A target the plan refused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspRefusedFileView {
    /// The path as the server named it.
    pub path: String,
    /// `outside_root` | `vcs` | `secret` | `not_found` | `too_large` | `overlapping_edits` |
    /// `resource_operation_unsupported`.
    pub reason: String,
}

/// `POST /v1/lsp/edit/preview` response: a single-use plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspEditPlanView {
    /// The plan id (`plan_<uuid>`).
    pub plan_id: String,
    /// What the server called the edit.
    pub title: String,
    /// The files the plan will write.
    pub files: Vec<LspPlannedFileView>,
    /// The total payload bytes.
    pub total_bytes: u64,
    /// The targets that were refused.
    pub refused: Vec<LspRefusedFileView>,
}

/// `POST /v1/lsp/edit/apply` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspEditApplyRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The plan id from the preview.
    pub plan_id: String,
}

/// `POST /v1/lsp/edit/apply` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspEditApplyResponse {
    /// The files written.
    pub applied: Vec<RootRelativePath>,
    /// The files whose content did not change.
    pub unchanged: Vec<RootRelativePath>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_round_trips_and_omits_absent_optionals() {
        let request = LspRequest {
            workspace: WorkspaceId::parse("ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6").expect("id"),
            path: RootRelativePath::parse("src/lib.rs").expect("path"),
            method: "hover".to_string(),
            version: Some(3),
            position: Some(LspPosition {
                line: 7,
                character: 11,
            }),
            context: None,
            text: None,
        };
        let json = serde_json::to_string(&request).expect("serialise");
        assert!(!json.contains("context"), "{json}");
        assert!(json.contains("\"line\":7"), "{json}");
        let parsed: LspRequest = serde_json::from_str(&json).expect("parse");
        assert_eq!(parsed, request);
    }

    #[test]
    fn an_edit_plan_round_trips() {
        let plan = LspEditPlanView {
            plan_id: "plan_0192f3c4-a5b6-7c8d-9e0f-a1b2c3d4e5f6".to_string(),
            title: "Rename `foo` to `bar`".to_string(),
            files: vec![LspPlannedFileView {
                path: RootRelativePath::parse("src/lib.rs").expect("path"),
                base_sha256: "0".repeat(64),
                edits: 2,
                changed: true,
            }],
            total_bytes: 42,
            refused: vec![LspRefusedFileView {
                path: "file:///etc/passwd".to_string(),
                reason: "outside_root".to_string(),
            }],
        };
        let json = serde_json::to_string(&plan).expect("serialise");
        let parsed: LspEditPlanView = serde_json::from_str(&json).expect("parse");
        assert_eq!(parsed, plan);
    }
}
