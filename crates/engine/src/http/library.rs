//! `/v1/library/*` handlers: thin wrappers over [`crate::library::LibraryRuntime`].
//!
//! Reads never write the library root. The two write routes resolve their target under a
//! **registered, trusted workspace** before any byte is written (the library crate's copy/bundle
//! code then writes only there). Verification and report rendering run on the blocking pool; both
//! are explicit actions with their own caches, never open-time work.

use std::path::PathBuf;
use std::sync::Arc;

use axum::Json;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::Response;
use codedon_api::{
    ErrorCode, LibraryBundlesResponse, LibraryClaimsResponse, LibraryContextQuery,
    LibraryContextResponse, LibraryCopyRequest, LibraryCopyResponse, LibraryEvidenceQuery,
    LibraryEvidenceResponse, LibraryExtraQuery, LibraryFileQuery, LibraryFileResponse,
    LibraryFormatsQuery, LibraryFormatsResponse, LibraryLicenceBundleRequest,
    LibraryLicenceBundleResponse, LibraryRecordResponse, LibraryReportResponse, LibrarySearchQuery,
    LibraryVerifyResponse,
};
use codedon_library::LibraryError;
use codedon_model::{AbsolutePath, RootRelativePath, WorkspaceId};

use crate::http::AppState;
use crate::http::error;
use crate::library::Unavailable;

/// `GET /v1/library/status`.
pub const LIBRARY_STATUS_PATH: &str = "/v1/library/status";
/// `GET /v1/library/entries`.
pub const LIBRARY_ENTRIES_PATH: &str = "/v1/library/entries";
/// `GET /v1/library/entries/{id}`.
pub const LIBRARY_ENTRY_PATH: &str = "/v1/library/entries/{id}";
/// `GET /v1/library/entries/{id}/file`.
pub const LIBRARY_FILE_PATH: &str = "/v1/library/entries/{id}/file";
/// `GET /v1/library/entries/{id}/context`.
pub const LIBRARY_CONTEXT_PATH: &str = "/v1/library/entries/{id}/context";
/// `GET /v1/library/evidence`.
pub const LIBRARY_EVIDENCE_PATH: &str = "/v1/library/evidence";
/// `GET /v1/library/extras`.
pub const LIBRARY_EXTRAS_PATH: &str = "/v1/library/extras";
/// `GET /v1/library/extras/{id}`.
pub const LIBRARY_EXTRA_PATH: &str = "/v1/library/extras/{id}";
/// `GET /v1/library/plan`.
pub const LIBRARY_PLAN_PATH: &str = "/v1/library/plan";
/// `GET /v1/library/bundles`.
pub const LIBRARY_BUNDLES_PATH: &str = "/v1/library/bundles";
/// `GET /v1/library/formats`.
pub const LIBRARY_FORMATS_PATH: &str = "/v1/library/formats";
/// `GET /v1/library/claims`.
pub const LIBRARY_CLAIMS_PATH: &str = "/v1/library/claims";
/// `GET /v1/library/attribution`.
pub const LIBRARY_ATTRIBUTION_PATH: &str = "/v1/library/attribution";
/// `GET /v1/library/report`.
pub const LIBRARY_REPORT_PATH: &str = "/v1/library/report";
/// `GET /v1/library/report.pdf`.
pub const LIBRARY_REPORT_PDF_PATH: &str = "/v1/library/report.pdf";
/// `GET /v1/library/report.html`.
pub const LIBRARY_REPORT_HTML_PATH: &str = "/v1/library/report.html";
/// `GET /v1/library/report.md`.
pub const LIBRARY_REPORT_MD_PATH: &str = "/v1/library/report.md";
/// `POST /v1/library/entries/{id}/copy`.
pub const LIBRARY_COPY_PATH: &str = "/v1/library/entries/{id}/copy";
/// `POST /v1/library/licence-bundle`.
pub const LIBRARY_LICENCE_BUNDLE_PATH: &str = "/v1/library/licence-bundle";
/// `POST /v1/library/verify`.
pub const LIBRARY_VERIFY_PATH: &str = "/v1/library/verify";

