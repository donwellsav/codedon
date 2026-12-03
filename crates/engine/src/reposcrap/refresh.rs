//! Refresh helpers: a bounded `git archive` extractor and the candidate-level diff.
//!
//! A refresh is a **fast-forward, never a rebase**: the orchestration in [`super`] fetches, proves
//! `HEAD` is an ancestor of the upstream, and only then merges. A dry run reads the target commit's
//! tree through `git archive` into a temporary directory, scans and compares it, then writes
//! nothing — the clone working tree, `HEAD`, the catalogue and `CHANGES.md` stay untouched.
//!
//! A candidate is *changed* when the SHA-256 over its catalogued `(source path, content hash)`
//! pairs moves. Nothing else counts: an unrelated file moving in the upstream diff does not rewrite
//! a candidate, and a file the extractor excludes is not part of any candidate hash.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

use codedon_api::ErrorCode;

use super::detect::{Candidate, PayloadFile, ScanResult};
use super::extract::Catalog;
use super::extract::candidate_hash;
use super::walk;

/// The most bytes one `git archive` extract writes to the temporary tree (256 MiB).
pub const MAX_ARCHIVE_BYTES: u64 = 256 * 1024 * 1024;
/// The most files one `git archive` extract writes.
pub const MAX_ARCHIVE_FILES: usize = 50_000;

/// Extract a ustar archive (the format `git archive --format=tar` emits) into `destination`.
///
/// Supports regular files, directories, GNU long names (`L`) and pax extended headers (`x`/`g`,
/// skipped); every path is refused when it is absolute, contains `..`, or would leave
/// `destination`. Files larger than [`MAX_ARCHIVE_BYTES`] or more than [`MAX_ARCHIVE_FILES`] stop
/// the extract with a typed refusal (never a silent partial tree).
pub fn extract_tar(bytes: &[u8], destination: &Path) -> Result<usize, ErrorCode> {
    fs::create_dir_all(destination).map_err(|_| ErrorCode::Internal)?;
    let mut offset = 0usize;
    let mut files = 0usize;
    let mut written = 0u64;
    let mut long_name: Option<String> = None;
    while offset + 512 <= bytes.len() {
        let header = &bytes[offset..offset + 512];
        if header.iter().all(|byte| *byte == 0) {
            break;
        }
        offset += 512;
        let mut name = field(header, 0, 100);
        if let Some(previous) = long_name.take() {
            name = previous;
        }
        let prefix = field(header, 345, 155);
        let size = parse_octal(field(header, 124, 12))?;
        let typeflag = header[156];
        let data_start = offset;
        let padded = size
            .checked_add(511)
            .ok_or(ErrorCode::UnsupportedMediaType)?
            / 512
            * 512;
        let data_end = data_start
            .checked_add(usize::try_from(padded).map_err(|_| ErrorCode::FileTooLarge)?)
            .ok_or(ErrorCode::FileTooLarge)?;
        if data_end > bytes.len() {
            return Err(ErrorCode::FileTooLarge);
        }
        let data = &bytes[data_start..data_start + usize::try_from(size).unwrap_or(0)];
        offset = data_end;
        match typeflag {
            // Regular file.
            b'0' | 0 => {
                let path = tar_path(&prefix, &name, destination)?;
                if files >= MAX_ARCHIVE_FILES {
                    return Err(ErrorCode::FileTooLarge);
                }
                written = written.saturating_add(u64::try_from(data.len()).unwrap_or(u64::MAX));
                if written > MAX_ARCHIVE_BYTES {
                    return Err(ErrorCode::FileTooLarge);
                }
                if let Some(parent) = path.parent() {
                    fs::create_dir_all(parent).map_err(|_| ErrorCode::Internal)?;
                }
                fs::write(&path, data).map_err(|_| ErrorCode::Internal)?;
                files += 1;
            }
            // Directory.
            b'5' => {
                let path = tar_path(&prefix, &name, destination)?;
                fs::create_dir_all(path).map_err(|_| ErrorCode::Internal)?;
            }
            // GNU long name for the next entry.
            b'L' => {
                long_name = Some(
                    String::from_utf8_lossy(data)
                        .trim_end_matches('\0')
                        .to_string(),
                );
            }
            // pax extended headers and anything else: skip the data block.
            _ => {}
        }
    }
    Ok(files)
}

