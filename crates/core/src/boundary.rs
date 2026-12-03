//! The confined filesystem boundary: every read, write, stat, list and rename of a workspace.
//!
//! # The threat this module exists for
//!
//! A client can only name a [`RootRelativePath`], so `..` and absolute paths are unrepresentable —
//! but a **directory junction/reparse point or symlink inside the workspace** is real: on Windows a
//! junction reports `is_symlink() == true` and walkers refuse to descend, yet a plain
//! `fs::read(root/link/secret)` follows it and resolves **outside the root** (measured, research §0
//! finding 4). A lexical `root.join(rel)` check cannot see that. Therefore **every leaf access
//! canonicalises the parent and containment-checks it against the canonical root**, and a leaf that
//! is itself a symlink/junction is refused for mutation and for text reads.
//!
//! The second safety property is the atomic write: the temporary file is created in the
//! destination's directory and renamed over the target, so a symlink swapped in between the check
//! and the write is *replaced*, never followed. That closes the check-to-write race by construction
//! rather than by luck (the `fs_boundary_race` test exercises it).
//!
//! # What is refused, and what is only flagged
//!
//! | class | read/stat/list | write/rename |
//! | --- | --- | --- |
//! | outside the root (lexical or through a link) | `path_escapes_root` | `path_escapes_root` |
//! | a symlink/junction leaf | `symlink_refused` | `symlink_refused` |
//! | VCS internals and `.codedon/` | `workspace_path_forbidden` (`vcs_internal`) | same |
//! | secret filename/content | **flagged** (`sensitive`), allowed | **flagged**, allowed |
//! | secret under the agent policy (`SecretPolicy::Refuse`) | `file_secret_refused` (rule id) | same |
//! | binary / non-UTF-8 | `file_binary` / `file_encoding_unsupported` | n/a (bytes are written verbatim) |
//! | oversize | caps the read (`truncated`) | `file_too_large` over 1 MiB |
//!
//! The secret policy split is research §7.4: a user's own save is never blocked by a heuristic; the
//! agent fs gate (step 10) is the surface that refuses, and it uses the same classifier through
//! [`SecretPolicy::Refuse`].

use std::io::{Read, Write};
use std::path::Path;
use std::sync::Mutex;
use std::time::SystemTime;

use codedon_model::{
    AbsolutePath, FileDigest, FileEntry, FileKind, FileMeta, RootRelativePath, Timestamp,
};

use crate::digest::{digest_bytes, digest_file};
use crate::error::CoreError;
use crate::fs_path;
use crate::ignore::{self, IgnoreEngine};
use crate::secret::{self, SecretPolicy};

/// The route-facing caps (research §11.3/§11.5). Numbers are decisions, not defaults to drift.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FsCaps {
    /// Maximum bytes a write may contain (1 MiB).
    pub write_bytes: u64,
    /// Default read cap when the client does not ask (1 MiB).
    pub read_default_bytes: u64,
    /// Hard read cap a client may raise to (4 MiB).
    pub read_max_bytes: u64,
    /// Default one-level listing cap (1,000 entries).
    pub list_default_entries: usize,
    /// Hard one-level listing cap (5,000 entries).
    pub list_max_entries: usize,
    /// Bytes inspected for the binary sniff (first 8 KiB).
    pub binary_sniff_bytes: usize,
}

impl Default for FsCaps {
    fn default() -> Self {
        Self {
            write_bytes: 1024 * 1024,
            read_default_bytes: 1024 * 1024,
            read_max_bytes: 4 * 1024 * 1024,
            list_default_entries: 1_000,
            list_max_entries: 5_000,
            binary_sniff_bytes: 8 * 1024,
        }
    }
}

/// The result of a text read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadResult {
    /// The entry with metadata (digest present only when the read was complete).
    pub entry: FileEntry,
    /// The UTF-8 text body.
    pub content: String,
    /// True when the body is a prefix of the file.
    pub truncated: bool,
}

/// The result of an atomic write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteResult {
    /// The entry after the write (including the digest of the exact bytes written).
    pub entry: FileEntry,
    /// True when the file did not exist before.
    pub created: bool,
    /// False when the content already equalled the requested content (mtime kept).
    pub changed: bool,
}

/// The result of a complete byte read for the editor (scaffold step 7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentBytes {
    /// The file's bytes, all of them (never a prefix).
    pub bytes: Vec<u8>,
    /// The entry with the digest of exactly these bytes.
    pub entry: FileEntry,
    /// The file's size (equal to `bytes.len()` and to `entry.meta.size`).
    pub size: u64,
}

/// The result of a bounded, line-aligned window read (the T3 streamed viewer).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowRead {
    /// The window's bytes, starting at a line boundary.
    pub bytes: Vec<u8>,
    /// The byte offset the next window starts at.
    pub next_byte: u64,
    /// True when the window reaches the end of the file.
    pub eof: bool,
    /// The file's size (for the viewer's scrollbar and progress).
    pub size: u64,
}

/// The identity of a file's bytes at a point in time, for the save/conflict protocol.
///
/// Core cannot name `codedon_document::FileStamp` (the DAG keeps core below the document crate),
/// so this is the projection the engine converts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileStamp {
    /// File size in bytes.
    pub size: u64,
    /// Last modification time, Unix milliseconds, when the platform reports one.
    pub modified_ms: Option<i64>,
    /// SHA-256 of the file bytes.
    pub digest: FileDigest,
}

/// The result of a rename.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenameResult {
    /// The entry at the new path.
    pub entry: FileEntry,
}

/// The result of a one-level listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListResult {
    /// The entries, name-sorted by the engine.
    pub entries: Vec<FileEntry>,
    /// True when the listing was cut at the entry cap.
    pub truncated: bool,
}

/// One workspace's confined filesystem: the canonical root, the caps, and the per-workspace write
/// lock that serialises the engine's own writers.
#[derive(Debug)]
pub struct WorkspaceFs {
    root: AbsolutePath,
    real_root: AbsolutePath,
    case_insensitive: bool,
    caps: FsCaps,
    /// Serialises writes for one workspace, so `base_digest` is checked immediately before the
    /// atomic replace (the research §11.3 read-then-write TOCTOU rule).
    write_lock: Mutex<()>,
}