/// Map an unavailable-library failure to the one error envelope.
fn unavailable_response(error: Unavailable) -> Response {
    match error {
        Unavailable::NotConfigured => error::error_response(
            ErrorCode::LibraryNotConfigured,
            Unavailable::NotConfigured.detail(),
        ),
        Unavailable::Failed {
            code,
            message,
            details,
        } => {
            let code = ErrorCode::parse(code).unwrap_or(ErrorCode::Internal);
            error::error_response_details(
                code,
                message,
                details
                    .into_iter()
                    .map(|(key, value)| (key.to_string(), serde_json::Value::String(value)))
                    .collect(),
            )
        }
    }
}

/// Map a library error to the one error envelope.
fn library_error(error: LibraryError) -> Response {
    let code = ErrorCode::parse(error.code()).unwrap_or(ErrorCode::Internal);
    error::error_response_details(
        code,
        error.to_string(),
        error
            .details()
            .into_iter()
            .map(|(key, value)| (key.to_string(), serde_json::Value::String(value)))
            .collect(),
    )
}

fn json<T: serde::Serialize>(value: &T) -> Response {
    error::json_response(StatusCode::OK, value)
}

/// `GET /v1/library/status`.
pub async fn status(State(state): State<Arc<AppState>>) -> Response {
    json(&state.library.status())
}

/// `GET /v1/library/entries`.
pub async fn entries(
    State(state): State<Arc<AppState>>,
    Query(query): Query<LibrarySearchQuery>,
) -> Response {
    let Ok(library) = state.library.library() else {
        return unavailable_response(state.library.library().unwrap_err());
    };
    let request = crate::library::search_request(
        query.q.as_deref(),
        query.kind.as_deref(),
        query.category.as_deref(),
        query.build.as_deref(),
        query.sort.as_deref(),
        query.offset,
        query.limit,
    );
    match library.search(&request) {
        Ok(page) => json(&crate::library::search_response(page)),
        Err(error) => library_error(error),
    }
}

/// `GET /v1/library/entries/{id}`.
pub async fn entry(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    let Ok(library) = state.library.library() else {
        return unavailable_response(state.library.library().unwrap_err());
    };
    let evidence = library.catalog().entry(&id).cloned();
    match library.record(&id) {
        Ok(record) => {
            let snippets = match library.snippets(&id) {
                Ok(snippets) => snippets,
                Err(error) => return library_error(error),
            };
            let response: LibraryRecordResponse =
                crate::library::record_response_with_evidence(record, evidence.as_ref(), snippets);
            json(&response)
        }
        Err(error) => library_error(error),
    }
}

/// `GET /v1/library/extras`.
pub async fn extras(State(state): State<Arc<AppState>>) -> Response {
    let Ok(library) = state.library.library() else {
        return unavailable_response(state.library.library().unwrap_err());
    };
    match library.extras() {
        Ok(extras) => json(&crate::library::extras_response(extras)),
        Err(error) => library_error(error),
    }
}

/// `GET /v1/library/extras/{id}` — one extras index, filtered and paged.
pub async fn extra(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Query(query): Query<LibraryExtraQuery>,
) -> Response {
    let Ok(library) = state.library.library() else {
        return unavailable_response(state.library.library().unwrap_err());
    };
    match library.extra(&id) {
        Ok(extra) => json(&crate::library::extra_page_response(
            extra.page(
                query.q.as_deref().unwrap_or(""),
                query.offset.unwrap_or(0) as usize,
                query
                    .limit
                    .unwrap_or(codedon_library::extras::DEFAULT_PAGE as u32)
                    as usize,
            ),
        )),
        Err(error) => library_error(error),
    }
}

/// `GET /v1/library/entries/{id}/file`.
pub async fn file(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Query(query): Query<LibraryFileQuery>,
) -> Response {
    let Ok(library) = state.library.library() else {
        return unavailable_response(state.library.library().unwrap_err());
    };
    let response: LibraryFileResponse = match library.payload_file(&id, &query.path) {
        Ok(file) => crate::library::file_response(file),
        Err(error) => return library_error(error),
    };
    json(&response)
}

