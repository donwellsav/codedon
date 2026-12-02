//! The crash-draft journal: `CDR2`, one small per-buffer file, written atomically.
//!
//! # The decision (architecture S4 as specified by research §7 / E18)
//!
//! The crash-draft journal protects **typed text that is not saved to disk yet** from a process
//! kill. SQLite's write-behind alone cannot do it: a kill between coalesced writes loses the last
//! 250–500 ms of typing. The chosen design is a *snapshot per buffer*, not an mmap'd journal and
//! not an append-only delta log in v1:
//!
//! - `memmap2` needs `unsafe`, which `[workspace.lints] unsafe_code = "forbid"` forbids, and buys
//!   nothing for kilobyte-to-megabyte files while adding a SIGBUS failure mode on truncation;
//! - a full snapshot is bounded (editable files are capped at 1 MiB, §4.3 E4; the draft cap is
//!   4 MiB for UTF-8 expansion) and recovery is "verify one file" instead of "replay N records".
//!
//! The format is versioned so a future delta mode can be added without a migration.
//!
//! # Format v1 (`CDR2`)
//!
//! ```text
//! magic      "CDR2" | u16 version=1 | u16 flags=0
//! u32 header_len | u32 header_crc32
//! header (UTF-8 JSON): buffer_id, workspace_id, relative_path, base_mtime_ns, base_size,
//!                      saved_sha256_prefix, written_at
//! u32 text_len | u32 text_crc32 | text bytes (UTF-8, the typed text verbatim)
//! ```
//!
//! Two CRCs, so a torn header is distinguishable from a torn payload. On any mismatch the whole
//! record is discarded — never a partial restore. A file may contain several complete records
//! (the layout is a record sequence and existing bytes are never rewritten in place); v1 writes
//! exactly one, atomically, and the reader keeps the **last complete** record and treats a torn
//! tail as disposable. That is also what [`DraftJournal::truncate`] repairs.
//!
//! # Atomicity, honestly stated (research §7.3)
//!
//! `atomic-write-file` writes a random temp file in the destination directory, `sync_all()`s it,
//! renames it over the target and (Unix) fsyncs the directory. A process kill is therefore safe:
//! either the old draft or the new one survives. A **power loss** may lose the last draft write
//! because `sync_all` is `fsync`, not `F_FULLFSYNC`; that is acceptable and documented: the file
//! on disk is truth, the draft is a convenience.
//!
//! # Recovery policy (research §7.4)
//!
//! - Prompt only when the previous shutdown was unclean (the clean-shutdown marker is absent).
//!   After a clean shutdown [`DraftJournal::recover`] returns no drafts to offer, so the product
//!   can never show a false "recovered unsaved changes" prompt.
//! - A draft whose base stamp no longer matches the file is a *conflict*, not an auto-apply; this
//!   layer reports the base stamp and the caller decides.
//! - Caps: payload ≤ 4 MiB (over that: [`crate::StorageError::DraftOversize`], never truncate
//!   silently), drafts directory ≤ 64 MiB (prune oldest), retention 14 days.
//! - Privacy: drafts hold typed text and may contain a pasted secret. They live in the per-user
//!   data directory (same ACL as the database), are never logged, and are never included in a
//!   support bundle. Log a buffer id, never the text.

use std::io::Write;
use std::path::Path;

use codedon_model::{AbsolutePath, BufferId, RootRelativePath, Timestamp, WorkspaceId};
use serde::{Deserialize, Serialize};

use crate::clock;
use crate::error::{Result, StorageError};

/// The format magic.
pub const MAGIC: &[u8; 4] = b"CDR2";
/// The only format version this build writes and reads.
pub const FORMAT_VERSION: u16 = 1;
/// The only flags value this build writes (unknown flags → ignore the file).
pub const FLAGS_NONE: u16 = 0;
/// Header cap: a header larger than this is corruption, not a valid file.
pub const MAX_HEADER_BYTES: u32 = 64 * 1024;
/// Decoder cap: a record claiming more text than this is discarded as oversize before allocation.
pub const MAX_DECODED_TEXT_BYTES: u32 = 8 * 1024 * 1024;
/// Default per-draft payload cap: 4 MiB (covers a 1 MiB editable buffer after UTF-8 expansion).
pub const DEFAULT_MAX_PAYLOAD_BYTES: usize = 4 * 1024 * 1024;
/// Default drafts-directory cap.
pub const DEFAULT_MAX_DIR_BYTES: u64 = 64 * 1024 * 1024;
/// Default retention for drafts of workspaces/buffers that were never reopened.
pub const DEFAULT_RETENTION_DAYS: u32 = 14;
/// How old a stray temp sibling must be before recovery prunes it.
pub const STALE_TEMP_AGE_MS: i64 = 24 * 60 * 60 * 1000;

/// The journal caps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DraftCaps {
    /// Maximum text bytes in one draft.
    pub max_payload_bytes: usize,
    /// Maximum total bytes in the drafts directory.
    pub max_dir_bytes: u64,
    /// How long a draft may live before retention prunes it.
    pub retention_days: u32,
}

impl Default for DraftCaps {
    fn default() -> Self {
        Self {
            max_payload_bytes: DEFAULT_MAX_PAYLOAD_BYTES,
            max_dir_bytes: DEFAULT_MAX_DIR_BYTES,
            retention_days: DEFAULT_RETENTION_DAYS,
        }
    }
}

/// The header half of a `CDR2` record: metadata only, never the typed text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct DraftHeader {
    buffer_id: BufferId,
    workspace_id: WorkspaceId,
    relative_path: RootRelativePath,
    base_mtime_ns: u64,
    base_size: u64,
    saved_sha256_prefix: String,
    written_at: Timestamp,
}

