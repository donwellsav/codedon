//! The bounded job log: one file per job, a 500 KB cap with an explicit truncation marker, and a
//! bounded tail reader.
//!
//! The product rule (old engine, kept by B3) is a **500,000-byte** file cap — worst case 200 rows ×
//! 500 KB = 100 MB bounded — with the newest ~400 KB kept and a first line
//! `[codedon] log cap reached; older lines dropped`. Truncation never splits a UTF-8 sequence: the
//! cut point is moved back to the previous newline.
//!
//! Two readers:
//!
//! * [`tail_lines`] — the Jobs panel's bounded tail (default 300 lines, max 1,000, ≤ 256 KiB);
//! * [`tail_from`] — the byte-offset chunk the panel polls at 500 ms while its log pane is open
//!   (`GET /v1/jobs/{id}/log?offset=&max=`).
//!
//! Child output is **untrusted**: control bytes (including ESC, so a child cannot drive the
//! terminal through the log pane) are escaped, and a single line is capped at
//! [`MAX_LINE_BYTES`] so one `printf` cannot make the log expensive to render.

use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};

use codedon_model::JobId;

/// The file cap (bytes kept in the file before truncation).
pub const LOG_CAP_BYTES: u64 = 500_000;
/// How many bytes of the newest output survive a truncation.
pub const LOG_KEEP_BYTES: u64 = 400_000;
/// The first line of a truncated log. The UI and the tests look for this exact text.
pub const TRUNCATION_MARKER: &str = "[codedon] log cap reached; older lines dropped";
/// The default tail length for `GET /v1/jobs/{id}`.
pub const TAIL_DEFAULT_LINES: usize = 300;
/// The maximum tail length any caller may ask for.
pub const TAIL_MAX_LINES: usize = 1_000;
/// The maximum bytes any tail read returns.
pub const TAIL_MAX_BYTES: usize = 256 * 1024;
/// The maximum bytes of one log line (longer lines are cut with a `[truncated]` suffix).
pub const MAX_LINE_BYTES: usize = 8 * 1024;

/// Why the log could not be written or read.
#[derive(Debug, thiserror::Error)]
pub enum LogError {
    /// The log file could not be opened/created.
    #[error("cannot open the job log: {0}")]
    Open(std::io::Error),
    /// A read/write/truncate operation failed.
    #[error("the job log failed: {0}")]
    Io(std::io::Error),
}

/// Where a job's log lives: `<data-dir>/logs/jobs/<job-id>.log` (architecture §8.1).
#[must_use]
pub fn log_path(data_dir: &Path, job: &JobId) -> PathBuf {
    data_dir
        .join("logs")
        .join("jobs")
        .join(format!("{}.log", job.as_str()))
}

/// One line-oriented appender per job. A single owner writes the file (the runner); readers only
/// ever read committed bytes.
#[derive(Debug)]
pub struct JobLog {
    path: PathBuf,
    file: File,
    bytes: u64,
    truncated: bool,
    dropped_bytes: u64,
    stdout_pending: Vec<u8>,
    stderr_pending: Vec<u8>,
}

/// Which child stream a chunk came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stream {
    /// The child's standard output.
    Stdout,
    /// The child's standard error.
    Stderr,
}

impl Stream {
    /// The prefix written before each line (the Jobs panel shows which stream spoke).
    #[must_use]
    pub const fn prefix(self) -> &'static str {
        match self {
            Self::Stdout => "[stdout] ",
            Self::Stderr => "[stderr] ",
        }
    }
}

