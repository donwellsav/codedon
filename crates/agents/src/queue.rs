//! The prompt queue / outbox delivery machine (pure).
//!
//! ACP v1 has no inbox: one prompt per turn, and a second prompt while a turn runs is the agent's
//! choice. codedon therefore *is* the queue server. This module owns the delivery state machine;
//! the engine owns the SQLite table and mounts the routes.
//!
//! Adapted from `opencode-rune`'s `features/inbox/src/queue/*` (MIT, commit `301cf1b`): the
//! states/operations/timeouts are re-derived in our types, never path-dependend on (that crate is
//! welded to a Rune desktop). The upstream's **interaction** machine (edit/undo/reorder as a UI
//! projection) stays in the shell; this is the **delivery** machine.
//!
//! The numbered rules are the ones in `step-10-agent-stack.md` §5.2:
//!
//! 1. FIFO over `position`; `sent` rows are history, skipped, and never count against the cap.
//! 2. Cap 50 unsent (32 000 chars queued; 100 000 direct).
//! 3. `sending` is exactly one attempt; a refusal settles `failed` **and halts** the drain.
//! 4. Retry backoff 1, 2, 4 … 30 s, expressed as `next_attempt`, enforced by the retry call.
//! 5. Cancel stops the drain and never clears the queue.
//! 6. Edit rewrites a queued row in place; `sending`/`sent` cannot change; a failed row's edit
//!    clears the error and re-queues it, but the drain stays halted until a retry.
//! 7. Remove keeps the removed snapshot for undo/restore.
//! 8. Reorder must be exactly the queued set.
//! 9. `request_id` is the only idempotency that exists in v1: a repeat returns the existing row.
//! 10. The queue is per session; a turn end is the only drain point.

use codedon_model::{QueuePhase, QueueState};
use serde::{Deserialize, Serialize};

use crate::clock::Timestamp;

/// The unsent-item cap per session.
pub const MAX_UNSENT: usize = 50;
/// The queued-prompt character cap (a *direct* prompt keeps the 100 000 cap).
pub const MAX_QUEUED_CHARS: usize = 32_000;
/// The direct-prompt character cap.
pub const MAX_DIRECT_CHARS: usize = 100_000;
/// The backoff ceiling.
pub const MAX_BACKOFF_SECS: u64 = 30;
/// The error string cap in a queue view (`agent.queue_updated` never copies a huge error).
pub const MAX_ERROR_CHARS: usize = 300;
/// The text preview cap in an event payload.
pub const MAX_PREVIEW_CHARS: usize = 200;

/// One queue row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueItem {
    /// `qt-<ulid>`.
    pub id: String,
    /// The prompt text (queued only; a direct prompt is not stored).
    pub text: String,
    /// The idempotency key, when the caller supplied one.
    pub request_id: Option<String>,
    /// The delivery state.
    pub state: QueueState,
    /// Delivery attempts so far.
    pub attempts: u32,
    /// The backoff deadline (RFC3339); `None` when not waiting.
    pub next_attempt: Option<Timestamp>,
    /// The last failure sentence.
    pub error: Option<String>,
    /// The FIFO slot.
    pub position: u64,
    /// When it was enqueued.
    pub created_at: Timestamp,
    /// When it last changed.
    pub updated_at: Timestamp,
}

impl QueueItem {
    /// The text length in characters.
    #[must_use]
    pub fn chars(&self) -> usize {
        self.text.chars().count()
    }

    /// The read-side view with the bounded preview and retry wait.
    #[must_use]
    pub fn view(&self, now: Timestamp) -> QueueItemView {
        QueueItemView {
            id: self.id.clone(),
            text: clip(&self.text, MAX_PREVIEW_CHARS),
            chars: self.chars(),
            position: self.position,
            state: self.state,
            attempts: self.attempts,
            next_attempt: self.next_attempt.map(|at| at.format()),
            retry_after_ms: self.next_attempt.map_or(0, |at| {
                (at.as_unix_millis() - now.as_unix_millis()).max(0) as u64
            }),
            error: self
                .error
                .as_deref()
                .map(|error| clip(error, MAX_ERROR_CHARS)),
            created_at: self.created_at.format(),
            updated_at: self.updated_at.format(),
        }
    }
}

