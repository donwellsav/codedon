//! `/v1/documents` handlers — the editor seam (contract schema revision 4, scaffold step 7).
//!
//! | route | handler | what it does |
//! | --- | --- | --- |
//! | `POST /v1/documents/open` | [`open`] | stat → read → decode → session registry → metadata |
//! | `PUT /v1/documents/save` | [`save`] | decide → encode → verify → atomic write → rebase |
//! | `POST /v1/documents/merge` | [`merge`] | disk + session base + request ours → structured regions |
//! | `POST /v1/documents/close` | [`close`] | release the session |
//! | `POST /v1/documents/convert` | [`convert`] | explicit encoding change (the "save as UTF-8" repair) |
//! | `GET /v1/documents/window` | [`window`] | bounded, line-aligned window for the T3 viewer |
//!
//! Every handler runs its filesystem work on the blocking pool (the step-3 body deadline and the
//! route's request allowance bound how many can be in flight), and every refusal goes through
//! [`crate::http::error`] so the shell parses one envelope.

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use codedon_api::{
    DocumentCloseRequest, DocumentCloseResponse, DocumentConvertRequest, DocumentConvertResponse,
    DocumentMergeRequest, DocumentMergeResponse, DocumentMeta, DocumentOpenQuery,
    DocumentOpenResponse, DocumentSaveRequest, DocumentSaveResponse, DocumentWindowQuery,
    DocumentWindowResponse, ErrorCode, LineSpan, MergeRegion,
};
use codedon_core::{CoreError, FileStamp as CoreStamp};
use codedon_document::{
    Bom, DocumentText, EncodingKind, EolMap, FileStamp, MergeOutcome, SaveDecision, SaveRequest,
    SessionBase, T2_MAX_BYTES, T3_WINDOW_BYTES, decide, encoding, merge3,
};
use codedon_model::{FileDigest, FileKind};

use crate::documents::DocumentSession;
use crate::http::AppState;
use crate::http::error;
use crate::http::extract::{ApiJson, ApiQuery};

/// `POST /v1/documents/open`.
pub const DOCUMENT_OPEN_PATH: &str = "/v1/documents/open";
/// `PUT /v1/documents/save`.
pub const DOCUMENT_SAVE_PATH: &str = "/v1/documents/save";
/// `POST /v1/documents/merge`.
pub const DOCUMENT_MERGE_PATH: &str = "/v1/documents/merge";
/// `POST /v1/documents/close`.
pub const DOCUMENT_CLOSE_PATH: &str = "/v1/documents/close";
/// `POST /v1/documents/convert`.
pub const DOCUMENT_CONVERT_PATH: &str = "/v1/documents/convert";
/// `GET /v1/documents/window`.
pub const DOCUMENT_WINDOW_PATH: &str = "/v1/documents/window";

// ── helpers ───────────────────────────────────────────────────────────────────────────────────

/// Run one blocking document operation and flatten the join error.
async fn run_blocking<F>(work: F) -> Result<Response, Response>
where
    F: FnOnce() -> Result<Response, Response> + Send + 'static,
{
    match tokio::task::spawn_blocking(work).await {
        Ok(result) => result,
        Err(join_error) => {
            tracing::error!(error = %join_error, "documents.worker_join_failed");
            Err(error::error_response(
                ErrorCode::Internal,
                "the document worker did not finish cleanly",
            ))
        }
    }
}

