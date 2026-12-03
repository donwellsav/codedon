//! The index job: walk → parse → store, the incremental update path, and the search service.
//!
//! One [`Indexer`] exists per open workspace. It owns the `code.db` connection (behind a mutex: the
//! engine calls it from `spawn_blocking`), the confined filesystem boundary every read crosses, and
//! the parser pool. It is the only thing that writes the index, so the build path and the
//! incremental path cannot disagree about what a row means.
//!
//! ## Build (research §3.5)
//!
//! 1. the step-5 walk ([`crate::walker::walk`]);
//! 2. `begin_build` (records the total, marks the build partial until it finishes);
//! 3. per 256-file batch: read through the fs boundary, sniff binary/encoding, extract symbols, one
//!    `write_batch` transaction (contentless FTS5 replace + symbols replace);
//! 4. `finish_build`, and the status becomes `ready`, `limit` (a cap cut the walk) or `degraded`
//!    (cancelled or an IO failure was tolerated).
//!
//! Cancellation commits the batches already written and records `partial` — the next search still
//! works against what exists, which is the honest alternative to deleting the previous index.
//!
//! ## Incremental updates
//!
//! The engine subscribes to the step-5 event bus and calls [`Indexer::sync_file`],
//! [`Indexer::remove_file`] or [`Indexer::rename_file`]. The digest-first rule is the important
//! one: a `file.changed` whose digest equals the stored digest is a **no-op** (no read, no parse),
//! which is what keeps a `cargo build` in a watched `target/` from re-parsing the same file.
//!
//! ## Snippets (research E76)
//!
//! Search is two-phase: the store returns ranked ids, and this module re-reads the **visible page**
//! (bounded: 8 MiB of file bytes per search) to build [`Snippet`]s. A hit whose file changed since
//! it was indexed is reindexed inline before its snippet is built, so a snippet always describes
//! the bytes the user would see.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use codedon_core::boundary::{FsCaps, WorkspaceFs};
use codedon_core::secret::SecretPolicy;
use codedon_core::{CoreError, registry};
use codedon_model::{AbsolutePath, FileDigest, RootRelativePath};

use crate::error::{IndexError, IndexResult};
use crate::lang::Language;
use crate::parser::SyntaxEngine;
use crate::query::{self, MAX_SNIPPETS_PER_FILE, QuerySpec, Snippet};
use crate::schema;
use crate::store::{CodeDb, ContentSearch, DbStatus, IndexedFile, PathHit, SymbolHit, SymbolQuery};
use crate::walker::{self, IndexLimits, WalkFile};

/// The largest amount of file bytes one search may re-read to build snippets.
pub const MAX_SNIPPET_READ_BYTES: u64 = 8 * 1024 * 1024;
/// The most hits one search builds snippets for (the UI's first page; the rest keep their rank).
pub const MAX_SNIPPET_FILES: usize = 20;
/// The default build/incremental batch size (research §3.5).
pub const DEFAULT_BATCH_FILES: usize = 256;
/// The bounded regex fallback's file cap (a regex scan is a walk, so it is capped much tighter than
/// the index build; the wire reports a cut page via `truncated`).
pub const MAX_REGEX_FILES: u64 = 2_000;
/// The bounded regex fallback's per-file byte cap (regexes run over decoded text).
pub const MAX_REGEX_FILE_BYTES: u64 = 1024 * 1024;
/// The bounded regex fallback's total scan budget.
pub const MAX_REGEX_TOTAL_BYTES: u64 = 32 * 1024 * 1024;
/// The most regex matches counted per file (the ranking is path order; this keeps a pathological
/// one-line file from turning a search into a scan of every byte).
pub const MAX_REGEX_MATCHES_PER_FILE: usize = 1_000;

/// The indexer's configuration for one workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IndexerConfig {
    /// The size/count/byte caps.
    pub limits: IndexLimits,
    /// The workspace volume's case-insensitivity trait.
    pub case_insensitive: bool,
    /// Files per build transaction.
    pub batch_files: usize,
}

impl Default for IndexerConfig {
    fn default() -> Self {
        Self {
            limits: IndexLimits::default(),
            case_insensitive: false,
            batch_files: DEFAULT_BATCH_FILES,
        }
    }
}