/// The read-side queue row (the wire shape).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueItemView {
    /// The id.
    pub id: String,
    /// A bounded text preview.
    pub text: String,
    /// The full text length.
    pub chars: usize,
    /// The FIFO slot.
    pub position: u64,
    /// The delivery state.
    pub state: QueueState,
    /// Attempts so far.
    pub attempts: u32,
    /// The next attempt time, when waiting.
    pub next_attempt: Option<String>,
    /// The remaining backoff in milliseconds.
    pub retry_after_ms: u64,
    /// The bounded failure sentence.
    pub error: Option<String>,
    /// Creation time.
    pub created_at: String,
    /// Last update time.
    pub updated_at: String,
}

/// The full queue view carried by `GET /queue`, the session view and the `agent.queue_updated`
/// event (the event clips the text preview; the route carries the same rows).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueView {
    /// The rows, FIFO order.
    pub items: Vec<QueueItemView>,
    /// Total rows including history.
    pub count: u64,
    /// `queued` rows.
    pub queued: u64,
    /// `failed` rows.
    pub failed: u64,
    /// `sent` history rows.
    pub sent: u64,
    /// The unsent cap.
    pub max: u64,
    /// The drain phase.
    pub phase: QueuePhase,
    /// Why the drain is halted.
    pub halted_reason: Option<String>,
}

/// Why a queue operation was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum QueueError {
    /// The unsent cap was reached.
    #[error("the prompt queue is full ({MAX_UNSENT} unsent)")]
    Full,
    /// The prompt is over the queued cap.
    #[error("the prompt is {chars} chars; the queued cap is {MAX_QUEUED_CHARS}")]
    TooLong {
        /// The actual length.
        chars: usize,
    },
    /// The prompt is empty.
    #[error("the prompt is empty")]
    Empty,
    /// The item does not exist.
    #[error("no queue item `{id}`")]
    NotFound {
        /// The requested id.
        id: String,
    },
    /// The item is being delivered.
    #[error("queue item `{id}` is being delivered")]
    InFlight {
        /// The item id.
        id: String,
    },
    /// The item was already delivered.
    #[error("queue item `{id}` was already delivered")]
    Sent {
        /// The item id.
        id: String,
    },
    /// The reorder ids are not exactly the queued set.
    #[error("the reorder ids are not exactly the queued set")]
    InvalidReorder,
    /// The retry backoff has not elapsed.
    #[error("the retry backoff has not elapsed ({retry_after_ms} ms remaining)")]
    Backoff {
        /// The remaining wait.
        retry_after_ms: u64,
    },
    /// The item cannot be retried in its current state.
    #[error("queue item `{id}` is not in a retryable state")]
    NotRetryable {
        /// The item id.
        id: String,
    },
}

/// The result of enqueueing: the row plus whether a `request_id` de-duplicated it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Enqueued {
    /// The row (existing when deduplicated).
    pub item: QueueItem,
    /// True when an existing `request_id` row was returned instead of inserting.
    pub deduplicated: bool,
    /// The unsent count after the operation.
    pub unsent: u64,
}

/// The removed-row snapshot the UI can undo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemovedItem {
    /// The removed row.
    pub item: QueueItem,
    /// The position it occupied.
    pub position: u64,
}

/// The queue machine for one session.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QueueMachine {
    items: Vec<QueueItem>,
    phase: QueuePhaseValue,
    halted_reason: Option<String>,
    next_position: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum QueuePhaseValue {
    #[default]
    Idle,
    Draining,
    Halted,
}

impl QueuePhaseValue {
    fn to_wire(self) -> QueuePhase {
        match self {
            Self::Idle => QueuePhase::Idle,
            Self::Draining => QueuePhase::Draining,
            Self::Halted => QueuePhase::Halted,
        }
    }
}

impl QueueMachine {
    /// A fresh, idle queue.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The drain phase.
    #[must_use]
    pub fn phase(&self) -> QueuePhase {
        self.phase.to_wire()
    }

    /// Why the drain is halted.
    #[must_use]
    pub fn halted_reason(&self) -> Option<&str> {
        self.halted_reason.as_deref()
    }

    /// Every row (history included), FIFO order.
    #[must_use]
    pub fn items(&self) -> &[QueueItem] {
        &self.items
    }

    /// The unsent (`queued` + `sending` + `failed`) count.
    #[must_use]
    pub fn unsent(&self) -> u64 {
        self.items
            .iter()
            .filter(|item| item.state != QueueState::Sent)
            .count() as u64
    }