/// Map a `codedon-document` refusal onto the wire envelope (`details` carries the offset).
fn document_error(error_value: &codedon_document::DocumentError) -> Response {
    let code = ErrorCode::parse(error_value.wire_code()).unwrap_or(ErrorCode::Internal);
    let mut details: BTreeMap<String, serde_json::Value> = BTreeMap::new();
    match error_value {
        codedon_document::DocumentError::Unmappable {
            encoding,
            offset,
            character,
        } => {
            details.insert("encoding".to_string(), serde_json::json!(encoding));
            details.insert("offset".to_string(), serde_json::json!(offset));
            details.insert(
                "character".to_string(),
                serde_json::json!(character.to_string()),
            );
        }
        codedon_document::DocumentError::InvalidUtf16 { offset, length }
        | codedon_document::DocumentError::InvalidByteOffset { offset, length } => {
            details.insert("offset".to_string(), serde_json::json!(offset));
            details.insert("length".to_string(), serde_json::json!(length));
        }
        codedon_document::DocumentError::SurrogateSplit { line, utf16_col } => {
            details.insert("line".to_string(), serde_json::json!(line));
            details.insert("utf16_col".to_string(), serde_json::json!(utf16_col));
        }
        codedon_document::DocumentError::TierExceeded { size, limit } => {
            details.insert("size".to_string(), serde_json::json!(size));
            details.insert("limit".to_string(), serde_json::json!(limit));
        }
        codedon_document::DocumentError::EolMismatch { expected, found } => {
            details.insert(
                "expected_terminators".to_string(),
                serde_json::json!(expected),
            );
            details.insert("found_terminators".to_string(), serde_json::json!(found));
        }
        codedon_document::DocumentError::Utf16WithoutBom => {
            details.insert("hint".to_string(), serde_json::json!("utf-16-without-bom"));
        }
        codedon_document::DocumentError::RoundTripMismatch { encoding, offset } => {
            details.insert("encoding".to_string(), serde_json::json!(encoding));
            details.insert("offset".to_string(), serde_json::json!(offset));
        }
        _ => {}
    }
    error::error_response_details(code, error_value.to_string(), details)
}

/// Map a core error from the document routes: an over-cap open is `file_tier_exceeded`, not
/// `file_too_large` (the tier cap is a product promise, not a request limit).
fn core_error(error_value: CoreError) -> Response {
    match &error_value {
        CoreError::TooLarge { size, limit } => {
            let mut details = BTreeMap::new();
            details.insert("size".to_string(), serde_json::json!(size));
            details.insert("limit".to_string(), serde_json::json!(limit));
            error::error_response_details(
                ErrorCode::FileTierExceeded,
                format!("the file is {size} bytes, above the {limit}-byte document cap"),
                details,
            )
        }
        _ => error::core_error(error_value),
    }
}

/// The core stamp → the document crate's stamp.
fn document_stamp(stamp: &CoreStamp) -> FileStamp {
    FileStamp {
        size: stamp.size,
        modified_ms: stamp.modified_ms,
        digest: stamp.digest.clone(),
    }
}

/// The wire metadata for an open document.
fn document_meta(document: &DocumentText) -> DocumentMeta {
    let meta = document.meta();
    let mut reasons: Vec<String> = meta
        .tier_reasons
        .iter()
        .map(|reason| reason.label().to_string())
        .collect();
    reasons.sort();
    reasons.dedup();
    DocumentMeta {
        encoding: meta.encoding.label().to_string(),
        bom: meta.bom.map(|bom| bom.label().to_string()),
        eol: meta.eol.label().to_string(),
        lossy: meta.lossy,
        writable: meta.writable,
        tier: meta.tier.label().to_string(),
        tier_reasons: reasons,
        line_count: meta.line_count,
        line_index_ready: meta.line_index_ready,
    }
}

/// A conflict envelope: the existing `file_conflict` code with the closed `kind` detail.
fn conflict_response(conflict: &codedon_document::Conflict) -> Response {
    let mut details: BTreeMap<String, serde_json::Value> = BTreeMap::new();
    details.insert("kind".to_string(), serde_json::json!(conflict.kind.label()));
    details.insert(
        "disk_digest".to_string(),
        serde_json::json!(conflict.disk.as_ref().map(|disk| disk.digest.as_str())),
    );
    details.insert(
        "disk_mtime".to_string(),
        serde_json::json!(conflict.disk.as_ref().and_then(|disk| disk.modified_ms)),
    );
    details.insert(
        "served_digest".to_string(),
        serde_json::json!(conflict.served_digest.as_ref().map(FileDigest::as_str)),
    );
    error::error_response_details(
        ErrorCode::FileConflict,
        format!(
            "the file changed in a way this save cannot silently replace ({})",
            conflict.kind.label()
        ),
        details,
    )
}