impl JobLog {
    /// Create (or reopen, when recovering) the log file for a job.
    pub fn create(data_dir: &Path, job: &JobId) -> Result<Self, LogError> {
        let path = log_path(data_dir, job);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(LogError::Open)?;
        }
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .append(true)
            .open(&path)
            .map_err(LogError::Open)?;
        let bytes = file.metadata().map_err(LogError::Open)?.len();
        Ok(Self {
            path,
            file,
            bytes,
            truncated: false,
            dropped_bytes: 0,
            stdout_pending: Vec::new(),
            stderr_pending: Vec::new(),
        })
    }

    /// The log file path.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Bytes currently in the file.
    #[must_use]
    pub const fn bytes(&self) -> u64 {
        self.bytes
    }

    /// Whether the cap was crossed (the file carries [`TRUNCATION_MARKER`]).
    #[must_use]
    pub const fn truncated(&self) -> bool {
        self.truncated
    }

    /// Bytes discarded because a line exceeded [`MAX_LINE_BYTES`] or the cap was crossed.
    #[must_use]
    pub const fn dropped_bytes(&self) -> u64 {
        self.dropped_bytes
    }

    /// Append one stream chunk. Lines are emitted whole; a partial line is buffered until the next
    /// chunk or [`Self::finish`].
    pub fn append(&mut self, stream: Stream, chunk: &[u8]) -> Result<(), LogError> {
        // Take the pending buffer out so `self.write_line` can borrow the log while a line is
        // emitted; it is put back (drained) before return.
        let mut pending = match stream {
            Stream::Stdout => std::mem::take(&mut self.stdout_pending),
            Stream::Stderr => std::mem::take(&mut self.stderr_pending),
        };
        pending.extend_from_slice(chunk);
        let mut start = 0usize;
        while let Some(relative) = pending[start..].iter().position(|byte| *byte == b'\n') {
            let end = start + relative;
            let line = pending[start..end].to_vec();
            self.write_line(stream, &line)?;
            start = end + 1;
        }
        if start > 0 {
            pending.drain(..start);
        }
        // A runaway line without a newline is cut at the line cap.
        while pending.len() > MAX_LINE_BYTES {
            let take = MAX_LINE_BYTES;
            let line = pending[..take].to_vec();
            self.write_line(stream, &line)?;
            pending.drain(..take);
            self.write_line(stream, b"[codedon] line truncated")?;
        }
        match stream {
            Stream::Stdout => self.stdout_pending = pending,
            Stream::Stderr => self.stderr_pending = pending,
        }
        Ok(())
    }

    /// Flush a trailing partial line and the file. Called when the child settles.
    pub fn finish(&mut self) -> Result<(), LogError> {
        let stdout = std::mem::take(&mut self.stdout_pending);
        if !stdout.is_empty() {
            self.write_line(Stream::Stdout, &stdout)?;
        }
        let stderr = std::mem::take(&mut self.stderr_pending);
        if !stderr.is_empty() {
            self.write_line(Stream::Stderr, &stderr)?;
        }
        self.file.flush().map_err(LogError::Io)
    }

    fn write_line(&mut self, stream: Stream, line: &[u8]) -> Result<(), LogError> {
        let text = String::from_utf8_lossy(line);
        let escaped = escape_controls(&text);
        let mut rendered = String::with_capacity(stream.prefix().len() + escaped.len() + 1);
        rendered.push_str(stream.prefix());
        rendered.push_str(&escaped);
        rendered.push('\n');
        // The cap counts kept bytes; a single huge write cannot grow the file past the cap because
        // the truncation pass runs immediately below.
        self.file
            .write_all(rendered.as_bytes())
            .map_err(LogError::Io)?;
        self.bytes += rendered.len() as u64;
        if self.bytes > LOG_CAP_BYTES {
            self.truncate()?;
        }
        Ok(())
    }

    /// Keep the newest [`LOG_KEEP_BYTES`] with the marker first; never cut mid-UTF-8.
    fn truncate(&mut self) -> Result<(), LogError> {
        let total = self.bytes;
        let mut file = File::open(&self.path).map_err(LogError::Io)?;
        let keep_from = total.saturating_sub(LOG_KEEP_BYTES);
        file.seek(SeekFrom::Start(keep_from))
            .map_err(LogError::Io)?;
        let mut tail = Vec::new();
        file.read_to_end(&mut tail).map_err(LogError::Io)?;
        // Move the cut to the previous newline so the first kept line is whole (and the cut is a
        // UTF-8 boundary by construction: a newline is ASCII).
        let cut = if keep_from == 0 {
            0
        } else {
            tail.iter()
                .position(|byte| *byte == b'\n')
                .map(|position| position + 1)
                .unwrap_or(0)
        };
        let kept = &tail[cut..];
        let mut rebuilt = Vec::with_capacity(kept.len() + TRUNCATION_MARKER.len() + 2);
        rebuilt.extend_from_slice(TRUNCATION_MARKER.as_bytes());
        rebuilt.push(b'\n');
        rebuilt.extend_from_slice(kept);
        let temp = self.path.with_extension("log.tmp");
        std::fs::write(&temp, &rebuilt).map_err(LogError::Io)?;
        drop(file);
        std::fs::rename(&temp, &self.path).map_err(LogError::Io)?;
        self.dropped_bytes += total.saturating_sub(kept.len() as u64);
        self.bytes = rebuilt.len() as u64;
        self.truncated = true;
        // Reopen the append handle against the replaced file.
        self.file = OpenOptions::new()
            .read(true)
            .append(true)
            .open(&self.path)
            .map_err(LogError::Open)?;
        Ok(())
    }
}

