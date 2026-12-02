//! `/v1/documents` — the editor's save/open/merge surface (contract schema revision 4).
//!
//! # Why this is not `/v1/files/read`
//!
//! Step 5's file routes are the *filesystem* contract: UTF-8 only, a 1 MiB/4 MiB read cap and a
//! 1 MiB write cap, no encoding concept. The editor needs different questions answered:
//!
//! - "open this file: what encoding is it, what are its line endings, is it lossy, may I save it,
//!   which large-file tier is it, and what are the bytes?" ([`DocumentOpenQuery`]);
//! - "save this decoded text back through the encoding/EOL decision the engine made"
//!   ([`DocumentSaveRequest`]);
//! - "merge the disk's version and the editor's version against the base you served"
//!   ([`DocumentMergeRequest`]);
//! - "stream a bounded window of a viewer-tier file" ([`DocumentWindowQuery`]).
//!
//! # The save/conflict protocol
//!
//! A save carries the buffer's `document_id`, the `revision` the client's base came from, the
//! `base_digest` it read, and the decoded `text` plus the encoding decision. The engine answers
//! either a normal [`DocumentSaveResponse`] or `file_conflict` (409) with
//! `details.kind ∈ {external, base, deleted}` — one existing code, a closed `kind`, and the disk/served
//! digests, so the UI can branch exhaustively without a growing error vocabulary. A merge result is a
//! **200 body**, not an error: conflicts are data the UI resolves.
//!
//! # What the shell does (and does not do)
//!
//! The webview never resolves a path and never encodes a byte: it sends decoded UTF-8 text to the
//! shell, the shell forwards it to the engine, and the engine makes every encoding/EOL/write decision
//! (architecture §4.1 E1/E7). The shell's `document_save` command carries the text as a **raw IPC
//! body** (`InvokeBody::Raw`), not a JSON string, with the metadata in headers — the step-7 research
//! §3.4 measurement is the reason (a JSON number-array costs ~10× a raw body).

use serde::{Deserialize, Serialize};

use codedon_model::{BufferId, FileDigest, FileEntry, RootRelativePath, WorkspaceId};

/// The document metadata the UI displays and the save path re-sends (wire `DocumentMeta`).
///
/// `encoding`/`bom`/`eol`/`tier` are the closed-string forms of the crate's own enums
/// (`utf-8`, `utf-16le`, `windows-1252`, …; `lf`/`crlf`/`cr`/`mixed`; `t1`/`t2`/`t3`). They are
/// strings on the wire because a legacy encoding label is dynamic by nature; the engine validates
/// every one of them against the encoding table when it is used, and an unknown value fails closed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentMeta {
    /// Canonical encoding label (`encoding_rs::Encoding::name()`).
    pub encoding: String,
    /// The BOM the file had, if any (`utf-8`, `utf-16le`, `utf-16be`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bom: Option<String>,
    /// `lf` | `crlf` | `cr` | `mixed`.
    pub eol: String,
    /// True when decoding had to replace malformed bytes: the buffer is read-only.
    pub lossy: bool,
    /// True when this buffer may be saved.
    pub writable: bool,
    /// `t1` (normal) | `t2` (degraded) | `t3` (read-only viewer).
    pub tier: String,
    /// Why the tier is not T1 (`large_bytes`, `many_lines`, `varying_eol`, `read_only_viewer`).
    pub tier_reasons: Vec<String>,
    /// Logical line count.
    pub line_count: u32,
    /// False only for the streamed viewer tier.
    pub line_index_ready: bool,
}

/// `POST /v1/documents/open` — open one document by workspace-relative path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentOpenQuery {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The file, relative to the root.
    pub path: RootRelativePath,
}

/// `POST /v1/documents/open` response.
///
/// `content` is the decoded **normalized** text (every terminator is `\n`; its UTF-16 length is
/// exactly the CodeMirror document length). `eol_map` is the RLE string that restores the original
/// terminators on save; the UI configures `EditorState.lineSeparator` from `line_separator` but the
/// map is the authority.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentOpenResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The opened file.
    pub path: RootRelativePath,
    /// The buffer id every later call names (stable across saves, gone on close).
    pub document_id: BufferId,
    /// The entry with the digest of the **file bytes**.
    pub entry: FileEntry,
    /// Encoding/EOL/tier/lossy metadata.
    pub meta: DocumentMeta,
    /// The decoded text (empty when `truncated`).
    pub content: String,
    /// The RLE EOL map (`"412:crlf,1:lf"`; empty for a terminator-free file).
    pub eol_map: String,
    /// The dominant terminator's CM6 `lineSeparator` value, when the file has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_separator: Option<String>,
    /// True only for the streamed viewer tier, whose content is fetched in windows.
    pub truncated: bool,
    /// The buffer revision these bytes belong to (send it back on save).
    pub revision: u64,
}

/// `PUT /v1/documents/save` — write the editor's decoded text through the engine's encoding decision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentSaveRequest {
    /// The buffer id from open.
    pub document_id: BufferId,
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The file, relative to the root.
    pub path: RootRelativePath,
    /// The revision the client's base came from.
    pub revision: u64,
    /// The decoded UTF-8 text, terminators normalized to `\n`.
    pub text: String,
    /// The encoding to write (`utf-8`, `utf-16le`, `utf-16be`, or a legacy label).
    pub encoding: String,
    /// The BOM to re-emit, if the file had one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bom: Option<String>,
    /// The surviving document's EOL run map.
    pub eol_map: String,
    /// The digest of the file bytes the client read; `None` is an explicitly labelled overwrite.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_digest: Option<FileDigest>,
    /// True when the client intends to re-create a file that no longer exists.
    #[serde(default)]
    pub create: bool,
}