/// The coarse lifecycle state reported by `GET /v1/index/status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndexState {
    /// No complete build has finished yet.
    Cold,
    /// A build is running.
    Building,
    /// A complete build finished and the caps were not hit.
    Ready,
    /// The last build was cancelled or tolerated failures; results are usable but incomplete.
    Degraded,
    /// A cap cut the build: `index_limit`.
    Limit,
}

impl IndexState {
    /// The wire string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cold => "cold",
            Self::Building => "building",
            Self::Ready => "ready",
            Self::Degraded => "degraded",
            Self::Limit => "limit",
        }
    }
}

/// The status view of one workspace index (`GET /v1/index/status`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexStatus {
    /// The lifecycle state.
    pub state: IndexState,
    /// Rows in `files`.
    pub files_indexed: u64,
    /// The count the last build walked.
    pub files_total: u64,
    /// Sum of indexed file sizes.
    pub bytes_indexed: u64,
    /// When the last complete build finished (Unix ms).
    pub built_at_ms: Option<i64>,
    /// The analyzer identity that produced the rows.
    pub analyzer_version: String,
    /// The caps in force.
    pub limits: IndexLimits,
    /// Files indexed by the build currently running (progress).
    pub progress_files: u64,
}

/// The outcome of one `build`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BuildOutcome {
    /// The build completed (with per-file skips counted).
    Complete {
        /// Files written to the index.
        files_indexed: u64,
        /// Files skipped for being binary/non-UTF-8/secret (still listed when they are not secret).
        skipped: u64,
    },
    /// The build was cancelled; the batches already written stay committed and the index is
    /// marked partial.
    Cancelled {
        /// Files written before the cancellation.
        files_indexed: u64,
    },
    /// A cap cut the walk; the files collected so far were indexed and the status is `limit`.
    Limited {
        /// Files written.
        files_indexed: u64,
    },
}

/// What one incremental event did to the index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeOutcome {
    /// The digest matched: no read, no parse, no write.
    NoOp,
    /// The file was read, parsed and replaced.
    Indexed,
    /// The file is gone (or became a directory/unreadable) and was removed.
    Removed,
    /// The file is secret, binary, non-UTF-8 or outside the caps; no row exists for it.
    Skipped,
}

/// One content hit with the snippets the UI renders.
#[derive(Debug, Clone, PartialEq)]
pub struct ContentHitView {
    /// The path.
    pub path: RootRelativePath,
    /// The language id.
    pub lang: String,
    /// `-bm25` (higher is better).
    pub score: f64,
    /// Occurrences on the visible page, when the file was re-read; `None` when it was not.
    pub matches: Option<u32>,
    /// The bounded snippets (empty when the file could not be re-read).
    pub snippets: Vec<Snippet>,
}

/// The result of a content search (`POST /v1/search/content`).
#[derive(Debug, Clone, Default)]
pub struct ContentSearchResult {
    /// The visible page.
    pub hits: Vec<ContentHitView>,
    /// Exact up to the cap.
    pub total_hits: u32,
    /// True when more hits exist than were returned.
    pub truncated: bool,
    /// True when the search was interrupted by a cancellation.
    pub cancelled: bool,
}

/// The result of a symbol search (`GET /v1/search/symbols`).
#[derive(Debug, Clone, Default)]
pub struct SymbolSearchResult {
    /// The hits.
    pub hits: Vec<SymbolHit>,
    /// True when the page was cut at the limit.
    pub truncated: bool,
}

/// The result of a quick-open candidate search (`GET /v1/search/paths`).
#[derive(Debug, Clone, Default)]
pub struct PathSearchResult {
    /// The candidates (path-ordered; the UI ranks).
    pub hits: Vec<PathHit>,
    /// True when the candidate page was cut at the limit.
    pub truncated: bool,
}

impl From<ContentSearch> for ContentSearchResult {
    fn from(search: ContentSearch) -> Self {
        Self {
            hits: search
                .hits
                .into_iter()
                .map(|hit| ContentHitView {
                    path: hit.path,
                    lang: hit.lang,
                    score: hit.score,
                    matches: None,
                    snippets: Vec::new(),
                })
                .collect(),
            total_hits: search.total_hits,
            truncated: search.truncated,
            cancelled: false,
        }
    }
}

