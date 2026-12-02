//! Document commands — the editor seam's shell hop (scaffold step 7).
//!
//! These are thin proxies to `/v1/documents/*` like `files_*` are to `/v1/files/*`: the shell
//! resolves no path, applies no policy and holds no editor state. The one shape difference is the
//! **save**: the webview sends the document text as a **raw IPC body** (`Uint8Array` →
//! `tauri::ipc::InvokeBody::Raw`) with the metadata in an `x-codedon-save-meta` header. That is the
//! step-7 research §3.4 decision: a JSON number-array for a 10 MB text costs an order of magnitude
//! more than a raw body, and the text is already UTF-8 bytes in the webview.
//!
//! The metadata header is `encodeURIComponent(JSON)`, because HTTP header values are restricted to
//! visible ASCII and a workspace path may contain anything (a CJK folder name is the normal case).
//! The shell percent-decodes it and re-validates every value through the contract's own newtypes —
//! the webview cannot express an absolute or traversing path even here.

use tauri::State;
use tauri::ipc::{InvokeBody, Request};

use codedon_api::{
    DocumentCloseRequest, DocumentCloseResponse, DocumentConvertRequest, DocumentConvertResponse,
    DocumentMergeRequest, DocumentMergeResponse, DocumentOpenQuery, DocumentOpenResponse,
    DocumentSaveRequest, DocumentSaveResponse, DocumentWindowQuery, DocumentWindowResponse,
};
use codedon_model::{BufferId, FileDigest, RootRelativePath, WorkspaceId};

use crate::commands::CommandResult;
use crate::commands::app::AppState;
use crate::error::ShellError;

/// The header carrying the percent-encoded JSON save metadata (see the module docs).
pub const SAVE_META_HEADER: &str = "x-codedon-save-meta";

/// The metadata half of a raw-body save (the text is the body).
///
/// `ts-rs`-generated so the webview wrapper is typed from Rust, not hand-written: the binding drift
/// gate covers it like every other command payload.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize, serde::Serialize, ts_rs::TS)]
#[ts(export)]
pub struct DocumentSaveMeta {
    /// The buffer id from `document_open`.
    pub document_id: String,
    /// The workspace id.
    pub workspace: String,
    /// The file, relative to the workspace root.
    pub path: String,
    /// The revision the client's base came from.
    #[ts(type = "number")]
    pub revision: u64,
    /// The encoding label to write.
    pub encoding: String,
    /// The BOM label to re-emit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bom: Option<String>,
    /// The surviving document's EOL run map.
    pub eol_map: String,
    /// The digest of the file bytes the client read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_digest: Option<String>,
    /// True when re-creating a file that no longer exists.
    #[serde(default)]
    pub create: bool,
}

/// Percent-decode an `encodeURIComponent` value (UTF-8).
///
/// Deliberately local and tiny: the shell needs one header decoded, and pulling a URL-decoding crate
/// for it would be a dependency the DAG does not need.
fn percent_decode(input: &str) -> Result<String, ShellError> {
    let bytes = input.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            if index + 2 >= bytes.len() {
                return Err(ShellError::invalid_argument(
                    "x-codedon-save-meta",
                    "truncated percent escape",
                ));
            }
            let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).map_err(|_| {
                ShellError::invalid_argument("x-codedon-save-meta", "percent escape is not ASCII")
            })?;
            let value = u8::from_str_radix(hex, 16).map_err(|_| {
                ShellError::invalid_argument("x-codedon-save-meta", "percent escape is not hex")
            })?;
            out.push(value);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).map_err(|_| {
        ShellError::invalid_argument("x-codedon-save-meta", "the decoded metadata is not UTF-8")
    })
}

/// Build the typed engine request from the header metadata and the raw text.
fn save_request(meta: &DocumentSaveMeta, text: String) -> Result<DocumentSaveRequest, ShellError> {
    let document_id = BufferId::parse(&meta.document_id)
        .map_err(|error| ShellError::invalid_argument("document_id", error.to_string()))?;
    let workspace = WorkspaceId::parse(&meta.workspace)
        .map_err(|error| ShellError::invalid_argument("workspace", error.to_string()))?;
    let path = RootRelativePath::parse(&meta.path)
        .map_err(|error| ShellError::invalid_argument("path", error.to_string()))?;
    let base_digest = match &meta.base_digest {
        None => None,
        Some(value) => Some(
            FileDigest::parse(value)
                .map_err(|error| ShellError::invalid_argument("base_digest", error.to_string()))?,
        ),
    };
    Ok(DocumentSaveRequest {
        document_id,
        workspace,
        path,
        revision: meta.revision,
        text,
        encoding: meta.encoding.clone(),
        bom: meta.bom.clone(),
        eol_map: meta.eol_map.clone(),
        base_digest,
        create: meta.create,
    })
}

/// `document_open` — read, decode and register one buffer.
#[tauri::command]
pub async fn document_open(
    state: State<'_, AppState>,
    query: DocumentOpenQuery,
) -> CommandResult<DocumentOpenResponse> {
    let client = state.client().await?;
    client
        .post_json("/v1/documents/open", &query)
        .await
        .map_err(ShellError::from)
}