/// One NUL-terminated tar header field.
fn field(header: &[u8], start: usize, length: usize) -> String {
    let slice = &header[start..start + length];
    let end = slice
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(slice.len());
    String::from_utf8_lossy(&slice[..end]).to_string()
}

/// Parse a tar octal field (trailing NUL/space tolerated).
fn parse_octal(text: String) -> Result<u64, ErrorCode> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(0);
    }
    // Base-256 (high bit set) is not produced by `git archive`; refuse rather than guess.
    if trimmed
        .as_bytes()
        .first()
        .is_some_and(|byte| byte & 0x80 != 0)
    {
        return Err(ErrorCode::UnsupportedMediaType);
    }
    u64::from_str_radix(trimmed, 8).map_err(|_| ErrorCode::InvalidRequest)
}

/// Resolve one tar entry path below `destination`, refusing traversal.
fn tar_path(prefix: &str, name: &str, destination: &Path) -> Result<PathBuf, ErrorCode> {
    let joined = if prefix.is_empty() {
        name.to_string()
    } else {
        format!("{prefix}/{name}")
    };
    let relative = walk::normalise(&joined);
    if !walk::stays_inside(&relative) {
        return Err(ErrorCode::PathEscapesRoot);
    }
    let mut path = destination.to_path_buf();
    for component in Path::new(&relative).components() {
        match component {
            Component::Normal(part) => path.push(part),
            Component::CurDir => {}
            _ => return Err(ErrorCode::PathEscapesRoot),
        }
    }
    Ok(path)
}

/// The candidate-level outcome of one refresh.
#[derive(Debug, Clone, Default)]
pub struct RefreshDiff {
    /// Candidates that appeared.
    pub added: Vec<String>,
    /// Candidates that vanished.
    pub removed: Vec<String>,
    /// Candidates whose catalogued hash moved.
    pub changed: Vec<String>,
    /// Candidates whose hash is byte-for-byte the same.
    pub unchanged: Vec<String>,
    /// The new scan's candidates, with payload hashes computed from the new tree.
    pub candidates: Vec<Candidate>,
}

impl RefreshDiff {
    /// True when nothing moved.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty() && self.changed.is_empty()
    }
}

/// Scan the new tree and diff it against the old catalogue by candidate id and payload hash.
pub fn compare(old: &Catalog, scan: &ScanResult, root: &Path) -> RefreshDiff {
    let old_by_id: BTreeMap<&str, &Candidate> = old
        .candidates
        .iter()
        .map(|candidate| (candidate.id.as_str(), candidate))
        .collect();
    let mut diff = RefreshDiff::default();
    let mut seen = BTreeMap::new();
    for candidate in &scan.candidates {
        if candidate.payload.is_empty()
            && candidate.index_only
            && old_by_id.contains_key(candidate.id.as_str())
        {
            // An empty plan for a previously copied candidate is a real change (files removed).
        }
        let mut candidate = candidate.clone();
        candidate.payload = hash_payload(root, &candidate.payload);
        candidate.hash = Some(candidate_hash(&candidate.payload));
        match old_by_id.get(candidate.id.as_str()) {
            None => diff.added.push(candidate.id.clone()),
            Some(previous) => {
                if previous.hash.as_deref() == candidate.hash.as_deref()
                    && previous.payload.len() == candidate.payload.len()
                {
                    diff.unchanged.push(candidate.id.clone());
                } else {
                    diff.changed.push(candidate.id.clone());
                }
            }
        }
        seen.insert(candidate.id.clone(), candidate);
    }
    for id in old_by_id.keys() {
        if !seen.contains_key(*id) {
            diff.removed.push((*id).to_string());
        }
    }
    diff.added.sort();
    diff.removed.sort();
    diff.changed.sort();
    diff.unchanged.sort();
    diff.candidates = seen.into_values().collect();
    diff
}

