//! Gap phase reposcrap commands — thin proxies to `/v1/repos/scrap*`.
//!
//! The engine owns every rule: `add` clones a real git URL into `<data>/reposcrap/<name>`, scan/
//! extract/refresh are durable native jobs (`job_get` polls them), the licence gate is the engine's,
//! and the context pack is bounded there. The shell never resolves a path, launches git or reads a
//! payload; it forwards typed arguments and returns the wire types.
//!
//! Mutating calls hold an activity lease so a supervisor restart cannot interrupt an in-flight
//! write. Reads are plain typed proxies.

use base64::Engine as _;
use tauri::State;

use codedon_api::{
    ReposcrapAddRequest, ReposcrapBookView, ReposcrapCheckResponse, ReposcrapContextQuery,
    ReposcrapContextResponse, ReposcrapDeleteResponse, ReposcrapExtractRequest,
    ReposcrapGetResponse, ReposcrapJobResponse, ReposcrapListResponse, ReposcrapRefreshRequest,
    ReposcrapRefreshResponse, ReposcrapSearchQuery, ReposcrapSearchResponse, ReposcrapWatchRequest,
};

use crate::commands::CommandResult;
use crate::commands::app::AppState;
use crate::commands::projects::ReportArtifact;
use crate::error::ShellError;

/// `reposcrap_list` — every scrapbook, newest first.
#[tauri::command]
pub async fn reposcrap_list(state: State<'_, AppState>) -> CommandResult<ReposcrapListResponse> {
    let client = state.client().await?;
    client
        .get_json("/v1/repos/scrap", &[])
        .await
        .map_err(ShellError::from)
}

/// `reposcrap_add` — clone a git URL shallowly and start the add job.
#[tauri::command]
pub async fn reposcrap_add(
    state: State<'_, AppState>,
    request: ReposcrapAddRequest,
) -> CommandResult<ReposcrapJobResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json("/v1/repos/scrap", &request)
        .await
        .map_err(ShellError::from)
}

/// `reposcrap_get` — one scrapbook plus its recorded candidates.
#[tauri::command]
pub async fn reposcrap_get(
    state: State<'_, AppState>,
    name: String,
) -> CommandResult<ReposcrapGetResponse> {
    let client = state.client().await?;
    client
        .get_json(&format!("/v1/repos/scrap/{name}"), &[])
        .await
        .map_err(ShellError::from)
}

/// `reposcrap_delete` — remove the scrapbook and its clone.
#[tauri::command]
pub async fn reposcrap_delete(
    state: State<'_, AppState>,
    name: String,
) -> CommandResult<ReposcrapDeleteResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .delete_json(&format!("/v1/repos/scrap/{name}"))
        .await
        .map_err(ShellError::from)
}

/// `reposcrap_scan` — static detection as a durable job.
#[tauri::command]
pub async fn reposcrap_scan(
    state: State<'_, AppState>,
    name: String,
) -> CommandResult<ReposcrapJobResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json(
            &format!("/v1/repos/scrap/{name}/scan"),
            &serde_json::json!({}),
        )
        .await
        .map_err(ShellError::from)
}

/// `reposcrap_extract` — the licence gate and the scrapbook write, as a job.
#[tauri::command]
pub async fn reposcrap_extract(
    state: State<'_, AppState>,
    name: String,
    request: ReposcrapExtractRequest,
) -> CommandResult<ReposcrapJobResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json(&format!("/v1/repos/scrap/{name}/extract"), &request)
        .await
        .map_err(ShellError::from)
}

/// `reposcrap_refresh` — a synchronous plan, then the apply job.
#[tauri::command]
pub async fn reposcrap_refresh(
    state: State<'_, AppState>,
    name: String,
    request: ReposcrapRefreshRequest,
) -> CommandResult<ReposcrapRefreshResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json(&format!("/v1/repos/scrap/{name}/refresh"), &request)
        .await
        .map_err(ShellError::from)
}

/// `reposcrap_reindex` — rebuild one book's persisted FTS5 index as a durable job.
#[tauri::command]
pub async fn reposcrap_reindex(
    state: State<'_, AppState>,
    name: String,
) -> CommandResult<ReposcrapJobResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json(
            &format!("/v1/repos/scrap/{name}/reindex"),
            &serde_json::json!({}),
        )
        .await
        .map_err(ShellError::from)
}