/// `GET /v1/library/entries/{id}/context`.
pub async fn context(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Query(query): Query<LibraryContextQuery>,
) -> Response {
    let Ok(library) = state.library.library() else {
        return unavailable_response(state.library.library().unwrap_err());
    };
    let raw = query.max_bytes.map(|value| value.to_string());
    let result =
        tokio::task::spawn_blocking(move || library.context_pack(&id, raw.as_deref())).await;
    match result {
        Ok(Ok(pack)) => {
            let response: LibraryContextResponse = crate::library::context_response(pack);
            json(&response)
        }
        Ok(Err(error)) => library_error(error),
        Err(error) => error::error_response(
            ErrorCode::Internal,
            format!("the context-pack task failed: {error}"),
        ),
    }
}

/// `GET /v1/library/plan` — a need projected to ranked candidates and the nearest starter bundle.
pub async fn plan(
    State(state): State<Arc<AppState>>,
    Query(query): Query<codedon_api::LibraryPlanQuery>,
) -> Response {
    let Ok(library) = state.library.library() else {
        return unavailable_response(state.library.library().unwrap_err());
    };
    let need = query.need.trim().to_string();
    if need.is_empty() {
        return error::error_response(
            ErrorCode::InvalidQuery,
            "need is required (the catalog search terms for the plan)",
        );
    }
    let limit = query.limit.unwrap_or(10).clamp(1, 50);
    let request = crate::library::search_request(
        Some(&need),
        None,
        None,
        None,
        Some("relevance"),
        Some(0),
        Some(limit),
    );
    let page = match library.search(&request) {
        Ok(page) => page,
        Err(error) => return library_error(error),
    };
    let response = crate::library::search_response(page);
    let total = response.total;
    let candidates = response.entries;
    let candidate_ids: Vec<&str> = candidates.iter().map(|row| row.id.as_str()).collect();
    let nearest = library
        .bundles()
        .iter()
        .map(|bundle| {
            let overlap = bundle
                .picks
                .iter()
                .filter(|pick| pick.resolved && candidate_ids.contains(&pick.id.as_str()))
                .count() as u64;
            (overlap, bundle)
        })
        .filter(|(overlap, _)| *overlap > 0)
        .max_by_key(|(overlap, _)| *overlap)
        .map(|(overlap, bundle)| {
            let mut views = crate::library::bundles_response(std::slice::from_ref(bundle)).bundles;
            let bundle_view = views.pop().unwrap_or(codedon_api::LibraryBundleView {
                id: bundle.id.clone(),
                title: bundle.title.clone(),
                description: bundle.description.clone(),
                notes: Vec::new(),
                picks: Vec::new(),
                pick_count: 0,
                known_pick_count: 0,
            });
            codedon_api::LibraryPlanBundle {
                bundle: bundle_view,
                overlap,
            }
        });
    let mut warnings = Vec::new();
    let noassertion: Vec<&str> = candidates
        .iter()
        .filter(|row| row.license == "NOASSERTION")
        .map(|row| row.id.as_str())
        .collect();
    if !noassertion.is_empty() {
        warnings.push(format!(
            "NOASSERTION candidates are refused by copy and the licence bundle: {}",
            noassertion.join(", ")
        ));
    }
    let unverified: Vec<&str> = candidates
        .iter()
        .filter(|row| row.build == "unverified")
        .map(|row| row.id.as_str())
        .collect();
    if !unverified.is_empty() {
        warnings.push(format!(
            "recorded build is unverified (not re-run by this app): {}",
            unverified.join(", ")
        ));
    }
    json(&codedon_api::LibraryPlanResponse {
        need,
        candidates,
        total,
        nearest_bundle: nearest,
        warnings,
        note: "a projection of catalog search + the starter bundles; no model or build ran"
            .to_string(),
    })
}

/// `GET /v1/library/evidence`.
pub async fn evidence(
    State(state): State<Arc<AppState>>,
    Query(query): Query<LibraryEvidenceQuery>,
) -> Response {
    let Ok(library) = state.library.library() else {
        return unavailable_response(state.library.library().unwrap_err());
    };
    let Some(ids) = query
        .ids
        .as_deref()
        .map(str::trim)
        .filter(|ids| !ids.is_empty())
    else {
        return error::error_response(
            ErrorCode::InvalidQuery,
            "ids is required (comma-separated scrap ids)",
        );
    };
    let ids: Vec<String> = ids
        .split(',')
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .collect();
    match library.evidence_batch(&ids) {
        Ok(batch) => {
            let response: LibraryEvidenceResponse = crate::library::evidence_response(batch);
            json(&response)
        }
        Err(error) => library_error(error),
    }
}