/// One workspace's code index.
pub struct Indexer {
    root: AbsolutePath,
    fs: WorkspaceFs,
    db: Mutex<CodeDb>,
    parser: Arc<SyntaxEngine>,
    config: IndexerConfig,
    root_key: String,
    interrupt: rusqlite::InterruptHandle,
    state: Mutex<IndexState>,
    progress_files: AtomicU64,
    cancel: AtomicBool,
}

/// Progress reported after each committed build batch (`index.progress` on the wire).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuildProgress {
    /// Files written so far.
    pub files_indexed: u64,
    /// Files the walk found.
    pub files_total: u64,
}

impl Indexer {
    /// Open (or create) the index for a workspace root.
    ///
    /// The root must be a registered, canonical workspace root: the boundary canonicalises it and
    /// a missing/non-directory root is [`CoreError`]. A `code.db` from a different analyzer
    /// identity or a different root key is rebuilt by [`CodeDb::open`].
    pub fn open(root: &AbsolutePath, config: IndexerConfig) -> IndexResult<Arc<Self>> {
        let root_key = registry::root_key(root, registry::probe_volume(root));
        let index_dir_path = PathBuf::from(root.as_str())
            .join(registry::CODEDON_DIR)
            .join(schema::INDEX_DIR_NAME);
        std::fs::create_dir_all(&index_dir_path).map_err(|error| {
            IndexError::io(format!("create {}", index_dir_path.display()), error)
        })?;
        let db_path = index_dir_path.join(schema::CODE_DB_FILE);
        let caps = FsCaps {
            read_max_bytes: config
                .limits
                .max_file_bytes
                .max(FsCaps::default().read_max_bytes),
            read_default_bytes: FsCaps::default().read_default_bytes,
            ..FsCaps::default()
        };
        let fs = WorkspaceFs::new(root, config.case_insensitive, caps)?;
        let db = CodeDb::open(&db_path, &root_key)?;
        let interrupt = db.interrupt_handle();
        let state = if db.is_ready()? {
            IndexState::Ready
        } else {
            IndexState::Cold
        };
        Ok(Arc::new(Self {
            root: root.clone(),
            fs,
            db: Mutex::new(db),
            parser: SyntaxEngine::shared(),
            config,
            root_key,
            interrupt,
            state: Mutex::new(state),
            progress_files: AtomicU64::new(0),
            cancel: AtomicBool::new(false),
        }))
    }

    /// The workspace root this index belongs to.
    #[must_use]
    pub fn root(&self) -> &AbsolutePath {
        &self.root
    }

    /// The volume-sensitive root key the DB is bound to.
    #[must_use]
    pub fn root_key(&self) -> &str {
        &self.root_key
    }

    /// The caps in force.
    #[must_use]
    pub const fn limits(&self) -> &IndexLimits {
        &self.config.limits
    }

    fn lock_db(&self) -> MutexGuard<'_, CodeDb> {
        self.db.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn lock_state(&self) -> MutexGuard<'_, IndexState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The current status view.
    pub fn status(&self) -> IndexResult<IndexStatus> {
        let db_status: DbStatus = self.lock_db().status()?;
        let state = *self.lock_state();
        // A cold database that the status route asks about while nothing is building is `cold`;
        // once a build finishes `ready`. A partial build reports `degraded` until the next build.
        let state = match state {
            IndexState::Cold if db_status.built_at_ms.is_some() => IndexState::Ready,
            IndexState::Ready if db_status.partial => IndexState::Degraded,
            other => other,
        };
        Ok(IndexStatus {
            state,
            files_indexed: db_status.files_indexed,
            files_total: db_status.files_total,
            bytes_indexed: db_status.bytes_indexed,
            built_at_ms: db_status.built_at_ms,
            analyzer_version: db_status.analyzer_version,
            limits: self.config.limits,
            progress_files: self.progress_files.load(Ordering::Relaxed),
        })
    }

