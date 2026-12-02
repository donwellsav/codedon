//! Licence-gated payload copy.
//!
//! The old `scraplib.py copy` wrote one entry's payload into a project. B1a keeps the same gate and
//! the same outcome, without the Python scaffolder: the target must be a caller-chosen directory
//! **inside a registered workspace** (the engine enforces that), `NOASSERTION` records are refused
//! with their note, every source byte is re-hashed before it is written, and the outcome returns
//! the files, their hashes and the licence notice.
//!
//! This module is one of the two places in the crate that write at all; both write only under the
//! caller's target. Nothing here opens the library root for writing.

use std::path::{Path, PathBuf};

use crate::catalog::Catalog;
use crate::error::LibraryError;
use crate::model;
use crate::paths;
use crate::records;
use crate::root::LibraryRoot;

/// One copied file.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CopiedFile {
    /// The path relative to the copy target (payload prefix stripped).
    pub path: String,
    /// SHA-256 of the bytes written (and of the source bytes read).
    pub sha256: String,
    /// Bytes written.
    pub bytes: u64,
}

/// The result of copying one entry.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CopyOutcome {
    /// The scrap id.
    pub id: String,
    /// The absolute target directory (as the caller supplied it).
    pub target: String,
    /// The files written, sorted by path.
    pub files: Vec<CopiedFile>,
    /// Files written.
    pub file_count: usize,
    /// Bytes written.
    pub bytes: u64,
    /// The licence decision that allowed the copy.
    pub licence: model::LicenceDecision,
    /// The attribution notice the caller must keep with the copy.
    pub notice: String,
}

/// Copy one entry's payload into `target`, licence-gated and hash-verified.
pub fn copy_entry(
    root: &LibraryRoot,
    catalog: &Catalog,
    id: &str,
    target: &Path,
) -> Result<CopyOutcome, LibraryError> {
    let entry = catalog
        .entry(id)
        .ok_or_else(|| LibraryError::UnknownScrap(id.to_string()))?;
    let licence = records::licence_decision(entry);
    if !licence.permitted {
        return Err(LibraryError::LicenceNotPermitted(
            licence
                .reason
                .clone()
                .unwrap_or_else(|| format!("licence {} is not permitted", licence.expression)),
        ));
    }
    let scrap_relative = paths::normalize(&entry.scrap_path)
        .map_err(|error| LibraryError::InvalidPath(error.to_string()))?;
    if !target.is_dir() {
        std::fs::create_dir_all(target).map_err(|error| {
            LibraryError::WriteFailed(format!("cannot create {}: {error}", target.display()))
        })?;
    }
    let mut files = Vec::with_capacity(entry.files.len());
    let mut bytes = 0u64;
    let mut ordered = entry.files.clone();
    ordered.sort_by(|left, right| left.path.cmp(&right.path));
    for file in &ordered {
        let normalized = paths::normalize(&file.path)
            .map_err(|error| LibraryError::InvalidPath(error.to_string()))?;
        // Strip the recorded `payload/` container: the copy lays the crate out at the target.
        let relative = normalized
            .strip_prefix("payload/")
            .unwrap_or(&normalized)
            .to_string();
        if relative.is_empty() {
            return Err(LibraryError::InvalidPath(normalized));
        }
        let source_relative = format!("{scrap_relative}/{normalized}");
        let source_path = paths::join_under(root.path(), &source_relative)
            .map_err(|error| LibraryError::InvalidPath(error.to_string()))?;
        paths::canonical_under(root.path(), &source_path)
            .map_err(|_| LibraryError::InvalidPath(normalized.clone()))?;
        let source = std::fs::read(&source_path).map_err(|error| {
            LibraryError::Unreadable(format!("{}: {error}", source_path.display()))
        })?;
        let hash = crate::root::sha256_hex(&source);
        if hash != file.sha256 {
            return Err(LibraryError::Unreadable(format!(
                "{}: payload hash differs for {} (the copy was refused before writing)",
                entry.id, normalized
            )));
        }
        let destination = paths::join_under(target, &relative)
            .map_err(|error| LibraryError::InvalidPath(error.to_string()))?;
        if !paths::descends_from(target, &destination) {
            return Err(LibraryError::InvalidPath(relative));
        }
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent).map_err(|error| {
                LibraryError::WriteFailed(format!("cannot create {}: {error}", parent.display()))
            })?;
        }
        std::fs::write(&destination, &source).map_err(|error| {
            LibraryError::WriteFailed(format!("cannot write {}: {error}", destination.display()))
        })?;
        bytes += source.len() as u64;
        files.push(CopiedFile {
            path: relative,
            sha256: hash,
            bytes: source.len() as u64,
        });
    }
    files.sort_by(|left, right| left.path.cmp(&right.path));
    let notice = format!(
        "{} ({}) from {}@{} — licence {}; attribution and the full record must travel with this copy.",
        entry.title,
        entry.id,
        entry.source.repo,
        entry.source.commit,
        entry.license.clone().unwrap_or_default()
    );
    Ok(CopyOutcome {
        id: entry.id.clone(),
        target: target.display().to_string(),
        file_count: files.len(),
        bytes,
        files,
        licence,
        notice,
    })
}

/// The directory a copy would use for an id (the engine validates it under a workspace).
#[must_use]
pub fn default_copy_target(workspace_root: &Path, id: &str) -> PathBuf {
    workspace_root.join("vendor").join(id)
}