/// Escape control bytes for display: ESC becomes the literal text `\x1b` so a child's ANSI cannot
/// drive the log pane; other C0/C1 controls become `\x{..}`. Tabs are kept.
#[must_use]
pub fn escape_controls(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '\t' => out.push('\t'),
            character if character.is_control() => {
                let code = character as u32;
                if code <= 0xFF {
                    out.push_str(&format!("\\x{code:02x}"));
                } else {
                    out.push_str(&format!("\\u{{{code:x}}}"));
                }
            }
            character => out.push(character),
        }
    }
    out
}

/// A bounded tail read: the last `lines` lines, capped at [`TAIL_MAX_BYTES`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogTail {
    /// The text (already escaped when written; this reader does not re-interpret it).
    pub text: String,
    /// How many lines the text holds.
    pub lines: usize,
    /// Total bytes in the file.
    pub bytes: u64,
    /// Whether the file was truncated at its cap.
    pub truncated: bool,
    /// True when the read hit the byte bound (the oldest lines were dropped from the response).
    pub truncated_by_tail: bool,
}

/// The byte length and truncation-marker state of a log file, from a bounded 64-byte read.
///
/// The list/detail route renders this metadata for up to 500 rows; it must never read a 500 KB log
/// just to say how large it is (`std::fs::read` of every row's file was the old shape).
pub fn log_meta(path: &Path) -> Result<(u64, bool), LogError> {
    let mut file = File::open(path).map_err(LogError::Open)?;
    let bytes = file.metadata().map_err(LogError::Open)?.len();
    let truncated = file_carries_marker(&mut file)?;
    Ok((bytes, truncated))
}

/// An open read handle for one job log, plus the length/marker facts the last read observed.
///
/// A cold `File::open` of a ~500 KB log on a Defender-scanned volume is the measured p95 cost of the
/// Jobs panel's tail route. The panel polls the same job's log, so the engine keeps a
/// [`LogCache`] and every read after the first is a seek on an already-open handle. The reader is
/// also correct when the log's cap rewrite replaces the file: [`Self::refresh`] notices that the
/// path and the open handle disagree and reopens (the cap rewrite is the only writer that renames).
#[derive(Debug)]
pub struct LogReader {
    path: PathBuf,
    file: File,
    bytes: u64,
    truncated: bool,
}

impl LogReader {
    /// Open the log file and read its length and truncation marker.
    pub fn open(path: &Path) -> Result<Self, LogError> {
        let file = File::open(path).map_err(LogError::Open)?;
        let bytes = file.metadata().map_err(LogError::Open)?.len();
        let mut reader = Self {
            path: path.to_path_buf(),
            file,
            bytes,
            truncated: false,
        };
        reader.truncated = file_carries_marker(&mut reader.file)?;
        Ok(reader)
    }

    /// Bytes in the file as of the last refresh.
    #[must_use]
    pub const fn bytes(&self) -> u64 {
        self.bytes
    }

    /// Whether the file carries [`TRUNCATION_MARKER`] as of the last refresh.
    #[must_use]
    pub const fn truncated(&self) -> bool {
        self.truncated
    }

