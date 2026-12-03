//! Library commands — thin proxies to `/v1/library/*` (phase B1).
//!
//! The engine owns the library consumer: this layer validates nothing about the data, resolves no
//! path and holds no catalog state. Reads are plain typed proxies; `library_copy` and
//! `library_licence_bundle` are mutations (activity lease, licence-gated by the engine), and
//! `library_verify` is the explicit long-running re-hash (lease + the engine's own in-flight guard).

use tauri::State;

use codedon_api::{
    LibraryAttributionResponse, LibraryBundlesResponse, LibraryClaimsResponse, LibraryContextQuery,
    LibraryContextResponse, LibraryCopyRequest, LibraryCopyResponse, LibraryEvidenceQuery,
    LibraryEvidenceResponse, LibraryExtraQuery, LibraryExtraResponse, LibraryExtrasResponse,
    LibraryFileQuery, LibraryFileResponse, LibraryFormatsQuery, LibraryFormatsResponse,
    LibraryLicenceBundleRequest, LibraryLicenceBundleResponse,
    LibraryRecordResponse, LibrarySearchQuery, LibrarySearchResponse, LibraryStatusResponse,
    LibraryVerifyResponse,
};

use crate::commands::CommandResult;
use crate::commands::app::AppState;
use crate::error::ShellError;

/// `library_status` — configured root, digest and the recorded counts.
#[tauri::command]
pub async fn library_status(state: State<'_, AppState>) -> CommandResult<LibraryStatusResponse> {
    let client = state.client().await?;
    client
        .get_json("/v1/library/status", &[])
        .await
        .map_err(ShellError::from)
}

/// `library_search` — the old ranker's page plus facets (server-side sort over the filtered set).
#[tauri::command]
pub async fn library_search(
    state: State<'_, AppState>,
    query: LibrarySearchQuery,
) -> CommandResult<LibrarySearchResponse> {
    let client = state.client().await?;
    let mut pairs: Vec<(String, String)> = Vec::new();
    if let Some(q) = query.q.as_deref().filter(|q| !q.is_empty()) {
        pairs.push(("q".to_string(), q.to_string()));
    }
    for (name, value) in [
        ("kind", query.kind.as_deref()),
        ("category", query.category.as_deref()),
        ("build", query.build.as_deref()),
        ("sort", query.sort.as_deref()),
    ] {
        if let Some(value) = value.filter(|value| !value.is_empty()) {
            pairs.push((name.to_string(), value.to_string()));
        }
    }
    if let Some(offset) = query.offset {
        pairs.push(("offset".to_string(), offset.to_string()));
    }
    if let Some(limit) = query.limit {
        pairs.push(("limit".to_string(), limit.to_string()));
    }
    client
        .get_json("/v1/library/entries", &pairs)
        .await
        .map_err(ShellError::from)
}

/// `library_record` — one record (the Details/Evidence tabs' read).
#[tauri::command]
pub async fn library_record(
    state: State<'_, AppState>,
    id: String,
) -> CommandResult<LibraryRecordResponse> {
    let client = state.client().await?;
    client
        .get_json(&format!("/v1/library/entries/{id}"), &[])
        .await
        .map_err(ShellError::from)
}

/// `library_file` — one payload text file (open-example doorway).
#[tauri::command]
pub async fn library_file(
    state: State<'_, AppState>,
    id: String,
    query: LibraryFileQuery,
) -> CommandResult<LibraryFileResponse> {
    let client = state.client().await?;
    let pairs = vec![("path".to_string(), query.path)];
    client
        .get_json(&format!("/v1/library/entries/{id}/file"), &pairs)
        .await
        .map_err(ShellError::from)
}

/// `library_context` — the paste-ready context pack.
#[tauri::command]
pub async fn library_context(
    state: State<'_, AppState>,
    id: String,
    query: LibraryContextQuery,
) -> CommandResult<LibraryContextResponse> {
    let client = state.client().await?;
    let mut pairs: Vec<(String, String)> = Vec::new();
    if let Some(max_bytes) = query.max_bytes {
        pairs.push(("max_bytes".to_string(), max_bytes.to_string()));
    }
    client
        .get_json(&format!("/v1/library/entries/{id}/context"), &pairs)
        .await
        .map_err(ShellError::from)
}