    fn queued(&self) -> u64 {
        self.items
            .iter()
            .filter(|item| item.state == QueueState::Queued)
            .count() as u64
    }

    /// Prune delivered history so the cap counts pending work, not history (rule 2).
    fn prune_sent(&mut self) {
        self.items.retain(|item| item.state != QueueState::Sent);
    }

    /// Enqueue a prompt (deduplicating by `request_id`, rule 9).
    pub fn enqueue(
        &mut self,
        id: impl Into<String>,
        text: impl Into<String>,
        request_id: Option<String>,
        now: Timestamp,
    ) -> Result<Enqueued, QueueError> {
        let text = text.into();
        let chars = text.chars().count();
        if chars == 0 {
            return Err(QueueError::Empty);
        }
        if chars > MAX_QUEUED_CHARS {
            return Err(QueueError::TooLong { chars });
        }
        if let Some(request_id) = request_id.as_deref()
            && let Some(existing) = self
                .items
                .iter()
                .find(|item| item.request_id.as_deref() == Some(request_id))
        {
            return Ok(Enqueued {
                item: existing.clone(),
                deduplicated: true,
                unsent: self.unsent(),
            });
        }
        if self.unsent() as usize >= MAX_UNSENT {
            self.prune_sent();
            if self.unsent() as usize >= MAX_UNSENT {
                return Err(QueueError::Full);
            }
        }
        let position = self.next_position;
        self.next_position += 1;
        let item = QueueItem {
            id: id.into(),
            text,
            request_id,
            state: QueueState::Queued,
            attempts: 0,
            next_attempt: None,
            error: None,
            position,
            created_at: now,
            updated_at: now,
        };
        self.items.push(item.clone());
        Ok(Enqueued {
            item,
            deduplicated: false,
            unsent: self.unsent(),
        })
    }

    /// Mark the first `queued` row `sending` and return it. The phase becomes `draining`.
    pub fn begin_next(&mut self, now: Timestamp) -> Option<QueueItem> {
        if self.phase == QueuePhaseValue::Halted {
            return None;
        }
        if self
            .items
            .iter()
            .any(|item| item.state == QueueState::Sending)
        {
            return None;
        }
        let mut first: Option<usize> = None;
        for (index, item) in self.items.iter().enumerate() {
            if item.state == QueueState::Queued {
                first = Some(index);
                break;
            }
        }
        let index = first?;
        let item = &mut self.items[index];
        item.state = QueueState::Sending;
        item.attempts = item.attempts.saturating_add(1);
        item.updated_at = now;
        self.phase = QueuePhaseValue::Draining;
        self.halted_reason = None;
        Some(self.items[index].clone())
    }

    /// The adapter accepted the prompt: settle `sent` (rule 3).
    pub fn settle_sent(&mut self, id: &str, now: Timestamp) -> Result<QueueItem, QueueError> {
        let item = self
            .items
            .iter_mut()
            .find(|item| item.id == id)
            .ok_or_else(|| QueueError::NotFound { id: id.to_string() })?;
        item.state = QueueState::Sent;
        item.error = None;
        item.next_attempt = None;
        item.updated_at = now;
        self.phase = QueuePhaseValue::Idle;
        Ok(item.clone())
    }

    /// The adapter refused / the transport died: settle `failed` and halt (rule 3, rule 4).
    pub fn settle_failed(
        &mut self,
        id: &str,
        error: impl Into<String>,
        now: Timestamp,
    ) -> Result<QueueItem, QueueError> {
        let item = self
            .items
            .iter_mut()
            .find(|item| item.id == id)
            .ok_or_else(|| QueueError::NotFound { id: id.to_string() })?;
        item.state = QueueState::Failed;
        item.error = Some(clip(&error.into(), MAX_ERROR_CHARS));
        item.next_attempt = Some(retry_at(now, item.attempts));
        item.updated_at = now;
        self.phase = QueuePhaseValue::Halted;
        self.halted_reason = item.error.clone();
        Ok(item.clone())
    }

    /// Halt the drain without touching the rows (cancel, rule 5).
    pub fn halt(&mut self, reason: impl Into<String>) {
        if self.phase != QueuePhaseValue::Halted {
            self.phase = QueuePhaseValue::Halted;
        }
        self.halted_reason = Some(clip(&reason.into(), MAX_ERROR_CHARS));
    }

