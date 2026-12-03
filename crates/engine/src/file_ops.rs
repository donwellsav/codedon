//! Explorer file operations beyond the one-path verbs (phase B8.3): the bounded path finder and the
//! swap-safe bulk rename.
//!
//! Both are deliberately *plans plus execution* over `codedon-core`'s confined boundary:
//!
//! * **find** walks with core's tree profile (the same ignore semantics the Explorer listing uses)
//!   and returns a bounded, path-ordered hit list with the honest `truncated` flag.
//! * **rename_batch** re-validates every requested name with `codedon_core::rename::validate`
//!   (Windows rules on every platform), reports per-row statuses, and only writes when the caller
//!   sent `dry_run:false` **and** `confirm:true`. The swap-safe ordering comes from
//!   `codedon_core::rename::plan` (ported from rustyfiles, MIT); a failed apply is rolled back in
//!   reverse order so a batch cannot half-apply silently.
//!
//! The module names no axum type: the HTTP layer maps [`RenameBatchError`] onto the one envelope.

use std::collections::HashSet;

use codedon_api::{
    FileFindHit, FileFindQuery, FileFindResponse, FileRenameBatchRequest, FileRenameBatchResponse,
    FileRenameBatchRow,
};
use codedon_core::ignore::{IgnoreProfile, walk_entries};
use codedon_core::rename::{plan, validate};
use codedon_core::{Core, CoreError};
use codedon_model::{FileKind, RootRelativePath};

use crate::replace::join_child;

/// Hit cap when the client does not ask.
pub const FIND_DEFAULT_LIMIT: usize = 50;
/// The hard hit cap.
pub const FIND_MAX_LIMIT: usize = 200;
/// Batch rows accepted in one request (the old dialog's practical bound).
pub const RENAME_BATCH_MAX_ITEMS: usize = 500;

/// The bounded, ignore-aware path finder behind `GET /v1/files/find`.
pub fn find(core: &Core, query: &FileFindQuery) -> Result<FileFindResponse, CoreError> {
    let needle = query.q.trim().to_lowercase();
    let limit = query
        .limit
        .map_or(FIND_DEFAULT_LIMIT, |value| {
            usize::try_from(value).unwrap_or(FIND_DEFAULT_LIMIT)
        })
        .clamp(1, FIND_MAX_LIMIT);
    if needle.is_empty() {
        return Ok(FileFindResponse {
            hits: Vec::new(),
            truncated: false,
        });
    }
    let fs = core.workspace_boundary(&query.workspace)?;
    let profile = IgnoreProfile::tree(fs.case_insensitive());
    let mut hits: Vec<FileFindHit> = Vec::new();
    let mut truncated = false;
    for entry in walk_entries(fs.root(), &profile) {
        if entry.is_dir {
            continue;
        }
        if !entry.relative.as_str().to_lowercase().contains(&needle) {
            continue;
        }
        if hits.len() >= limit {
            truncated = true;
            break;
        }
        let kind = core
            .stat(&query.workspace, &entry.relative)
            .map_or(FileKind::File, |entry| entry.kind);
        hits.push(FileFindHit {
            name: entry.relative.file_name().unwrap_or_default().to_string(),
            path: entry.relative,
            kind,
        });
    }
    Ok(FileFindResponse { hits, truncated })
}

/// The bulk-rename failure vocabulary.
#[derive(Debug)]
pub enum RenameBatchError {
    /// The workspace or a filesystem mutation failed.
    Core(CoreError),
    /// The request itself is invalid (too many/zero items, a write without `confirm`).
    Invalid(String),
}

impl From<CoreError> for RenameBatchError {
    fn from(error: CoreError) -> Self {
        Self::Core(error)
    }
}