/// `reposcrap_check` — fetch and record whether a refresh would change anything.
#[tauri::command]
pub async fn reposcrap_check(
    state: State<'_, AppState>,
    name: String,
) -> CommandResult<ReposcrapCheckResponse> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json(
            &format!("/v1/repos/scrap/{name}/check"),
            &serde_json::json!({}),
        )
        .await
        .map_err(ShellError::from)
}

/// `reposcrap_watch` — persist the clone watcher's auto-refresh preference.
#[tauri::command]
pub async fn reposcrap_watch(
    state: State<'_, AppState>,
    name: String,
    request: ReposcrapWatchRequest,
) -> CommandResult<ReposcrapBookView> {
    let _lease = state.supervisor().lease();
    let client = state.client().await?;
    client
        .post_json(&format!("/v1/repos/scrap/{name}/watch"), &request)
        .await
        .map_err(ShellError::from)
}

/// `reposcrap_search` — code search across scrapbooks.
#[tauri::command]
pub async fn reposcrap_search(
    state: State<'_, AppState>,
    query: ReposcrapSearchQuery,
) -> CommandResult<ReposcrapSearchResponse> {
    let client = state.client().await?;
    let mut pairs: Vec<(String, String)> = Vec::new();
    if let Some(text) = query.q.filter(|value| !value.is_empty()) {
        pairs.push(("q".to_string(), text));
    }
    if let Some(book) = query.book.filter(|value| !value.is_empty()) {
        pairs.push(("book".to_string(), book));
    }
    if let Some(ext) = query.ext.filter(|value| !value.is_empty()) {
        pairs.push(("ext".to_string(), ext));
    }
    if let Some(limit) = query.limit {
        pairs.push(("limit".to_string(), limit.to_string()));
    }
    if let Some(mode) = query.mode.filter(|value| !value.is_empty()) {
        pairs.push(("mode".to_string(), mode));
    }
    if query.rebuild {
        pairs.push(("rebuild".to_string(), "true".to_string()));
    }
    client
        .get_json("/v1/repos/scrap/search", &pairs)
        .await
        .map_err(ShellError::from)
}

/// `reposcrap_context` — one bounded context pack.
#[tauri::command]
pub async fn reposcrap_context(
    state: State<'_, AppState>,
    name: String,
    id: String,
    query: ReposcrapContextQuery,
) -> CommandResult<ReposcrapContextResponse> {
    let client = state.client().await?;
    let mut pairs: Vec<(String, String)> = Vec::new();
    if let Some(max_bytes) = query.max_bytes {
        pairs.push(("max_bytes".to_string(), max_bytes.to_string()));
    }
    client
        .get_json(&format!("/v1/repos/scrap/{name}/context/{id}"), &pairs)
        .await
        .map_err(ShellError::from)
}

/// `reposcrap_report` — the report as a real download (Markdown or the in-process PDF).
#[tauri::command]
pub async fn reposcrap_report(
    state: State<'_, AppState>,
    name: String,
    format: String,
) -> CommandResult<ReportArtifact> {
    let extension = match format.as_str() {
        "pdf" => "pdf",
        "md" | "markdown" => "md",
        other => {
            return Err(ShellError::invalid_argument(
                "format",
                format!("expected \"pdf\" or \"md\", got {other:?}"),
            ));
        }
    };
    let client = state.client().await?;
    let (bytes, content_type, etag) = client
        .get_bytes(&format!("/v1/repos/scrap/{name}/report.{extension}"))
        .await?;
    let sha256 = match etag.as_deref().map(|value| value.trim_matches('"')) {
        Some(digest)
            if digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit()) =>
        {
            digest.to_ascii_lowercase()
        }
        _ => {
            use sha2::{Digest as _, Sha256};
            let mut hasher = Sha256::new();
            hasher.update(&bytes);
            hex::encode(hasher.finalize())
        }
    };
    Ok(ReportArtifact {
        file_name: format!("{name}-REPORT.{extension}"),
        content_type: content_type.unwrap_or_else(|| {
            if extension == "pdf" {
                "application/pdf".to_string()
            } else {
                "text/markdown; charset=utf-8".to_string()
            }
        }),
        bytes: u64::try_from(bytes.len()).unwrap_or(u64::MAX),
        sha256,
        data_base64: base64::engine::general_purpose::STANDARD.encode(&bytes),
    })
}