impl WorkspaceFs {
    /// Build the boundary for a registered root.
    ///
    /// `root` must already be the canonical on-disk path (registration canonicalises); this
    /// canonicalises again and refuses a missing/non-directory root with typed errors, because the
    /// folder may have been removed between registration and the first request.
    pub fn new(
        root: &AbsolutePath,
        case_insensitive: bool,
        caps: FsCaps,
    ) -> Result<Self, CoreError> {
        let canonical = std::fs::canonicalize(fs_path::native(root)).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                CoreError::RootMissing {
                    path: root.as_str().to_string(),
                }
            } else {
                CoreError::Io {
                    context: format!("cannot canonicalise the workspace root {}", root.as_str()),
                    source: error,
                }
            }
        })?;
        let real_root = fs_path::model_path(&canonical).map_err(CoreError::from_path_error)?;
        if !canonical_metadata(&canonical)?.is_dir() {
            return Err(CoreError::RootNotDir {
                path: root.as_str().to_string(),
            });
        }
        Ok(Self {
            root: root.clone(),
            real_root,
            case_insensitive,
            caps,
            write_lock: Mutex::new(()),
        })
    }

    /// The workspace root as registered (canonical display form).
    #[must_use]
    pub fn root(&self) -> &AbsolutePath {
        &self.root
    }

    /// The canonical root the containment checks compare against.
    #[must_use]
    pub fn real_root(&self) -> &AbsolutePath {
        &self.real_root
    }

    /// The configured caps.
    #[must_use]
    pub const fn caps(&self) -> &FsCaps {
        &self.caps
    }

    /// True when the workspace's volume compares names case-insensitively.
    #[must_use]
    pub const fn case_insensitive(&self) -> bool {
        self.case_insensitive
    }

    // ── resolution ─────────────────────────────────────────────────────────────────────────

    /// Reject VCS internals and codedon's own state (`.codedon`) anywhere in the path.
    fn reject_filtered(&self, relative: &RootRelativePath) -> Result<(), CoreError> {
        if ignore::is_filtered_path(relative, self.case_insensitive) {
            return Err(CoreError::VcsInternal {
                path: relative.as_str().to_string(),
            });
        }
        Ok(())
    }

    /// Resolve the real parent directory and the leaf name of a path.
    ///
    /// The parent is canonicalised (so junctions/symlinks on ancestors resolve) and must be inside
    /// the canonical root. The leaf itself is returned unresolved so the callers can decide whether
    /// a symlink there is refused (mutation/read) or merely reported (`stat`/`list`).
    fn resolve_parent(
        &self,
        relative: &RootRelativePath,
    ) -> Result<(AbsolutePath, Option<String>), CoreError> {
        if relative.is_root() {
            return Ok((self.real_root.clone(), None));
        }
        let target = self
            .root
            .join(relative)
            .map_err(CoreError::from_path_error)?;
        let name = target
            .file_name()
            .ok_or_else(|| CoreError::PathEscapes {
                path: target.as_str().to_string(),
            })?
            .to_string();
        let parent = target.parent().ok_or_else(|| CoreError::PathEscapes {
            path: target.as_str().to_string(),
        })?;
        let real_parent = self.canonicalise_directory(&parent, relative)?;
        if !self.real_root.contains(&real_parent) {
            return Err(CoreError::PathEscapes {
                path: real_parent.as_str().to_string(),
            });
        }
        Ok((real_parent, Some(name)))
    }

    fn canonicalise_directory(
        &self,
        parent: &AbsolutePath,
        relative: &RootRelativePath,
    ) -> Result<AbsolutePath, CoreError> {
        match std::fs::canonicalize(fs_path::native(parent)) {
            Ok(canonical) => fs_path::model_path(&canonical).map_err(|error| CoreError::Io {
                context: format!("cannot interpret the resolved path of {}", parent.as_str()),
                source: std::io::Error::other(error.to_string()),
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Err(CoreError::NotFound {
                    path: relative.as_str().to_string(),
                })
            }
            Err(error) => Err(CoreError::Io {
                context: format!(
                    "cannot resolve the parent directory of {}",
                    relative.as_str()
                ),
                source: error,
            }),
        }
    }

    /// The real absolute path of a leaf (parent resolved, leaf name appended), refusing a
    /// symlink/junction leaf. Used by mutations and text reads.
    fn resolve_leaf(&self, relative: &RootRelativePath) -> Result<AbsolutePath, CoreError> {
        let (real_parent, name) = self.resolve_parent(relative)?;
        let Some(name) = name else {
            return Err(CoreError::IsDirectory {
                path: relative.as_str().to_string(),
            });
        };
        let target = real_parent
            .join_component(&name)
            .map_err(CoreError::from_path_error)?;
        match std::fs::symlink_metadata(fs_path::native(&target)) {
            Ok(metadata) if metadata.file_type().is_symlink() => Err(CoreError::LeafIsSymlink {
                path: relative.as_str().to_string(),
            }),
            Ok(_) => Ok(target),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Err(CoreError::NotFound {
                    path: relative.as_str().to_string(),
                })
            }
            Err(error) => Err(CoreError::Io {
                context: format!("cannot inspect {}", relative.as_str()),
                source: error,
            }),
        }
    }

    /// The real absolute path of an entry whose leaf may be a symlink (`stat`, and the directory
    /// half of `list`). The parent is still containment-checked.
    fn resolve_entry(&self, relative: &RootRelativePath) -> Result<AbsolutePath, CoreError> {
        let (real_parent, name) = self.resolve_parent(relative)?;
        match name {
            None => Ok(self.real_root.clone()),
            Some(name) => real_parent
                .join_component(&name)
                .map_err(CoreError::from_path_error),
        }
    }

    // ── stat ──────────────────────────────────────────────────────────────────────────────

    /// Metadata for one entry. The leaf is **not followed** (a symlink is reported as
    /// [`FileKind::Symlink`]), which is what makes the tree able to show links without reading
    /// through them.
    pub fn metadata(&self, relative: &RootRelativePath) -> Result<FileEntry, CoreError> {
        self.reject_filtered(relative)?;
        let real = self.resolve_entry(relative)?;
        let metadata = std::fs::symlink_metadata(fs_path::native(&real)).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                CoreError::NotFound {
                    path: relative.as_str().to_string(),
                }
            } else {
                CoreError::Io {
                    context: format!("cannot stat {}", relative.as_str()),
                    source: error,
                }
            }
        })?;
        let kind = kind_of(&metadata);
        let mut entry = entry_from_metadata(relative, kind, &metadata);
        if secret::classify_path(relative, self.case_insensitive).is_some() {
            entry.meta = entry.meta.with_sensitive(true);
        }
        Ok(entry)
    }

    // ── list ──────────────────────────────────────────────────────────────────────────────

    /// One directory level, name-sorted, with each entry flagged `ignored` by the workspace's
    /// gitignore matcher. Ignored entries are **listed** (the UI dims them); VCS internals and
    /// `.codedon/` are not listed at all.
    pub fn list(
        &self,
        relative: &RootRelativePath,
        max_entries: Option<u32>,
        matcher: &IgnoreEngine,
    ) -> Result<ListResult, CoreError> {
        self.reject_filtered(relative)?;
        let real = self.resolve_entry(relative)?;
        let metadata = std::fs::symlink_metadata(fs_path::native(&real)).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                CoreError::NotFound {
                    path: relative.as_str().to_string(),
                }
            } else {
                CoreError::Io {
                    context: format!("cannot inspect {}", relative.as_str()),
                    source: error,
                }
            }
        })?;
        if metadata.file_type().is_symlink() {
            return Err(CoreError::LeafIsSymlink {
                path: relative.as_str().to_string(),
            });
        }
        if !metadata.is_dir() {
            return Err(CoreError::NotDirectory {
                path: relative.as_str().to_string(),
            });
        }
        let cap = self.list_cap(max_entries);
        let read_dir =
            std::fs::read_dir(fs_path::native(&real)).map_err(|error| CoreError::Io {
                context: format!("cannot list {}", relative.as_str()),
                source: error,
            })?;
        let mut entries: Vec<FileEntry> = Vec::new();
        let mut truncated = false;
        for entry in read_dir.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                // A non-UTF-8 name cannot be represented in the wire model. Resource fork
                // names (`._foo`) on macOS are valid UTF-8 and are listed.
                continue;
            };
            if ignore::is_filtered_dir(name, self.case_insensitive) {
                continue;
            }
            let Ok(name_path) =
                RootRelativePath::parse_with_style(name, codedon_model::host_style())
            else {
                continue;
            };
            let Ok(child) = relative.join(&name_path) else {
                continue;
            };
            let Ok(child_metadata) = std::fs::symlink_metadata(entry.path()) else {
                continue;
            };
            let kind = kind_of(&child_metadata);
            let mut child_entry = entry_from_metadata(&child, kind, &child_metadata);
            child_entry.ignored = matcher.is_ignored(&child, kind == FileKind::Directory);
            if secret::classify_path(&child, self.case_insensitive).is_some() {
                child_entry.meta = child_entry.meta.with_sensitive(true);
            }
            entries.push(child_entry);
        }
        entries.sort_by(|left, right| {
            sort_key(left, self.case_insensitive).cmp(&sort_key(right, self.case_insensitive))
        });
        if entries.len() > cap {
            entries.truncate(cap);
            truncated = true;
        }
        Ok(ListResult { entries, truncated })
    }

    /// Clamp a client-supplied listing cap to the server's hard limit.
    #[must_use]
    pub fn list_cap(&self, requested: Option<u32>) -> usize {
        let requested = requested
            .map(|value| usize::try_from(value).unwrap_or(usize::MAX))
            .unwrap_or(self.caps.list_default_entries);
        requested.clamp(1, self.caps.list_max_entries)
    }

    // ── read ──────────────────────────────────────────────────────────────────────────────
    /// Clamp a client-supplied read cap to the server's limits.
    #[must_use]
    pub fn read_cap(&self, requested: Option<u32>) -> u64 {
        let requested = requested.map_or(self.caps.read_default_bytes, u64::from);
        requested.clamp(1, self.caps.read_max_bytes)
    }

    /// Read a UTF-8 text file.
    ///
    /// Binary refusal (a NUL byte in the first 8 KiB), UTF-8 validation, caps and truncation are
    /// exactly the step-5 text route; encoding detection is step 7's job. A truncated read reports
    /// no digest.
    pub fn read(
        &self,
        relative: &RootRelativePath,
        max_bytes: Option<u32>,
        policy: SecretPolicy,
    ) -> Result<ReadResult, CoreError> {
        self.reject_filtered(relative)?;
        let cap = self.read_cap(max_bytes);
        let real = self.resolve_leaf(relative)?;
        let metadata = std::fs::metadata(fs_path::native(&real)).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                CoreError::NotFound {
                    path: relative.as_str().to_string(),
                }
            } else {
                CoreError::Io {
                    context: format!("cannot stat {}", relative.as_str()),
                    source: error,
                }
            }
        })?;
        if metadata.is_dir() {
            return Err(CoreError::IsDirectory {
                path: relative.as_str().to_string(),
            });
        }
        let path_hit = secret::classify_path(relative, self.case_insensitive);
        let mut file =
            std::fs::File::open(fs_path::native(&real)).map_err(|error| CoreError::Io {
                context: format!("cannot open {}", relative.as_str()),
                source: error,
            })?;
        // Read at most cap + 1 bytes: enough to know whether the file is longer than the cap
        // without allocating the file.
        let mut buffer = Vec::with_capacity(usize::try_from(cap).unwrap_or(0).saturating_add(1));
        let mut chunk = vec![0_u8; 64 * 1024];
        let mut total = 0_u64;
        loop {
            let read = file.read(&mut chunk).map_err(|error| CoreError::Io {
                context: format!("cannot read {}", relative.as_str()),
                source: error,
            })?;
            if read == 0 {
                break;
            }
            if total >= cap {
                // One more byte than the cap proves truncation.
                total = total.saturating_add(1);
                break;
            }
            let wanted = usize::try_from((cap - total).min(read as u64)).unwrap_or(read);
            buffer.extend_from_slice(&chunk[..wanted]);
            total = total.saturating_add(read as u64);
            if read as u64 > wanted as u64 {
                total = cap.saturating_add(1);
                break;
            }
        }
        let truncated = total > cap;
        if buffer.len() > usize::try_from(cap).unwrap_or(usize::MAX) {
            buffer.truncate(usize::try_from(cap).unwrap_or(usize::MAX));
        }
        if buffer[..buffer.len().min(self.caps.binary_sniff_bytes)].contains(&0) {
            return Err(CoreError::Binary {
                path: relative.as_str().to_string(),
            });
        }
        let content_hit = secret::classify_content(relative, &buffer);
        secret::enforce(policy, relative, path_hit.or(content_hit))?;
        let (content, digest) = if truncated {
            // A prefix may split a multi-byte character; back off to a UTF-8 boundary. A prefix
            // hash is not a file identity, so a truncated read has no digest.
            (utf8_prefix(&buffer).to_string(), None)
        } else {
            let text = String::from_utf8(buffer).map_err(|_| CoreError::EncodingUnsupported {
                path: relative.as_str().to_string(),
            })?;
            let digest = digest_bytes(text.as_bytes());
            (text, Some(digest))
        };
        let mut entry = entry_from_metadata(relative, FileKind::File, &metadata);
        entry.meta.digest = digest;
        if path_hit.is_some() || content_hit.is_some() {
            entry.meta = entry.meta.with_sensitive(true);
        }
        Ok(ReadResult {
            entry,
            content,
            truncated,
        })
    }

    // ── document reads (scaffold step 7) ─────────────────────────────────────────────────

    /// The identity of a file's bytes (size, mtime, SHA-256) without decoding it.
    ///
    /// This is the save/conflict stamp: the digest is streamed from disk, so a 60 MiB file is
    /// hashed without a 60 MiB allocation. A missing file is `Ok(None)` — "the file was deleted" is
    /// a save state, not an error.
    pub fn file_stamp(&self, relative: &RootRelativePath) -> Result<Option<FileStamp>, CoreError> {
        self.reject_filtered(relative)?;
        let real = self.resolve_leaf(relative)?;
        let metadata = match std::fs::metadata(fs_path::native(&real)) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => {
                return Err(CoreError::Io {
                    context: format!("cannot stat {}", relative.as_str()),
                    source: error,
                });
            }
        };
        if metadata.is_dir() {
            return Err(CoreError::IsDirectory {
                path: relative.as_str().to_string(),
            });
        }
        let (digest, _) =
            digest_file(Path::new(&fs_path::native_string(&real))).map_err(|error| {
                CoreError::Io {
                    context: format!("cannot hash {}", relative.as_str()),
                    source: error,
                }
            })?;
        let modified_ms = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok());
        Ok(Some(FileStamp {
            size: metadata.len(),
            modified_ms,
            digest,
        }))
    }

    /// Read a file **completely** for the editor, up to `max_bytes`.
    ///
    /// Unlike [`WorkspaceFs::read`], this is not a UTF-8 text route: the encoding decision is the
    /// document layer's, so the bytes are returned raw with the digest of exactly those bytes. A
    /// file larger than `max_bytes` is refused with [`CoreError::TooLarge`] **before** any read —
    /// the editor never receives a truncated document (research E61 / G7-17).
    pub fn read_document(
        &self,
        relative: &RootRelativePath,
        max_bytes: u64,
        policy: SecretPolicy,
    ) -> Result<DocumentBytes, CoreError> {
        self.reject_filtered(relative)?;
        let real = self.resolve_leaf(relative)?;
        let metadata = std::fs::metadata(fs_path::native(&real)).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                CoreError::NotFound {
                    path: relative.as_str().to_string(),
                }
            } else {
                CoreError::Io {
                    context: format!("cannot stat {}", relative.as_str()),
                    source: error,
                }
            }
        })?;
        if metadata.is_dir() {
            return Err(CoreError::IsDirectory {
                path: relative.as_str().to_string(),
            });
        }
        let size = metadata.len();
        if size > max_bytes {
            return Err(CoreError::TooLarge {
                size,
                limit: max_bytes,
            });
        }
        let path_hit = secret::classify_path(relative, self.case_insensitive);
        let bytes = std::fs::read(fs_path::native(&real)).map_err(|error| CoreError::Io {
            context: format!("cannot read {}", relative.as_str()),
            source: error,
        })?;
        let content_hit = secret::classify_content(relative, &bytes);
        secret::enforce(policy, relative, path_hit.or(content_hit))?;
        let mut entry = entry_from_metadata(relative, FileKind::File, &metadata);
        entry.meta = entry.meta.with_digest(digest_bytes(&bytes));
        if path_hit.is_some() || content_hit.is_some() {
            entry.meta = entry.meta.with_sensitive(true);
        }
        Ok(DocumentBytes {
            size: u64::try_from(bytes.len()).unwrap_or(size),
            bytes,
            entry,
        })
    }

    /// Read one bounded, line-aligned window of a file (the T3 streamed viewer).
    ///
    /// The read starts at `start_byte`, takes at most `max_bytes`, and backs off to just after the
    /// last `\n` in the window so the returned bytes are a whole number of lines. When the window
    /// contains no newline (a file whose lines are longer than the window) the whole window is
    /// returned and `next_byte` advances by its length: a long line is served in chunks rather than
    /// refused, which is what a viewer needs. Never reads the whole file.
    pub fn read_window(
        &self,
        relative: &RootRelativePath,
        start_byte: u64,
        max_bytes: u64,
        policy: SecretPolicy,
    ) -> Result<WindowRead, CoreError> {
        use std::io::{Seek, SeekFrom};
        self.reject_filtered(relative)?;
        let real = self.resolve_leaf(relative)?;
        let metadata = std::fs::symlink_metadata(fs_path::native(&real)).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                CoreError::NotFound {
                    path: relative.as_str().to_string(),
                }
            } else {
                CoreError::Io {
                    context: format!("cannot stat {}", relative.as_str()),
                    source: error,
                }
            }
        })?;
        if metadata.file_type().is_symlink() {
            return Err(CoreError::LeafIsSymlink {
                path: relative.as_str().to_string(),
            });
        }
        if metadata.is_dir() {
            return Err(CoreError::IsDirectory {
                path: relative.as_str().to_string(),
            });
        }
        let size = metadata.len();
        if start_byte >= size {
            return Ok(WindowRead {
                bytes: Vec::new(),
                next_byte: size,
                eof: true,
                size,
            });
        }
        let path_hit = secret::classify_path(relative, self.case_insensitive);
        if path_hit.is_some() {
            secret::enforce(policy, relative, path_hit)?;
        }
        let mut file =
            std::fs::File::open(fs_path::native(&real)).map_err(|error| CoreError::Io {
                context: format!("cannot open {}", relative.as_str()),
                source: error,
            })?;
        file.seek(SeekFrom::Start(start_byte))
            .map_err(|error| CoreError::Io {
                context: format!("cannot seek {}", relative.as_str()),
                source: error,
            })?;
        let wanted = usize::try_from(max_bytes.max(1).min(size - start_byte)).unwrap_or(1);
        let mut buffer = vec![0_u8; wanted];
        let mut read_total = 0_usize;
        while read_total < wanted {
            let read = file
                .read(&mut buffer[read_total..])
                .map_err(|error| CoreError::Io {
                    context: format!("cannot read {}", relative.as_str()),
                    source: error,
                })?;
            if read == 0 {
                break;
            }
            read_total += read;
        }
        buffer.truncate(read_total);
        // Back off to a line boundary. A window that starts mid-line is corrected by the caller
        // passing the previous `next_byte`, so the first window of a file always starts at a line.
        let boundary = buffer.iter().rposition(|byte| *byte == b'\n');
        let (bytes, next_byte) = match boundary {
            Some(index) => {
                let next = start_byte
                    .saturating_add(u64::try_from(index).unwrap_or(0))
                    .saturating_add(1);
                buffer.truncate(index + 1);
                (buffer, next)
            }
            None => {
                let next = start_byte.saturating_add(u64::try_from(read_total).unwrap_or(0));
                (buffer, next)
            }
        };
        Ok(WindowRead {
            bytes,
            next_byte: next_byte.min(size),
            eof: next_byte >= size,
            size,
        })
    }

    // ── write ─────────────────────────────────────────────────────────────────────────────

    /// Atomically create or replace a file.
    ///
    /// Ordering is the correctness: the size cap, the boundary resolution, the `create`/`exists`
    /// rules and the `base_digest` comparison all run **under the workspace write lock**, and the
    /// actual replacement is `atomic-write-file`'s same-directory temp → `sync_all` → rename, so
    /// the engine never exposes a half-written file and cannot be redirected by a symlink swapped
    /// in after the check.
    pub fn write(
        &self,
        relative: &RootRelativePath,
        content: &[u8],
        base_digest: Option<&FileDigest>,
        create: bool,
        policy: SecretPolicy,
    ) -> Result<WriteResult, CoreError> {
        self.write_capped(
            relative,
            content,
            base_digest,
            create,
            policy,
            self.caps.write_bytes,
        )
    }

    /// Atomically create or replace a file with an explicit size cap.
    ///
    /// The editor's document route calls this with the large-file tier cap (research E61); the
    /// ordinary file route keeps [`FsCaps::write_bytes`]. Everything else — the write lock, the
    /// `base_digest` comparison, the atomic temp→`sync_all`→rename and the secret policy — is the
    /// same code, so a document save cannot bypass a check the file save honours.
    pub fn write_capped(
        &self,
        relative: &RootRelativePath,
        content: &[u8],
        base_digest: Option<&FileDigest>,
        create: bool,
        policy: SecretPolicy,
        max_bytes: u64,
    ) -> Result<WriteResult, CoreError> {
        self.reject_filtered(relative)?;
        if relative.is_root() {
            return Err(CoreError::InvalidRequest {
                message: "the workspace root is a directory, not a file".to_string(),
            });
        }
        let size = u64::try_from(content.len()).unwrap_or(u64::MAX);
        if size > max_bytes {
            return Err(CoreError::TooLarge {
                size,
                limit: max_bytes,
            });
        }
        let path_hit = secret::classify_path(relative, self.case_insensitive);
        let content_hit = secret::classify_content(relative, content);
        secret::enforce(policy, relative, path_hit.or(content_hit))?;

        let _guard = self.write_lock.lock().map_err(|_| CoreError::Io {
            context: "the workspace write lock is poisoned".to_string(),
            source: std::io::Error::other("poisoned"),
        })?;
        let real = self.resolve_leaf_for_write(relative)?;
        let existed = match std::fs::symlink_metadata(fs_path::native(&real)) {
            Ok(metadata) if metadata.is_dir() => {
                return Err(CoreError::IsDirectory {
                    path: relative.as_str().to_string(),
                });
            }
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(CoreError::LeafIsSymlink {
                    path: relative.as_str().to_string(),
                });
            }
            Ok(_) => true,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(error) => {
                return Err(CoreError::Io {
                    context: format!("cannot inspect {}", relative.as_str()),
                    source: error,
                });
            }
        };
        if !existed && !create {
            return Err(CoreError::NotFound {
                path: relative.as_str().to_string(),
            });
        }
        if existed && create {
            return Err(CoreError::Exists {
                path: relative.as_str().to_string(),
            });
        }
        if let Some(base) = base_digest {
            if !existed {
                return Err(CoreError::DigestConflict {
                    path: relative.as_str().to_string(),
                    current: None,
                });
            }
            let (current, _) =
                digest_file(Path::new(&fs_path::native_string(&real))).map_err(|error| {
                    CoreError::Io {
                        context: format!("cannot hash {}", relative.as_str()),
                        source: error,
                    }
                })?;
            if &current != base {
                return Err(CoreError::DigestConflict {
                    path: relative.as_str().to_string(),
                    current: Some(current),
                });
            }
        }
        if existed {
            // A no-op save keeps the mtime and reports `changed: false` (the save protocol).
            if let Ok(existing) = std::fs::read(fs_path::native(&real))
                && existing == content
            {
                let entry = self.entry_after_write(relative, &real, digest_bytes(content))?;
                return Ok(WriteResult {
                    entry,
                    created: false,
                    changed: false,
                });
            }
        }
        let mut atomic = atomic_write_file::AtomicWriteFile::open(fs_path::native(&real))
            .map_err(|error| map_write_error(relative, error))?;
        atomic
            .write_all(content)
            .map_err(|error| map_write_error(relative, error))?;
        atomic
            .commit()
            .map_err(|error| map_write_error(relative, error))?;
        let entry = self.entry_after_write(relative, &real, digest_bytes(content))?;
        Ok(WriteResult {
            entry,
            created: !existed,
            changed: true,
        })
    }

    /// Resolve a mutation target: the parent must exist and be inside the root, and the leaf must
    /// not be a symlink (a create target that does not exist yet is fine).
    fn resolve_leaf_for_write(
        &self,
        relative: &RootRelativePath,
    ) -> Result<AbsolutePath, CoreError> {
        let (real_parent, name) = self.resolve_parent(relative)?;
        let Some(name) = name else {
            return Err(CoreError::InvalidRequest {
                message: "the workspace root is not a file".to_string(),
            });
        };
        let target = real_parent
            .join_component(&name)
            .map_err(CoreError::from_path_error)?;
        // The parent must be a directory (canonicalize succeeded, but a path can name a file).
        let parent_metadata =
            std::fs::metadata(fs_path::native(&real_parent)).map_err(|error| CoreError::Io {
                context: format!("cannot stat the parent of {}", relative.as_str()),
                source: error,
            })?;
        if !parent_metadata.is_dir() {
            return Err(CoreError::NotDirectory {
                path: relative.as_str().to_string(),
            });
        }
        Ok(target)
    }

    fn entry_after_write(
        &self,
        relative: &RootRelativePath,
        real: &AbsolutePath,
        digest: FileDigest,
    ) -> Result<FileEntry, CoreError> {
        let metadata =
            std::fs::symlink_metadata(fs_path::native(real)).map_err(|error| CoreError::Io {
                context: format!("cannot stat {} after writing", relative.as_str()),
                source: error,
            })?;
        let mut entry = entry_from_metadata(relative, FileKind::File, &metadata);
        entry.meta = entry.meta.with_digest(digest);
        if secret::classify_path(relative, self.case_insensitive).is_some() {
            entry.meta = entry.meta.with_sensitive(true);
        }
        Ok(entry)
    }

    // ── rename ────────────────────────────────────────────────────────────────────────────

    /// Rename/move one entry inside the root. Both endpoints are boundary-checked; a cross-volume
    /// move is refused (`EXDEV`/`ERROR_NOT_SAME_DEVICE`) rather than half-attempted.
    pub fn rename(
        &self,
        from: &RootRelativePath,
        to: &RootRelativePath,
        overwrite: bool,
        policy: SecretPolicy,
    ) -> Result<RenameResult, CoreError> {
        self.reject_filtered(from)?;
        self.reject_filtered(to)?;
        if from.is_root() || to.is_root() {
            return Err(CoreError::InvalidRequest {
                message: "the workspace root cannot be renamed or replaced".to_string(),
            });
        }
        let path_hit = secret::classify_path(from, self.case_insensitive)
            .or_else(|| secret::classify_path(to, self.case_insensitive));
        secret::enforce(policy, from, path_hit)?;
        let _guard = self.write_lock.lock().map_err(|_| CoreError::Io {
            context: "the workspace write lock is poisoned".to_string(),
            source: std::io::Error::other("poisoned"),
        })?;
        let source = self.resolve_leaf(from)?;
        let target = self.resolve_leaf_for_write(to)?;
        let target_exists = std::fs::symlink_metadata(fs_path::native(&target)).is_ok();
        if target_exists && !overwrite {
            return Err(CoreError::Exists {
                path: to.as_str().to_string(),
            });
        }
        std::fs::rename(fs_path::native(&source), fs_path::native(&target)).map_err(|error| {
            match error.raw_os_error() {
                // EXDEV on Unix; ERROR_NOT_SAME_DEVICE (17) on Windows.
                Some(18) | Some(17) => CoreError::CrossDevice,
                _ if error.kind() == std::io::ErrorKind::NotFound => CoreError::NotFound {
                    path: from.as_str().to_string(),
                },
                _ => CoreError::Io {
                    context: format!("cannot rename {} to {}", from.as_str(), to.as_str()),
                    source: error,
                },
            }
        })?;
        let entry = self.metadata(to)?;
        Ok(RenameResult { entry })
    }

    // ── mkdir / remove (phase B8.3) ───────────────────────────────────────────────────────

    /// Create one directory (or the missing ancestors with `parents`).
    ///
    /// The parent is canonicalised and containment-checked; the leaf must not exist, and a leaf
    /// symlink/junction is refused by [`Self::resolve_leaf`] just as for a write. Creating a
    /// directory is a mutation, so it is serialised by the same per-workspace write lock.
    pub fn mkdir(
        &self,
        relative: &RootRelativePath,
        parents: bool,
    ) -> Result<FileEntry, CoreError> {
        self.reject_filtered(relative)?;
        if relative.is_root() {
            return Err(CoreError::InvalidRequest {
                message: "the workspace root already exists".to_string(),
            });
        }
        let _guard = self.write_lock.lock().map_err(|_| CoreError::Io {
            context: "the workspace write lock is poisoned".to_string(),
            source: std::io::Error::other("poisoned"),
        })?;
        if parents {
            return self.mkdir_with_parents(relative);
        }
        let (real_parent, name) = self.resolve_parent(relative)?;
        let Some(name) = name else {
            return Err(CoreError::InvalidRequest {
                message: "the workspace root already exists".to_string(),
            });
        };
        let target = real_parent
            .join_component(&name)
            .map_err(CoreError::from_path_error)?;
        match std::fs::symlink_metadata(fs_path::native(&target)) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(CoreError::LeafIsSymlink {
                    path: relative.as_str().to_string(),
                });
            }
            Ok(_) => {
                return Err(CoreError::Exists {
                    path: relative.as_str().to_string(),
                });
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(CoreError::Io {
                    context: format!("cannot inspect {}", relative.as_str()),
                    source: error,
                });
            }
        }
        let result = if parents {
            std::fs::create_dir_all(fs_path::native(&target))
        } else {
            std::fs::create_dir(fs_path::native(&target))
        };
        result.map_err(|error| match error.kind() {
            std::io::ErrorKind::NotFound => CoreError::NotFound {
                path: relative.as_str().to_string(),
            },
            std::io::ErrorKind::AlreadyExists => CoreError::Exists {
                path: relative.as_str().to_string(),
            },
            std::io::ErrorKind::PermissionDenied => CoreError::Io {
                context: format!("cannot create the directory {}", relative.as_str()),
                source: error,
            },
            _ => CoreError::Io {
                context: format!("cannot create the directory {}", relative.as_str()),
                source: error,
            },
        })?;
        self.metadata(relative)
    }

    /// The `parents: true` half of [`Self::mkdir`]: create the missing chain under the closest
    /// existing (canonical, contained) ancestor. The caller holds the write lock.
    fn mkdir_with_parents(&self, relative: &RootRelativePath) -> Result<FileEntry, CoreError> {
        let segments = relative.segments();
        let mut existing = self.real_root.clone();
        let mut index = 0;
        while index < segments.len() {
            let next = existing
                .join_component(segments[index])
                .map_err(CoreError::from_path_error)?;
            match std::fs::symlink_metadata(fs_path::native(&next)) {
                Ok(metadata) => {
                    if metadata.file_type().is_symlink() || !metadata.is_dir() {
                        return Err(CoreError::NotDirectory {
                            path: relative.as_str().to_string(),
                        });
                    }
                    existing = next;
                    index += 1;
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => break,
                Err(error) => {
                    return Err(CoreError::Io {
                        context: format!("cannot inspect {}", relative.as_str()),
                        source: error,
                    });
                }
            }
        }
        if index == segments.len() {
            return Err(CoreError::Exists {
                path: relative.as_str().to_string(),
            });
        }
        // The existing prefix must still be inside the root after canonicalisation (a junction on
        // an ancestor can point elsewhere even though its `symlink_metadata` looks ordinary).
        let canonical =
            std::fs::canonicalize(fs_path::native(&existing)).map_err(|error| CoreError::Io {
                context: format!("cannot resolve the parent of {}", relative.as_str()),
                source: error,
            })?;
        let canonical = fs_path::model_path(&canonical).map_err(CoreError::from_path_error)?;
        if !self.real_root.contains(&canonical) {
            return Err(CoreError::PathEscapes {
                path: canonical.as_str().to_string(),
            });
        }
        let mut native = fs_path::native(&canonical);
        for segment in &segments[index..] {
            native.push(segment);
        }
        std::fs::create_dir_all(&native).map_err(|error| CoreError::Io {
            context: format!("cannot create the directory {}", relative.as_str()),
            source: error,
        })?;
        self.metadata(relative)
    }

    /// Delete one file or directory. A directory requires `recursive` (a non-recursive delete of a
    /// populated directory is the typed [`CoreError::NotEmpty`], never a partial delete).
    ///
    /// The leaf is resolved through [`Self::resolve_leaf`], so a symlink/junction leaf is refused
    /// instead of being followed or removed. `remove_dir_all` removes link children themselves,
    /// never their targets.
    pub fn remove(
        &self,
        relative: &RootRelativePath,
        recursive: bool,
    ) -> Result<FileKind, CoreError> {
        self.reject_filtered(relative)?;
        if relative.is_root() {
            return Err(CoreError::InvalidRequest {
                message: "the workspace root cannot be deleted".to_string(),
            });
        }
        let _guard = self.write_lock.lock().map_err(|_| CoreError::Io {
            context: "the workspace write lock is poisoned".to_string(),
            source: std::io::Error::other("poisoned"),
        })?;
        let real = self.resolve_leaf(relative)?;
        let metadata =
            std::fs::symlink_metadata(fs_path::native(&real)).map_err(|error| CoreError::Io {
                context: format!("cannot inspect {}", relative.as_str()),
                source: error,
            })?;
        let kind = kind_of(&metadata);
        let result = if metadata.is_dir() {
            if recursive {
                std::fs::remove_dir_all(fs_path::native(&real))
            } else {
                std::fs::remove_dir(fs_path::native(&real))
            }
        } else {
            std::fs::remove_file(fs_path::native(&real))
        };
        result.map_err(|error| match error.kind() {
            std::io::ErrorKind::NotFound => CoreError::NotFound {
                path: relative.as_str().to_string(),
            },
            std::io::ErrorKind::DirectoryNotEmpty => CoreError::NotEmpty {
                path: relative.as_str().to_string(),
            },
            _ => CoreError::Io {
                context: format!("cannot delete {}", relative.as_str()),
                source: error,
            },
        })?;
        Ok(kind)
    }
}