/// `GET /v1/library/bundles`.
pub async fn bundles(State(state): State<Arc<AppState>>) -> Response {
    let Ok(library) = state.library.library() else {
        return unavailable_response(state.library.library().unwrap_err());
    };
    let response: LibraryBundlesResponse = crate::library::bundles_response(library.bundles());
    json(&response)
}

/// `GET /v1/library/formats`.
pub async fn formats(
    State(state): State<Arc<AppState>>,
    Query(query): Query<LibraryFormatsQuery>,
) -> Response {
    let Ok(library) = state.library.library() else {
        return unavailable_response(state.library.library().unwrap_err());
    };
    let response: LibraryFormatsResponse =
        crate::library::formats_response(library.formats(query.q.as_deref().unwrap_or("")));
    json(&response)
}

/// `GET /v1/library/claims`.
pub async fn claims(State(state): State<Arc<AppState>>) -> Response {
    let Ok(library) = state.library.library() else {
        return unavailable_response(state.library.library().unwrap_err());
    };
    let response: LibraryClaimsResponse = crate::library::claims_response(library.claims());
    json(&response)
}

/// `GET /v1/library/attribution`.
pub async fn attribution(State(state): State<Arc<AppState>>) -> Response {
    let Ok(library) = state.library.library() else {
        return unavailable_response(state.library.library().unwrap_err());
    };
    json(&crate::library::attribution_response(library.attribution()))
}

/// `GET /v1/library/report` — metadata only.
pub async fn report(State(state): State<Arc<AppState>>) -> Response {
    let runtime = Arc::clone(&state);
    let result = tokio::task::spawn_blocking(move || runtime.library.report()).await;
    match result {
        Ok(Ok(report)) => {
            let response: LibraryReportResponse = crate::library::report_response(&report);
            json(&response)
        }
        Ok(Err(unavailable)) => unavailable_response(unavailable),
        Err(error) => error::error_response(
            ErrorCode::Internal,
            format!("the report task failed: {error}"),
        ),
    }
}

/// `GET /v1/library/report.pdf`.
pub async fn report_pdf(State(state): State<Arc<AppState>>) -> Response {
    report_artifact(state, "pdf").await
}

/// `GET /v1/library/report.html`.
pub async fn report_html(State(state): State<Arc<AppState>>) -> Response {
    report_artifact(state, "html").await
}

/// `GET /v1/library/report.md`.
pub async fn report_md(State(state): State<Arc<AppState>>) -> Response {
    report_artifact(state, "md").await
}

async fn report_artifact(state: Arc<AppState>, format: &'static str) -> Response {
    let runtime = Arc::clone(&state);
    let result = tokio::task::spawn_blocking(move || {
        let report = runtime.library.report()?;
        let (bytes, content_type): (Vec<u8>, &'static str) = match format {
            "pdf" => match &report.pdf {
                Some(bytes) => (bytes.clone(), "application/pdf"),
                None => {
                    return Err(Unavailable::Failed {
                        code: "report_pdf_unavailable",
                        message: "PDF rendering is not compiled into this build (feature `pdf`); \
                                  the HTML and Markdown artifacts are available"
                            .to_string(),
                        details: Vec::new(),
                    });
                }
            },
            "html" => (report.html.clone().into_bytes(), "text/html; charset=utf-8"),
            _ => (
                report.markdown.clone().into_bytes(),
                "text/markdown; charset=utf-8",
            ),
        };
        Ok::<(Vec<u8>, &'static str, String), Unavailable>((
            bytes,
            content_type,
            report.model.digest.clone(),
        ))
    })
    .await;
    match result {
        Ok(Ok((bytes, content_type, digest))) => {
            let mut response = Response::new(Body::from(bytes));
            response.headers_mut().insert(
                header::CONTENT_TYPE,
                header::HeaderValue::from_static(content_type),
            );
            if let Ok(etag) = header::HeaderValue::from_str(&format!("\"{digest}\"")) {
                response.headers_mut().insert(header::ETAG, etag);
            }
            response.headers_mut().insert(
                header::CACHE_CONTROL,
                header::HeaderValue::from_static("no-store"),
            );
            response
        }
        Ok(Err(unavailable)) => unavailable_response(unavailable),
        Err(error) => error::error_response(
            ErrorCode::Internal,
            format!("the report task failed: {error}"),
        ),
    }
}

