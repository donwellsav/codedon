//! `GET /v1/recent/files` — the recency feed (schema revision 13, phase B6).
//!
//! One indexed storage read plus a per-row reachability check. The storage DB and the index DB are
//! separate; the filter is a `core.stat` per row (a syscall, not a walk), which is both cheaper and
//! more accurate than the index (an index row can outlive the file too). A row whose stat fails is
//! counted as `stale`, never silently returned.

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use codedon_api::{ErrorCode, RecentFileView, RecentFilesQuery, RecentFilesResponse};

use crate::http::AppState;
use crate::http::error;
use crate::http::extract::ApiQuery;

/// `GET /v1/recent/files`.
pub const RECENT_FILES_PATH: &str = "/v1/recent/files";

/// The default page size.
const DEFAULT_LIMIT: u32 = 50;
/// The maximum page size.
const MAX_LIMIT: u32 = 100;
/// The per-workspace store cap (the writer prunes to this many rows).
const STORE_READ_LIMIT: usize = 100;

/// `GET /v1/recent/files?workspace=<id>&limit=<1..100>`.
pub async fn files(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<RecentFilesQuery>,
) -> Response {
    let limit = query.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    // Read the whole per-workspace history (bounded at 100 rows by the writer) so stale rows do not
    // eat the page: the cap applies to the files actually returned.
    let requested = STORE_READ_LIMIT;
    let data_dir = state.data_dir.clone();
    let workspace = query.workspace.clone();
    let read_workspace = workspace.clone();
    let rows = match tokio::task::spawn_blocking(move || {
        let reader = codedon_storage::db::ReadOnly::open(&data_dir).map_err(|error| {
            (
                ErrorCode::Internal,
                format!("cannot open the storage database: {}", error.code()),
            )
        })?;
        reader
            .recent_files(&read_workspace, requested)
            .map_err(|error| {
                (
                    ErrorCode::Internal,
                    format!("cannot read the recent files: {}", error.code()),
                )
            })
    })
    .await
    {
        Ok(Ok(rows)) => rows,
        Ok(Err((code, message))) => return error::error_response(code, message),
        Err(join_error) => {
            return error::error_response(
                ErrorCode::Internal,
                format!("the recent-files read task failed: {join_error}"),
            );
        }
    };

    let mut files = Vec::new();
    let mut stale: u32 = 0;
    for row in &rows {
        // The file must still be readable through the workspace boundary; a failure is a stale row.
        match state.core.stat(&workspace, &row.path) {
            Ok(_) => files.push(RecentFileView {
                path: row.path.clone(),
                opened_at: row.opened_at,
            }),
            Err(_) => stale = stale.saturating_add(1),
        }
    }
    let page_size = usize::try_from(limit).unwrap_or(DEFAULT_LIMIT as usize);
    let truncated = files.len() > page_size;
    files.truncate(page_size);
    error::json_response(
        StatusCode::OK,
        &RecentFilesResponse {
            workspace,
            files,
            stale,
            truncated,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::RECENT_FILES_PATH;

    #[test]
    fn the_route_path_matches_the_contract() {
        assert_eq!(RECENT_FILES_PATH, "/v1/recent/files");
        let routes = codedon_api::routes::ROUTES;
        assert!(
            routes
                .iter()
                .any(|route| route.path == RECENT_FILES_PATH && route.method.as_str() == "GET"),
            "the contract route table does not list the recent-files route"
        );
    }
}
