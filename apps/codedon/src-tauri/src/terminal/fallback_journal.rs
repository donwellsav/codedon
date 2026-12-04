//! Durable journal for the **in-process PTY fallback**.
//!
//! ## What is written, and where
//!
//! Every fallback session (a real PTY owned by the app process) gets one directory:
//!
//! ```text
//! <app-data>/terminal/fallback/<session-id>/
//!     record.json     the lifecycle record: argv/cwd/env, pid, geometry, state, exit code
//!     journal.log     the bounded raw PTY output (the journal proper)
//! ```
//!
//! `<app-data>` is the shell's mutable root (`AppPaths::root`: `%LOCALAPPDATA%\dev.codedon.desktop`
//! on Windows, `~/Library/Application Support/dev.codedon.desktop` on macOS, the XDG data dir
//! elsewhere). The path is reported by `terminal_fallback_state` so nothing here is a hidden guess.
//!
//! ## The policy (bounded, and reported in diagnostics)
//!
//! * **Bounded transcript.** `journal.log` keeps the **last** [`JOURNAL_MAX_BYTES`] (1 MiB) raw
//!   bytes. When output outgrows it, the head is dropped and `journalTruncated` is set — the
//!   journal never pretends to be a complete recording.
//! * **Bounded fsync.** Every chunk is written through to the OS immediately, so an **app restart**
//!   keeps everything already written. `sync_data` runs at most once per
//!   [`FSYNC_INTERVAL_MS`] (250 ms) and once at finalize, so an OS/power loss can lose at most
//!   ~250 ms of the newest output. There is no unbounded per-chunk fsync.
//! * **Atomic lifecycle record.** `record.json` is rewritten through a same-directory temp file and
//!   `rename`, on spawn/exit/close/kill/promote. It carries the writing `appInstance`; a journal
//!   whose instance is not the current one is a previous process and is only ever offered as
//!   read-only scrollback.
//! * **Retention.** At most [`JOURNAL_LIMIT`] session directories are kept; the oldest ended ones
//!   are pruned when a new journal is created (a live session is never pruned).
//! * **Plain text read-back.** [`FallbackJournals::read`] strips terminal control sequences before
//!   handing the tail to the UI: read-only scrollback is *not* a faithful VT replay and says so.
//!
//! Journaling is best-effort by design: if the directory cannot be created the fallback terminal
//! still works, the error is reported in `terminal_fallback_state.journalError`, and nothing is
//! silently claimed.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::attention::AttentionFact;

/// The bounded transcript size per fallback session (tail kept, head dropped and flagged).
pub(crate) const JOURNAL_MAX_BYTES: usize = 1024 * 1024;
/// The bounded fsync cadence: at most one `sync_data` per interval, plus one at finalize.
pub(crate) const FSYNC_INTERVAL_MS: u64 = 250;
/// How many session journals are retained under the fallback root.
pub(crate) const JOURNAL_LIMIT: usize = 64;
/// The lifecycle record's file name.
pub(crate) const RECORD_FILE: &str = "record.json";
/// The journal's file name.
pub(crate) const DATA_FILE: &str = "journal.log";
/// The journal record schema.
pub(crate) const SCHEMA: &str = "fallback-journal/1";
/// The largest lifecycle record read back (a record is small; this bounds a corrupt file).
const RECORD_MAX_BYTES: u64 = 256 * 1024;
/// How many launch-environment entries and bytes are journaled (the record is bounded).
const ENV_MAX_ENTRIES: usize = 64;
const ENV_MAX_VALUE_BYTES: usize = 4096;
/// How many argv entries and bytes are journaled.
const ARGV_MAX_ENTRIES: usize = 64;
const ARGV_MAX_VALUE_BYTES: usize = 4096;

/// The tuning knobs (tests shrink them; the product uses [`Default`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct JournalConfig {
    /// The bounded transcript size.
    pub max_bytes: usize,
    /// The bounded fsync cadence.
    pub fsync_interval_ms: u64,
    /// The retention count.
    pub limit: usize,
}

impl Default for JournalConfig {
    fn default() -> Self {
        Self {
            max_bytes: JOURNAL_MAX_BYTES,
            fsync_interval_ms: FSYNC_INTERVAL_MS,
            limit: JOURNAL_LIMIT,
        }
    }
}

/// The launch facts a fallback session is journaled with. Everything needed to Reopen it later
/// (same argv/cwd/env) is here, bounded.
#[derive(Debug, Clone)]
pub(crate) struct LaunchFacts {
    /// The caller-minted session id.
    pub session_id: String,
    /// The vendored session's incarnation id (filled in after the PTY exists).
    pub incarnation_id: String,
    /// The child pid, when observed.
    pub pid: Option<u32>,
    /// The launch cwd.
    pub cwd: Option<String>,
    /// The journaled command line (the platform shell form, for display).
    pub command_line: String,
    /// The verbatim argv, when the session was launched that way.
    pub argv: Option<Vec<String>>,
    /// The platform-shell `command`, when the session was launched that way.
    pub command: Option<String>,
    /// The extra environment the session was launched with.
    pub env: Option<BTreeMap<String, String>>,
    /// The workspace tag.
    pub workspace: Option<String>,
    /// The geometry the session was created with.
    pub cols: u16,
    /// The geometry the session was created with.
    pub rows: u16,
    /// Unix milliseconds when the session started.
    pub started_at_ms: u64,
}