/// One unsaved buffer snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Draft {
    /// Stable buffer id (the file stem, not the path).
    pub buffer_id: BufferId,
    /// Owning workspace.
    pub workspace_id: WorkspaceId,
    /// The buffer's root-relative path when the draft was taken (metadata, not identity).
    pub relative_path: RootRelativePath,
    /// The on-disk file's mtime (ns) when the draft was based on it; 0 when unknown.
    pub base_mtime_ns: u64,
    /// The on-disk file's size when the draft was based on it; 0 when unknown.
    pub base_size: u64,
    /// First 16 hex characters of the saved file's SHA-256; empty when unknown.
    pub saved_sha256_prefix: String,
    /// The typed text, verbatim.
    pub text: String,
    /// When this snapshot was written.
    pub written_at: Timestamp,
}

impl Draft {
    /// Build a draft with an empty base stamp (file not saved yet).
    pub fn new_unsaved(
        workspace_id: WorkspaceId,
        buffer_id: BufferId,
        relative_path: RootRelativePath,
        text: impl Into<String>,
    ) -> Result<Self> {
        Ok(Self {
            buffer_id,
            workspace_id,
            relative_path,
            base_mtime_ns: 0,
            base_size: 0,
            saved_sha256_prefix: String::new(),
            text: text.into(),
            written_at: clock::now_timestamp()?,
        })
    }

    /// True when `saved_sha256_prefix` is empty or 16 lowercase hex characters.
    #[must_use]
    pub fn has_valid_digest_prefix(&self) -> bool {
        self.saved_sha256_prefix.is_empty()
            || (self.saved_sha256_prefix.len() == 16
                && self
                    .saved_sha256_prefix
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()))
    }
}

/// Why a draft file was discarded by recovery.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiscardReason {
    /// The magic or a header field is not `CDR2` v1.
    NotCdr2,
    /// A record is torn (truncated) and no complete record preceded it.
    Truncated,
    /// A CRC does not match: the bytes changed.
    ChecksumMismatch,
    /// A newer format version or unknown flags: ignore it, never prompt from it.
    UnknownVersion,
    /// The text is larger than the cap in force.
    Oversize,
    /// The file name and the header disagree about the buffer/workspace.
    IdentityMismatch,
    /// The header is not valid UTF-8 JSON.
    InvalidHeader,
}

impl DiscardReason {
    /// The stable reason string used in logs and tests.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotCdr2 => "not_cdr2",
            Self::Truncated => "truncated",
            Self::ChecksumMismatch => "checksum_mismatch",
            Self::UnknownVersion => "unknown_version",
            Self::Oversize => "oversize",
            Self::IdentityMismatch => "identity_mismatch",
            Self::InvalidHeader => "invalid_header",
        }
    }
}

/// One discarded draft file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscardedDraft {
    /// The file path.
    pub path: String,
    /// Why it was discarded.
    pub reason: DiscardReason,
    /// The file size.
    pub bytes: u64,
}

/// What a recovery scan found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecoveryReport {
    /// Whether the previous shutdown was clean (from the marker).
    pub previous_shutdown_clean: bool,
    /// Drafts to offer the user (never populated after a clean shutdown).
    pub drafts: Vec<Draft>,
    /// Files rejected and removed (corrupt, torn, oversize, foreign).
    pub discarded: Vec<DiscardedDraft>,
    /// Draft files left in place because the previous shutdown was clean (stale, not prompted).
    pub stale: usize,
    /// Files removed by retention or the directory cap.
    pub pruned: Vec<String>,
}

/// What [`DraftJournal::truncate`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TruncateOutcome {
    /// Whether the file existed.
    pub existed: bool,
    /// Whether a complete record survived.
    pub record_kept: bool,
    /// Bytes removed from the end (a torn tail).
    pub removed_bytes: u64,
}

/// The drafts directory and its policy.
#[derive(Debug, Clone)]
pub struct DraftJournal {
    root: AbsolutePath,
    caps: DraftCaps,
}

/// Counts for `doctor` and the caps test.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DraftStats {
    /// Number of `.draft` files.
    pub files: usize,
    /// Total bytes of `.draft` files.
    pub bytes: u64,
    /// How many workspace directories contain drafts.
    pub workspaces: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TailState {
    Complete,
    Truncated,
    Corrupt(DiscardReason),
    UnknownVersion,
}

struct DecodedRecords {
    last: Option<Draft>,
    records: usize,
    tail: TailState,
}

impl DraftJournal {
    /// Open (and create if needed) the drafts directory under `data_dir`.
    pub fn new(data_dir: &AbsolutePath, caps: DraftCaps) -> Result<Self> {
        let root = data_dir
            .join_component(crate::DRAFTS_DIR)
            .map_err(|error| StorageError::Path {
                message: error.to_string(),
            })?;
        std::fs::create_dir_all(root.to_string()).map_err(|source| StorageError::Io {
            context: "create the drafts directory".to_string(),
            path: root.to_string(),
            source,
        })?;
        Ok(Self { root, caps })
    }

    /// The drafts directory root.
    #[must_use]
    pub fn root(&self) -> &AbsolutePath {
        &self.root
    }

    /// The caps in force.
    #[must_use]
    pub fn caps(&self) -> DraftCaps {
        self.caps
    }

    /// The `<workspace-id>` directory, created on demand by [`DraftJournal::write`].
    fn workspace_dir(&self, workspace_id: &WorkspaceId) -> Result<AbsolutePath> {
        self.root
            .join_component(workspace_id.as_str())
            .map_err(|error| StorageError::Path {
                message: error.to_string(),
            })
    }