/// The base the save decision compares against.
fn session_base(session: &DocumentSession) -> SessionBase {
    SessionBase {
        revision: session.revision,
        base: session.base.clone(),
    }
}

/// Parse the encoding/bom/eol decision a save request carries, failing closed on unknown labels.
///
/// The EOL map is **adapted** to the request's text: the editor sends the map it opened with, and
/// growing or shrinking the text grows or truncates the map (new lines use the dominant terminator).
/// That is what makes an unedited save byte-identical while an edited save still preserves the
/// original line endings of the lines that existed.
fn parse_encoding_decision(
    encoding_label: &str,
    bom_label: Option<&str>,
    eol_map: &str,
    text: &str,
) -> Result<(EncodingKind, Option<Bom>, EolMap), Response> {
    let encoding = EncodingKind::parse(encoding_label).ok_or_else(|| {
        error::error_response(
            ErrorCode::FileEncodingUnsupported,
            format!("`{encoding_label}` is not an encoding this engine can write"),
        )
    })?;
    let bom = match bom_label {
        None => None,
        Some(label) => Some(Bom::parse(label).ok_or_else(|| {
            error::error_response(
                ErrorCode::InvalidRequest,
                format!("`{label}` is not a valid BOM label"),
            )
        })?),
    };
    let eol = EolMap::parse_wire(eol_map).map_err(|error_value| document_error(&error_value))?;
    let eol = eol
        .adapt(text)
        .map_err(|error_value| document_error(&error_value))?;
    Ok((encoding, bom, eol))
}

fn workspace_path_mismatch() -> Response {
    error::error_response(
        ErrorCode::InvalidRequest,
        "the save/merge request's workspace and path do not match the open session",
    )
}

// ── handlers ─────────────────────────────────────────────────────────────────────────────────