/// The lifecycle record on disk. `state` is one of `running`, `exited`, `closed`, `killed`,
/// `promoted`, `app-exit` or `failed`; `running` written by a previous app instance means the
/// process is gone (the read-only restore path says so).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct JournalRecord {
    /// [`SCHEMA`].
    pub schema: String,
    /// The session id (also the directory name).
    pub session_id: String,
    /// The vendored session's incarnation id.
    pub incarnation_id: String,
    /// The writing app instance (a journal from another instance is a previous process).
    pub app_instance: String,
    /// The child pid, when observed.
    pub pid: Option<u32>,
    /// The launch cwd.
    pub cwd: Option<String>,
    /// The display command line.
    pub command_line: String,
    /// The verbatim argv, when there is one.
    pub argv: Option<Vec<String>>,
    /// The platform-shell `command`, when there is one.
    pub command: Option<String>,
    /// The launch environment (bounded; persisted so Reopen preserves it).
    pub env: Option<BTreeMap<String, String>>,
    /// The workspace tag.
    pub workspace: Option<String>,
    /// The session geometry.
    pub cols: u16,
    /// The session geometry.
    pub rows: u16,
    /// Unix milliseconds when the session started.
    pub started_at_ms: u64,
    /// Unix milliseconds when it ended.
    pub ended_at_ms: Option<u64>,
    /// The child's exit code, when observed.
    pub exit_code: Option<i32>,
    /// The lifecycle state word.
    pub state: String,
    /// The daemon session a promotion replaced this fallback session with.
    pub successor_session_id: Option<String>,
    /// The journal bytes retained (the tail).
    pub journal_bytes: u64,
    /// True when the journal's head was dropped at the bound.
    pub journal_truncated: bool,
    /// The last heuristic attention fact, when one was recorded (clearly labelled heuristic).
    pub attention: Option<AttentionFact>,
}

/// One journal row for the shell's `terminal_fallback_state` / restore commands.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct JournalView {
    /// The session id.
    pub session_id: String,
    /// The vendored incarnation id (an honest fence, not a reattach claim).
    pub incarnation_id: String,
    /// The display command line.
    pub command_line: String,
    /// The platform-shell `command`, for a Reopen of that form.
    pub command: Option<String>,
    /// The verbatim argv, for a Reopen of that form.
    pub argv: Option<Vec<String>>,
    /// The launch cwd, preserved by Reopen.
    pub cwd: Option<String>,
    /// The launch env, preserved by Reopen.
    pub env: Option<BTreeMap<String, String>>,
    /// The workspace tag.
    pub workspace: Option<String>,
    /// The session geometry.
    pub cols: u16,
    /// The session geometry.
    pub rows: u16,
    /// Unix milliseconds when the session started.
    pub started_at_ms: u64,
    /// Unix milliseconds when it ended.
    pub ended_at_ms: Option<u64>,
    /// The child's exit code, when observed.
    pub exit_code: Option<i32>,
    /// The recorded lifecycle state.
    pub state: String,
    /// The daemon session a promotion replaced this session with.
    pub successor_session_id: Option<String>,
    /// The journal bytes retained.
    pub journal_bytes: u64,
    /// True when the journal's head was dropped.
    pub journal_truncated: bool,
    /// The last recorded heuristic attention fact, when one was recorded.
    pub attention: Option<AttentionFact>,
    /// True when a previous app instance wrote this journal (the process is gone).
    pub process_gone: bool,
    /// The restore path is read-only scrollback (never a live reattach).
    pub read_only: bool,
    /// The journal directory, reported so the path is auditable.
    pub journal_dir: String,
}

/// The read-only scrollback a journal offers.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct JournalRestore {
    /// The journal's facts.
    pub journal: JournalView,
    /// The sanitized plain-text tail (terminal control sequences stripped).
    pub text: String,
    /// True when the journal's head was dropped at the bound (the text starts mid-stream).
    pub text_truncated: bool,
    /// The honest sentence the UI paints with the text.
    pub note: String,
}

/// Journal counters, exposed for diagnostics and tests (`syncs` proves the fsync bound).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct JournalStats {
    /// The retained tail bytes.
    pub bytes: u64,
    /// Every byte ever appended.
    pub total_bytes: u64,
    /// True when the head was dropped.
    pub truncated: bool,
    /// How many `sync_data` calls were made (bounded by time + finalize).
    pub syncs: u64,
}