    /// Re-read the file's length and marker; reopen when the cap rewrite replaced the file.
    ///
    /// `append` keeps the same handle valid across growth, so a length mismatch between the path and
    /// the handle is exactly the cap rewrite (temp → rename) replacing the file under the reader.
    pub fn refresh(&mut self) -> Result<(), LogError> {
        let path_len = std::fs::metadata(&self.path).map_err(LogError::Io)?.len();
        let handle_len = self.file.metadata().map_err(LogError::Io)?.len();
        if path_len != handle_len {
            *self = Self::open(&self.path)?;
            return Ok(());
        }
        self.bytes = handle_len;
        self.truncated = file_carries_marker(&mut self.file)?;
        Ok(())
    }

    /// Read the last `lines` lines (clamped to 1..=[`TAIL_MAX_LINES`]) from this handle.
    ///
    /// The read window starts at a per-line estimate (`lines × 96` bytes) and doubles until the
    /// window holds enough newlines or hits [`TAIL_MAX_BYTES`]. The old shape always read 256 KiB
    /// for a 1,000 line tail of short lines — the byte count is bounded either way, but a smaller
    /// first read is what makes a cold read land inside the 30 ms budget on a Defender-scanned
    /// volume.
    pub fn tail_lines(&mut self, lines: usize) -> Result<LogTail, LogError> {
        self.refresh()?;
        let lines = lines.clamp(1, TAIL_MAX_LINES);
        let mut window =
            (u64::try_from(lines).unwrap_or(1) * 96).clamp(4_096, TAIL_MAX_BYTES as u64);
        let (text, from) = loop {
            let from = self.bytes.saturating_sub(window);
            self.file
                .seek(SeekFrom::Start(from))
                .map_err(LogError::Io)?;
            let mut bytes = Vec::new();
            self.file.read_to_end(&mut bytes).map_err(LogError::Io)?;
            let text = String::from_utf8_lossy(&bytes).to_string();
            let newlines = text.bytes().filter(|byte| *byte == b'\n').count();
            if from == 0 || newlines >= lines || window >= TAIL_MAX_BYTES as u64 {
                break (text, from);
            }
            window = (window * 2).min(TAIL_MAX_BYTES as u64);
        };
        let mut collected: Vec<&str> = text.lines().collect();
        let truncated_by_tail = from > 0;
        if collected.len() > lines {
            collected = collected.split_off(collected.len() - lines);
        }
        Ok(LogTail {
            text: collected.join("\n"),
            lines: collected.len(),
            bytes: self.bytes,
            truncated: self.truncated,
            truncated_by_tail,
        })
    }

    /// Read at most `max` bytes from `offset` (clamped) from this handle.
    pub fn tail_from(&mut self, offset: u64, max: usize) -> Result<LogChunk, LogError> {
        self.refresh()?;
        let max = max.clamp(1, TAIL_MAX_BYTES);
        let offset = offset.min(self.bytes);
        self.file
            .seek(SeekFrom::Start(offset))
            .map_err(LogError::Io)?;
        let mut bytes = Vec::new();
        (&mut self.file)
            .take(max as u64)
            .read_to_end(&mut bytes)
            .map_err(LogError::Io)?;
        let next_offset = offset + bytes.len() as u64;
        Ok(LogChunk {
            data: String::from_utf8_lossy(&bytes).to_string(),
            next_offset,
            eof: next_offset >= self.bytes,
            truncated: self.truncated,
            bytes: self.bytes,
        })
    }
}

/// A bounded least-recently-used cache of open [`LogReader`]s (one per polling Jobs panel).
///
/// The engine owns one of these in the job service: `GET /v1/jobs/{id}/log` is polled at 500 ms
/// while a log pane is open, and the first request for a job pays a cold open (a Defender scan of
/// the file) while every later one is a seek. The cache is bounded so a long engine run cannot pin
/// an unbounded number of handles; evicting only loses the warm handle, never data.
#[derive(Debug)]
pub struct LogCache {
    capacity: usize,
    entries: VecDeque<(PathBuf, LogReader)>,
}

impl LogCache {
    /// How many job logs stay open at once (the panel shows one; a handful of list polls must not
    /// evict the open pane's handle every time).
    pub const DEFAULT_CAPACITY: usize = 16;