/// `POST /v1/documents/open` — read, decode and register one buffer.
pub async fn open(
    State(state): State<Arc<AppState>>,
    ApiJson(query): ApiJson<DocumentOpenQuery>,
) -> Response {
    let recent_workspace = query.workspace.clone();
    let recent_path = query.path.clone();
    let core = Arc::clone(&state.core);
    let registry = Arc::clone(&state.documents);
    let work = move || -> Result<Response, Response> {
        let started = std::time::Instant::now();
        let entry = core
            .stat(&query.workspace, &query.path)
            .map_err(core_error)?;
        if entry.kind != FileKind::File {
            return Err(error::error_response(
                ErrorCode::FileIsDirectory,
                "the path is not a regular file",
            ));
        }
        let size = entry.meta.size;

        // T3: above the T2 cap. Never read the whole file; the viewer streams windows. The metadata
        // comes from the first window, which is enough to choose a decoder (and a boundary split is
        // reported as lossy, the honest answer).
        if size > T2_MAX_BYTES {
            let window = core
                .read_window(&query.workspace, &query.path, 0, T3_WINDOW_BYTES)
                .map_err(core_error)?;
            let detected = encoding::detect(&window.bytes)
                .map_err(|error_value| document_error(&error_value))?;
            let mut reasons: Vec<String> =
                vec!["large_bytes".to_string(), "read_only_viewer".to_string()];
            reasons.sort();
            let meta = DocumentMeta {
                encoding: detected.encoding.label().to_string(),
                bom: detected.bom.map(|bom| bom.label().to_string()),
                eol: detected.eol.kind().label().to_string(),
                lossy: detected.lossy,
                writable: false,
                tier: "t3".to_string(),
                tier_reasons: reasons,
                line_count: 0,
                line_index_ready: false,
            };
            tracing::info!(
                workspace = %query.workspace,
                path = %query.path,
                size,
                elapsed_ms = started.elapsed().as_millis() as u64,
                "documents.opened_viewer"
            );
            return Ok(error::json_response(
                StatusCode::OK,
                &DocumentOpenResponse {
                    workspace: query.workspace,
                    path: query.path,
                    document_id: codedon_model::BufferId::mint(),
                    entry,
                    meta,
                    content: String::new(),
                    eol_map: detected.eol.encode_wire(),
                    line_separator: detected.eol.dominant().map(|eol| eol.as_str().to_string()),
                    truncated: true,
                    revision: 0,
                },
            ));
        }

        let read = core
            .read_document(&query.workspace, &query.path, T2_MAX_BYTES)
            .map_err(core_error)?;
        let stamp = FileStamp {
            size: read.size,
            modified_ms: entry
                .meta
                .modified
                .map(codedon_model::Timestamp::as_unix_millis),
            digest: read.entry.meta.digest.clone().ok_or_else(|| {
                error::error_response(ErrorCode::Internal, "the read had no digest")
            })?,
        };
        let document = DocumentText::open(&read.bytes, Some(stamp.clone()))
            .map_err(|error_value| document_error(&error_value))?;
        let document_id = document.id().clone();
        let eol_map = document.eol().encode_wire();
        let revision = 1;
        registry.insert(DocumentSession {
            id: document_id.clone(),
            workspace: query.workspace.clone(),
            path: query.path.clone(),
            revision,
            base: stamp,
            base_text: document.text().to_string(),
            eol_map: eol_map.clone(),
            encoding: document.meta().encoding.label().to_string(),
            bom: document.meta().bom.map(|bom| bom.label().to_string()),
            writable: document.meta().writable,
        });
        let meta = document_meta(&document);
        let line_separator = document.line_separator().map(str::to_string);
        let content = document.text().to_string();
        tracing::info!(
            workspace = %query.workspace,
            path = %query.path,
            size,
            tier = meta.tier.as_str(),
            lossy = meta.lossy,
            elapsed_ms = started.elapsed().as_millis() as u64,
            "documents.opened"
        );
        Ok(error::json_response(
            StatusCode::OK,
            &DocumentOpenResponse {
                workspace: query.workspace,
                path: query.path,
                document_id,
                entry: read.entry,
                meta,
                content,
                eol_map,
                line_separator,
                truncated: false,
                revision,
            },
        ))
    };
    let response = match run_blocking(work).await {
        Ok(response) | Err(response) => response,
    };
    // The recency feed's write half (schema revision 13): a successful open records the file so
    // `GET /v1/recent/files`, quick open and Home can list it. A write failure never fails the open.
    if response.status().is_success()
        && let Some(writer) = state.writer.clone()
        && let Ok(opened_at) = crate::http::registry::now_timestamp()
    {
        let record = codedon_storage::write::RecentFileRecord {
            workspace_id: recent_workspace,
            path: recent_path,
            opened_at,
        };
        if let Err(error) = writer
            .execute(codedon_storage::Write::RecordRecentFile(record))
            .await
        {
            tracing::warn!(code = error.code(), "documents.recent_write_failed");
        }
    }
    response
}