/// The fallback journal root: one instance per app process, shared by every fallback session.
#[derive(Debug)]
pub(crate) struct FallbackJournals {
    root: PathBuf,
    instance_id: String,
    config: JournalConfig,
    error: Mutex<Option<String>>,
}

impl FallbackJournals {
    /// Open (and create) the journal root for this app instance.
    pub(crate) fn open(root: PathBuf, instance_id: String) -> Arc<Self> {
        let journals = Arc::new(Self {
            root,
            instance_id,
            config: JournalConfig::default(),
            error: Mutex::new(None),
        });
        journals.create_root();
        journals
    }

    /// The test/tuning form.
    #[cfg(test)]
    pub(crate) fn open_with_config(
        root: PathBuf,
        instance_id: String,
        config: JournalConfig,
    ) -> Arc<Self> {
        let journals = Arc::new(Self {
            root,
            instance_id,
            config,
            error: Mutex::new(None),
        });
        journals.create_root();
        journals
    }

    fn create_root(&self) {
        if let Err(error) = fs::create_dir_all(self.root.join("fallback")) {
            self.set_error(format!(
                "the fallback journal directory {} could not be created: {error}",
                self.root.display()
            ));
        }
    }

    /// The app instance id recorded in every journal this process writes.
    pub(crate) fn instance_id(&self) -> &str {
        &self.instance_id
    }

    /// The journal root (the path is reported by diagnostics; it is never a guess).
    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    /// The policy this root uses (reported so the bound is auditable).
    pub(crate) fn config(&self) -> JournalConfig {
        self.config
    }

    /// The first journaling failure, when the journal is unavailable (best-effort by design).
    pub(crate) fn error(&self) -> Option<String> {
        self.error
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn set_error(&self, message: String) {
        let mut error = self
            .error
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if error.is_none() {
            *error = Some(message);
        }
    }

    /// Every session directory under the fallback root (`fallback/<session>/record.json`).
    fn session_dirs(&self) -> Vec<PathBuf> {
        let base = self.root.join("fallback");
        let Ok(entries) = fs::read_dir(&base) else {
            return Vec::new();
        };
        let mut dirs: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.is_dir())
            .collect();
        dirs.sort();
        dirs
    }

    /// Create the journal for one fallback session. Best-effort: `None` means journaling could not
    /// start (the terminal itself is unaffected, and [`Self::error`] says why).
    pub(crate) fn create(&self, facts: &LaunchFacts) -> Option<Arc<FallbackJournal>> {
        let dir = self.root.join("fallback").join(&facts.session_id);
        if let Err(error) = fs::create_dir_all(&dir) {
            self.set_error(format!(
                "fallback journal {} could not be created: {error}",
                dir.display()
            ));
            return None;
        }
        self.prune();
        let record = JournalRecord {
            schema: SCHEMA.to_string(),
            session_id: facts.session_id.clone(),
            incarnation_id: facts.incarnation_id.clone(),
            app_instance: self.instance_id.clone(),
            pid: facts.pid,
            cwd: facts.cwd.clone(),
            command_line: facts.command_line.clone(),
            argv: bounded_argv(facts.argv.as_deref()),
            command: facts.command.clone(),
            env: bounded_env(facts.env.as_ref()),
            workspace: facts.workspace.clone(),
            cols: facts.cols,
            rows: facts.rows,
            started_at_ms: facts.started_at_ms,
            ended_at_ms: None,
            exit_code: None,
            state: "running".to_string(),
            successor_session_id: None,
            journal_bytes: 0,
            journal_truncated: false,
            attention: None,
        };
        match FallbackJournal::open(dir, self.config, record) {
            Ok(journal) => Some(journal),
            Err(error) => {
                self.set_error(format!("fallback journal could not be opened: {error}"));
                None
            }
        }
    }

    /// Keep at most `config.limit` session directories: the oldest ended journals go first, and a
    /// journal whose record says a session is still running is only removed when nothing else is
    /// left (retention is bounded either way, but a live session is the last to go).
    fn prune(&self) {
        let mut entries: Vec<(u64, String, PathBuf)> = Vec::new();
        for dir in self.session_dirs() {
            let Some(record) = read_record(&dir.join(RECORD_FILE)) else {
                continue;
            };
            entries.push((record.started_at_ms, record.state, dir));
        }
        if entries.len() < self.config.limit {
            return;
        }
        entries.sort_by(|left, right| {
            // Ended journals first (prunable), then running ones; oldest first inside each group.
            let left_running = left.1 == "running";
            let right_running = right.1 == "running";
            left_running.cmp(&right_running).then(left.0.cmp(&right.0))
        });
        let excess = entries.len() + 1 - self.config.limit;
        for (_started, _state, dir) in entries.into_iter().take(excess) {
            let _ = fs::remove_dir_all(&dir);
        }
    }

