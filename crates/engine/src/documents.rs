//! The engine's bounded per-buffer document sessions (scaffold step 7).
//!
//! # Why this state exists in the engine
//!
//! The save/conflict protocol has three inputs: the request's base, what the engine last served,
//! and what is on disk. "The base the client used is stale" is a fact about the **engine's** state,
//! not about the disk, so it cannot be decided in `codedon-document` (a pure library) or in the UI.
//! This registry is that state, kept next to the routes that create it — exactly as the research
//! says (step-7 §3.4) — and it is deliberately bounded twice (entry count and total base-text
//! bytes), so opening many large documents cannot grow engine memory without limit.
//!
//! # What a session holds
//!
//! - the buffer identity (`document_id`), the workspace and the root-relative path;
//! - the **revision** the client's base came from (a save names it; a mismatch is `conflict_base`);
//! - the `FileStamp` (size, mtime, SHA-256) the engine served (a save whose `base_digest` differs
//!   from this is `conflict_base`, before the disk is consulted at all);
//! - the **decoded base text** and its EOL map: the three-way merge input for `theirs`-vs-`ours`
//!   (the base is not on disk once the user has edited, so the engine must remember it).
//!
//! The base text is the only large field, which is why the byte budget exists.

use std::collections::VecDeque;
use std::sync::Mutex;

use codedon_document::FileStamp;
use codedon_model::{BufferId, RootRelativePath, WorkspaceId};

/// The maximum number of open buffers the engine keeps session state for (LRU).
pub const MAX_SESSIONS: usize = 8;
/// The maximum total base-text bytes the registry retains (the merge inputs).
pub const MAX_BASE_TEXT_BYTES: usize = 32 * 1024 * 1024;

/// One open editor buffer's engine-side state.
#[derive(Debug, Clone)]
pub struct DocumentSession {
    /// The buffer id from `POST /v1/documents/open`.
    pub id: BufferId,
    /// The workspace the buffer belongs to.
    pub workspace: WorkspaceId,
    /// The file, relative to the root.
    pub path: RootRelativePath,
    /// The revision the client's base corresponds to; incremented on every accepted save.
    pub revision: u64,
    /// The stamp of the bytes the engine served for this revision.
    pub base: FileStamp,
    /// The decoded, normalized base text (the merge's `base` input).
    pub base_text: String,
    /// The base document's EOL run map.
    pub eol_map: String,
    /// The base document's encoding label.
    pub encoding: String,
    /// The base document's BOM label.
    pub bom: Option<String>,
    /// False when the buffer opened lossily: the engine refuses to write it (read-only rule).
    pub writable: bool,
}

impl DocumentSession {
    /// The text bytes this session charges to the registry budget.
    fn charge(&self) -> usize {
        self.base_text.len()
    }
}

#[derive(Debug, Default)]
struct Inner {
    /// Most-recently-used at the back; the front is evicted first.
    sessions: VecDeque<DocumentSession>,
    text_bytes: usize,
}

/// The bounded registry, shared by every document route of one engine run.
#[derive(Debug, Default)]
pub struct DocumentRegistry {
    inner: Mutex<Inner>,
}

impl DocumentRegistry {
    /// An empty registry.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Record (or replace) a session, evicting the least-recently-used buffers until the entry and
    /// byte budgets hold. A single buffer larger than the byte budget is still kept (an open
    /// document must work); it will be the first evicted when another opens.
    pub fn insert(&self, session: DocumentSession) {
        let Ok(mut inner) = self.inner.lock() else {
            return;
        };
        if let Some(index) = inner
            .sessions
            .iter()
            .position(|entry| entry.id == session.id)
        {
            let removed = inner.sessions.remove(index).expect("index from position");
            inner.text_bytes = inner.text_bytes.saturating_sub(removed.charge());
        }
        inner.text_bytes = inner.text_bytes.saturating_add(session.charge());
        inner.sessions.push_back(session);
        while inner.sessions.len() > MAX_SESSIONS {
            inner.evict_oldest();
        }
        while inner.text_bytes > MAX_BASE_TEXT_BYTES && inner.sessions.len() > 1 {
            inner.evict_oldest();
        }
    }

    /// Look up a session, marking it most-recently-used.
    #[must_use]
    pub fn get(&self, id: &BufferId) -> Option<DocumentSession> {
        let Ok(mut inner) = self.inner.lock() else {
            return None;
        };
        let index = inner.sessions.iter().position(|entry| &entry.id == id)?;
        let session = inner.sessions.remove(index)?;
        inner.sessions.push_back(session.clone());
        Some(session)
    }

    /// Replace a session's revision, base stamp and base text after an accepted save.
    ///
    /// Returns the new revision, or `None` when the buffer is not (or no longer) open.
    pub fn rebase(
        &self,
        id: &BufferId,
        base: FileStamp,
        base_text: String,
        eol_map: String,
    ) -> Option<u64> {
        let Ok(mut inner) = self.inner.lock() else {
            return None;
        };
        let index = inner.sessions.iter().position(|entry| &entry.id == id)?;
        let session = inner.sessions.remove(index)?;
        inner.text_bytes = inner.text_bytes.saturating_sub(session.charge());
        let revision = session.revision.saturating_add(1);
        let updated = DocumentSession {
            revision,
            base,
            base_text,
            eol_map,
            ..session
        };
        inner.text_bytes = inner.text_bytes.saturating_add(updated.charge());
        inner.sessions.push_back(updated);
        while inner.text_bytes > MAX_BASE_TEXT_BYTES && inner.sessions.len() > 1 {
            inner.evict_oldest();
        }
        Some(revision)
    }