/// `PUT /v1/documents/save` — the save/conflict protocol.
pub async fn save(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<DocumentSaveRequest>,
) -> Response {
    let core = Arc::clone(&state.core);
    let registry = Arc::clone(&state.documents);
    let work = move || -> Result<Response, Response> {
        let started = std::time::Instant::now();
        let Some(session) = registry.get(&request.document_id) else {
            // No session (engine restart, eviction): the honest answer is "re-read", i.e. a base
            // conflict — never a write against a base the engine cannot verify.
            return Err(conflict_response(&codedon_document::Conflict {
                kind: codedon_document::ConflictKind::Base,
                disk: None,
                served_digest: None,
            }));
        };
        if session.workspace != request.workspace || session.path != request.path {
            return Err(workspace_path_mismatch());
        }
        if !session.writable {
            let mut details: BTreeMap<String, serde_json::Value> = BTreeMap::new();
            details.insert("lossy".to_string(), serde_json::json!(true));
            return Err(error::error_response_details(
                ErrorCode::FileEncodingUnsupported,
                "this buffer was opened lossily (the file has bytes the engine could not decode) and \
                 is read-only; convert it to UTF-8 first",
                details,
            ));
        }
        let disk = core
            .file_stamp(&request.workspace, &request.path)
            .map_err(core_error)?
            .as_ref()
            .map(document_stamp);
        let decision = decide(
            Some(&session_base(&session)),
            &SaveRequest {
                revision: request.revision,
                base_digest: request.base_digest.clone(),
                create: request.create,
            },
            disk.as_ref(),
        );
        if let SaveDecision::Conflict(conflict) = decision {
            tracing::info!(
                document = %request.document_id,
                kind = conflict.kind.label(),
                "documents.save_conflict"
            );
            return Err(conflict_response(&conflict));
        }

        let (encoding, bom, eol) = parse_encoding_decision(
            &request.encoding,
            request.bom.as_deref(),
            &request.eol_map,
            &request.text,
        )?;
        // Encode + verify (an unmappable character or a round-trip mismatch refuses the save).
        let bytes = encoding::encode(&request.text, &eol, encoding, bom)
            .map_err(|error_value| document_error(&error_value))?;
        codedon_document::ensure_writable_size(u64::try_from(bytes.len()).unwrap_or(u64::MAX))
            .map_err(|error_value| document_error(&error_value))?;

        let written = core
            .write_document(
                &request.workspace,
                &request.path,
                &bytes,
                request.base_digest.as_ref(),
                request.create,
                codedon_document::MAX_DOCUMENT_BYTES,
            )
            .map_err(|error_value| {
                if matches!(error_value, CoreError::TooLarge { .. }) {
                    core_error(error_value)
                } else if matches!(error_value, CoreError::DigestConflict { .. }) {
                    // A concurrent out-of-band write slipped between the stamp and the lock.
                    conflict_response(&codedon_document::Conflict {
                        kind: codedon_document::ConflictKind::External,
                        disk: None,
                        served_digest: Some(session.base.digest.clone()),
                    })
                } else {
                    core_error(error_value)
                }
            })?;

        let new_stamp = FileStamp {
            size: bytes.len() as u64,
            modified_ms: written
                .entry
                .meta
                .modified
                .map(codedon_model::Timestamp::as_unix_millis),
            digest: written.entry.meta.digest.clone().ok_or_else(|| {
                error::error_response(ErrorCode::Internal, "the write had no digest")
            })?,
        };
        // Re-open the bytes we just wrote so the returned metadata is derived from the file, not
        // from the request (a decoded-and-reencoded legacy save is verified, not assumed).
        let document = DocumentText::open(&bytes, Some(new_stamp.clone()))
            .map_err(|error_value| document_error(&error_value))?;
        let meta = document_meta(&document);
        let revision = registry
            .rebase(
                &request.document_id,
                new_stamp,
                document.text().to_string(),
                document.eol().encode_wire(),
            )
            .unwrap_or(request.revision.saturating_add(1));
        tracing::info!(
            document = %request.document_id,
            path = %request.path,
            bytes = bytes.len() as u64,
            created = written.created,
            changed = written.changed,
            elapsed_ms = started.elapsed().as_millis() as u64,
            "documents.saved"
        );
        Ok(error::json_response(
            StatusCode::OK,
            &DocumentSaveResponse {
                entry: written.entry,
                meta,
                eol_map: document.eol().encode_wire(),
                created: written.created,
                changed: written.changed,
                revision,
            },
        ))
    };
    match run_blocking(work).await {
        Ok(response) | Err(response) => response,
    }
}