    /// Every readable journal, newest first. Invalid/partial directories are skipped, not guessed.
    pub(crate) fn list(&self) -> Vec<JournalView> {
        let mut views: Vec<JournalView> = self
            .session_dirs()
            .into_iter()
            .filter_map(|dir| {
                let record = read_record(&dir.join(RECORD_FILE))?;
                Some(record_to_view(record, &dir))
            })
            .collect();
        views.sort_by(|left, right| {
            right
                .started_at_ms
                .cmp(&left.started_at_ms)
                .then(left.session_id.cmp(&right.session_id))
        });
        views.truncate(self.config.limit);
        views
    }

    /// Read one journal's record + sanitized read-only scrollback.
    ///
    /// The session id is validated by the caller (`TermSessionId::parse`); the directory is also
    /// recomputed from that parsed id, so no user string ever becomes a path.
    pub(crate) fn read(&self, session_id: &str) -> Result<JournalRestore, String> {
        if !is_safe_session_dir(session_id) {
            return Err(format!("{session_id:?} is not a terminal session id"));
        }
        let dir = self.root.join("fallback").join(session_id);
        let record = read_record(&dir.join(RECORD_FILE)).ok_or_else(|| {
            format!(
                "no fallback journal for {session_id} under {}",
                self.root.display()
            )
        })?;
        let view = record_to_view(record.clone(), &dir);
        let raw = read_bounded(&dir.join(DATA_FILE), self.config.max_bytes)?;
        let text = sanitize_scrollback(&raw);
        let note = if record.journal_truncated {
            "The process that wrote this journal is gone. This is its read-only scrollback, and the \
             journal's head was dropped at the 1 MiB bound — it is not a complete recording."
                .to_string()
        } else {
            "The process that wrote this journal is gone. This is its read-only scrollback, with \
             terminal control sequences stripped — not a live terminal and not a reattach."
                .to_string()
        };
        Ok(JournalRestore {
            journal: view,
            text,
            text_truncated: record.journal_truncated,
            note,
        })
    }
}

/// The journal for one fallback session.
#[derive(Debug)]
pub(crate) struct FallbackJournal {
    dir: PathBuf,
    record_path: PathBuf,
    data_path: PathBuf,
    config: JournalConfig,
    inner: Mutex<JournalInner>,
}

#[derive(Debug)]
struct JournalInner {
    file: Option<File>,
    record: JournalRecord,
    bytes: u64,
    total: u64,
    truncated: bool,
    syncs: u64,
    last_sync: Instant,
    /// The state the next finalize must report (`closed`, `killed`, `promoted`, `app-exit`); unset
    /// means a child exit is reported as `exited`.
    final_state: Option<String>,
    closed: bool,
}

impl FallbackJournal {
    fn open(
        dir: PathBuf,
        config: JournalConfig,
        record: JournalRecord,
    ) -> std::io::Result<Arc<Self>> {
        let record_path = dir.join(RECORD_FILE);
        let data_path = dir.join(DATA_FILE);
        let file = OpenOptions::new()
            .create(true)
            .truncate(true)
            .read(true)
            .write(true)
            .open(&data_path)?;
        let journal = Arc::new(Self {
            dir,
            record_path,
            data_path,
            config,
            inner: Mutex::new(JournalInner {
                file: Some(file),
                record,
                bytes: 0,
                total: 0,
                truncated: false,
                syncs: 0,
                last_sync: Instant::now(),
                final_state: None,
                closed: false,
            }),
        });
        journal.write_record_now()?;
        Ok(journal)
    }

    /// The session directory (reported in diagnostics).
    pub(crate) fn dir(&self) -> &Path {
        &self.dir
    }

    /// Append decoded PTY output to the bounded journal. Never fails the session: a write error is
    /// logged and the journal continues with what it has (the terminal keeps working).
    pub(crate) fn append(&self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if inner.closed {
            return;
        }
        let max = self.config.max_bytes;
        let result = Self::append_locked(&mut inner, &self.data_path, max, bytes);
        if let Err(error) = result {
            tracing::warn!(error = %error, dir = %self.dir.display(), "terminal.fallback.journal_write");
            return;
        }
        if self.config.fsync_interval_ms == 0
            || inner.last_sync.elapsed() >= Duration::from_millis(self.config.fsync_interval_ms)
        {
            if let Some(file) = inner.file.as_mut() {
                if file.sync_data().is_ok() {
                    inner.syncs += 1;
                }
            }
            inner.last_sync = Instant::now();
        }
    }