    /// Resume the drain (a retry, or a normal prompt after the user asked).
    pub fn resume(&mut self) {
        if self.phase == QueuePhaseValue::Halted {
            self.phase = QueuePhaseValue::Idle;
            self.halted_reason = None;
        }
    }

    /// Retry a failed row explicitly (rule 4). The first retry is immediate; later ones respect
    /// the backoff deadline.
    pub fn retry(&mut self, id: &str, now: Timestamp) -> Result<QueueItem, QueueError> {
        let item = self
            .items
            .iter_mut()
            .find(|item| item.id == id)
            .ok_or_else(|| QueueError::NotFound { id: id.to_string() })?;
        match item.state {
            QueueState::Failed => {}
            QueueState::Queued => {
                // A queued row (e.g. edited after a failure) has nothing to retry; a retry means
                // "resume the drain". The row is already in line, so the phase is the only state.
                self.phase = QueuePhaseValue::Idle;
                self.halted_reason = None;
                return Ok(item.clone());
            }
            _ => {
                return Err(QueueError::NotRetryable { id: id.to_string() });
            }
        }
        if let Some(next) = item.next_attempt {
            let wait = next.as_unix_millis() - now.as_unix_millis();
            if wait > 0 {
                return Err(QueueError::Backoff {
                    retry_after_ms: wait as u64,
                });
            }
        }
        item.state = QueueState::Queued;
        item.error = None;
        item.next_attempt = None;
        item.updated_at = now;
        let item = item.clone();
        self.phase = QueuePhaseValue::Idle;
        self.halted_reason = None;
        Ok(item)
    }

    /// Rewrite a queued prompt in place (rule 6). A failed row's edit re-queues it and clears the
    /// error, but the drain stays halted until a retry.
    pub fn edit(
        &mut self,
        id: &str,
        text: impl Into<String>,
        now: Timestamp,
    ) -> Result<QueueItem, QueueError> {
        let text = text.into();
        let chars = text.chars().count();
        if chars == 0 {
            return Err(QueueError::Empty);
        }
        if chars > MAX_QUEUED_CHARS {
            return Err(QueueError::TooLong { chars });
        }
        let item = self
            .items
            .iter_mut()
            .find(|item| item.id == id)
            .ok_or_else(|| QueueError::NotFound { id: id.to_string() })?;
        match item.state {
            QueueState::Sending => {
                return Err(QueueError::InFlight { id: id.to_string() });
            }
            QueueState::Sent => {
                return Err(QueueError::Sent { id: id.to_string() });
            }
            QueueState::Queued | QueueState::Failed => {}
        }
        item.text = text;
        item.error = None;
        item.next_attempt = None;
        if item.state == QueueState::Failed {
            item.state = QueueState::Queued;
        }
        item.updated_at = now;
        Ok(item.clone())
    }

    /// Remove a row (rule 7): the snapshot is returned so the shell can offer undo.
    pub fn remove(&mut self, id: &str) -> Result<RemovedItem, QueueError> {
        let index = self
            .items
            .iter()
            .position(|item| item.id == id)
            .ok_or_else(|| QueueError::NotFound { id: id.to_string() })?;
        if self.items[index].state == QueueState::Sending {
            return Err(QueueError::InFlight { id: id.to_string() });
        }
        let item = self.items.remove(index);
        Ok(RemovedItem {
            position: item.position,
            item,
        })
    }

    /// Restore a removed row at its old position (rule 7).
    pub fn restore(&mut self, removed: RemovedItem) -> Result<(), QueueError> {
        if self.unsent() as usize >= MAX_UNSENT {
            return Err(QueueError::Full);
        }
        if self.items.iter().any(|item| item.id == removed.item.id) {
            return Ok(());
        }
        let mut item = removed.item;
        item.state = QueueState::Queued;
        item.error = None;
        item.next_attempt = None;
        let insert_at = self
            .items
            .iter()
            .position(|existing| existing.position > item.position)
            .unwrap_or(self.items.len());
        self.items.insert(insert_at, item);
        Ok(())
    }