    /// A cache holding at most `capacity` open readers (clamped to at least one).
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            entries: VecDeque::new(),
        }
    }

    /// The default cache (16 readers).
    #[must_use]
    pub fn with_default_capacity() -> Self {
        Self::new(Self::DEFAULT_CAPACITY)
    }

    /// How many readers are currently cached.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether no reader is cached.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Drop the cached handle for `path` (e.g. the job's row was deleted).
    pub fn invalidate(&mut self, path: &Path) {
        self.entries.retain(|(cached, _)| cached != path);
    }

    /// The reader for `path`, opening it on a miss and marking it most-recently-used.
    fn reader(&mut self, path: &Path) -> Result<&mut LogReader, LogError> {
        if let Some(index) = self
            .entries
            .iter()
            .position(|(cached, _)| cached.as_path() == path)
        {
            let entry = self
                .entries
                .remove(index)
                .expect("index came from position");
            self.entries.push_back(entry);
        } else {
            if self.entries.len() >= self.capacity {
                self.entries.pop_front();
            }
            self.entries
                .push_back((path.to_path_buf(), LogReader::open(path)?));
        }
        Ok(&mut self.entries.back_mut().expect("an entry was just pushed").1)
    }

    /// [`LogReader::tail_lines`] through the cache.
    pub fn tail_lines(&mut self, path: &Path, lines: usize) -> Result<LogTail, LogError> {
        self.reader(path)?.tail_lines(lines)
    }

    /// [`LogReader::tail_from`] through the cache.
    pub fn tail_from(
        &mut self,
        path: &Path,
        offset: u64,
        max: usize,
    ) -> Result<LogChunk, LogError> {
        self.reader(path)?.tail_from(offset, max)
    }
}

/// Read the last `lines` lines with a one-shot open (the crate-level convenience; the engine uses
/// [`LogCache`] so a polled tail stays warm).
pub fn tail_lines(path: &Path, lines: usize) -> Result<LogTail, LogError> {
    LogReader::open(path)?.tail_lines(lines)
}

/// One byte-offset chunk for the polling log pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogChunk {
    /// The bytes from `offset` (capped). May start mid-line; the client concatenates chunks.
    pub data: String,
    /// The offset after this chunk.
    pub next_offset: u64,
    /// True when `next_offset` is the end of the file.
    pub eof: bool,
    /// Whether the file was truncated at its cap.
    pub truncated: bool,
    /// Total bytes in the file when this chunk was read.
    pub bytes: u64,
}

/// Read at most `max` bytes from `offset` with a one-shot open (the engine uses [`LogCache`]).
pub fn tail_from(path: &Path, offset: u64, max: usize) -> Result<LogChunk, LogError> {
    LogReader::open(path)?.tail_from(offset, max)
}