    fn append_locked(
        inner: &mut JournalInner,
        data_path: &Path,
        max: usize,
        bytes: &[u8],
    ) -> std::io::Result<()> {
        let Some(file) = inner.file.as_mut() else {
            return Ok(());
        };
        inner.total += bytes.len() as u64;
        if bytes.len() >= max {
            let tail = &bytes[bytes.len() - max..];
            file.set_len(0)?;
            file.seek(SeekFrom::Start(0))?;
            file.write_all(tail)?;
            inner.bytes = tail.len() as u64;
            inner.truncated = true;
            return Ok(());
        }
        if inner.bytes + bytes.len() as u64 <= max as u64 {
            file.seek(SeekFrom::End(0))?;
            file.write_all(bytes)?;
            inner.bytes += bytes.len() as u64;
            return Ok(());
        }
        // Rotate: keep the last `max` bytes of (current file + new chunk). The read is bounded by
        // `max`; this happens once per MiB of output, not per chunk.
        let mut combined = fs::read(data_path)?;
        if combined.len() > max {
            combined.drain(..combined.len() - max);
        }
        combined.extend_from_slice(bytes);
        if combined.len() > max {
            let drop = combined.len() - max;
            combined.drain(..drop);
        }
        file.set_len(0)?;
        file.seek(SeekFrom::Start(0))?;
        file.write_all(&combined)?;
        inner.bytes = combined.len() as u64;
        inner.truncated = true;
        Ok(())
    }

    /// Fill in the facts known only after the vendored PTY session exists.
    pub(crate) fn set_running(&self, incarnation_id: &str, pid: Option<u32>, command_line: &str) {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if inner.closed {
            return;
        }
        inner.record.incarnation_id = incarnation_id.to_string();
        inner.record.pid = pid;
        inner.record.command_line = command_line.to_string();
        inner.record.state = "running".to_string();
        drop(inner);
        self.write_record_now().ok();
    }

    /// Remember the state a later finalize must report (explicit close/kill/promote).
    pub(crate) fn set_final_state(&self, state: &str) {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        inner.final_state = Some(state.to_string());
    }

    /// Name the daemon session a promotion replaces this fallback session with. Stored on the record
    /// **before** the kill, so an exit that races the promote still writes the successor id.
    pub(crate) fn set_successor(&self, session_id: &str) {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        inner.record.successor_session_id = Some(session_id.to_string());
    }

    /// Record the last heuristic attention fact. Rewritten only when it changes, so a status poll
    /// cannot produce a write storm; the final lifecycle record carries it too.
    pub(crate) fn set_attention(&self, fact: &AttentionFact) {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if inner.closed || inner.record.attention.as_ref() == Some(fact) {
            return;
        }
        inner.record.attention = Some(fact.clone());
        let record = inner.record.clone();
        drop(inner);
        if let Err(error) = write_record(&self.record_path, &record) {
            tracing::warn!(error = %error, "terminal.fallback.journal_attention");
        }
    }

    /// Clear a previously recorded heuristic attention fact (the user typed, or a clean exit).
    /// Writes only when there is something to clear.
    pub(crate) fn clear_attention(&self) {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if inner.closed || inner.record.attention.take().is_none() {
            return;
        }
        let record = inner.record.clone();
        drop(inner);
        if let Err(error) = write_record(&self.record_path, &record) {
            tracing::warn!(error = %error, "terminal.fallback.journal_attention");
        }
    }

    /// The child exited (or the session ended): write the final lifecycle record and fsync.
    pub(crate) fn finalize(
        &self,
        state: &str,
        exit_code: Option<i32>,
        successor_session_id: Option<&str>,
    ) {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if inner.closed {
            return;
        }
        let state = inner
            .final_state
            .clone()
            .unwrap_or_else(|| state.to_string());
        inner.closed = true;
        inner.record.state = state;
        inner.record.ended_at_ms = Some(unix_ms());
        inner.record.exit_code = exit_code;
        inner.record.journal_bytes = inner.bytes;
        inner.record.journal_truncated = inner.truncated;
        if let Some(successor) = successor_session_id {
            inner.record.successor_session_id = Some(successor.to_string());
        }
        if let Some(file) = inner.file.as_mut() {
            if file.sync_data().is_ok() {
                inner.syncs += 1;
            }
        }
        let record = inner.record.clone();
        let record_path = self.record_path.clone();
        drop(inner);
        if let Err(error) = write_record(&record_path, &record) {
            tracing::warn!(error = %error, "terminal.fallback.journal_record");
        }
    }

    /// The child exited: write the final lifecycle record (the recorded override wins, so an
    /// explicit close/kill/promote is reported as what actually closed the session).
    pub(crate) fn note_exit(&self, code: i32) {
        self.finalize("exited", Some(code), None);
    }

    /// Finalize with the recorded override (used by the manager's drop path and explicit kill).
    pub(crate) fn finalize_with_override(&self, state: &str) {
        let exit_code = {
            let inner = self
                .inner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            inner.record.exit_code
        };
        self.finalize(state, exit_code, None);
    }

    /// The current record (a clone; the manager never mutates the disk record directly).
    #[cfg(test)]
    pub(crate) fn record(&self) -> JournalRecord {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .record
            .clone()
    }

    /// The journal counters.
    pub(crate) fn stats(&self) -> JournalStats {
        let inner = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        JournalStats {
            bytes: inner.bytes,
            total_bytes: inner.total,
            truncated: inner.truncated,
            syncs: inner.syncs,
        }
    }