    /// Rewrite the queued order; `ids` must be exactly the queued set (rule 8).
    pub fn reorder(&mut self, ids: &[String], now: Timestamp) -> Result<(), QueueError> {
        let queued_ids: Vec<&str> = self
            .items
            .iter()
            .filter(|item| item.state == QueueState::Queued)
            .map(|item| item.id.as_str())
            .collect();
        if queued_ids.len() != ids.len() {
            return Err(QueueError::InvalidReorder);
        }
        for id in ids {
            if !queued_ids.contains(&id.as_str()) {
                return Err(QueueError::InvalidReorder);
            }
        }
        if ids.iter().collect::<std::collections::BTreeSet<_>>().len() != ids.len() {
            return Err(QueueError::InvalidReorder);
        }
        // Renumber only the queued rows, keeping the removed/failed/sent rows' slots untouched in
        // order: the reorder is a permutation of what the caller can see.
        let mut next = 0u64;
        for id in ids {
            if let Some(item) = self.items.iter_mut().find(|item| &item.id == id) {
                item.position = next;
                item.updated_at = now;
                next += 1;
            }
        }
        self.next_position = self.next_position.max(next);
        Ok(())
    }

    /// Clear every row that is not being delivered (rule 5's explicit clear).
    pub fn clear(&mut self) -> u64 {
        let before = self.items.len();
        self.items.retain(|item| item.state == QueueState::Sending);
        self.next_position = 0;
        if self.phase != QueuePhaseValue::Halted {
            self.phase = QueuePhaseValue::Idle;
            self.halted_reason = None;
        }
        (before - self.items.len()) as u64
    }

    /// A `sending` row whose session stopped settles `failed`: a restart never claims delivery
    /// (rule 9). Returns the settled id, if any.
    pub fn interrupt_in_flight(&mut self, now: Timestamp) -> Option<String> {
        let item = self
            .items
            .iter_mut()
            .find(|item| item.state == QueueState::Sending)?;
        item.state = QueueState::Failed;
        item.error =
            Some("the session stopped while this prompt was being delivered; retry it".to_string());
        item.next_attempt = Some(now);
        item.updated_at = now;
        let id = item.id.clone();
        self.phase = QueuePhaseValue::Halted;
        self.halted_reason = item.error.clone();
        Some(id)
    }

    /// The read-side view.
    #[must_use]
    pub fn view(&self, now: Timestamp) -> QueueView {
        let mut items: Vec<&QueueItem> = self.items.iter().collect();
        items.sort_by_key(|item| item.position);
        QueueView {
            items: items.iter().map(|item| item.view(now)).collect(),
            count: self.items.len() as u64,
            queued: self.queued(),
            failed: self
                .items
                .iter()
                .filter(|item| item.state == QueueState::Failed)
                .count() as u64,
            sent: self
                .items
                .iter()
                .filter(|item| item.state == QueueState::Sent)
                .count() as u64,
            max: MAX_UNSENT as u64,
            phase: self.phase.to_wire(),
            halted_reason: self.halted_reason.clone(),
        }
    }

    /// Validate a *direct* prompt (the 100 000-char cap).
    pub fn validate_direct(text: &str) -> Result<(), QueueError> {
        let chars = text.chars().count();
        if chars == 0 {
            return Err(QueueError::Empty);
        }
        if chars > MAX_DIRECT_CHARS {
            return Err(QueueError::TooLong { chars });
        }
        Ok(())
    }
}