/// Hash a payload plan's source bytes (no copying).
#[must_use]
pub fn hash_payload(root: &Path, planned: &[PayloadFile]) -> Vec<PayloadFile> {
    let mut output = Vec::with_capacity(planned.len());
    for file in planned {
        let Some(bytes) = walk::read_payload(&root.join(&file.path), &file.path) else {
            continue;
        };
        output.push(PayloadFile {
            path: file.path.clone(),
            bytes: u64::try_from(bytes.len()).unwrap_or(u64::MAX),
            sha256: Some(walk::sha256_hex(&bytes)),
            copied: false,
        });
        if output.len() >= walk::MAX_PAYLOAD_FILES {
            break;
        }
    }
    output
}

/// The `CHANGES.md` tool log for one applied refresh.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn changes_markdown(
    name: &str,
    old_commit: &str,
    new_commit: &str,
    branch: &str,
    commit_date: &str,
    policy: &str,
    diff: &RefreshDiff,
    file_changes: &[(String, String)],
    insertions: u64,
    deletions: u64,
    up_to_date: bool,
    refreshed_at: &str,
) -> String {
    let mut out = String::new();
    out.push_str(&format!("# CHANGES — {name}\n\n"));
    out.push_str(&format!(
        "Refreshed {refreshed_at} by `codedon` (native repository scraper). This is a tool log, not \
         a review of the upstream changes.\n\n"
    ));
    out.push_str("| | |\n| --- | --- |\n");
    out.push_str(&format!("| Previous commit | `{old_commit}` |\n"));
    out.push_str(&format!("| New commit | `{new_commit}` |\n"));
    out.push_str(&format!("| Branch | `{branch}` |\n"));
    out.push_str(&format!("| Commit date | `{commit_date}` |\n"));
    out.push_str(&format!(
        "| Commit range | `{}` |\n",
        if old_commit == new_commit {
            String::new()
        } else {
            format!("{old_commit}..{new_commit}")
        }
    ));
    out.push_str(&format!("| Extraction policy | `{policy}` |\n"));
    if up_to_date {
        out.push_str(
            "\nAlready up to date: the clone was at the upstream commit and no candidate \
                      hash moved.\n",
        );
        return out;
    }
    out.push_str(&format!(
        "\n## File changes\n\n`git diff --name-status {old_commit}..{new_commit}`: {} file(s) \
         changed — {} insertions, {} deletions.\n\n",
        file_changes.len(),
        insertions,
        deletions
    ));
    if !file_changes.is_empty() {
        out.push_str("| status | path |\n| --- | --- |\n");
        for (status, path) in file_changes.iter().take(200) {
            out.push_str(&format!("| `{status}` | `{path}` |\n"));
        }
        if file_changes.len() > 200 {
            out.push_str(&format!(
                "\n({} more rows not shown)\n",
                file_changes.len() - 200
            ));
        }
    }
    out.push_str(
        "\n## Candidate changes\n\n| change | count | candidates |\n| --- | ---: | --- |\n",
    );
    for (label, list) in [
        ("added", &diff.added),
        ("removed", &diff.removed),
        ("changed", &diff.changed),
        ("unchanged", &diff.unchanged),
    ] {
        let names = if list.is_empty() {
            "—".to_string()
        } else {
            list.iter()
                .take(60)
                .map(|id| format!("`{id}`"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        out.push_str(&format!("| {label} | {} | {names} |\n", list.len()));
    }
    out.push_str("\n## Payload updates\n\n");
    if diff.added.is_empty() && diff.changed.is_empty() && diff.removed.is_empty() {
        out.push_str("- none: every payload tree is byte-for-byte unchanged\n");
    } else {
        for id in diff.added.iter().chain(diff.changed.iter()) {
            out.push_str(&format!("- re-extracted: `{id}`\n"));
        }
        for id in &diff.removed {
            out.push_str(&format!("- removed: `{id}`\n"));
        }
    }
    out.push_str(
        "\n## Notes\n\n- A candidate is changed only when the SHA-256 over its catalogued \
                  `(path, content hash)` pairs moves; a change in an excluded path is invisible \
                  here.\n- The candidate table is the authoritative record of what was \
                  re-extracted.\n",
    );
    out
}