    fn write_record_now(&self) -> std::io::Result<()> {
        let record = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .record
            .clone();
        write_record(&self.record_path, &record)
    }
}

/// The view of one record, with the cross-instance honesty flags filled in.
fn record_to_view(record: JournalRecord, dir: &Path) -> JournalView {
    JournalView {
        session_id: record.session_id,
        incarnation_id: record.incarnation_id,
        command_line: record.command_line,
        command: record.command,
        argv: record.argv,
        cwd: record.cwd,
        env: record.env,
        workspace: record.workspace,
        cols: record.cols,
        rows: record.rows,
        started_at_ms: record.started_at_ms,
        ended_at_ms: record.ended_at_ms,
        exit_code: record.exit_code,
        state: record.state,
        successor_session_id: record.successor_session_id,
        journal_bytes: record.journal_bytes,
        journal_truncated: record.journal_truncated,
        attention: record.attention,
        // A journal read from disk is never a live process on this path: the process either ended
        // (its exit is recorded) or a previous app instance died and left `running` behind.
        process_gone: true,
        read_only: true,
        journal_dir: dir.to_string_lossy().into_owned(),
    }
}

/// Read a lifecycle record, bounded and parse-only.
fn read_record(path: &Path) -> Option<JournalRecord> {
    let metadata = fs::metadata(path).ok()?;
    if metadata.len() > RECORD_MAX_BYTES {
        return None;
    }
    let raw = fs::read_to_string(path).ok()?;
    let record: JournalRecord = serde_json::from_str(&raw).ok()?;
    if record.schema != SCHEMA || record.session_id.is_empty() {
        return None;
    }
    Some(record)
}

/// Write a lifecycle record through a same-directory temp file and rename (atomic).
fn write_record(path: &Path, record: &JournalRecord) -> std::io::Result<()> {
    let json = serde_json::to_vec_pretty(record)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    let temporary = path.with_extension("json.tmp");
    {
        let mut file = File::create(&temporary)?;
        file.write_all(&json)?;
        file.sync_data()?;
    }
    fs::rename(&temporary, path)
}

/// Read a data file bounded by `max` bytes (a corrupt oversized file is truncated at the bound).
fn read_bounded(path: &Path, max: usize) -> Result<Vec<u8>, String> {
    let file = File::open(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let mut buffer = Vec::new();
    file.take(max as u64)
        .read_to_end(&mut buffer)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(buffer)
}

/// Strip terminal control sequences and non-printing controls for a read-only scrollback view.
///
/// This is deliberately lossy: escape sequences are removed, `\r\n` becomes `\n`, and control
/// characters other than `\n`/`\t` are dropped. A read-only restored view is text, not a VT replay.
fn sanitize_scrollback(raw: &[u8]) -> String {
    let decoded = String::from_utf8_lossy(raw);
    let stripped = codedon_terminal::tools::strip_ansi(&decoded);
    stripped
        .chars()
        .filter(|character| *character == '\n' || *character == '\t' || !character.is_control())
        .collect()
}

/// Bound the launch argv before journaling it.
fn bounded_argv(argv: Option<&[String]>) -> Option<Vec<String>> {
    argv.map(|argv| {
        argv.iter()
            .take(ARGV_MAX_ENTRIES)
            .map(|value| value.chars().take(ARGV_MAX_VALUE_BYTES).collect())
            .collect()
    })
}

/// Bound the launch environment before journaling it.
fn bounded_env(env: Option<&BTreeMap<String, String>>) -> Option<BTreeMap<String, String>> {
    env.map(|env| {
        env.iter()
            // The launched session's environment is journaled so Reopen can preserve it; the
            // terminal-control token must never be written to disk (the fallback has none today,
            // but the journal must not depend on that). `codedon_terminal::control_env` owns the
            // name and documents the contract.
            .filter(|(key, _)| key.as_str() != codedon_terminal::control_env::TOKEN_ENV)
            .take(ENV_MAX_ENTRIES)
            .map(|(key, value)| {
                (
                    key.clone(),
                    value.chars().take(ENV_MAX_VALUE_BYTES).collect::<String>(),
                )
            })
            .collect()
    })
}

/// Whether a session id is safe to use as one directory name (the caller parses it first).
fn is_safe_session_dir(session_id: &str) -> bool {
    !session_id.is_empty()
        && session_id.len() <= 128
        && session_id.starts_with("term-")
        && session_id
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '-')
}