/// `POST /v1/documents/merge` — structured three-way merge regions.
pub async fn merge(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<DocumentMergeRequest>,
) -> Response {
    let core = Arc::clone(&state.core);
    let registry = Arc::clone(&state.documents);
    let work = move || -> Result<Response, Response> {
        let started = std::time::Instant::now();
        let Some(session) = registry.get(&request.document_id) else {
            return Err(error::error_response(
                ErrorCode::FileNotFound,
                "no open document with that id; re-open the file and retry the merge",
            ));
        };
        if session.workspace != request.workspace || session.path != request.path {
            return Err(workspace_path_mismatch());
        }
        if session.revision != request.revision {
            return Err(conflict_response(&codedon_document::Conflict {
                kind: codedon_document::ConflictKind::Base,
                disk: None,
                served_digest: Some(session.base.digest.clone()),
            }));
        }
        let read = match core.read_document(&request.workspace, &request.path, T2_MAX_BYTES) {
            Ok(read) => read,
            Err(CoreError::NotFound { .. }) => {
                return Err(conflict_response(&codedon_document::Conflict {
                    kind: codedon_document::ConflictKind::Deleted,
                    disk: None,
                    served_digest: Some(session.base.digest.clone()),
                }));
            }
            Err(other) => return Err(core_error(other)),
        };
        let theirs = DocumentText::open(&read.bytes, None)
            .map_err(|error_value| document_error(&error_value))?;
        let outcome: MergeOutcome = merge3(&session.base_text, &request.ours, theirs.text())
            .map_err(|error_value| document_error(&error_value))?;
        let regions: Vec<MergeRegion> = outcome
            .regions
            .iter()
            .map(|region| MergeRegion {
                resolution: region.resolution.label().to_string(),
                base: LineSpan {
                    start: region.base.start,
                    end: region.base.end,
                },
                ours: LineSpan {
                    start: region.ours.start,
                    end: region.ours.end,
                },
                theirs: LineSpan {
                    start: region.theirs.start,
                    end: region.theirs.end,
                },
                ours_text: region.ours_text.clone(),
                theirs_text: region.theirs_text.clone(),
                base_text: region.base_text.clone(),
                merged_text: region.merged_text.clone(),
                coarse: region.coarse,
            })
            .collect();
        let theirs_digest = read.entry.meta.digest.clone();
        tracing::info!(
            document = %request.document_id,
            conflicts = outcome.conflict_count as u64,
            coarse = outcome.coarse,
            elapsed_ms = started.elapsed().as_millis() as u64,
            "documents.merged"
        );
        Ok(error::json_response(
            StatusCode::OK,
            &DocumentMergeResponse {
                conflicted: outcome.conflicted,
                conflict_count: u32::try_from(outcome.conflict_count).unwrap_or(u32::MAX),
                coarse: outcome.coarse,
                regions,
                merged_text: outcome.merged_text,
                base_digest: session.base.digest.clone(),
                theirs_digest,
                budget_ms: outcome.budget_ms,
                elapsed_ms: outcome.elapsed_ms,
            },
        ))
    };
    match run_blocking(work).await {
        Ok(response) | Err(response) => response,
    }
}

/// `POST /v1/documents/close` — release the per-buffer session.
pub async fn close(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<DocumentCloseRequest>,
) -> Response {
    let closed = state.documents.remove(&request.document_id);
    error::json_response(
        StatusCode::OK,
        &DocumentCloseResponse {
            document_id: request.document_id,
            closed,
        },
    )
}

/// `POST /v1/documents/convert` — the explicit encoding conversion.
pub async fn convert(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<DocumentConvertRequest>,
) -> Response {
    let core = Arc::clone(&state.core);
    let work = move || -> Result<Response, Response> {
        let read = core
            .read_document(&request.workspace, &request.path, T2_MAX_BYTES)
            .map_err(core_error)?;
        let document = DocumentText::open(&read.bytes, None)
            .map_err(|error_value| document_error(&error_value))?;
        let encoding = EncodingKind::parse(&request.encoding).ok_or_else(|| {
            error::error_response(
                ErrorCode::FileEncodingUnsupported,
                format!(
                    "`{}` is not an encoding this engine can write",
                    request.encoding
                ),
            )
        })?;
        let bom = match request.bom.as_deref() {
            None => None,
            Some(label) => Some(Bom::parse(label).ok_or_else(|| {
                error::error_response(
                    ErrorCode::InvalidRequest,
                    format!("`{label}` is not a valid BOM label"),
                )
            })?),
        };
        let (_converted, bytes) = document
            .convert(encoding, bom)
            .map_err(|error_value| document_error(&error_value))?;
        let written = core
            .write_document(
                &request.workspace,
                &request.path,
                &bytes,
                request.base_digest.as_ref(),
                false,
                codedon_document::MAX_DOCUMENT_BYTES,
            )
            .map_err(core_error)?;
        let reopened =
            DocumentText::open(&bytes, None).map_err(|error_value| document_error(&error_value))?;
        Ok(error::json_response(
            StatusCode::OK,
            &DocumentConvertResponse {
                entry: written.entry,
                meta: document_meta(&reopened),
                eol_map: reopened.eol().encode_wire(),
            },
        ))
    };
    match run_blocking(work).await {
        Ok(response) | Err(response) => response,
    }
}