/// Resolve a copy/bundle target inside a registered, trusted workspace.
fn resolve_workspace_target(
    state: &AppState,
    workspace: &WorkspaceId,
    path: &str,
) -> Result<PathBuf, Response> {
    let registered = state.core.workspace(workspace).map_err(|core_error| {
        error::error_response(
            ErrorCode::WorkspaceNotFound,
            format!("no workspace with id {workspace}: {core_error}"),
        )
    })?;
    if !registered.trusted {
        return Err(error::error_response(
            ErrorCode::WorkspaceNotTrusted,
            "the workspace is not trusted; library writes are refused",
        ));
    }
    let relative = RootRelativePath::parse(path).map_err(|parse_error| {
        error::error_response(
            ErrorCode::InvalidPath,
            format!("the target path is not a workspace-relative path: {parse_error}"),
        )
    })?;
    if relative.is_root() {
        return Err(error::error_response(
            ErrorCode::InvalidPath,
            "the target path must name a directory or file inside the workspace",
        ));
    }
    let joined: AbsolutePath = registered
        .root
        .path()
        .join(&relative)
        .map_err(|path_error| {
            error::error_response(
                ErrorCode::PathEscapesRoot,
                format!("the target path leaves the workspace: {path_error}"),
            )
        })?;
    let root = PathBuf::from(registered.root.path().as_str());
    let target = PathBuf::from(joined.as_str());
    codedon_library::paths::canonical_under(&root, &target).map_err(|_| {
        error::error_response(
            ErrorCode::TargetOutsideWorkspace,
            "the target resolves outside the registered workspace",
        )
    })?;
    Ok(target)
}

/// `POST /v1/library/entries/{id}/copy`.
pub async fn copy(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(request): Json<LibraryCopyRequest>,
) -> Response {
    let target = match resolve_workspace_target(&state, &request.workspace, &request.path) {
        Ok(target) => target,
        Err(response) => return response,
    };
    let Ok(library) = state.library.library() else {
        return unavailable_response(state.library.library().unwrap_err());
    };
    let result = tokio::task::spawn_blocking(move || library.copy(&id, &target)).await;
    match result {
        Ok(Ok(outcome)) => {
            let response: LibraryCopyResponse = crate::library::copy_response(outcome);
            json(&response)
        }
        Ok(Err(error)) => library_error(error),
        Err(error) => error::error_response(
            ErrorCode::Internal,
            format!("the copy task failed: {error}"),
        ),
    }
}

/// `POST /v1/library/licence-bundle`.
pub async fn licence_bundle(
    State(state): State<Arc<AppState>>,
    Json(request): Json<LibraryLicenceBundleRequest>,
) -> Response {
    let target = match resolve_workspace_target(&state, &request.workspace, &request.path) {
        Ok(target) => target,
        Err(response) => return response,
    };
    let Ok(library) = state.library.library() else {
        return unavailable_response(state.library.library().unwrap_err());
    };
    let ids = request.ids;
    let result = tokio::task::spawn_blocking(move || library.licence_bundle(&ids, &target)).await;
    match result {
        Ok(Ok(outcome)) => {
            let response: LibraryLicenceBundleResponse =
                crate::library::licence_bundle_response(outcome);
            json(&response)
        }
        Ok(Err(error)) => library_error(error),
        Err(error) => error::error_response(
            ErrorCode::Internal,
            format!("the licence-bundle task failed: {error}"),
        ),
    }
}

/// `POST /v1/library/verify`.
pub async fn verify(State(state): State<Arc<AppState>>) -> Response {
    let runtime = Arc::clone(&state);
    let result = tokio::task::spawn_blocking(move || runtime.library.verify()).await;
    match result {
        Ok(Ok(report)) => {
            let response: LibraryVerifyResponse = crate::library::verify_response(&report);
            json(&response)
        }
        Ok(Err(unavailable)) => unavailable_response(unavailable),
        Err(error) => error::error_response(
            ErrorCode::Internal,
            format!("the verify task failed: {error}"),
        ),
    }
}