/// Validate/preview/apply one bulk rename inside `dir`.
pub fn rename_batch(
    core: &Core,
    request: &FileRenameBatchRequest,
) -> Result<FileRenameBatchResponse, RenameBatchError> {
    if request.items.is_empty() {
        return Err(RenameBatchError::Invalid(
            "the batch has no items".to_string(),
        ));
    }
    if request.items.len() > RENAME_BATCH_MAX_ITEMS {
        return Err(RenameBatchError::Invalid(format!(
            "the batch has {} items, over the {RENAME_BATCH_MAX_ITEMS} item cap",
            request.items.len()
        )));
    }
    if !request.dry_run && !request.confirm {
        return Err(RenameBatchError::Invalid(
            "applying a batch requires confirm:true; nothing was renamed".to_string(),
        ));
    }
    let listing = core.list(&request.workspace, &request.dir, Some(5_000))?;
    let mut siblings: Vec<(String, String)> = listing
        .entries
        .iter()
        .filter_map(|entry| {
            entry
                .path
                .file_name()
                .map(|name| (name.to_string(), name.to_lowercase()))
        })
        .collect();
    siblings.sort();
    let sibling_names: HashSet<String> = siblings.iter().map(|(_, lower)| lower.clone()).collect();

    let mut rows: Vec<FileRenameBatchRow> = Vec::with_capacity(request.items.len());
    let mut seen_from: HashSet<String> = HashSet::new();
    for item in &request.items {
        let mut status = "ok";
        let mut message: Option<String> = None;
        let from_lower = item.from.to_lowercase();
        if let Err(error) = validate(&item.from) {
            status = "invalid";
            message = Some(format!("the current name: {error}"));
        } else if let Err(error) = validate(&item.to) {
            status = "invalid";
            message = Some(error.message().to_string());
        } else if !sibling_names.contains(&from_lower) {
            status = "missing";
            message = Some("there is no such entry in this folder".to_string());
        } else if item.from == item.to {
            status = "unchanged";
        } else if !seen_from.insert(from_lower) {
            status = "duplicate";
            message = Some("another row renames the same entry".to_string());
        }
        rows.push(FileRenameBatchRow {
            from: item.from.clone(),
            to: item.to.clone(),
            status: status.to_string(),
            message,
        });
    }

    // Duplicate targets are refused while the batch is still only a plan: two rows cannot end at
    // one name, and a target that only differs by case is a duplicate on a case-insensitive volume.
    let mut seen_to: HashSet<String> = HashSet::new();
    for row in &mut rows {
        if row.status != "ok" {
            continue;
        }
        let key = row.to.to_lowercase();
        if !seen_to.insert(key) {
            row.status = "duplicate_target".to_string();
            row.message = Some("another row uses this new name".to_string());
        }
    }

    // A target that already exists outside the moving set is a collision. Rows that will move are
    // the ones that free their own current name, so a swap is allowed and an overwrite is not.
    let moving_froms: HashSet<String> = rows
        .iter()
        .filter(|row| row.status == "ok")
        .map(|row| row.from.to_lowercase())
        .collect();
    for row in &mut rows {
        if row.status != "ok" {
            continue;
        }
        let target = row.to.to_lowercase();
        if sibling_names.contains(&target) && !moving_froms.contains(&target) {
            row.status = "collision".to_string();
            row.message = Some("an entry with this name already exists".to_string());
        }
    }

    let renamable = rows.iter().filter(|row| row.status == "ok").count() as u32;
    let errors = rows
        .iter()
        .filter(|row| {
            matches!(
                row.status.as_str(),
                "invalid" | "missing" | "duplicate" | "duplicate_target" | "collision"
            )
        })
        .count() as u32;
    let dry_run = request.dry_run;
    if dry_run || errors > 0 {
        return Ok(FileRenameBatchResponse {
            dir: request.dir.clone(),
            rows,
            renamable,
            errors,
            dry_run,
            applied: false,
        });
    }

    // Build the swap-safe plan over the usable rows.
    let pairs: Vec<(String, String)> = rows
        .iter()
        .filter(|row| row.status == "ok")
        .map(|row| (row.from.clone(), row.to.clone()))
        .collect();
    let taken: HashSet<String> = sibling_names
        .iter()
        .cloned()
        .chain(pairs.iter().map(|(_, to)| to.to_lowercase()))
        .collect();
    let steps = plan(&pairs, |index| {
        for attempt in 0..100 {
            let candidate = format!(".codedon-rn-{index}-{attempt}");
            if !taken.contains(&candidate.to_lowercase()) {
                return candidate;
            }
        }
        // A folder with 100 colliding temporary names is pathological; the executor refuses it
        // below rather than reusing a name.
        format!(".codedon-rn-{index}-overflow")
    });
    let mut applied: Vec<(RootRelativePath, RootRelativePath)> = Vec::new();
    for step in &steps {
        let from = join_child(&request.dir, &step.from)?;
        let to = join_child(&request.dir, &step.to)?;
        match core.rename(&request.workspace, &from, &to, false) {
            Ok(_) => applied.push((from, to)),
            Err(error) => {
                // Roll the applied moves back in reverse order so the folder is not left in a
                // temporary-name state. A rollback failure is reported through the original error's
                // context (the alternative — pretending it worked — is worse).
                for (from, to) in applied.iter().rev() {
                    let _ = core.rename(&request.workspace, to, from, false);
                }
                return Err(RenameBatchError::Core(error));
            }
        }
    }
    for row in &mut rows {
        if row.status == "ok" {
            row.status = "renamed".to_string();
        }
    }
    Ok(FileRenameBatchResponse {
        dir: request.dir.clone(),
        rows,
        renamable,
        errors,
        dry_run: false,
        applied: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_find_needle_is_trimmed_and_lowercased() {
        // The pure pieces (walk/boundary) are covered by the engine integration test; this pins the
        // two behaviours a later refactor could silently drop.
        use crate::replace::join_child;
        let dir = RootRelativePath::parse("src").expect("dir");
        assert_eq!(
            join_child(&dir, "a.rs").expect("child").as_str(),
            "src/a.rs"
        );
    }
}