    /// Ask a running build (or search) to stop at the next checkpoint.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
        self.interrupt.interrupt();
    }

    /// Clear the cancellation flag before a new build.
    pub fn reset_cancel(&self) {
        self.cancel.store(false, Ordering::SeqCst);
    }

    /// True when a cancellation has been requested.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    /// Run a full build. Blocking: the engine calls this from `spawn_blocking`.
    pub fn build(&self) -> IndexResult<BuildOutcome> {
        self.build_with_progress(|_progress| {})
    }

    /// Run a full build, reporting progress after every committed batch.
    ///
    /// The callback is where the engine publishes `index.progress` and where a test can cancel
    /// deterministically: after the batch is committed and before the next one is read.
    pub fn build_with_progress(
        &self,
        mut on_progress: impl FnMut(BuildProgress),
    ) -> IndexResult<BuildOutcome> {
        self.reset_cancel();
        *self.lock_state() = IndexState::Building;
        self.progress_files.store(0, Ordering::Relaxed);
        let plan = walker::walk(
            &self.root,
            self.config.case_insensitive,
            &self.config.limits,
        )?;
        let total = plan.files.len() as u64;
        let walked: Vec<String> = plan
            .files
            .iter()
            .map(|file| file.relative.as_str().to_string())
            .collect();
        self.lock_db().begin_build(total)?;
        let mut files_indexed = 0_u64;
        let mut skipped = 0_u64;
        let mut cancelled = false;
        let batch_size = self.config.batch_files.max(1);
        for chunk in plan.files.chunks(batch_size) {
            if self.is_cancelled() {
                cancelled = true;
                break;
            }
            let mut batch: Vec<IndexedFile> = Vec::with_capacity(chunk.len());
            for file in chunk {
                match self.index_file(file) {
                    Ok(Some(indexed)) => batch.push(indexed),
                    Ok(None) => {
                        // The file is no longer indexable (secret/binary/encoding/vanished). Remove
                        // any row a previous build left, so the index cannot keep a stale secret.
                        let _ = self.lock_db().delete_file(&file.relative);
                        skipped = skipped.saturating_add(1);
                    }
                    Err(error) => {
                        tracing::warn!(
                            path = file.relative.as_str(),
                            code = error.code(),
                            "index.file_failed"
                        );
                        skipped = skipped.saturating_add(1);
                    }
                }
            }
            if !batch.is_empty() {
                self.lock_db().write_batch(&batch)?;
                files_indexed = files_indexed.saturating_add(batch.len() as u64);
            }
            self.progress_files.store(files_indexed, Ordering::Relaxed);
            on_progress(BuildProgress {
                files_indexed,
                files_total: total,
            });
        }
        self.lock_db().finish_build(now_millis(), cancelled)?;
        if cancelled {
            *self.lock_state() = IndexState::Degraded;
            return Ok(BuildOutcome::Cancelled { files_indexed });
        }
        if plan.limit_hit() {
            *self.lock_state() = IndexState::Limit;
            return Ok(BuildOutcome::Limited { files_indexed });
        }
        // A complete walk is the deletion truth: rows for paths the walk did not see are stale
        // (a watcher gap, or a change while the engine was not running).
        self.lock_db().sync_deletions(&walked)?;
        *self.lock_state() = IndexState::Ready;
        Ok(BuildOutcome::Complete {
            files_indexed,
            skipped,
        })
    }

    /// Index one walked file: read through the boundary, sniff binary/encoding, parse, symbolise.
    fn index_file(&self, file: &WalkFile) -> IndexResult<Option<IndexedFile>> {
        let (body, entry) = match self.fs.read(
            &file.relative,
            Some(u32::try_from(self.config.limits.max_file_bytes).unwrap_or(u32::MAX)),
            SecretPolicy::Refuse,
        ) {
            Ok(read) if !read.truncated => {
                let Some(digest) = read.entry.meta.digest.clone() else {
                    return Ok(None);
                };
                (
                    Some(read.content),
                    (file.size, digest, read.entry.meta.modified),
                )
            }
            // A complete-but-too-small read means the file changed under us; re-stat below.
            Ok(_read) => return self.index_metadata_only(&file.relative),
            // Binary/non-UTF-8 files are still in the file list (quick open), just not in `content`.
            Err(CoreError::Binary { .. } | CoreError::EncodingUnsupported { .. }) => {
                return self.index_metadata_only(&file.relative);
            }
            // Secret path/content: absent from every surface.
            Err(CoreError::SecretRefused { .. } | CoreError::NotFound { .. }) => return Ok(None),
            Err(CoreError::TooLarge { .. }) => return Ok(None),
            Err(error) => return Err(IndexError::Core(error)),
        };
        let language = Language::detect(&file.relative);
        let symbols = match &body {
            Some(text) => self.parser.symbols(language, text),
            None => Vec::new(),
        };
        let (size, digest, modified) = entry;
        Ok(Some(IndexedFile {
            path: file.relative.clone(),
            lang: language.id(),
            size,
            digest,
            mtime_ms: modified.map_or(0, |timestamp| timestamp.as_unix_millis()),
            indexed_at_ms: now_millis(),
            body,
            symbols,
        }))
    }

    fn index_metadata_only(&self, relative: &RootRelativePath) -> IndexResult<Option<IndexedFile>> {
        let stamp = match self.fs.file_stamp(relative) {
            Ok(Some(stamp)) => stamp,
            Ok(None) | Err(CoreError::NotFound { .. }) => return Ok(None),
            Err(CoreError::SecretRefused { .. }) => return Ok(None),
            Err(error) => return Err(IndexError::Core(error)),
        };
        let language = Language::detect(relative);
        Ok(Some(IndexedFile {
            path: relative.clone(),
            lang: language.id(),
            size: stamp.size,
            digest: stamp.digest,
            mtime_ms: stamp.modified_ms.unwrap_or(0),
            indexed_at_ms: now_millis(),
            body: None,
            symbols: Vec::new(),
        }))
    }

    /// One watcher `created`/`changed` event.
    ///
    /// `observed_digest` is the digest the watcher/engine computed, when it has one: an event whose
    /// digest equals the stored digest is a no-op and never reads the file (research §3.5).
    pub fn sync_file(
        &self,
        relative: &RootRelativePath,
        observed_digest: Option<&FileDigest>,
    ) -> IndexResult<ChangeOutcome> {
        {
            let db = self.lock_db();
            if let Some(observed) = observed_digest
                && db.stored_digest(relative)? == Some(observed.clone())
            {
                return Ok(ChangeOutcome::NoOp);
            }
        }
        let metadata = match self.fs.metadata(relative) {
            Ok(entry) => entry,
            Err(CoreError::NotFound { .. }) => {
                let removed = self.lock_db().delete_file(relative)?;
                return Ok(if removed {
                    ChangeOutcome::Removed
                } else {
                    ChangeOutcome::NoOp
                });
            }
            Err(CoreError::SecretRefused { .. }) => return Ok(ChangeOutcome::Skipped),
            Err(error) => return Err(IndexError::Core(error)),
        };
        if metadata.kind != codedon_model::FileKind::File {
            return Ok(ChangeOutcome::Skipped);
        }
        let file = WalkFile {
            relative: relative.clone(),
            absolute: PathBuf::new(),
            size: metadata.meta.size,
            lang: Language::detect(relative),
        };
        match self.index_file(&file)? {
            Some(indexed) => {
                self.lock_db().write_batch(&[indexed])?;
                Ok(ChangeOutcome::Indexed)
            }
            None => {
                self.lock_db().delete_file(relative)?;
                Ok(ChangeOutcome::Skipped)
            }
        }
    }

    /// One watcher `deleted` event.
    pub fn remove_file(&self, relative: &RootRelativePath) -> IndexResult<ChangeOutcome> {
        let removed = self.lock_db().delete_file(relative)?;
        Ok(if removed {
            ChangeOutcome::Removed
        } else {
            ChangeOutcome::NoOp
        })
    }

    /// One watcher `renamed` event: move the path, keep the symbols, then reindex the new path so
    /// the contentless row carries the new path column.
    pub fn rename_file(
        &self,
        from: &RootRelativePath,
        to: &RootRelativePath,
    ) -> IndexResult<ChangeOutcome> {
        let moved = self.lock_db().rename_file(from, to)?;
        if !moved {
            return Ok(ChangeOutcome::NoOp);
        }
        self.sync_file(to, None)?;
        Ok(ChangeOutcome::Indexed)
    }

    /// A watcher gap (`watcher_rescan`/`watcher_overflow`/`rescan_required`): re-walk the whole
    /// workspace and reconcile deletions, because a gap can hide a delete forever.
    pub fn rescan(&self) -> IndexResult<BuildOutcome> {
        self.build()
    }

    // ── search ─────────────────────────────────────────────────────────────────────────────

    /// Content search with **rank only** (no snippets): the phase-1 cost, for callers that only
    /// need paths/scores (and for the performance harness to separate ranking from re-reads).
    pub fn search_content_ranked(&self, spec: &QuerySpec) -> IndexResult<ContentSearchResult> {
        let search = {
            let db = self.lock_db();
            db.search_content(spec)?
        };
        Ok(ContentSearchResult::from(search))
    }

    /// Content search: ranked ids from FTS5, then a bounded re-read of the visible page for
    /// snippets. `spec` must be [`QuerySpec::normalized`].
    ///
    /// Snippets are built for at most [`MAX_SNIPPET_FILES`] hits (the UI's first page) and at most
    /// [`MAX_SNIPPET_READ_BYTES`] of re-read bytes, because the re-read crosses the confined fs
    /// boundary (content secret classification + digest), which is ~10-50× the ranking cost per
    /// file. Hits beyond the snippet budget keep their rank and report no snippet.
    pub fn search_content(&self, spec: &QuerySpec) -> IndexResult<ContentSearchResult> {
        let mut result = self.search_content_ranked(spec)?;
        let mut snippet_budget = MAX_SNIPPET_READ_BYTES;
        for hit in result.hits.iter_mut().take(MAX_SNIPPET_FILES) {
            if self.is_cancelled() {
                result.cancelled = true;
                break;
            }
            if snippet_budget == 0 {
                break;
            }
            let read = match self.fs.read(
                &hit.path,
                Some(u32::try_from(self.config.limits.max_file_bytes).unwrap_or(u32::MAX)),
                SecretPolicy::Refuse,
            ) {
                Ok(read) if !read.truncated => read,
                // Not readable any more (deleted, secret, binary, changed between phases): keep the
                // ranking hit but say honestly that there is no snippet.
                _ => continue,
            };
            snippet_budget = snippet_budget.saturating_sub(read.content.len() as u64);
            let stored = self.lock_db().stored_digest(&hit.path).unwrap_or(None);
            if read.entry.meta.digest.as_ref() != stored.as_ref() {
                // The index is stale for this file: reindex it before building the snippet.
                let _ = self.sync_file(&hit.path, None);
            }
            hit.matches = Some(
                u32::try_from(query::find_matches(spec, &read.content, 1_000).len())
                    .unwrap_or(u32::MAX),
            );
            hit.snippets = query::build_snippets(spec, &read.content, MAX_SNIPPETS_PER_FILE);
        }
        Ok(result)
    }

    /// The bounded **regex** content fallback (phase B8.11).
    ///
    /// FTS5 has no regex syntax, so a regex query is answered honestly: the same step-5 walker
    /// visits a capped set of files, each file is read through the confined fs boundary and matched
    /// with the `regex` crate, and snippets are built from the real match offsets. It is a **scan**,
    /// not the index: `truncated` records that the file/byte/match budget cut the answer, and the
    /// engine/UI labels the mode as a bounded scan (never FTS semantics).
    ///
    /// `spec` must be [`QuerySpec::normalized`]; its `terms[0]` is the pattern and
    /// `path_glob`/`exclude_glob`/`langs`/`limit`/`context_lines` apply exactly as they do to the
    /// FTS path.
    pub fn search_content_regex(
        &self,
        pattern: &str,
        spec: &QuerySpec,
    ) -> IndexResult<ContentSearchResult> {
        let expression = regex::RegexBuilder::new(pattern)
            .case_insensitive(!spec.case_sensitive)
            .build()
            .map_err(|error| {
                IndexError::InvalidQuery(format!("regular expression `{pattern}`: {error}"))
            })?;
        let include = spec.path_glob.as_deref().map(compile_glob).transpose()?;
        let exclude = spec.exclude_glob.as_deref().map(compile_glob).transpose()?;
        let limits = IndexLimits {
            max_file_bytes: self.config.limits.max_file_bytes.min(MAX_REGEX_FILE_BYTES),
            max_files: MAX_REGEX_FILES,
            max_total_bytes: MAX_REGEX_TOTAL_BYTES,
        };
        let plan = walker::walk(&self.root, self.config.case_insensitive, &limits)?;
        let cap = usize::from(spec.limit);
        let mut hits: Vec<ContentHitView> = Vec::new();
        let mut matched_files = 0_u32;
        let mut scanned_bytes = 0_u64;
        for file in &plan.files {
            if self.is_cancelled() {
                return Ok(ContentSearchResult {
                    hits,
                    total_hits: matched_files,
                    truncated: true,
                    cancelled: true,
                });
            }
            if include
                .as_ref()
                .is_some_and(|matcher| !matcher.is_match(file.relative.as_str()))
            {
                continue;
            }
            if exclude
                .as_ref()
                .is_some_and(|matcher| matcher.is_match(file.relative.as_str()))
            {
                continue;
            }
            if !spec.langs.is_empty() && !spec.langs.iter().any(|lang| lang == file.lang.id()) {
                continue;
            }
            if scanned_bytes.saturating_add(file.size) > MAX_REGEX_TOTAL_BYTES {
                break;
            }
            scanned_bytes = scanned_bytes.saturating_add(file.size);
            let read = match self.fs.read(
                &file.relative,
                Some(u32::try_from(MAX_REGEX_FILE_BYTES).unwrap_or(u32::MAX)),
                SecretPolicy::Refuse,
            ) {
                Ok(read) if !read.truncated => read,
                // Deleted, secret, binary or above the scan cap since the walk: not a hit.
                _ => continue,
            };
            let starts = query::line_starts(&read.content);
            let mut spans = Vec::new();
            let mut matches = 0_u32;
            for found in expression.find_iter(&read.content) {
                matches = matches.saturating_add(1);
                if spans.len() < MAX_REGEX_MATCHES_PER_FILE {
                    spans.push(query::span_at(
                        &read.content,
                        &starts,
                        found.start(),
                        found.end(),
                    ));
                }
                if matches as usize >= MAX_REGEX_MATCHES_PER_FILE {
                    break;
                }
            }
            if matches == 0 {
                continue;
            }
            matched_files = matched_files.saturating_add(1);
            if hits.len() < cap {
                hits.push(ContentHitView {
                    path: file.relative.clone(),
                    lang: file.lang.id().to_string(),
                    score: 0.0,
                    matches: Some(matches),
                    snippets: query::snippets_from_spans(
                        &read.content,
                        &spans,
                        MAX_SNIPPETS_PER_FILE,
                        spec.context_lines,
                    ),
                });
            }
        }
        hits.sort_by(|left, right| left.path.as_str().cmp(right.path.as_str()));
        let truncated =
            plan.limit_hit() || u32::try_from(hits.len()).unwrap_or(u32::MAX) < matched_files;
        Ok(ContentSearchResult {
            hits,
            total_hits: matched_files,
            truncated,
            cancelled: false,
        })
    }

    /// Symbol search over `symbols` + the `names` FTS table.
    pub fn search_symbols(
        &self,
        spec: &QuerySpec,
        query: &SymbolQuery,
    ) -> IndexResult<SymbolSearchResult> {
        let search = self.lock_db().search_symbols(spec, query)?;
        let truncated = search.hits.len() >= usize::from(spec.limit);
        Ok(SymbolSearchResult {
            hits: search.hits,
            truncated,
        })
    }

    /// Quick-open candidates (the UI ranks them; research E88).
    pub fn search_paths(&self, spec: &QuerySpec) -> IndexResult<PathSearchResult> {
        let search = self.lock_db().search_paths(spec)?;
        let truncated = search.hits.len() >= usize::from(spec.limit);
        Ok(PathSearchResult {
            hits: search.hits,
            truncated,
        })
    }
}

/// Compile one glob for the regex fallback's include/exclude filter.
fn compile_glob(pattern: &str) -> IndexResult<globset::GlobMatcher> {
    globset::Glob::new(pattern)
        .map(|glob| glob.compile_matcher())
        .map_err(|error| IndexError::InvalidQuery(format!("glob `{pattern}`: {error}")))
}

fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| i64::try_from(duration.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}