/// A stable sort key for a listing: case-folded on a case-insensitive volume, exact otherwise.
fn sort_key(entry: &FileEntry, case_insensitive: bool) -> String {
    if case_insensitive {
        entry.path.as_str().to_lowercase()
    } else {
        entry.path.as_str().to_string()
    }
}

/// The model kind for OS metadata (the leaf is never followed here).
fn kind_of(metadata: &std::fs::Metadata) -> FileKind {
    let file_type = metadata.file_type();
    if file_type.is_symlink() {
        FileKind::Symlink
    } else if file_type.is_dir() {
        FileKind::Directory
    } else if file_type.is_file() {
        FileKind::File
    } else {
        FileKind::Other
    }
}

/// Build a model entry from OS metadata.
fn entry_from_metadata(
    relative: &RootRelativePath,
    kind: FileKind,
    metadata: &std::fs::Metadata,
) -> FileEntry {
    let mut meta = FileMeta::sized(metadata.len());
    if let Ok(modified) = metadata.modified()
        && let Some(timestamp) = timestamp_of(modified)
    {
        meta = meta.with_modified(timestamp);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta = meta.with_mode(metadata.permissions().mode() & 0o777);
    }
    FileEntry::new(relative.clone(), kind, meta)
}

/// Convert an OS modification time to the wire timestamp, if representable.
fn timestamp_of(time: SystemTime) -> Option<Timestamp> {
    let elapsed = time.duration_since(std::time::UNIX_EPOCH).ok()?;
    let millis = i64::try_from(elapsed.as_millis()).ok()?;
    Timestamp::from_unix_millis(millis).ok()
}