/// `GET /v1/documents/window` — a bounded, line-aligned window of a viewer-tier file.
pub async fn window(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<DocumentWindowQuery>,
) -> Response {
    let core = Arc::clone(&state.core);
    let work = move || -> Result<Response, Response> {
        let entry = core
            .stat(&query.workspace, &query.path)
            .map_err(core_error)?;
        if entry.kind != FileKind::File {
            return Err(error::error_response(
                ErrorCode::FileIsDirectory,
                "the path is not a regular file",
            ));
        }
        let start_byte = query.start_byte.unwrap_or(0);
        let window = core
            .read_window(&query.workspace, &query.path, start_byte, T3_WINDOW_BYTES)
            .map_err(core_error)?;
        // The window is line-aligned at its start and end, so a UTF-8 boundary is preserved. When a
        // single line is longer than the window, trim to the last complete character so the viewer
        // never shows a replacement character it could avoid.
        let (text, consumed) = match std::str::from_utf8(&window.bytes) {
            Ok(text) => (text.to_string(), window.bytes.len()),
            Err(utf8_error) => {
                let valid = utf8_error.valid_up_to();
                if valid == 0 {
                    return Err(error::error_response(
                        ErrorCode::FileEncodingUnsupported,
                        "the windowed viewer serves UTF-8 files; open this file with the desktop \
                         editor encoding support instead",
                    ));
                }
                (
                    std::str::from_utf8(&window.bytes[..valid])
                        .map_err(|error_value| {
                            error::error_response(
                                ErrorCode::Internal,
                                format!("the validated UTF-8 prefix did not decode: {error_value}"),
                            )
                        })?
                        .to_string(),
                    valid,
                )
            }
        };
        let lines_in_window =
            u32::try_from(text.bytes().filter(|byte| *byte == b'\n').count()).unwrap_or(u32::MAX);
        let next_byte = start_byte
            .saturating_add(u64::try_from(consumed).unwrap_or(0))
            .min(window.size);
        let eof = next_byte >= window.size;
        let meta = DocumentMeta {
            encoding: "utf-8".to_string(),
            bom: None,
            eol: "lf".to_string(),
            lossy: false,
            writable: false,
            tier: "t3".to_string(),
            tier_reasons: vec!["large_bytes".to_string(), "read_only_viewer".to_string()],
            line_count: 0,
            line_index_ready: false,
        };
        let mut entry = entry;
        if eof {
            // The digest is only meaningful for a complete read.
            entry.meta.digest = None;
        }
        Ok(error::json_response(
            StatusCode::OK,
            &DocumentWindowResponse {
                workspace: query.workspace,
                path: query.path,
                start_byte,
                next_byte,
                eof,
                text,
                start_line: if start_byte == 0 { Some(0) } else { None },
                lines: lines_in_window,
                meta,
                entry,
                truncated: !eof,
            },
        ))
    };
    match run_blocking(work).await {
        Ok(response) | Err(response) => response,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DOCUMENT_CLOSE_PATH, DOCUMENT_CONVERT_PATH, DOCUMENT_MERGE_PATH, DOCUMENT_OPEN_PATH,
        DOCUMENT_SAVE_PATH, DOCUMENT_WINDOW_PATH,
    };
    use codedon_api::ROUTES;

    #[test]
    fn every_document_handler_is_in_the_contract_table() {
        for (method, path) in [
            ("POST", DOCUMENT_OPEN_PATH),
            ("PUT", DOCUMENT_SAVE_PATH),
            ("POST", DOCUMENT_MERGE_PATH),
            ("POST", DOCUMENT_CLOSE_PATH),
            ("POST", DOCUMENT_CONVERT_PATH),
            ("GET", DOCUMENT_WINDOW_PATH),
        ] {
            assert!(
                ROUTES
                    .iter()
                    .any(|route| route.path == path && route.method.as_str() == method),
                "{method} {path} is missing from the contract route table"
            );
        }
    }
}