    /// The `<buffer-id>.draft` path for a buffer.
    pub fn path_for(
        &self,
        workspace_id: &WorkspaceId,
        buffer_id: &BufferId,
    ) -> Result<AbsolutePath> {
        let directory = self.workspace_dir(workspace_id)?;
        directory
            .join_component(&format!("{}.draft", buffer_id.as_str()))
            .map_err(|error| StorageError::Path {
                message: error.to_string(),
            })
    }

    /// Write a draft atomically. Returns the path written.
    pub fn write(&self, draft: &Draft) -> Result<AbsolutePath> {
        if draft.text.len() > self.caps.max_payload_bytes {
            return Err(StorageError::DraftOversize {
                bytes: draft.text.len(),
                max: self.caps.max_payload_bytes,
            });
        }
        if !draft.has_valid_digest_prefix() {
            return Err(StorageError::DraftInvalid {
                path: draft.buffer_id.as_str().to_string(),
                message: "saved_sha256_prefix must be empty or 16 lowercase hex characters"
                    .to_string(),
            });
        }
        let path = self.path_for(&draft.workspace_id, &draft.buffer_id)?;
        let directory = self.workspace_dir(&draft.workspace_id)?;
        std::fs::create_dir_all(directory.to_string()).map_err(|source| StorageError::Io {
            context: "create the draft workspace directory".to_string(),
            path: directory.to_string(),
            source,
        })?;
        let bytes = encode(draft)?;
        write_atomic(&path, &bytes)?;
        self.enforce_dir_cap(&path)?;
        Ok(path)
    }