fn file_carries_marker(file: &mut File) -> Result<bool, LogError> {
    let mut head = vec![0u8; TRUNCATION_MARKER.len().min(256)];
    let position = file.stream_position().map_err(LogError::Io)?;
    file.seek(SeekFrom::Start(0)).map_err(LogError::Io)?;
    let read = file.read(&mut head).map_err(LogError::Io)?;
    file.seek(SeekFrom::Start(position)).map_err(LogError::Io)?;
    Ok(read >= TRUNCATION_MARKER.len()
        && &head[..TRUNCATION_MARKER.len()] == TRUNCATION_MARKER.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::{
        JobLog, LOG_CAP_BYTES, LogCache, LogReader, Stream, TAIL_MAX_LINES, TRUNCATION_MARKER,
        escape_controls, tail_from, tail_lines,
    };
    use codedon_model::JobId;

    fn job() -> JobId {
        JobId::parse("job-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6").expect("job id")
    }

    #[test]
    fn lines_are_prefixed_escaped_and_flushed() {
        let data = tempfile::tempdir().expect("data");
        let mut log = JobLog::create(data.path(), &job()).expect("log");
        log.append(Stream::Stdout, b"hello\nwor").expect("append");
        log.append(Stream::Stdout, b"ld\n").expect("append");
        log.append(Stream::Stderr, b"\x1b[31mred\x1b[0m\n")
            .expect("append");
        log.finish().expect("finish");
        let text = std::fs::read_to_string(log.path()).expect("read");
        assert_eq!(
            text,
            "[stdout] hello\n[stdout] world\n[stderr] \\x1b[31mred\\x1b[0m\n"
        );
        assert!(!log.truncated());
    }

    #[test]
    fn the_cap_keeps_the_newest_bytes_and_marks_the_file() {
        let data = tempfile::tempdir().expect("data");
        let mut log = JobLog::create(data.path(), &job()).expect("log");
        let line = format!("{}\n", "x".repeat(120));
        let mut written = 0u64;
        while written < 2 * 1024 * 1024 {
            log.append(Stream::Stdout, line.as_bytes()).expect("append");
            written += line.len() as u64;
        }
        log.finish().expect("finish");
        assert!(log.truncated());
        assert!(log.bytes() <= LOG_CAP_BYTES + 4_096);
        let text = std::fs::read_to_string(log.path()).expect("read");
        assert!(text.starts_with(TRUNCATION_MARKER));
        assert!(text.is_char_boundary(text.len() - 1));
        let tail = tail_lines(log.path(), 10).expect("tail");
        assert!(tail.truncated);
        assert!(tail.lines <= 10);
    }

    #[test]
    fn the_tail_is_bounded_by_lines_and_bytes() {
        let data = tempfile::tempdir().expect("data");
        let mut log = JobLog::create(data.path(), &job()).expect("log");
        for index in 0..2_000 {
            log.append(Stream::Stdout, format!("line {index}\n").as_bytes())
                .expect("append");
        }
        log.finish().expect("finish");
        let tail = tail_lines(log.path(), 50).expect("tail");
        assert_eq!(tail.lines, 50);
        assert_eq!(tail.text.lines().last(), Some("[stdout] line 1999"));
        // Ask for more than the maximum: the reader clamps instead of returning the whole file.
        let tail = tail_lines(log.path(), 10_000).expect("tail");
        assert_eq!(tail.lines, TAIL_MAX_LINES);
    }

    #[test]
    fn the_offset_reader_is_eof_aware_and_truncation_aware() {
        let data = tempfile::tempdir().expect("data");
        let mut log = JobLog::create(data.path(), &job()).expect("log");
        log.append(Stream::Stdout, b"alpha\nbeta\n")
            .expect("append");
        log.finish().expect("finish");
        let first = tail_from(log.path(), 0, 8).expect("chunk");
        assert_eq!(first.data, "[stdout]");
        assert_eq!(first.next_offset, 8);
        assert!(!first.eof);
        let rest = tail_from(log.path(), first.next_offset, 4096).expect("chunk");
        assert!(rest.eof);
        assert_eq!(
            format!("{}{}", first.data, rest.data),
            "[stdout] alpha\n[stdout] beta\n"
        );
        assert!(!rest.truncated);
    }

    #[test]
    fn control_escape_never_passes_an_escape_through() {
        assert_eq!(escape_controls("a\u{1b}[0m"), "a\\x1b[0m");
        assert_eq!(escape_controls("a\tb"), "a\tb");
        assert!(escape_controls("\u{1}").starts_with("\\x"));
    }

    #[test]
    fn a_cached_reader_survives_the_cap_rewrite() {
        let data = tempfile::tempdir().expect("data");
        let mut log = JobLog::create(data.path(), &job()).expect("log");
        log.append(Stream::Stdout, b"before\n").expect("append");
        log.finish().expect("finish");
        // Open (and keep) a handle, then let the writer cross the cap so its rewrite replaces the
        // file under the open handle (temp -> rename).
        let mut reader = LogReader::open(log.path()).expect("reader");
        assert_eq!(reader.bytes(), "[stdout] before\n".len() as u64);
        let line = format!("{}\n", "x".repeat(120));
        let mut written = 0u64;
        while written < 2 * 1024 * 1024 {
            log.append(Stream::Stdout, line.as_bytes()).expect("append");
            written += line.len() as u64;
        }
        log.finish().expect("finish");
        assert!(log.truncated());
        let tail = reader.tail_lines(10).expect("tail");
        assert!(tail.truncated, "the reopened reader sees the marker");
        assert!(tail.lines > 0);
        assert_eq!(reader.bytes(), tail.bytes);
        assert!(reader.bytes() <= LOG_CAP_BYTES + 4_096);
    }

    #[test]
    fn the_log_cache_is_bounded_and_reuses_the_open_handle() {
        let data = tempfile::tempdir().expect("data");
        let mut paths = Vec::new();
        for index in 0..3 {
            let id = JobId::mint();
            let mut log = JobLog::create(data.path(), &id).expect("log");
            log.append(Stream::Stdout, format!("line {index}\n").as_bytes())
                .expect("append");
            log.finish().expect("finish");
            paths.push(super::log_path(data.path(), &id));
        }
        let mut cache = LogCache::new(2);
        cache.tail_lines(&paths[0], 5).expect("tail");
        cache.tail_lines(&paths[1], 5).expect("tail");
        // Touch the first so the second is the least recently used, then add a third.
        cache.tail_lines(&paths[0], 5).expect("tail");
        cache.tail_lines(&paths[2], 5).expect("tail");
        assert_eq!(cache.len(), 2);
        // The first is still cached (its handle is reachable) and reading it is still correct.
        let tail = cache.tail_lines(&paths[0], 5).expect("tail");
        assert_eq!(tail.text, "[stdout] line 0");
        // Invalidation removes the handle; the next read reopens it.
        cache.invalidate(&paths[0]);
        assert!(cache.tail_lines(&paths[0], 5).is_ok());
    }

    /// A manual perf smoke (not a CI gate):
    /// `cargo test -p codedon-jobs perf_tail -- --ignored --nocapture`.
    #[test]
    #[ignore = "perf smoke; run manually with --ignored --nocapture"]
    fn perf_tail_cold_vs_warm() {
        let data = tempfile::tempdir().expect("data");
        let mut log = JobLog::create(data.path(), &JobId::mint()).expect("log");
        // Same shape as the B3 evidence row: a capped (~489 KB) log, read as a 1,000-line tail.
        for index in 0..200_000 {
            log.append(
                Stream::Stderr,
                format!("line {index} from the child process\n").as_bytes(),
            )
            .expect("append");
        }
        log.finish().expect("finish");
        let path = log.path().to_path_buf();
        let bytes = log.bytes();
        // The first read after the log was written is the cold one (a Defender scan of the file on
        // first open); a cache-miss read on a session that already opened it is only a fresh
        // `File::open`.
        let first = std::time::Instant::now();
        let mut cache = LogCache::with_default_capacity();
        let tail = cache.tail_lines(&path, 1_000).expect("tail");
        let first_ms = first.elapsed().as_secs_f64() * 1000.0;
        assert!(!tail.text.is_empty());
        let mut warm = Vec::new();
        for _ in 0..20 {
            let started = std::time::Instant::now();
            let tail = cache.tail_lines(&path, 1_000).expect("tail");
            warm.push(started.elapsed().as_secs_f64() * 1000.0);
            assert!(!tail.text.is_empty());
        }
        warm.sort_by(|a, b| a.partial_cmp(b).expect("finite"));
        let mut cold_open = Vec::new();
        for _ in 0..20 {
            let started = std::time::Instant::now();
            let mut fresh = LogCache::with_default_capacity();
            let tail = fresh.tail_lines(&path, 1_000).expect("tail");
            cold_open.push(started.elapsed().as_secs_f64() * 1000.0);
            assert!(!tail.text.is_empty());
        }
        cold_open.sort_by(|a, b| a.partial_cmp(b).expect("finite"));
        println!(
            "PERF log tail {bytes}B: first(cold)={first_ms:.2}ms \
             warm p50={:.2}ms p95={:.2}ms cold-open p50={:.2}ms p95={:.2}ms",
            warm[warm.len() / 2],
            warm[(warm.len() * 95 / 100).min(warm.len() - 1)],
            cold_open[cold_open.len() / 2],
            cold_open[(cold_open.len() * 95 / 100).min(cold_open.len() - 1)]
        );
    }
}
