//! Logging: JSON lines to a bounded, rotated file, plus human logs on stderr.
//!
//! The engine always writes `<data-dir>/engine.log` (one JSON object per line, lossless for support
//! bundles) and writes human-readable logs to stderr when stderr is a terminal or `--verbose` was
//! passed. A daemon spawned by the Tauri shell has no console, so the file is the durable sink.
//!
//! Rotation is our own ~60-line size-capped writer (research §10.1): 16 MiB per file, 5 files
//! (`engine.log`, `engine.log.1` … `engine.log.4`), rotating inside `write()`. `tracing-appender`
//! is used only for its non-blocking channel and `WorkerGuard`; its own rolling is *time*-based and
//! unbounded, which is wrong for a months-long daemon.
//!
//! Privacy rules enforced here rather than by convention:
//!
//! - `TraceLayer` is built with `include_headers(false)` (its default), so the `Authorization` header
//!   can never reach a log line;
//! - nothing in this crate logs a token, a request body or a response body;
//! - the default filter is `info,codedond=debug`; `CODEDON_LOG` / `RUST_LOG` override it.

use std::fs::{File, OpenOptions};
use std::io::{self, IsTerminal, Write};
use std::path::PathBuf;

use codedon_model::AbsolutePath;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::Layer;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

use crate::config::{LOG_MAX_FILE_BYTES, LOG_MAX_FILES};

/// The log file name inside the data directory.
pub const LOG_FILE_NAME: &str = "engine.log";

/// The default filter when neither `CODEDON_LOG` nor `RUST_LOG` is set.
pub const DEFAULT_LOG_FILTER: &str = "info,codedond=debug";

/// Why logging could not be initialised.
#[derive(Debug, thiserror::Error)]
pub enum LogError {
    /// The log file or directory could not be opened.
    #[error("cannot open the engine log {path}: {source}")]
    Open {
        /// The log file path.
        path: String,
        /// The OS error.
        source: io::Error,
    },
    /// Another subscriber is already installed in this process (a programming error).
    #[error("logging is already initialised in this process")]
    AlreadyInitialised,
    /// The log filter string is invalid.
    #[error("invalid log filter {filter:?}: {message}")]
    Filter {
        /// The filter string.
        filter: String,
        /// The parse error.
        message: String,
    },
}

/// Keeps the non-blocking writer alive; dropping it flushes the log and stops the writer thread.
#[derive(Debug)]
pub struct LogGuard {
    _worker: tracing_appender::non_blocking::WorkerGuard,
    log_path: AbsolutePath,
}

impl LogGuard {
    /// The log file path (`doctor` prints it).
    #[must_use]
    pub fn log_path(&self) -> &AbsolutePath {
        &self.log_path
    }
}

/// Initialise the global subscriber.
///
/// Must be called at most once per process, after the data directory exists and the single-instance
/// lock is ours (so two engines never write the same log file).
pub fn init(data_dir: &AbsolutePath, verbose: bool) -> Result<LogGuard, LogError> {
    let log_path = data_dir
        .join_component(LOG_FILE_NAME)
        .map_err(|error| LogError::Open {
            path: data_dir.as_str().to_string(),
            source: io::Error::other(error.to_string()),
        })?;
    let display = log_path.to_string();

    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&display)
        .map_err(|source| LogError::Open {
            path: display.clone(),
            source,
        })?;
    let rotating = SizeRotatingWriter::new(
        file,
        PathBuf::from(display.clone()),
        LOG_MAX_FILE_BYTES,
        LOG_MAX_FILES,
    );
    let (non_blocking, worker) = tracing_appender::non_blocking(rotating);

    let filter_text = std::env::var("CODEDON_LOG")
        .or_else(|_| std::env::var("RUST_LOG"))
        .unwrap_or_else(|_| DEFAULT_LOG_FILTER.to_string());
    let filter = EnvFilter::try_new(&filter_text).map_err(|error| LogError::Filter {
        filter: filter_text.clone(),
        message: error.to_string(),
    })?;

    let file_layer = tracing_subscriber::fmt::layer()
        .json()
        .with_writer(non_blocking)
        .with_filter(filter.clone());

    let human = verbose || io::stderr().is_terminal();
    let subscriber = tracing_subscriber::registry().with(file_layer);
    if human {
        let stderr_layer = tracing_subscriber::fmt::layer()
            .with_writer(io::stderr)
            .with_filter(filter);
        subscriber
            .with(stderr_layer)
            .try_init()
            .map_err(|_| LogError::AlreadyInitialised)?;
    } else {
        subscriber
            .try_init()
            .map_err(|_| LogError::AlreadyInitialised)?;
    }

    Ok(LogGuard {
        _worker: worker,
        log_path,
    })
}