    /// Read the newest complete record for a buffer, or `None` when absent/corrupt.
    pub fn read(&self, workspace_id: &WorkspaceId, buffer_id: &BufferId) -> Result<Option<Draft>> {
        let path = self.path_for(workspace_id, buffer_id)?;
        let display = path.to_string();
        let bytes = match std::fs::read(&display) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(source) => {
                return Err(StorageError::Io {
                    context: "read the draft".to_string(),
                    path: display,
                    source,
                });
            }
        };
        Ok(decode(&bytes).last)
    }

    /// Remove a draft (on successful save, discard, or workspace removal).
    pub fn remove(&self, workspace_id: &WorkspaceId, buffer_id: &BufferId) -> Result<()> {
        let path = self.path_for(workspace_id, buffer_id)?;
        crate::db::remove_file(&path.to_string())?;
        // An empty workspace directory is noise in `doctor` and in support listings.
        if let Ok(directory) = self.workspace_dir(workspace_id) {
            let display = directory.to_string();
            if Path::new(&display).is_dir() {
                let empty = std::fs::read_dir(&display)
                    .map(|mut entries| entries.next().is_none())
                    .unwrap_or(false);
                if empty {
                    let _ = std::fs::remove_dir(&display);
                }
            }
        }
        Ok(())
    }

    /// Scan every draft, discard the invalid ones, and report the recoverable drafts.
    ///
    /// `previous_shutdown_clean` comes from the clean-shutdown marker. After a clean shutdown the
    /// returned `drafts` list is empty (no prompt) but the files are left in place for retention
    /// to age out, and stale temp siblings are pruned.
    pub fn recover(&self, previous_shutdown_clean: bool) -> Result<RecoveryReport> {
        let mut report = RecoveryReport {
            previous_shutdown_clean,
            ..RecoveryReport::default()
        };
        self.prune_temp_siblings(&mut report)?;
        let retention_cutoff =
            clock::now_unix_millis() - i64::from(self.caps.retention_days) * 24 * 60 * 60 * 1000;
        for (workspace_dir, workspace_id) in self.workspace_dirs()? {
            let entries = match std::fs::read_dir(workspace_dir.to_string()) {
                Ok(entries) => entries,
                Err(source) => {
                    return Err(StorageError::Io {
                        context: "read a drafts workspace directory".to_string(),
                        path: workspace_dir.to_string(),
                        source,
                    });
                }
            };
            for entry in entries {
                let entry = entry.map_err(|source| StorageError::Io {
                    context: "read a drafts entry".to_string(),
                    path: workspace_dir.to_string(),
                    source,
                })?;
                let name = entry.file_name().to_string_lossy().to_string();
                if !name.ends_with(".draft") {
                    continue;
                }
                let path = entry.path();
                let display_path = path.to_string_lossy().to_string();
                let buffer_stem = name.trim_end_matches(".draft");
                let buffer_id = match BufferId::parse(buffer_stem) {
                    Ok(id) => id,
                    Err(_) => {
                        let bytes = entry.metadata().map(|metadata| metadata.len()).unwrap_or(0);
                        report.discarded.push(DiscardedDraft {
                            path: display_path.clone(),
                            reason: DiscardReason::IdentityMismatch,
                            bytes,
                        });
                        let _ = std::fs::remove_file(&path);
                        continue;
                    }
                };
                let bytes = match std::fs::read(&path) {
                    Ok(bytes) => bytes,
                    Err(source) => {
                        return Err(StorageError::Io {
                            context: "read a draft".to_string(),
                            path: display_path,
                            source,
                        });
                    }
                };
                let decoded = decode(&bytes);
                if decoded.records > 1 {
                    // The format is a record sequence; v1 writes one, but a future append mode (or
                    // a foreign writer) may leave several and the newest complete one wins.
                    tracing::debug!(
                        path = %display_path,
                        records = decoded.records,
                        "storage.draft_multi_record"
                    );
                }
                let Some(draft) = decoded.last else {
                    let reason = match decoded.tail {
                        TailState::Truncated => DiscardReason::Truncated,
                        TailState::UnknownVersion => DiscardReason::UnknownVersion,
                        TailState::Corrupt(reason) => reason,
                        TailState::Complete => DiscardReason::NotCdr2,
                    };
                    let file_bytes = u64::try_from(bytes.len()).unwrap_or(0);
                    let _ = std::fs::remove_file(&path);
                    report.discarded.push(DiscardedDraft {
                        path: display_path,
                        reason,
                        bytes: file_bytes,
                    });
                    continue;
                };
                if draft.workspace_id != workspace_id || draft.buffer_id != buffer_id {
                    let _ = std::fs::remove_file(&path);
                    report.discarded.push(DiscardedDraft {
                        path: display_path,
                        reason: DiscardReason::IdentityMismatch,
                        bytes: u64::try_from(bytes.len()).unwrap_or(0),
                    });
                    continue;
                }
                if draft.text.len() > self.caps.max_payload_bytes {
                    let _ = std::fs::remove_file(&path);
                    report.discarded.push(DiscardedDraft {
                        path: display_path,
                        reason: DiscardReason::Oversize,
                        bytes: u64::try_from(bytes.len()).unwrap_or(0),
                    });
                    continue;
                }
                if decoded.tail != TailState::Complete
                    && !matches!(decoded.tail, TailState::Corrupt(_))
                {
                    // A torn tail after a complete record is disposable; the record is kept.
                    let _ = truncate_to_last(&display_path, &draft);
                }
                // Retention: prune drafts nobody reopened.
                if draft.written_at.as_unix_millis() < retention_cutoff {
                    let _ = std::fs::remove_file(&path);
                    report.pruned.push(display_path);
                    continue;
                }
                if previous_shutdown_clean {
                    report.stale += 1;
                } else {
                    report.drafts.push(draft);
                }
            }
        }
        Ok(report)
    }

    /// Repair a torn tail by rewriting the file with only its last complete record.
    pub fn truncate(
        &self,
        workspace_id: &WorkspaceId,
        buffer_id: &BufferId,
    ) -> Result<TruncateOutcome> {
        let path = self.path_for(workspace_id, buffer_id)?;
        let display = path.to_string();
        let bytes = match std::fs::read(&display) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(TruncateOutcome {
                    existed: false,
                    record_kept: false,
                    removed_bytes: 0,
                });
            }
            Err(source) => {
                return Err(StorageError::Io {
                    context: "read the draft".to_string(),
                    path: display,
                    source,
                });
            }
        };
        let decoded = decode(&bytes);
        let Some(draft) = decoded.last else {
            let removed = u64::try_from(bytes.len()).unwrap_or(0);
            crate::db::remove_file(&display)?;
            return Ok(TruncateOutcome {
                existed: true,
                record_kept: false,
                removed_bytes: removed,
            });
        };
        let kept = encode(&draft)?;
        let removed = u64::try_from(bytes.len().saturating_sub(kept.len())).unwrap_or(0);
        if kept.len() != bytes.len() {
            write_atomic(&path, &kept)?;
        }
        Ok(TruncateOutcome {
            existed: true,
            record_kept: true,
            removed_bytes: removed,
        })
    }

    /// Count the drafts and their bytes.
    pub fn stats(&self) -> Result<DraftStats> {
        let mut stats = DraftStats {
            files: 0,
            bytes: 0,
            workspaces: 0,
        };
        for (directory, _) in self.workspace_dirs()? {
            let mut workspace_files = 0;
            let entries = match std::fs::read_dir(directory.to_string()) {
                Ok(entries) => entries,
                Err(_) => continue,
            };
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if !name.ends_with(".draft") {
                    continue;
                }
                workspace_files += 1;
                stats.bytes += entry.metadata().map(|metadata| metadata.len()).unwrap_or(0);
            }
            stats.files += workspace_files;
            if workspace_files > 0 {
                stats.workspaces += 1;
            }
        }
        Ok(stats)
    }

    /// Apply retention and, when needed, the directory cap. Returns removed paths.
    pub fn prune(&self) -> Result<Vec<String>> {
        let mut removed = Vec::new();
        let cutoff = clock::now_unix_millis() - i64::from(self.caps.retention_days) * 86_400_000;
        for (directory, _) in self.workspace_dirs()? {
            let entries = match std::fs::read_dir(directory.to_string()) {
                Ok(entries) => entries,
                Err(_) => continue,
            };
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if !name.ends_with(".draft") {
                    continue;
                }
                let path = entry.path();
                let old = entry
                    .metadata()
                    .ok()
                    .and_then(|metadata| metadata.modified().ok())
                    .is_some_and(|modified| clock::unix_millis_of(modified) < cutoff);
                if old && std::fs::remove_file(&path).is_ok() {
                    removed.push(path.to_string_lossy().to_string());
                }
            }
        }
        // Then the byte cap, oldest file first.
        let mut files = self.draft_files()?;
        let mut total: u64 = files.iter().map(|(_, bytes, _)| bytes).sum();
        if total > self.caps.max_dir_bytes {
            files.sort_by_key(|(modified, _, _)| *modified);
            for (_, bytes, path) in files {
                if total <= self.caps.max_dir_bytes {
                    break;
                }
                if std::fs::remove_file(&path).is_ok() {
                    total = total.saturating_sub(bytes);
                    removed.push(path.to_string_lossy().to_string());
                }
            }
        }
        Ok(removed)
    }

    /// Every `(workspace directory, workspace id)` pair under the drafts root.
    fn workspace_dirs(&self) -> Result<Vec<(AbsolutePath, WorkspaceId)>> {
        let root_display = self.root.to_string();
        let entries = match std::fs::read_dir(&root_display) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(source) => {
                return Err(StorageError::Io {
                    context: "read the drafts directory".to_string(),
                    path: root_display,
                    source,
                });
            }
        };
        let mut directories = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|source| StorageError::Io {
                context: "read a drafts entry".to_string(),
                path: self.root.to_string(),
                source,
            })?;
            if !entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            let Ok(workspace_id) = WorkspaceId::parse(&name) else {
                continue;
            };
            let directory =
                self.root
                    .join_component(&name)
                    .map_err(|error| StorageError::Path {
                        message: error.to_string(),
                    })?;
            directories.push((directory, workspace_id));
        }
        Ok(directories)
    }

    /// Every draft file with its mtime, size and path.
    fn draft_files(&self) -> Result<Vec<(std::time::SystemTime, u64, std::path::PathBuf)>> {
        let mut files = Vec::new();
        for (directory, _) in self.workspace_dirs()? {
            let entries = match std::fs::read_dir(directory.to_string()) {
                Ok(entries) => entries,
                Err(_) => continue,
            };
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if !name.ends_with(".draft") {
                    continue;
                }
                let Ok(metadata) = entry.metadata() else {
                    continue;
                };
                if !metadata.is_file() {
                    continue;
                }
                let modified = metadata
                    .modified()
                    .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
                files.push((modified, metadata.len(), entry.path()));
            }
        }
        Ok(files)
    }

    /// Remove random temp siblings left by a killed `atomic-write-file` commit (older than 24 h).
    fn prune_temp_siblings(&self, report: &mut RecoveryReport) -> Result<()> {
        let cutoff = clock::now_unix_millis() - STALE_TEMP_AGE_MS;
        for (directory, _) in self.workspace_dirs()? {
            let entries = match std::fs::read_dir(directory.to_string()) {
                Ok(entries) => entries,
                Err(_) => continue,
            };
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if name.ends_with(".draft") {
                    continue;
                }
                let old = entry
                    .metadata()
                    .ok()
                    .and_then(|metadata| metadata.modified().ok())
                    .is_some_and(|modified| clock::unix_millis_of(modified) < cutoff);
                if old {
                    let path = entry.path();
                    if std::fs::remove_file(&path).is_ok() {
                        report.pruned.push(path.to_string_lossy().to_string());
                    }
                }
            }
        }
        Ok(())
    }

    /// Keep the drafts directory under its byte cap, oldest first (the just-written file is never
    /// the one removed while anything older exists).
    fn enforce_dir_cap(&self, just_written: &AbsolutePath) -> Result<()> {
        let mut files = self.draft_files()?;
        let mut total: u64 = files.iter().map(|(_, bytes, _)| bytes).sum();
        if total <= self.caps.max_dir_bytes {
            return Ok(());
        }
        let just_written = std::path::PathBuf::from(just_written.to_string());
        files.sort_by_key(|(modified, _, _)| *modified);
        for (_, bytes, path) in files {
            if total <= self.caps.max_dir_bytes {
                return Ok(());
            }
            if path == just_written {
                continue;
            }
            if std::fs::remove_file(&path).is_ok() {
                total = total.saturating_sub(bytes);
            }
        }
        if total > self.caps.max_dir_bytes {
            return Err(StorageError::DraftsFull {
                max: self.caps.max_dir_bytes,
            });
        }
        Ok(())
    }
}