/// `PUT /v1/documents/save` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentSaveResponse {
    /// The entry after the write (digest of the bytes actually written).
    pub entry: FileEntry,
    /// The metadata after the write (encoding/EOL unchanged; tier may have been re-classified).
    pub meta: DocumentMeta,
    /// The EOL map the write preserved.
    pub eol_map: String,
    /// True when the write created the file.
    pub created: bool,
    /// False when the bytes already equalled the file's bytes (mtime kept).
    pub changed: bool,
    /// The new buffer revision (the base for the next save).
    pub revision: u64,
}

/// A half-open line range in one merge input (`start` inclusive, `end` exclusive, 0-based).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineSpan {
    /// First line.
    pub start: u32,
    /// One past the last line.
    pub end: u32,
}

/// One resolved or unresolved merge region (the UI's accept/reject unit).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeRegion {
    /// `unchanged` | `ours` | `theirs` | `both` | `conflict`.
    pub resolution: String,
    /// The corresponding range in the common ancestor.
    pub base: LineSpan,
    /// The corresponding range in the editor's text.
    pub ours: LineSpan,
    /// The corresponding range in the disk's text.
    pub theirs: LineSpan,
    /// The editor's lines for this region, terminators included.
    pub ours_text: String,
    /// The disk's lines for this region.
    pub theirs_text: String,
    /// The ancestor's lines for this region.
    pub base_text: String,
    /// The lines this region contributes to a merged result (`None` for a conflict).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merged_text: Option<String>,
    /// True when the region is the honest coarse fallback.
    pub coarse: bool,
}

/// `POST /v1/documents/merge` — three-way merge of base (engine), ours (request) and theirs (disk).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentMergeRequest {
    /// The buffer id from open.
    pub document_id: BufferId,
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The file, relative to the root.
    pub path: RootRelativePath,
    /// The revision the client's base came from.
    pub revision: u64,
    /// The editor's current decoded text.
    pub ours: String,
}

/// `POST /v1/documents/merge` response — a **success** body even when `conflicted` is true.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentMergeResponse {
    /// True when at least one region needs the user.
    pub conflicted: bool,
    /// Number of unresolved regions.
    pub conflict_count: u32,
    /// True when the line cap or the time budget produced the coarse fallback.
    pub coarse: bool,
    /// Structured regions in document order.
    pub regions: Vec<MergeRegion>,
    /// The fully merged text when `conflicted` is false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merged_text: Option<String>,
    /// The base the engine merged against.
    pub base_digest: FileDigest,
    /// The disk version it merged with, when the file still exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theirs_digest: Option<FileDigest>,
    /// The merge budget in milliseconds.
    pub budget_ms: u64,
    /// The measured merge time in milliseconds.
    pub elapsed_ms: u64,
}

/// `POST /v1/documents/close` — release the engine's per-buffer session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentCloseRequest {
    /// The buffer id from open.
    pub document_id: BufferId,
}

/// `POST /v1/documents/close` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentCloseResponse {
    /// The buffer that was released.
    pub document_id: BufferId,
    /// False when the engine had already forgotten it (a harmless re-close).
    pub closed: bool,
}

/// `POST /v1/documents/convert` — the explicit "save as UTF-8" repair action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentConvertRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The file, relative to the root.
    pub path: RootRelativePath,
    /// The target encoding (`utf-8` is the repair).
    pub encoding: String,
    /// The target BOM.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bom: Option<String>,
    /// The digest the client expects; a conversion is still a conditional write.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_digest: Option<FileDigest>,
}

/// `POST /v1/documents/convert` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentConvertResponse {
    /// The entry after the conversion.
    pub entry: FileEntry,
    /// The metadata of the converted file.
    pub meta: DocumentMeta,
    /// The preserved EOL map.
    pub eol_map: String,
}

/// `GET /v1/documents/window` — a bounded, line-aligned window of a viewer-tier file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentWindowQuery {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The file, relative to the root.
    pub path: RootRelativePath,
    /// Byte offset to start at (0 = the beginning; the engine backs off to a line start).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_byte: Option<u64>,
}

/// `GET /v1/documents/window` response — decoded text for a byte window, line-aligned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentWindowResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The file.
    pub path: RootRelativePath,
    /// The byte offset the returned text starts at (line-aligned).
    pub start_byte: u64,
    /// The byte offset the next window should start at.
    pub next_byte: u64,
    /// True when this window reaches the end of the file.
    pub eof: bool,
    /// The decoded, normalized lines in this window.
    pub text: String,
    /// The 0-based line number the window starts at, when the engine could count it cheaply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_line: Option<u32>,
    /// How many complete lines the window contains.
    pub lines: u32,
    /// The document metadata (tier T3, read-only).
    pub meta: DocumentMeta,
    /// The entry (digest only when the window reached EOF).
    pub entry: FileEntry,
    /// True when the window stopped at the byte cap before the line cap.
    pub truncated: bool,
}