/// `document_save` — the save/conflict protocol over a **raw** IPC body.
#[tauri::command]
pub async fn document_save(
    state: State<'_, AppState>,
    request: Request<'_>,
) -> CommandResult<DocumentSaveResponse> {
    // A save is a mutation: hold an activity lease so a supervisor restart cannot interrupt it.
    let _lease = state.supervisor().lease();
    let raw = match request.body() {
        InvokeBody::Raw(bytes) => bytes.clone(),
        InvokeBody::Json(_) => {
            return Err(ShellError::invalid_argument(
                "body",
                "document_save expects the text as a raw body (a string argument is not accepted: \
                 it would double the payload in JSON escaping)",
            ));
        }
    };
    let header = request
        .headers()
        .get(SAVE_META_HEADER)
        .ok_or_else(|| ShellError::invalid_argument(SAVE_META_HEADER, "the header is missing"))?;
    let header = header.to_str().map_err(|_| {
        ShellError::invalid_argument(SAVE_META_HEADER, "the header value is not ASCII")
    })?;
    let meta: DocumentSaveMeta = serde_json::from_str(&percent_decode(header)?)
        .map_err(|error| ShellError::invalid_argument(SAVE_META_HEADER, error.to_string()))?;
    let text = String::from_utf8(raw).map_err(|_| {
        ShellError::invalid_argument("body", "the raw save body is not valid UTF-8")
    })?;
    let request = save_request(&meta, text)?;
    let client = state.client().await?;
    client
        .put_json("/v1/documents/save", &request)
        .await
        .map_err(ShellError::from)
}

/// `document_close` — release the engine's per-buffer session.
#[tauri::command]
pub async fn document_close(
    state: State<'_, AppState>,
    request: DocumentCloseRequest,
) -> CommandResult<DocumentCloseResponse> {
    let client = state.client().await?;
    client
        .post_json("/v1/documents/close", &request)
        .await
        .map_err(ShellError::from)
}

/// `document_merge` — structured three-way merge regions.
#[tauri::command]
pub async fn document_merge(
    state: State<'_, AppState>,
    request: DocumentMergeRequest,
) -> CommandResult<DocumentMergeResponse> {
    let client = state.client().await?;
    client
        .post_json("/v1/documents/merge", &request)
        .await
        .map_err(ShellError::from)
}

/// `document_convert` — the explicit encoding conversion.
#[tauri::command]
pub async fn document_convert(
    state: State<'_, AppState>,
    request: DocumentConvertRequest,
) -> CommandResult<DocumentConvertResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/documents/convert", &request)
        .await
        .map_err(ShellError::from)
}

/// `document_window` — a bounded, line-aligned viewer window.
#[tauri::command]
pub async fn document_window(
    state: State<'_, AppState>,
    query: DocumentWindowQuery,
) -> CommandResult<DocumentWindowResponse> {
    let client = state.client().await?;
    let mut pairs = vec![
        (
            "workspace".to_string(),
            query.workspace.as_str().to_string(),
        ),
        ("path".to_string(), query.path.as_str().to_string()),
    ];
    if let Some(start_byte) = query.start_byte {
        pairs.push(("start_byte".to_string(), start_byte.to_string()));
    }
    client
        .get_json("/v1/documents/window", &pairs)
        .await
        .map_err(ShellError::from)
}

#[cfg(test)]
mod tests {
    use super::{DocumentSaveMeta, percent_decode, save_request};

    fn meta() -> DocumentSaveMeta {
        DocumentSaveMeta {
            document_id: "buf_0192f3c4a5b67c8d9e0fa1b2c3d4e5fb".to_string(),
            workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6".to_string(),
            path: "src/main.rs".to_string(),
            revision: 3,
            encoding: "utf-8".to_string(),
            bom: None,
            eol_map: "2:crlf".to_string(),
            base_digest: Some(
                "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08".to_string(),
            ),
            create: false,
        }
    }

    #[test]
    fn percent_decoding_round_trips_a_cjk_path() {
        let value = "src/\u{65e5}\u{672c}\u{8a9e}.rs";
        let encoded = "src%2F%E6%97%A5%E6%9C%AC%E8%AA%9E.rs";
        assert_eq!(percent_decode(encoded).expect("decode"), value);
        assert!(percent_decode("%E6%%").is_err());
        assert!(percent_decode("%GG").is_err());
        assert!(percent_decode("%2").is_err());
    }

    #[test]
    fn the_metadata_header_revalidates_every_contract_newtype() {
        let parsed = save_request(&meta(), "fn main() {}\n".to_string()).expect("request");
        assert_eq!(parsed.path.as_str(), "src/main.rs");
        assert_eq!(parsed.revision, 3);

        let mut bad = meta();
        bad.path = "../escape".to_string();
        assert!(save_request(&bad, String::new()).is_err());
        bad.path = "/etc/passwd".to_string();
        assert!(save_request(&bad, String::new()).is_err());
        bad.path = "src/main.rs".to_string();
        bad.workspace = "not-an-id".to_string();
        assert!(save_request(&bad, String::new()).is_err());
        bad.workspace = meta().workspace;
        bad.base_digest = Some("xyz".to_string());
        assert!(save_request(&bad, String::new()).is_err());
    }

    #[test]
    fn the_meta_serialises_to_the_header_shape() {
        let json = serde_json::to_string(&meta()).expect("json");
        assert!(json.contains("\"document_id\":\"buf_"));
        assert!(!json.contains("\"bom\""), "an absent BOM is omitted");
        let parsed: DocumentSaveMeta = serde_json::from_str(&json).expect("parse");
        assert_eq!(parsed, meta());
    }
}
