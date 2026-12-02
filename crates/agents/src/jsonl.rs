//! The per-session append-only transcript file (`events.jsonl`).
//!
//! The transcript is a **file**, not a database table: one JSON object per line, flushed on every
//! append, never trimmed. A write failure is recorded on the ring's `persist_error` and never fails
//! the session — the ring keeps serving live subscribers while the view honestly says the
//! transcript is not durable (`step-10 §4.3/§4.5`).

use std::fs::OpenOptions;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use crate::ring::AgentEvent;

/// The transcript file for a session: `<workspace>/agent-sessions/<sess-id>/events.jsonl`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscriptFile {
    path: PathBuf,
}

impl TranscriptFile {
    /// The transcript at `<workspace>/agent-sessions/<session>/events.jsonl`.
    #[must_use]
    pub fn for_session(workspace_root: &Path, session_id: &str) -> Self {
        Self {
            path: workspace_root
                .join("agent-sessions")
                .join(session_id)
                .join("events.jsonl"),
        }
    }

    /// An explicit path (tests and the engine's data directory).
    #[must_use]
    pub fn at(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// The file path.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Append one event as a JSON line and flush it. Idempotent directories; callers treat an error
    /// as `persist_error`, never as a session failure.
    pub fn append(&self, event: &AgentEvent) -> std::io::Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut line = serde_json::to_vec(event).map_err(std::io::Error::other)?;
        line.push(b'\n');
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)?;
        file.write_all(&line)?;
        file.flush()?;
        Ok(())
    }

    /// Read every line as a JSON value (the durability test's inspector).
    pub fn read_lines(&self) -> std::io::Result<Vec<serde_json::Value>> {
        let text = std::fs::read_to_string(&self.path)?;
        let mut lines = Vec::new();
        for line in text.lines() {
            if line.trim().is_empty() {
                continue;
            }
            let value = serde_json::from_str(line).map_err(std::io::Error::other)?;
            lines.push(value);
        }
        Ok(lines)
    }

    /// The file's byte length, when it exists.
    #[must_use]
    pub fn len(&self) -> u64 {
        std::fs::metadata(&self.path).map_or(0, |metadata| metadata.len())
    }

    /// True when the file has no bytes.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::TranscriptFile;
    use crate::ring::{AgentEvent, AgentEventKind};

    #[test]
    fn appends_one_json_object_per_line_and_survives_reopen() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = TranscriptFile::at(dir.path().join("agent-sessions/sess-1/events.jsonl"));
        let event = AgentEvent {
            seq: 1,
            ts: crate::clock::timestamp(),
            kind: AgentEventKind::Update,
            payload: json!({"update": {"sessionUpdate": "agent_message_chunk"}}),
        };
        file.append(&event).expect("append");
        file.append(&event).expect("append");
        let lines = file.read_lines().expect("read");
        assert_eq!(lines.len(), 2);
        assert!(!file.is_empty());
        // A second handle sees the same file (durability across engine restarts).
        let reopened = TranscriptFile::at(file.path());
        assert_eq!(reopened.read_lines().expect("reopen").len(), 2);
    }
}