/// Clip a string to `max` chars with an ellipsis.
#[must_use]
pub fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_string()
    } else {
        let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

/// The backoff deadline for the next retry of an item with `attempts` failed attempts:
/// the first retry is immediate, then 1, 2, 4 … up to 30 s.
#[must_use]
pub fn retry_at(now: Timestamp, attempts: u32) -> Timestamp {
    let seconds = backoff_secs(attempts);
    Timestamp::from_unix_millis(now.as_unix_millis() + (seconds as i64) * 1000).unwrap_or(now)
}

/// Backoff seconds for the next retry. `attempts` counts attempts already made: 1 → 0 s,
/// 2 → 1 s, 3 → 2 s, 4 → 4 s … capped at 30 s.
#[must_use]
pub fn backoff_secs(attempts: u32) -> u64 {
    if attempts <= 1 {
        return 0;
    }
    let exponent = attempts.saturating_sub(2).min(6);
    1u64.checked_shl(exponent)
        .unwrap_or(MAX_BACKOFF_SECS)
        .min(MAX_BACKOFF_SECS)
}

#[cfg(test)]
mod tests {
    use codedon_model::{QueuePhase, QueueState};

    use super::{MAX_UNSENT, QueueError, QueueMachine, backoff_secs, clip};

    fn at(seconds: i64) -> crate::clock::Timestamp {
        crate::clock::timestamp_at(1_800_000_000 + seconds)
    }

    #[test]
    fn fifo_order_and_sent_rows_are_skipped() {
        let mut queue = QueueMachine::new();
        for index in 0..3 {
            queue
                .enqueue(
                    format!("qt-{index}"),
                    format!("prompt {index}"),
                    None,
                    at(0),
                )
                .expect("enqueue");
        }
        let first = queue.begin_next(at(0)).expect("first");
        assert_eq!(first.id, "qt-0");
        assert_eq!(first.state, QueueState::Sending);
        assert_eq!(queue.begin_next(at(0)), None, "only one sending at a time");
        queue.settle_sent("qt-0", at(1)).expect("settle");
        let second = queue.begin_next(at(2)).expect("second");
        assert_eq!(second.id, "qt-1");
        let view = queue.view(at(2));
        assert_eq!(view.sent, 1);
        assert_eq!(view.phase, QueuePhase::Draining);
    }

    #[test]
    fn request_id_deduplicates() {
        let mut queue = QueueMachine::new();
        let first = queue
            .enqueue("qt-1", "hello", Some("req-1".into()), at(0))
            .expect("first");
        assert!(!first.deduplicated);
        let second = queue
            .enqueue("qt-2", "hello again", Some("req-1".into()), at(0))
            .expect("second");
        assert!(second.deduplicated);
        assert_eq!(second.item.id, "qt-1");
        assert_eq!(queue.items().len(), 1);
    }

    #[test]
    fn the_cap_is_fifty_unsent_and_sent_history_is_pruned() {
        let mut queue = QueueMachine::new();
        for index in 0..MAX_UNSENT {
            queue
                .enqueue(format!("qt-{index}"), "x", None, at(0))
                .expect("enqueue");
        }
        assert!(matches!(
            queue.enqueue("qt-over", "x", None, at(0)),
            Err(QueueError::Full)
        ));
        // One delivery succeeds; the row becomes history and no longer counts.
        let id = queue.begin_next(at(0)).expect("begin").id;
        queue.settle_sent(&id, at(1)).expect("settle");
        assert!(
            queue.enqueue("qt-retry", "x", None, at(2)).is_ok(),
            "settled rows must not count against the cap"
        );
    }

    #[test]
    fn a_refusal_halts_the_drain_and_a_retry_resumes_it() {
        let mut queue = QueueMachine::new();
        queue.enqueue("qt-1", "x", None, at(0)).expect("enqueue");
        let id = queue.begin_next(at(0)).expect("begin").id;
        queue
            .settle_failed(&id, "adapter refused", at(1))
            .expect("fail");
        assert_eq!(queue.phase(), QueuePhase::Halted);
        assert_eq!(
            queue.begin_next(at(1)),
            None,
            "a halted queue does not drain"
        );
        queue.retry(&id, at(1)).expect("first retry immediate");
        assert_eq!(queue.phase(), QueuePhase::Idle);
        let item = queue.begin_next(at(2)).expect("begin again");
        assert_eq!(item.attempts, 2);
        queue
            .settle_failed(&id, "again", at(3))
            .expect("fail again");
        let error = queue.retry(&id, at(3)).expect_err("backoff applies");
        assert!(matches!(error, QueueError::Backoff { retry_after_ms } if retry_after_ms > 0));
    }

    #[test]
    fn edit_refuses_in_flight_and_sent_rows() {
        let mut queue = QueueMachine::new();
        queue.enqueue("qt-1", "x", None, at(0)).expect("enqueue");
        queue.enqueue("qt-2", "y", None, at(0)).expect("enqueue");
        let sending = queue.begin_next(at(0)).expect("begin");
        assert!(matches!(
            queue.edit(&sending.id, "new", at(1)),
            Err(QueueError::InFlight { .. })
        ));
        queue.settle_sent(&sending.id, at(2)).expect("settle");
        assert!(matches!(
            queue.edit(&sending.id, "new", at(3)),
            Err(QueueError::Sent { .. })
        ));
        queue.edit("qt-2", "edited", at(4)).expect("queued edit");
    }

    #[test]
    fn a_failed_rows_edit_requeues_it_but_keeps_the_drain_halted() {
        let mut queue = QueueMachine::new();
        queue.enqueue("qt-1", "x", None, at(0)).expect("enqueue");
        let id = queue.begin_next(at(0)).expect("begin").id;
        queue.settle_failed(&id, "boom", at(1)).expect("fail");
        queue.edit(&id, "rewritten", at(2)).expect("edit");
        let item = queue
            .items()
            .iter()
            .find(|item| item.id == id)
            .expect("row");
        assert_eq!(item.state, QueueState::Queued);
        assert!(item.error.is_none());
        assert_eq!(queue.phase(), QueuePhase::Halted);
        assert!(queue.begin_next(at(3)).is_none());
        queue.retry(&id, at(3)).expect("retry");
        assert!(queue.begin_next(at(3)).is_some());
    }

    #[test]
    fn remove_and_restore_keep_the_position() {
        let mut queue = QueueMachine::new();
        queue.enqueue("qt-1", "a", None, at(0)).expect("enqueue");
        queue.enqueue("qt-2", "b", None, at(0)).expect("enqueue");
        let removed = queue.remove("qt-1").expect("remove");
        assert_eq!(removed.position, 0);
        assert_eq!(queue.items().len(), 1);
        queue.restore(removed).expect("restore");
        let positions: Vec<u64> = queue.items().iter().map(|item| item.position).collect();
        assert_eq!(positions, vec![0, 1]);
    }

    #[test]
    fn reorder_requires_exactly_the_queued_set() {
        let mut queue = QueueMachine::new();
        queue.enqueue("qt-1", "a", None, at(0)).expect("enqueue");
        queue.enqueue("qt-2", "b", None, at(0)).expect("enqueue");
        queue
            .reorder(&["qt-2".to_string(), "qt-1".to_string()], at(1))
            .expect("permutation");
        let order: Vec<&str> = {
            let mut items: Vec<_> = queue.items().iter().collect();
            items.sort_by_key(|item| item.position);
            items.iter().map(|item| item.id.as_str()).collect()
        };
        assert_eq!(order, vec!["qt-2", "qt-1"]);
        assert!(matches!(
            queue.reorder(&["qt-1".to_string()], at(2)),
            Err(QueueError::InvalidReorder)
        ));
        assert!(matches!(
            queue.reorder(&["qt-1".to_string(), "qt-1".to_string()], at(3)),
            Err(QueueError::InvalidReorder)
        ));
    }

    #[test]
    fn clear_keeps_the_in_flight_row() {
        let mut queue = QueueMachine::new();
        queue.enqueue("qt-1", "a", None, at(0)).expect("enqueue");
        queue.enqueue("qt-2", "b", None, at(0)).expect("enqueue");
        let sending = queue.begin_next(at(0)).expect("begin");
        assert_eq!(queue.clear(), 1);
        assert_eq!(queue.items().len(), 1);
        assert_eq!(queue.items()[0].id, sending.id);
    }

    #[test]
    fn an_interrupted_sending_row_settles_failed() {
        let mut queue = QueueMachine::new();
        queue.enqueue("qt-1", "a", None, at(0)).expect("enqueue");
        queue.begin_next(at(0)).expect("begin");
        let id = queue.interrupt_in_flight(at(5)).expect("interrupt");
        assert_eq!(id, "qt-1");
        let item = queue
            .items()
            .iter()
            .find(|item| item.id == "qt-1")
            .expect("row");
        assert_eq!(item.state, QueueState::Failed);
        assert!(item.error.as_deref().unwrap_or_default().contains("retry"));
        assert_eq!(queue.phase(), QueuePhase::Halted);
    }

    #[test]
    fn caps_and_backoff_are_the_documented_numbers() {
        assert_eq!(backoff_secs(1), 0);
        assert_eq!(backoff_secs(2), 1);
        assert_eq!(backoff_secs(3), 2);
        assert_eq!(backoff_secs(4), 4);
        assert_eq!(backoff_secs(8), 30);
        assert!(matches!(
            QueueMachine::validate_direct(&"x".repeat(super::MAX_DIRECT_CHARS + 1)),
            Err(QueueError::TooLong { .. })
        ));
        assert_eq!(clip("abcdef", 4), "abc…");
    }
}