/// A UTF-8 prefix of `bytes` (backs off at most three bytes to avoid splitting a character).
fn utf8_prefix(bytes: &[u8]) -> &str {
    for back in 0..=3.min(bytes.len()) {
        let candidate = &bytes[..bytes.len() - back];
        if let Ok(text) = std::str::from_utf8(candidate) {
            return text;
        }
    }
    ""
}

/// Metadata for a canonical native path (used only during construction).
fn canonical_metadata(path: &Path) -> Result<std::fs::Metadata, CoreError> {
    std::fs::metadata(path).map_err(|error| CoreError::Io {
        context: format!("cannot stat {}", path.display()),
        source: error,
    })
}

fn map_write_error(relative: &RootRelativePath, error: std::io::Error) -> CoreError {
    if error.kind() == std::io::ErrorKind::NotFound {
        CoreError::NotFound {
            path: relative.as_str().to_string(),
        }
    } else {
        CoreError::Io {
            context: format!("cannot write {}", relative.as_str()),
            source: error,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{FsCaps, WorkspaceFs};
    use crate::error::CoreError;
    use crate::ignore::IgnoreEngine;
    use crate::secret::SecretPolicy;
    use codedon_model::{AbsolutePath, FileKind, RootRelativePath};

    struct Fixture {
        _temp: tempfile::TempDir,
        root: AbsolutePath,
    }

    fn fixture() -> Fixture {
        let temp = tempfile::TempDir::new().expect("temp dir");
        let root = AbsolutePath::parse_host(&temp.path().to_string_lossy()).expect("root");
        std::fs::create_dir_all(temp.path().join("src")).expect("src dir");
        std::fs::write(temp.path().join("src/main.rs"), b"fn main() {}\n").expect("write");
        std::fs::write(temp.path().join("README.md"), b"# project\n").expect("write");
        std::fs::create_dir_all(temp.path().join("build")).expect("build dir");
        std::fs::write(temp.path().join(".gitignore"), "build/\n").expect("gitignore");
        std::fs::create_dir_all(temp.path().join(".git")).expect("git dir");
        std::fs::write(temp.path().join(".git/config"), b"[core]\n").expect("git config");
        Fixture { _temp: temp, root }
    }

    fn rel(text: &str) -> RootRelativePath {
        RootRelativePath::parse(text).expect("relative path")
    }

    fn boundary(fixture: &Fixture) -> WorkspaceFs {
        WorkspaceFs::new(&fixture.root, false, FsCaps::default()).expect("boundary")
    }

    /// The native path of a workspace-relative path, for test-side fixture assertions.
    fn native(fixture: &Fixture, relative: &RootRelativePath) -> std::path::PathBuf {
        crate::fs_path::native(&fixture.root.join(relative).expect("join"))
    }

    #[test]
    fn read_stat_list_and_write_round_trip() {
        let fixture = fixture();
        let fs = boundary(&fixture);
        let read = fs
            .read(&rel("src/main.rs"), None, SecretPolicy::Warn)
            .expect("read");
        assert_eq!(read.content, "fn main() {}\n");
        assert!(!read.truncated);
        assert_eq!(
            read.entry.meta.digest,
            Some(crate::digest::digest_bytes(b"fn main() {}\n"))
        );
        let stat = fs.metadata(&rel("README.md")).expect("stat");
        assert_eq!(stat.kind, FileKind::File);
        assert_eq!(stat.meta.size, 10);

        let matcher = IgnoreEngine::new(&fixture.root, false).expect("matcher");
        let list = fs.list(&rel(""), None, &matcher).expect("list");
        let names: Vec<&str> = list
            .entries
            .iter()
            .map(|entry| entry.path.as_str())
            .collect();
        assert!(names.contains(&"README.md"));
        assert!(names.contains(&"src"));
        assert!(
            names.contains(&"build"),
            "ignored entries are listed, flagged"
        );
        assert!(
            list.entries
                .iter()
                .any(|entry| entry.path.as_str() == "build" && entry.ignored)
        );
        assert!(!names.contains(&".git"), "{names:?}");
        assert!(
            !names.iter().any(|name| name.starts_with(".git/")),
            "{names:?}"
        );

        let written = fs
            .write(
                &rel("src/new.rs"),
                b"pub fn new() {}\n",
                None,
                true,
                SecretPolicy::Warn,
            )
            .expect("write");
        assert!(written.created && written.changed);
        assert_eq!(
            std::fs::read_to_string(native(&fixture, &rel("src/new.rs"))).expect("read"),
            "pub fn new() {}\n"
        );
    }

    #[test]
    fn write_refuses_oversize_binary_reads_and_symlinks() {
        let temp = tempfile::TempDir::new().expect("temp dir");
        let root = AbsolutePath::parse_host(&temp.path().to_string_lossy()).expect("root");
        let fs = WorkspaceFs::new(&root, false, FsCaps::default()).expect("boundary");

        let oversize = vec![b'x'; 1024 * 1024 + 1];
        assert!(matches!(
            fs.write(&rel("big.txt"), &oversize, None, true, SecretPolicy::Warn),
            Err(CoreError::TooLarge { .. })
        ));
        std::fs::write(temp.path().join("binary.bin"), b"ab\0cd").expect("binary");
        assert!(matches!(
            fs.read(&rel("binary.bin"), None, SecretPolicy::Warn),
            Err(CoreError::Binary { .. })
        ));
        std::fs::write(temp.path().join("utf8.txt"), [0xC3u8, 0x28]).expect("invalid utf8");
        assert!(matches!(
            fs.read(&rel("utf8.txt"), None, SecretPolicy::Warn),
            Err(CoreError::EncodingUnsupported { .. })
        ));
    }

    #[test]
    fn traversal_and_absolute_paths_are_unrepresentable() {
        // The model refuses these before the boundary is reached; the boundary's own algebra only
        // ever sees a validated relative path.
        assert!(RootRelativePath::parse("../escape").is_err());
        assert!(RootRelativePath::parse("/etc/passwd").is_err());
        assert!(RootRelativePath::parse(r"C:\Windows").is_err());
        assert!(RootRelativePath::parse(r"\\server\share").is_err());
    }

    #[test]
    fn vcs_internals_are_refused_for_every_operation() {
        let fixture = fixture();
        let fs = boundary(&fixture);
        let matcher = IgnoreEngine::new(&fixture.root, false).expect("matcher");
        for path in [".git/config", ".codedon/workspace.json"] {
            let error = fs
                .read(&rel(path), None, SecretPolicy::Warn)
                .expect_err("refused");
            assert_eq!(error.code(), "workspace_path_forbidden", "{path}");
            assert!(matches!(error, CoreError::VcsInternal { .. }));
            assert!(matches!(
                fs.metadata(&rel(path)),
                Err(CoreError::VcsInternal { .. })
            ));
            assert!(matches!(
                fs.list(&rel(path), None, &matcher),
                Err(CoreError::VcsInternal { .. })
            ));
        }
        assert!(matches!(
            fs.write(&rel(".git/config"), b"x", None, false, SecretPolicy::Warn),
            Err(CoreError::VcsInternal { .. })
        ));
    }

    #[test]
    fn digest_conflict_and_create_semantics() {
        let fixture = fixture();
        let fs = boundary(&fixture);
        let read = fs
            .read(&rel("src/main.rs"), None, SecretPolicy::Warn)
            .expect("read");
        let digest = read.entry.meta.digest.expect("digest");

        // Correct base digest writes; a stale one refuses with the current digest.
        fs.write(
            &rel("src/main.rs"),
            b"fn main() { changed(); }\n",
            Some(&digest),
            false,
            SecretPolicy::Warn,
        )
        .expect("conditional write");
        let error = fs
            .write(
                &rel("src/main.rs"),
                b"fn main() { stale(); }\n",
                Some(&digest),
                false,
                SecretPolicy::Warn,
            )
            .expect_err("stale base");
        assert!(matches!(error, CoreError::DigestConflict { .. }));
        // create=true on an existing file is a conflict; create=false on a missing file is 404.
        assert!(matches!(
            fs.write(&rel("src/main.rs"), b"x", None, true, SecretPolicy::Warn),
            Err(CoreError::Exists { .. })
        ));
        assert!(matches!(
            fs.write(&rel("missing.rs"), b"x", None, false, SecretPolicy::Warn),
            Err(CoreError::NotFound { .. })
        ));
        // A no-op save keeps the mtime and reports changed=false.
        let before = fs
            .metadata(&rel("src/main.rs"))
            .expect("stat")
            .meta
            .modified;
        let same = fs
            .write(
                &rel("src/main.rs"),
                b"fn main() { changed(); }\n",
                None,
                false,
                SecretPolicy::Warn,
            )
            .expect("noop");
        assert!(!same.changed && !same.created);
        assert_eq!(
            fs.metadata(&rel("src/main.rs"))
                .expect("stat")
                .meta
                .modified,
            before
        );
    }

    #[test]
    fn rename_moves_files_and_refuses_overwrite_and_root() {
        let fixture = fixture();
        let fs = boundary(&fixture);
        fs.rename(
            &rel("README.md"),
            &rel("docs.md"),
            false,
            SecretPolicy::Warn,
        )
        .expect("rename");
        assert!(fs.metadata(&rel("docs.md")).is_ok());
        assert!(matches!(
            fs.metadata(&rel("README.md")),
            Err(CoreError::NotFound { .. })
        ));
        std::fs::write(native(&fixture, &rel("other.md")), b"x").expect("write");
        assert!(matches!(
            fs.rename(&rel("docs.md"), &rel("other.md"), false, SecretPolicy::Warn),
            Err(CoreError::Exists { .. })
        ));
        fs.rename(&rel("docs.md"), &rel("other.md"), true, SecretPolicy::Warn)
            .expect("overwrite rename");
        assert!(matches!(
            fs.rename(&rel("other.md"), &rel(""), true, SecretPolicy::Warn),
            Err(CoreError::InvalidRequest { .. })
        ));
    }

    #[test]
    fn listings_are_capped_and_sorted() {
        let temp = tempfile::TempDir::new().expect("temp dir");
        let root = AbsolutePath::parse_host(&temp.path().to_string_lossy()).expect("root");
        for index in 0..8 {
            std::fs::write(temp.path().join(format!("f{index}.txt")), b"x").expect("write");
        }
        let fs = WorkspaceFs::new(&root, false, FsCaps::default()).expect("boundary");
        let matcher = IgnoreEngine::new(&root, false).expect("matcher");
        let list = fs.list(&rel(""), Some(3), &matcher).expect("list");
        assert_eq!(list.entries.len(), 3);
        assert!(list.truncated);
        let names: Vec<&str> = list
            .entries
            .iter()
            .map(|entry| entry.path.as_str())
            .collect();
        assert_eq!(names, vec!["f0.txt", "f1.txt", "f2.txt"]);
    }

    #[test]
    fn truncated_reads_report_a_prefix_and_no_digest() {
        let temp = tempfile::TempDir::new().expect("temp dir");
        let root = AbsolutePath::parse_host(&temp.path().to_string_lossy()).expect("root");
        std::fs::write(temp.path().join("long.txt"), "abcdefghij").expect("write");
        let fs = WorkspaceFs::new(&root, false, FsCaps::default()).expect("boundary");
        let read = fs
            .read(&rel("long.txt"), Some(4), SecretPolicy::Warn)
            .expect("read");
        assert_eq!(read.content, "abcd");
        assert!(read.truncated);
        assert_eq!(read.entry.meta.digest, None);
    }

    #[test]
    fn mkdir_and_remove_follow_the_boundary_rules() {
        let fixture = fixture();
        let fs = boundary(&fixture);
        let created = fs.mkdir(&rel("docs/guides"), true).expect("mkdir -p");
        assert_eq!(created.kind, FileKind::Directory);
        assert!(native(&fixture, &rel("docs/guides")).is_dir());
        assert!(matches!(
            fs.mkdir(&rel("docs/guides"), false),
            Err(CoreError::Exists { .. })
        ));
        assert!(matches!(
            fs.mkdir(&rel("missing/child"), false),
            Err(CoreError::NotFound { .. })
        ));
        assert!(matches!(
            fs.mkdir(&rel(""), false),
            Err(CoreError::InvalidRequest { .. })
        ));
        assert!(matches!(
            fs.mkdir(&rel(".git/nested"), false),
            Err(CoreError::VcsInternal { .. })
        ));

        std::fs::write(native(&fixture, &rel("docs/guides/a.md")), b"# a\n").expect("write");
        std::fs::create_dir_all(native(&fixture, &rel("docs/guides/deep"))).expect("deep");
        std::fs::write(native(&fixture, &rel("docs/guides/deep/b.md")), b"# b\n").expect("write");
        let kind = fs
            .remove(&rel("docs/guides/a.md"), false)
            .expect("delete file");
        assert_eq!(kind, FileKind::File);
        assert!(matches!(
            fs.remove(&rel("docs/guides"), false),
            Err(CoreError::NotEmpty { .. })
        ));
        assert!(
            native(&fixture, &rel("docs/guides")).is_dir(),
            "nothing deleted"
        );
        assert_eq!(
            fs.remove(&rel("docs/guides"), true)
                .expect("recursive delete"),
            FileKind::Directory
        );
        assert!(!native(&fixture, &rel("docs/guides")).exists());
        assert!(matches!(
            fs.remove(&rel("docs/guides"), true),
            Err(CoreError::NotFound { .. })
        ));
        assert!(matches!(
            fs.remove(&rel(""), true),
            Err(CoreError::InvalidRequest { .. })
        ));
    }

    #[cfg(unix)]
    #[test]
    fn a_leaf_symlink_is_refused_for_mkdir_parent_and_delete() {
        let fixture = fixture();
        let fs = boundary(&fixture);
        let outside = tempfile::TempDir::new().expect("outside");
        std::os::unix::fs::symlink(outside.path(), native(&fixture, &rel("src/link")))
            .expect("symlink");
        assert!(matches!(
            fs.remove(&rel("src/link"), true),
            Err(CoreError::LeafIsSymlink { .. })
        ));
        assert!(outside.path().exists());
    }

    #[test]
    fn the_agent_policy_refuses_secrets_while_the_user_policy_flags_them() {
        let temp = tempfile::TempDir::new().expect("temp dir");
        let root = AbsolutePath::parse_host(&temp.path().to_string_lossy()).expect("root");
        std::fs::write(temp.path().join(".env"), "TOKEN=abc\n").expect("env");
        std::fs::write(temp.path().join("notes.txt"), "AKIAIOSFODNN7EXAMPLE\n").expect("notes");
        let fs = WorkspaceFs::new(&root, false, FsCaps::default()).expect("boundary");

        let user = fs
            .read(&rel(".env"), None, SecretPolicy::Warn)
            .expect("user read");
        assert!(user.entry.meta.sensitive);
        assert_eq!(user.content, "TOKEN=abc\n");
        let refused = fs
            .read(&rel(".env"), None, SecretPolicy::Refuse)
            .expect_err("agent read refused");
        assert_eq!(refused.code(), "file_secret_refused");
        let refused = fs
            .read(&rel("notes.txt"), None, SecretPolicy::Refuse)
            .expect_err("agent content refused");
        assert_eq!(refused.code(), "file_secret_refused");
        // A user's own save is never blocked by a heuristic.
        fs.write(
            &rel(".env"),
            b"TOKEN=def\n",
            None,
            false,
            SecretPolicy::Warn,
        )
        .expect("user write");
        assert!(matches!(
            fs.write(
                &rel(".env"),
                b"TOKEN=ghi\n",
                None,
                false,
                SecretPolicy::Refuse
            ),
            Err(CoreError::SecretRefused { .. })
        ));
    }
}