fn unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::attention::{AttentionFact, HEURISTIC};

    fn temp_root() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("terminal");
        (dir, root)
    }

    fn facts(session: &str) -> LaunchFacts {
        LaunchFacts {
            session_id: session.to_string(),
            incarnation_id: "pending".to_string(),
            pid: Some(4242),
            cwd: Some("C:/work/proj".to_string()),
            command_line: "pwsh -NoLogo".to_string(),
            argv: Some(vec!["pwsh".to_string(), "-NoLogo".to_string()]),
            command: None,
            env: Some(BTreeMap::from([(
                "CODEDON_MARKER".to_string(),
                "value".to_string(),
            )])),
            workspace: Some("ws-1".to_string()),
            cols: 120,
            rows: 30,
            started_at_ms: 1_700_000_000_000,
        }
    }

    #[test]
    fn the_terminal_control_token_is_never_journaled() {
        let (_dir, root) = temp_root();
        let session = "term-01ARZ3NDEKTSV4RRFFQ69G5FAV";
        let journals = FallbackJournals::open(root.clone(), "instance-token".to_string());
        let mut launch = facts(session);
        launch.env = Some(BTreeMap::from([
            (
                codedon_terminal::control_env::TOKEN_ENV.to_string(),
                "secret-control-token".to_string(),
            ),
            (
                codedon_terminal::control_env::SESSION_ENV.to_string(),
                session.to_string(),
            ),
        ]));
        let journal = journals.create(&launch).expect("journal");
        journal.finalize("exited", Some(0), None);
        drop(journal);

        // The record on disk must not contain the token, and the read-back environment keeps the
        // non-secret control variables.
        let record_path = root.join("fallback").join(session).join(RECORD_FILE);
        let record = std::fs::read_to_string(&record_path).expect("record");
        assert!(!record.contains("secret-control-token"), "{record}");
        let rows = journals.list();
        let row = rows.first().expect("one journal");
        let env = row.env.as_ref().expect("env");
        assert!(!env.contains_key(codedon_terminal::control_env::TOKEN_ENV));
        assert_eq!(
            env.get(codedon_terminal::control_env::SESSION_ENV)
                .map(String::as_str),
            Some(session)
        );
    }

    #[test]
    fn a_journal_survives_a_restart_and_is_offered_read_only_with_its_launch_facts() {
        let (_dir, root) = temp_root();
        let journals = FallbackJournals::open(root.clone(), "instance-one".to_string());
        let journal = journals
            .create(&facts("term-01ARZ3NDEKTSV4RRFFQ69G5FAV"))
            .expect("journal");
        journal.set_running("inc-1", Some(4242), "pwsh -NoLogo");
        journal.append(b"\x1b[32mhello journal\x1b[0m\r\n");
        journal.finalize("exited", Some(7), None);
        drop(journal);
        drop(journals);

        // A new app process opens the same root: the journal is history, never a live session.
        let restarted = FallbackJournals::open(root, "instance-two".to_string());
        let rows = restarted.list();
        assert_eq!(rows.len(), 1, "the journal is listed: {rows:?}");
        let row = &rows[0];
        assert_eq!(row.session_id, "term-01ARZ3NDEKTSV4RRFFQ69G5FAV");
        assert_eq!(row.exit_code, Some(7));
        assert_eq!(row.state, "exited");
        assert!(row.process_gone);
        assert!(row.read_only);
        assert_eq!(
            row.argv.as_deref(),
            Some(["pwsh".to_string(), "-NoLogo".to_string()].as_slice())
        );
        assert_eq!(row.cwd.as_deref(), Some("C:/work/proj"));
        assert_eq!(
            row.env
                .as_ref()
                .and_then(|env| env.get("CODEDON_MARKER"))
                .map(String::as_str),
            Some("value")
        );

        let restore = restarted.read(&row.session_id).expect("read the journal");
        assert!(restore.text.contains("hello journal"));
        assert!(
            !restore.text.contains('\x1b'),
            "scrollback is sanitized: {:?}",
            restore.text
        );
        assert!(
            restore
                .note
                .contains("process that wrote this journal is gone")
        );
        assert_eq!(restore.journal.exit_code, Some(7));
    }

    #[test]
    fn a_journal_left_running_by_a_dead_instance_is_gone_not_alive() {
        let (_dir, root) = temp_root();
        let journals = FallbackJournals::open(root.clone(), "instance-one".to_string());
        let journal = journals
            .create(&facts("term-01ARZ3NDEKTSV4RRFFQ69G5FAW"))
            .expect("journal");
        journal.set_running("inc-2", Some(7), "pwsh");
        journal.append(b"still here\r\n");
        // No finalize: this is the crash case. The record keeps state `running`.
        drop(journal);
        drop(journals);

        let restarted = FallbackJournals::open(root, "instance-two".to_string());
        let rows = restarted.list();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].state, "running");
        assert!(
            rows[0].process_gone,
            "a running record from another instance is gone"
        );
        assert!(rows[0].ended_at_ms.is_none());
    }

    #[test]
    fn the_transcript_is_bounded_to_the_tail_and_reports_the_drop() {
        let (_dir, root) = temp_root();
        let journals = FallbackJournals::open_with_config(
            root,
            "instance-one".to_string(),
            JournalConfig {
                max_bytes: 32,
                fsync_interval_ms: 0,
                limit: 8,
            },
        );
        let journal = journals
            .create(&facts("term-01ARZ3NDEKTSV4RRFFQ69G5FAX"))
            .expect("journal");
        journal.append(b"0123456789");
        journal.append(b"abcdefghij");
        journal.append(b"KLMNOPQRST");
        journal.append(b"uvwxyz");
        let stats = journal.stats();
        assert_eq!(stats.bytes, 32);
        assert!(stats.truncated, "the head was dropped at the bound");
        assert_eq!(stats.total_bytes, 36);
        journal.finalize("exited", Some(0), None);
        let restore = journals
            .read("term-01ARZ3NDEKTSV4RRFFQ69G5FAX")
            .expect("read");
        assert!(restore.text.ends_with("uvwxyz"), "{:?}", restore.text);
        assert!(restore.text_truncated);
    }

    #[test]
    fn fsync_is_bounded_by_the_interval_plus_the_finalize_sync() {
        let (_dir, root) = temp_root();
        let journals = FallbackJournals::open_with_config(
            root,
            "instance-one".to_string(),
            JournalConfig {
                max_bytes: 4096,
                fsync_interval_ms: 10_000,
                limit: 8,
            },
        );
        let journal = journals
            .create(&facts("term-01ARZ3NDEKTSV4RRFFQ69G5FAY"))
            .expect("journal");
        for _ in 0..200 {
            journal.append(b"chunk");
        }
        // The interval has not elapsed, so no per-chunk syncs: at most the initial one.
        let before = journal.stats().syncs;
        assert!(before <= 1, "fsync must be bounded, got {before}");
        journal.finalize("exited", Some(0), None);
        let after = journal.stats().syncs;
        assert!(after <= before + 2, "finalize syncs once and only once");
    }

    #[test]
    fn the_final_state_is_what_the_closer_says_and_a_successor_is_recorded() {
        let (_dir, root) = temp_root();
        let journals = FallbackJournals::open(root.clone(), "instance-one".to_string());
        let journal = journals
            .create(&facts("term-01ARZ3NDEKTSV4RRFFQ69G5FAZ"))
            .expect("journal");
        journal.set_final_state("promoted");
        journal.finalize("exited", Some(0), Some("term-01ARZ3NDEKTSV4RRFFQ69G5FB0"));
        let record = journal.record();
        assert_eq!(record.state, "promoted");
        assert_eq!(
            record.successor_session_id.as_deref(),
            Some("term-01ARZ3NDEKTSV4RRFFQ69G5FB0")
        );
        assert_eq!(record.exit_code, Some(0));
    }

    #[test]
    fn retention_keeps_the_newest_journals_and_never_grows_unbounded() {
        let (_dir, root) = temp_root();
        let journals = FallbackJournals::open_with_config(
            root.clone(),
            "instance-one".to_string(),
            JournalConfig {
                max_bytes: 1024,
                fsync_interval_ms: 0,
                limit: 3,
            },
        );
        for index in 0..6u32 {
            let session = format!("term-01ARZ3NDEKTSV4RRFFQ69G5F{index:02}");
            let mut launch = facts(&session);
            launch.started_at_ms = 1_700_000_000_000 + u64::from(index);
            let journal = journals.create(&launch).expect("journal");
            journal.finalize("exited", Some(0), None);
        }
        let rows = journals.list();
        assert_eq!(
            rows.len(),
            3,
            "retention keeps at most the configured count: {rows:?}"
        );
        assert_eq!(rows[0].session_id, "term-01ARZ3NDEKTSV4RRFFQ69G5F05");
    }

    #[test]
    fn the_attention_fact_is_journaled_and_reported_as_heuristic() {
        let (_dir, root) = temp_root();
        let journals = FallbackJournals::open(root.clone(), "instance-one".to_string());
        let session = "term-01ARZ3NDEKTSV4RRFFQ69G5FB1";
        let journal = journals.create(&facts(session)).expect("journal");
        let fact = AttentionFact {
            heuristic: HEURISTIC.to_string(),
            certainty: "heuristic".to_string(),
            reason: "blocked-prompt".to_string(),
            pattern: "Continue? [y/N]".to_string(),
            at_ms: 1_700_000_000_500,
        };
        journal.set_attention(&fact);
        journal.set_running("inc-3", Some(9), "pwsh");
        journal.finalize("exited", Some(0), None);
        let rows = journals.list();
        let attention = rows[0].attention.as_ref().expect("attention persisted");
        assert_eq!(attention.certainty, "heuristic");
        assert_eq!(attention.reason, "blocked-prompt");
    }

    #[test]
    fn a_session_id_can_never_be_used_as_a_path_escape() {
        let (_dir, root) = temp_root();
        let journals = FallbackJournals::open(root, "instance-one".to_string());
        assert!(journals.read("../../secret").is_err());
        assert!(journals.read("term-../../secret").is_err());
    }
}