/// A `Write` sink that rotates the log by size and never grows past `max_bytes * max_files`.
///
/// Rotation happens inside `write()`: if the next write would exceed `max_bytes`, the existing files
/// are shifted (`engine.log` → `engine.log.1`, `.1` → `.2`, …), the oldest is discarded, and a fresh
/// `engine.log` is opened. A single write larger than `max_bytes` rotates first and is then written
/// whole — a log line is never truncated.
#[derive(Debug)]
pub struct SizeRotatingWriter {
    file: File,
    path: PathBuf,
    written: u64,
    max_bytes: u64,
    max_files: usize,
}

impl SizeRotatingWriter {
    /// Build a writer over an already-open log file.
    #[must_use]
    pub fn new(file: File, path: PathBuf, max_bytes: u64, max_files: usize) -> Self {
        let written = file.metadata().map(|meta| meta.len()).unwrap_or(0);
        Self {
            file,
            path,
            written,
            max_bytes,
            max_files: max_files.max(1),
        }
    }

    /// The number of bytes written to the current file.
    #[must_use]
    pub const fn written(&self) -> u64 {
        self.written
    }

    fn rotate(&mut self) -> io::Result<()> {
        self.file.flush()?;
        self.file.sync_all()?;
        let base = self.path.clone();
        if self.max_files <= 1 {
            // A single-file log: truncate in place.
            self.file = OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&base)?;
            self.written = 0;
            return Ok(());
        }
        // The oldest file (`engine.log.<max_files-1>`) is discarded, the rest shift up by one.
        let oldest = numbered_path(&base, self.max_files - 1);
        if oldest.exists() {
            std::fs::remove_file(&oldest)?;
        }
        for index in (1..=self.max_files - 2).rev() {
            let from = numbered_path(&base, index);
            let to = numbered_path(&base, index + 1);
            if from.exists() {
                std::fs::rename(&from, &to)?;
            }
        }
        let first = numbered_path(&base, 1);
        if first.exists() {
            std::fs::remove_file(&first)?;
        }
        std::fs::rename(&base, &first)?;
        let file = OpenOptions::new().create(true).append(true).open(&base)?;
        self.file = file;
        self.written = 0;
        Ok(())
    }
}

fn numbered_path(base: &std::path::Path, index: usize) -> PathBuf {
    let mut name = base.as_os_str().to_os_string();
    name.push(format!(".{index}"));
    PathBuf::from(name)
}

impl Write for SizeRotatingWriter {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        if self.written > 0
            && self
                .written
                .saturating_add(u64::try_from(buffer.len()).unwrap_or(u64::MAX))
                > self.max_bytes
        {
            self.rotate()?;
        }
        let written = self.file.write(buffer)?;
        self.written = self.written.saturating_add(written as u64);
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::SizeRotatingWriter;

    fn writer(directory: &std::path::Path, max_bytes: u64, max_files: usize) -> SizeRotatingWriter {
        let path = directory.join("engine.log");
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .expect("open log");
        SizeRotatingWriter::new(file, path, max_bytes, max_files)
    }

    #[test]
    fn rotation_bounds_the_log_and_keeps_the_newest_entries() {
        let temp = tempfile::TempDir::new().expect("temp dir");
        // 48 bytes = three 16-byte lines per file, 3 files kept.
        let mut writer = writer(temp.path(), 48, 3);
        // 10 writes of 16 bytes: the oldest file is discarded twice.
        for index in 0..10 {
            let line = format!("line-{index:02}-padding\n");
            writer.write_all(line.as_bytes()).expect("write");
        }
        writer.flush().expect("flush");

        let base = temp.path().join("engine.log");
        assert!(base.exists());
        let entries: Vec<(String, u64)> = std::fs::read_dir(temp.path())
            .expect("read dir")
            .map(|entry| {
                let entry = entry.expect("entry");
                let size = entry.metadata().expect("metadata").len();
                (entry.file_name().to_string_lossy().to_string(), size)
            })
            .collect();
        assert!(
            entries.len() <= 3,
            "at most 3 files are kept, found {entries:?}"
        );
        for (name, size) in &entries {
            assert!(*size <= 48, "{name} is {size} bytes, above the 48-byte cap");
        }
        // The newest line is in the current file and the oldest was discarded.
        let current = std::fs::read_to_string(&base).expect("read current");
        assert!(current.contains("line-09"), "{current:?}");
        let all: String = std::fs::read_dir(temp.path())
            .expect("read dir")
            .map(|entry| std::fs::read_to_string(entry.expect("entry").path()).unwrap_or_default())
            .collect();
        assert!(all.contains("line-06"), "{all:?}");
        assert!(!all.contains("line-00"), "the oldest line is discarded");
    }

    #[test]
    fn a_single_large_write_is_not_truncated() {
        let temp = tempfile::TempDir::new().expect("temp dir");
        let mut writer = writer(temp.path(), 16, 3);
        writer.write_all(b"0123456789abcdef").expect("first");
        // Larger than the cap: rotates first, then writes whole.
        writer.write_all(b"0123456789abcdef0123").expect("second");
        writer.flush().expect("flush");
        let current = std::fs::read_to_string(temp.path().join("engine.log")).expect("read");
        assert_eq!(current, "0123456789abcdef0123");
    }
}