/// Encode one `CDR2` record.
fn encode(draft: &Draft) -> Result<Vec<u8>> {
    let header = DraftHeader {
        buffer_id: draft.buffer_id.clone(),
        workspace_id: draft.workspace_id.clone(),
        relative_path: draft.relative_path.clone(),
        base_mtime_ns: draft.base_mtime_ns,
        base_size: draft.base_size,
        saved_sha256_prefix: draft.saved_sha256_prefix.clone(),
        written_at: draft.written_at,
    };
    let header_bytes = serde_json::to_vec(&header).map_err(|error| StorageError::DraftInvalid {
        path: draft.buffer_id.as_str().to_string(),
        message: format!("cannot serialise the draft header: {error}"),
    })?;
    let header_len =
        u32::try_from(header_bytes.len()).map_err(|_| StorageError::DraftOversize {
            bytes: header_bytes.len(),
            max: usize::try_from(MAX_HEADER_BYTES).unwrap_or(usize::MAX),
        })?;
    if header_len > MAX_HEADER_BYTES {
        return Err(StorageError::DraftOversize {
            bytes: header_bytes.len(),
            max: usize::try_from(MAX_HEADER_BYTES).unwrap_or(usize::MAX),
        });
    }
    let text_bytes = draft.text.as_bytes();
    let text_len = u32::try_from(text_bytes.len()).map_err(|_| StorageError::DraftOversize {
        bytes: text_bytes.len(),
        max: usize::try_from(MAX_DECODED_TEXT_BYTES).unwrap_or(usize::MAX),
    })?;
    let mut out = Vec::with_capacity(16 + header_bytes.len() + 8 + text_bytes.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
    out.extend_from_slice(&FLAGS_NONE.to_le_bytes());
    out.extend_from_slice(&header_len.to_le_bytes());
    out.extend_from_slice(&crc32fast::hash(&header_bytes).to_le_bytes());
    out.extend_from_slice(&header_bytes);
    out.extend_from_slice(&text_len.to_le_bytes());
    out.extend_from_slice(&crc32fast::hash(text_bytes).to_le_bytes());
    out.extend_from_slice(text_bytes);
    Ok(out)
}

/// Decode every complete record in `bytes`; the newest wins, a torn tail is disposable.
fn decode(bytes: &[u8]) -> DecodedRecords {
    let mut last: Option<Draft> = None;
    let mut records = 0_usize;
    let mut offset = 0_usize;
    loop {
        let remaining = bytes.len().saturating_sub(offset);
        if remaining == 0 {
            return DecodedRecords {
                last,
                records,
                tail: TailState::Complete,
            };
        }
        if remaining < 16 {
            return DecodedRecords {
                last,
                records,
                tail: TailState::Truncated,
            };
        }
        if &bytes[offset..offset + 4] != MAGIC {
            return DecodedRecords {
                last,
                records,
                tail: TailState::Corrupt(if records == 0 {
                    DiscardReason::NotCdr2
                } else {
                    DiscardReason::ChecksumMismatch
                }),
            };
        }
        let version = read_u16(bytes, offset + 4);
        let flags = read_u16(bytes, offset + 6);
        if version != FORMAT_VERSION || flags != FLAGS_NONE {
            return DecodedRecords {
                last,
                records,
                tail: TailState::UnknownVersion,
            };
        }
        let header_len = read_u32(bytes, offset + 8);
        if header_len > MAX_HEADER_BYTES {
            return DecodedRecords {
                last,
                records,
                tail: TailState::Corrupt(DiscardReason::InvalidHeader),
            };
        }
        let header_crc = read_u32(bytes, offset + 12);
        let header_start = offset + 16;
        let header_end = header_start + usize::try_from(header_len).unwrap_or(usize::MAX);
        if header_end > bytes.len() {
            return DecodedRecords {
                last,
                records,
                tail: TailState::Truncated,
            };
        }
        let header_bytes = &bytes[header_start..header_end];
        if crc32fast::hash(header_bytes) != header_crc {
            return DecodedRecords {
                last,
                records,
                tail: TailState::Corrupt(DiscardReason::ChecksumMismatch),
            };
        }
        let header: DraftHeader = match serde_json::from_slice(header_bytes) {
            Ok(header) => header,
            Err(_) => {
                return DecodedRecords {
                    last,
                    records,
                    tail: TailState::Corrupt(DiscardReason::InvalidHeader),
                };
            }
        };
        if header_end + 8 > bytes.len() {
            return DecodedRecords {
                last,
                records,
                tail: TailState::Truncated,
            };
        }
        let text_len = read_u32(bytes, header_end);
        if text_len > MAX_DECODED_TEXT_BYTES {
            return DecodedRecords {
                last,
                records,
                tail: TailState::Corrupt(DiscardReason::Oversize),
            };
        }
        let text_crc = read_u32(bytes, header_end + 4);
        let text_start = header_end + 8;
        let text_end = text_start + usize::try_from(text_len).unwrap_or(usize::MAX);
        if text_end > bytes.len() {
            return DecodedRecords {
                last,
                records,
                tail: TailState::Truncated,
            };
        }
        let text_bytes = &bytes[text_start..text_end];
        if crc32fast::hash(text_bytes) != text_crc {
            return DecodedRecords {
                last,
                records,
                tail: TailState::Corrupt(DiscardReason::ChecksumMismatch),
            };
        }
        let Ok(text) = std::str::from_utf8(text_bytes) else {
            return DecodedRecords {
                last,
                records,
                tail: TailState::Corrupt(DiscardReason::ChecksumMismatch),
            };
        };
        last = Some(Draft {
            buffer_id: header.buffer_id,
            workspace_id: header.workspace_id,
            relative_path: header.relative_path,
            base_mtime_ns: header.base_mtime_ns,
            base_size: header.base_size,
            saved_sha256_prefix: header.saved_sha256_prefix,
            text: text.to_string(),
            written_at: header.written_at,
        });
        records += 1;
        offset = text_end;
    }
}

fn read_u16(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn read_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

fn write_atomic(path: &AbsolutePath, bytes: &[u8]) -> Result<()> {
    write_atomic_display(&path.to_string(), bytes)
}

/// The same write, addressed by a native display path (used where a `std::path::PathBuf` is the
/// only handle, e.g. a directory entry from the recovery scan).
fn write_atomic_display(display: &str, bytes: &[u8]) -> Result<()> {
    #[allow(unused_mut)]
    let mut options = atomic_write_file::OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(display).map_err(|source| StorageError::Io {
        context: "open the draft temp file for".to_string(),
        path: display.to_string(),
        source,
    })?;
    file.write_all(bytes).map_err(|source| StorageError::Io {
        context: "write the draft".to_string(),
        path: display.to_string(),
        source,
    })?;
    file.commit().map_err(|source| StorageError::Io {
        context: "commit the draft".to_string(),
        path: display.to_string(),
        source,
    })
}

/// Best-effort repair used by recovery: rewrite the file with only `draft`.
fn truncate_to_last(display: &str, draft: &Draft) -> Result<()> {
    let bytes = encode(draft)?;
    write_atomic_display(display, &bytes)
}

#[cfg(test)]
mod tests {
    use super::{
        DEFAULT_MAX_DIR_BYTES, DiscardReason, Draft, DraftCaps, DraftJournal, MAGIC, decode,
    };
    use crate::test_temp::{stamp, temp_data_dir};
    use codedon_model::{BufferId, RootRelativePath, WorkspaceId};

    fn journal(data_dir: &codedon_model::AbsolutePath) -> DraftJournal {
        DraftJournal::new(data_dir, DraftCaps::default()).expect("journal")
    }

    fn draft(text: &str) -> Draft {
        Draft::new_unsaved(
            WorkspaceId::mint(),
            BufferId::mint(),
            RootRelativePath::parse("src/main.rs").expect("relative"),
            text,
        )
        .expect("draft")
    }

    #[test]
    fn write_read_remove_round_trip() {
        let (_temp, data_dir) = temp_data_dir();
        let journal = journal(&data_dir);
        let draft = draft("fn main() {\n    println!(\"hi\");\n}\n");
        let path = journal.write(&draft).expect("write");
        assert!(path.to_string().ends_with(".draft"));
        let read = journal
            .read(&draft.workspace_id, &draft.buffer_id)
            .expect("read")
            .expect("present");
        assert_eq!(read, draft);
        let stats = journal.stats().expect("stats");
        assert_eq!(stats.files, 1);
        assert_eq!(
            stats.bytes,
            std::fs::metadata(path.to_string()).unwrap().len()
        );

        journal
            .remove(&draft.workspace_id, &draft.buffer_id)
            .expect("remove");
        assert!(
            journal
                .read(&draft.workspace_id, &draft.buffer_id)
                .expect("read")
                .is_none()
        );
        // The empty workspace directory was cleaned up too.
        assert_eq!(journal.stats().expect("stats").workspaces, 0);
    }

    #[test]
    fn the_file_stem_is_the_buffer_id_not_the_path() {
        let (_temp, data_dir) = temp_data_dir();
        let journal = journal(&data_dir);
        let workspace = WorkspaceId::mint();
        let buffer = BufferId::mint();
        let mut record = Draft::new_unsaved(
            workspace.clone(),
            buffer.clone(),
            RootRelativePath::parse("src/old-name.rs").expect("path"),
            "text",
        )
        .expect("draft");
        journal.write(&record).expect("write");
        // A rename changes the header path, not the file identity.
        record.relative_path = RootRelativePath::parse("src/new-name.rs").expect("path");
        record.text = "renamed".to_string();
        journal.write(&record).expect("rewrite");
        let read = journal
            .read(&workspace, &buffer)
            .expect("read")
            .expect("present");
        assert_eq!(read.text, "renamed");
        assert_eq!(read.relative_path.as_str(), "src/new-name.rs");
        assert_eq!(journal.stats().expect("stats").files, 1, "no second file");
    }

    #[test]
    fn a_corrupt_payload_is_discarded_whole_and_never_restored() {
        let (_temp, data_dir) = temp_data_dir();
        let journal = journal(&data_dir);
        let draft = draft("the quick brown fox");
        let path = journal.write(&draft).expect("write");
        let display = path.to_string();
        let mut bytes = std::fs::read(&display).expect("read");
        // Flip one byte of the text payload: the text CRC must catch it.
        let text_index = bytes.len() - 3;
        bytes[text_index] ^= 0xFF;
        std::fs::write(&display, &bytes).expect("corrupt");
        // The reader finds no complete record.
        assert!(decode(&bytes).last.is_none());
        let report = journal.recover(false).expect("recover");
        assert!(report.drafts.is_empty());
        assert_eq!(report.discarded.len(), 1);
        assert_eq!(report.discarded[0].reason, DiscardReason::ChecksumMismatch);
        assert!(
            !std::path::Path::new(&display).exists(),
            "discarded file is removed"
        );
    }

    #[test]
    fn a_torn_tail_keeps_the_last_complete_record_and_truncate_repairs_it() {
        let (_temp, data_dir) = temp_data_dir();
        let journal = journal(&data_dir);
        let first = draft("first version");
        let mut second = first.clone();
        second.text = "second version".to_string();
        let path = journal.write(&first).expect("write first");
        let display = path.to_string();
        // Append a complete second record, then tear it: this is the delta-log shape the format
        // is forward-compatible with, and the case truncate() repairs.
        let second_bytes = super::encode(&second).expect("encode");
        let mut bytes = std::fs::read(&display).expect("read");
        bytes.extend_from_slice(&second_bytes[..second_bytes.len() - 5]);
        std::fs::write(&display, &bytes).expect("torn write");

        let decoded = decode(&bytes);
        assert_eq!(decoded.records, 1);
        assert_eq!(decoded.last.as_ref().expect("record").text, "first version");
        assert!(matches!(decoded.tail, super::TailState::Truncated));

        let outcome = journal
            .truncate(&first.workspace_id, &first.buffer_id)
            .expect("truncate");
        assert!(outcome.existed);
        assert!(outcome.record_kept);
        assert!(outcome.removed_bytes > 0);
        let repaired = std::fs::read(&display).expect("read repaired");
        assert_eq!(repaired.len(), super::encode(&first).expect("encode").len());
        assert_eq!(
            journal
                .read(&first.workspace_id, &first.buffer_id)
                .expect("read")
                .expect("present")
                .text,
            "first version"
        );
    }

    #[test]
    fn a_truncated_first_record_is_discarded() {
        let (_temp, data_dir) = temp_data_dir();
        let journal = journal(&data_dir);
        let draft = draft("no complete record");
        let path = journal.write(&draft).expect("write");
        let display = path.to_string();
        let bytes = std::fs::read(&display).expect("read");
        std::fs::write(&display, &bytes[..bytes.len() - 20]).expect("truncate");
        let report = journal.recover(false).expect("recover");
        assert!(report.drafts.is_empty());
        assert_eq!(report.discarded[0].reason, DiscardReason::Truncated);
    }

    #[test]
    fn an_unknown_version_is_ignored_not_prompted() {
        let (_temp, data_dir) = temp_dir_counted();
        let journal = journal(&data_dir);
        let draft = draft("future format");
        let path = journal.write(&draft).expect("write");
        let display = path.to_string();
        let mut bytes = std::fs::read(&display).expect("read");
        // Bump the version field to 2 (and leave everything else).
        bytes[4..6].copy_from_slice(&2_u16.to_le_bytes());
        std::fs::write(&display, &bytes).expect("write future");
        let report = journal.recover(false).expect("recover");
        assert!(report.drafts.is_empty());
        assert_eq!(report.discarded[0].reason, DiscardReason::UnknownVersion);
    }

    #[test]
    fn an_oversize_payload_is_refused_never_truncated() {
        let (_temp, data_dir) = temp_data_dir();
        let journal = DraftJournal::new(
            &data_dir,
            DraftCaps {
                max_payload_bytes: 32,
                ..DraftCaps::default()
            },
        )
        .expect("journal");
        let error = journal
            .write(&draft(&"x".repeat(33)))
            .expect_err("oversize");
        assert_eq!(error.code(), "draft_oversize");
        // Exactly at the cap is allowed.
        journal.write(&draft(&"x".repeat(32))).expect("at the cap");
    }

    #[test]
    fn a_clean_shutdown_reports_no_prompt_but_a_crash_does() {
        let (_temp, data_dir) = temp_data_dir();
        let journal = journal(&data_dir);
        let draft = draft("unsaved text");
        journal.write(&draft).expect("write");

        let clean = journal.recover(true).expect("clean recover");
        assert!(clean.previous_shutdown_clean);
        assert!(clean.drafts.is_empty(), "a clean shutdown must not prompt");
        assert_eq!(clean.stale, 1);

        let crashed = journal.recover(false).expect("crashed recover");
        assert!(!crashed.previous_shutdown_clean);
        assert_eq!(crashed.drafts.len(), 1);
        assert_eq!(crashed.drafts[0].text, "unsaved text");
    }

    #[test]
    fn a_retention_prune_removes_only_old_drafts() {
        let (_temp, data_dir) = temp_data_dir();
        let journal = DraftJournal::new(
            &data_dir,
            DraftCaps {
                retention_days: 0,
                ..DraftCaps::default()
            },
        )
        .expect("journal");
        let mut draft = draft("old");
        draft.written_at = stamp("2000-01-01T00:00:00.000Z");
        journal.write(&draft).expect("write");
        let pruned = journal.prune().expect("prune");
        assert_eq!(pruned.len(), 1, "a zero-day retention prunes it");
        assert!(journal.stats().expect("stats").files == 0);
    }

    #[test]
    fn writing_keeps_the_file_count_at_one_and_leaves_no_temp_siblings() {
        let (temp, data_dir) = temp_data_dir();
        let journal = journal(&data_dir);
        let draft = draft("v1");
        for version in 1..=5 {
            let mut next = draft.clone();
            next.text = format!("v{version}");
            journal.write(&next).expect("write");
        }
        let files: Vec<String> = std::fs::read_dir(temp.path().join("drafts"))
            .expect("drafts")
            .flat_map(|entry| {
                let entry = entry.expect("entry");
                if entry.path().is_dir() {
                    std::fs::read_dir(entry.path())
                        .expect("workspace dir")
                        .map(|inner| {
                            inner
                                .expect("inner")
                                .file_name()
                                .to_string_lossy()
                                .to_string()
                        })
                        .collect::<Vec<_>>()
                } else {
                    vec![entry.file_name().to_string_lossy().to_string()]
                }
            })
            .collect();
        assert_eq!(
            files.len(),
            1,
            "one draft file, no temp leftovers: {files:?}"
        );
        assert!(files[0].ends_with(".draft"));
    }

    #[test]
    fn the_directory_cap_prunes_the_oldest_draft() {
        let (_temp, data_dir) = temp_data_dir();
        let journal = DraftJournal::new(
            &data_dir,
            DraftCaps {
                max_dir_bytes: 400,
                ..DraftCaps::default()
            },
        )
        .expect("journal");
        let mut older = draft(&"a".repeat(50));
        older.written_at = stamp("2000-01-01T00:00:00.000Z");
        journal.write(&older).expect("write older");
        std::thread::sleep(std::time::Duration::from_millis(20));
        let newer = draft(&"b".repeat(50));
        journal.write(&newer).expect("write newer");
        let stats = journal.stats().expect("stats");
        assert!(stats.bytes <= 400, "cap enforced: {stats:?}");
        assert_eq!(stats.files, 1, "the older draft was pruned: {stats:?}");
        assert!(
            journal
                .read(&newer.workspace_id, &newer.buffer_id)
                .expect("read")
                .is_some(),
            "the newest draft survives"
        );
    }

    #[test]
    fn the_decoder_rejects_a_non_cdr2_file() {
        assert_eq!(MAGIC, b"CDR2");
        let decoded = decode(b"not a draft at all, just text");
        assert!(decoded.last.is_none());
        assert!(matches!(
            decoded.tail,
            super::TailState::Corrupt(DiscardReason::NotCdr2)
        ));
        assert_eq!(DEFAULT_MAX_DIR_BYTES, 64 * 1024 * 1024);
    }

    #[test]
    fn an_identity_mismatch_is_discarded() {
        let (_temp, data_dir) = temp_data_dir();
        let journal = journal(&data_dir);
        let draft = draft("identity");
        let path = journal.write(&draft).expect("write");
        let other_buffer = BufferId::mint();
        let renamed = std::path::Path::new(&path.to_string())
            .parent()
            .expect("parent")
            .join(format!("{}.draft", other_buffer.as_str()));
        std::fs::rename(path.to_string(), &renamed).expect("rename");
        let report = journal.recover(false).expect("recover");
        assert!(report.drafts.is_empty());
        assert_eq!(report.discarded[0].reason, DiscardReason::IdentityMismatch);
    }

    // `temp_dir_counted` is just `temp_data_dir` under a different name for readability above.
    fn temp_dir_counted() -> (tempfile::TempDir, codedon_model::AbsolutePath) {
        temp_data_dir()
    }

    #[test]
    fn the_default_caps_are_the_researched_numbers() {
        let caps = DraftCaps::default();
        assert_eq!(caps.max_payload_bytes, 4 * 1024 * 1024);
        assert_eq!(caps.max_dir_bytes, 64 * 1024 * 1024);
        assert_eq!(caps.retention_days, 14);
    }
}