/// `library_evidence` — the compare/project tray's batch read.
#[tauri::command]
pub async fn library_evidence(
    state: State<'_, AppState>,
    query: LibraryEvidenceQuery,
) -> CommandResult<LibraryEvidenceResponse> {
    let client = state.client().await?;
    let mut pairs: Vec<(String, String)> = Vec::new();
    if let Some(ids) = query.ids {
        pairs.push(("ids".to_string(), ids));
    }
    client
        .get_json("/v1/library/evidence", &pairs)
        .await
        .map_err(ShellError::from)
}

/// `library_bundles` — the starter bundles.
#[tauri::command]
pub async fn library_bundles(state: State<'_, AppState>) -> CommandResult<LibraryBundlesResponse> {
    let client = state.client().await?;
    client
        .get_json("/v1/library/bundles", &[])
        .await
        .map_err(ShellError::from)
}

/// `library_formats` — the read/write matrix.
#[tauri::command]
pub async fn library_formats(
    state: State<'_, AppState>,
    query: LibraryFormatsQuery,
) -> CommandResult<LibraryFormatsResponse> {
    let client = state.client().await?;
    let mut pairs: Vec<(String, String)> = Vec::new();
    if let Some(q) = query.q.filter(|q| !q.is_empty()) {
        pairs.push(("q".to_string(), q));
    }
    client
        .get_json("/v1/library/formats", &pairs)
        .await
        .map_err(ShellError::from)
}

/// `library_claims` — the recorded claims ledger.
#[tauri::command]
pub async fn library_claims(state: State<'_, AppState>) -> CommandResult<LibraryClaimsResponse> {
    let client = state.client().await?;
    client
        .get_json("/v1/library/claims", &[])
        .await
        .map_err(ShellError::from)
}

/// `library_attribution` — repository rows, NOASSERTION notes and licence texts.
#[tauri::command]
pub async fn library_attribution(
    state: State<'_, AppState>,
) -> CommandResult<LibraryAttributionResponse> {
    let client = state.client().await?;
    client
        .get_json("/v1/library/attribution", &[])
        .await
        .map_err(ShellError::from)
}

/// `library_verify` — the explicit re-hash (reads the payload; never repairs it).
#[tauri::command]
pub async fn library_verify(state: State<'_, AppState>) -> CommandResult<LibraryVerifyResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/library/verify", &serde_json::json!({}))
        .await
        .map_err(ShellError::from)
}

/// `library_copy` — copy one payload into a trusted workspace (licence-gated by the engine).
#[tauri::command]
pub async fn library_copy(
    state: State<'_, AppState>,
    id: String,
    request: LibraryCopyRequest,
) -> CommandResult<LibraryCopyResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json(&format!("/v1/library/entries/{id}/copy"), &request)
        .await
        .map_err(ShellError::from)
}

/// `library_licence_bundle` — write the deterministic licence bundle into a workspace.
#[tauri::command]
pub async fn library_licence_bundle(
    state: State<'_, AppState>,
    request: LibraryLicenceBundleRequest,
) -> CommandResult<LibraryLicenceBundleResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/library/licence-bundle", &request)
        .await
        .map_err(ShellError::from)
}

/// `library_extras` — the seven generated extras indexes (unavailable ones included).
#[tauri::command]
pub async fn library_extras(state: State<'_, AppState>) -> CommandResult<LibraryExtrasResponse> {
    let client = state.client().await?;
    client
        .get_json("/v1/library/extras", &[])
        .await
        .map_err(ShellError::from)
}

/// `library_extra` — one extras index, filtered and paged.
#[tauri::command]
pub async fn library_extra(
    state: State<'_, AppState>,
    id: String,
    query: LibraryExtraQuery,
) -> CommandResult<LibraryExtraResponse> {
    let client = state.client().await?;
    let mut pairs: Vec<(String, String)> = Vec::new();
    if let Some(q) = query.q.filter(|q| !q.is_empty()) {
        pairs.push(("q".to_string(), q));
    }
    if let Some(offset) = query.offset {
        pairs.push(("offset".to_string(), offset.to_string()));
    }
    if let Some(limit) = query.limit {
        pairs.push(("limit".to_string(), limit.to_string()));
    }
    client
        .get_json(&format!("/v1/library/extras/{id}"), &pairs)
        .await
        .map_err(ShellError::from)
}