    /// Release a buffer; `false` when it was already gone (a harmless re-close).
    pub fn remove(&self, id: &BufferId) -> bool {
        let Ok(mut inner) = self.inner.lock() else {
            return false;
        };
        let Some(index) = inner.sessions.iter().position(|entry| &entry.id == id) else {
            return false;
        };
        let Some(removed) = inner.sessions.remove(index) else {
            return false;
        };
        inner.text_bytes = inner.text_bytes.saturating_sub(removed.charge());
        true
    }

    /// The number of open sessions (reported by health in a later step / tests).
    #[must_use]
    pub fn len(&self) -> usize {
        self.inner
            .lock()
            .map(|inner| inner.sessions.len())
            .unwrap_or(0)
    }

    /// True when no session is open.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The retained base-text bytes (the registry's memory charge).
    #[must_use]
    pub fn text_bytes(&self) -> usize {
        self.inner.lock().map(|inner| inner.text_bytes).unwrap_or(0)
    }
}

impl Inner {
    fn evict_oldest(&mut self) {
        if let Some(removed) = self.sessions.pop_front() {
            self.text_bytes = self.text_bytes.saturating_sub(removed.charge());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{DocumentRegistry, DocumentSession, MAX_BASE_TEXT_BYTES, MAX_SESSIONS};
    use codedon_document::FileStamp;
    use codedon_model::{BufferId, FileDigest, RootRelativePath, WorkspaceId};
    use uuid::Uuid;

    fn session(index: u128, text_len: usize) -> DocumentSession {
        let uuid = Uuid::from_u128(index + 1);
        DocumentSession {
            id: BufferId::from_uuid(uuid),
            workspace: WorkspaceId::parse("ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6").expect("ws"),
            path: RootRelativePath::parse(&format!("src/file{index}.rs")).expect("path"),
            revision: 1,
            base: FileStamp {
                size: 2,
                modified_ms: Some(1_700_000_000_000),
                digest: FileDigest::parse(
                    "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
                )
                .expect("digest"),
            },
            base_text: "x".repeat(text_len),
            eol_map: "1:lf".to_string(),
            encoding: "utf-8".to_string(),
            bom: None,
            writable: true,
        }
    }

    #[test]
    fn sessions_are_bounded_by_count_and_evict_oldest() {
        let registry = DocumentRegistry::new();
        for index in 0..(MAX_SESSIONS as u128 + 3) {
            registry.insert(session(index, 4));
        }
        assert_eq!(registry.len(), MAX_SESSIONS);
        // The oldest ids are gone; the newest are present.
        assert!(
            registry
                .get(&BufferId::from_uuid(Uuid::from_u128(1)))
                .is_none()
        );
        assert!(
            registry
                .get(&BufferId::from_uuid(Uuid::from_u128(
                    MAX_SESSIONS as u128 + 3
                )))
                .is_some()
        );
    }

    #[test]
    fn the_base_text_budget_evicts_and_a_single_oversized_buffer_survives() {
        let registry = DocumentRegistry::new();
        registry.insert(session(1, 1024));
        registry.insert(session(2, MAX_BASE_TEXT_BYTES));
        // The oversized buffer is kept (one open document must work) but the small one was evicted.
        assert_eq!(registry.len(), 1);
        assert!(registry.text_bytes() <= MAX_BASE_TEXT_BYTES);
    }

    #[test]
    fn rebase_bumps_the_revision_and_replacing_a_session_does_not_double_charge() {
        let registry = DocumentRegistry::new();
        let first = session(1, 10);
        let id = first.id.clone();
        registry.insert(first);
        assert_eq!(registry.text_bytes(), 10);
        let revision = registry
            .rebase(
                &id,
                session(1, 3).base,
                "abc".to_string(),
                "1:lf".to_string(),
            )
            .expect("rebase");
        assert_eq!(revision, 2);
        assert_eq!(registry.text_bytes(), 3);
        assert_eq!(registry.get(&id).expect("session").revision, 2);
    }

    #[test]
    fn remove_reports_whether_the_session_existed() {
        let registry = DocumentRegistry::new();
        let entry = session(1, 1);
        let id = entry.id.clone();
        registry.insert(entry);
        assert!(registry.remove(&id));
        assert!(!registry.remove(&id));
        assert!(registry.is_empty());
    }

    #[test]
    fn get_marks_a_session_most_recently_used() {
        let registry = DocumentRegistry::new();
        let first = session(1, 4);
        let first_id = first.id.clone();
        registry.insert(first);
        for index in 2..(MAX_SESSIONS as u128 + 1) {
            registry.insert(session(index, 4));
        }
        // Touch the oldest, then add one more: the second-oldest is evicted, not the touched one.
        assert!(registry.get(&first_id).is_some());
        registry.insert(session(99, 4));
        assert!(registry.get(&first_id).is_some());
        assert!(
            registry
                .get(&BufferId::from_uuid(Uuid::from_u128(3)))
                .is_none()
        );
    }
}
