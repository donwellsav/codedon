//! The shell-side output coalescer: how terminal bytes cross the Tauri IPC boundary.
//!
//! Tauri 2.13's raw Channel path costs **one `invoke()` round trip per message** for payloads above
//! 1 KiB, so sending one message per daemon frame (a cursor blink can be ~40 bytes) would spend
//! most of the throughput budget on IPC plumbing. The shell accumulates output per session and
//! flushes a contiguous byte prefix when:
//!
//! 1. the pending buffer reaches the target chunk (16–64 KiB),
//! 2. the stream has been quiet for roughly one frame (~4 ms), or
//! 3. the caller drains an already-queued batch at an explicit boundary.
//!
//! Forwarding a contiguous prefix is what keeps DEC mode 2026 synchronized-output brackets intact:
//! the coalescer never reorders or splits a bracket, it only delays the bytes.
//!
//! Backpressure is bounded and honest: at [`CoalesceConfig::max_pending`] the **oldest** pending
//! bytes are dropped and a [`GapNotice`] reports the exact count, so a stuck webview shows "output
//! dropped" instead of silently losing data. That mirrors the daemon's own `overflowed` honesty.

use std::time::{Duration, Instant};

/// Default minimum flush chunk (16 KiB): below this a Channel message is dominated by IPC overhead.
pub const MIN_CHUNK_BYTES: usize = 16 * 1024;
/// Default target flush chunk (64 KiB): large enough to amortise the fetch path, small enough that a
/// frame is delivered promptly (a 200×60 screen is ~12 KiB of bytes; 64 KiB is a few screens).
pub const TARGET_CHUNK_BYTES: usize = 64 * 1024;
/// The per-session pending bound before drop-with-gap starts (4 MiB).
pub const MAX_PENDING_BYTES: usize = 4 * 1024 * 1024;

/// Why a buffer was flushed. Recorded in the throughput harness so the chunk-size curve is
/// explainable rather than a single number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlushReason {
    /// The target chunk size was reached while pushing.
    TargetReached,
    /// The stream went quiet for the configured interval.
    Quiet,
    /// The caller asked to flush what is pending (pane unmount, detach, test boundary).
    Drained,
}

/// The coalescer configuration. Defaults are the 16–64 KiB / 4 ms design; the harness varies them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoalesceConfig {
    /// Minimum chunk the coalescer tries to reach before flushing on size.
    pub min_chunk_bytes: usize,
    /// Chunk size that forces a flush.
    pub target_chunk_bytes: usize,
    /// Quiet period after which pending bytes are flushed even below `min_chunk_bytes`.
    pub quiet_flush: Duration,
    /// Per-session pending ceiling; beyond this the oldest bytes are dropped with a gap notice.
    pub max_pending_bytes: usize,
}

impl Default for CoalesceConfig {
    fn default() -> Self {
        Self {
            min_chunk_bytes: MIN_CHUNK_BYTES,
            target_chunk_bytes: TARGET_CHUNK_BYTES,
            quiet_flush: Duration::from_millis(4),
            max_pending_bytes: MAX_PENDING_BYTES,
        }
    }
}

impl CoalesceConfig {
    /// Validate a config: the target must be at least the minimum, the minimum non-zero, and the
    /// bound at least the minimum (a memory-constrained profile may cap the outstanding budget
    /// below one target chunk and accept the resulting gap notice).
    pub fn validate(&self) -> Result<(), String> {
        if self.min_chunk_bytes == 0 {
            return Err("min_chunk_bytes must be greater than zero".into());
        }
        if self.target_chunk_bytes < self.min_chunk_bytes {
            return Err("target_chunk_bytes must be at least min_chunk_bytes".into());
        }
        if self.max_pending_bytes < self.min_chunk_bytes {
            return Err("max_pending_bytes must be at least min_chunk_bytes".into());
        }
        Ok(())
    }
}

/// A contiguous batch of terminal bytes ready for one Channel message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoalescedChunk {
    /// The contiguous bytes, in daemon order.
    pub bytes: Vec<u8>,
    /// Why it was flushed.
    pub reason: FlushReason,
}

/// One honest "bytes were dropped" event. The UI paints "output dropped" from this; it is never
/// emitted for an ordinary flush.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GapNotice {
    /// How many bytes were dropped (oldest first).
    pub dropped_bytes: u64,
    /// How many bytes had been accepted in total when the drop happened.
    pub accepted_bytes: u64,
}

/// A per-session coalescer. Not `Sync`: each attached session owns one and the shell's reader
/// thread is its only writer.
#[derive(Debug)]
pub struct Coalescer {
    config: CoalesceConfig,
    pending: Vec<u8>,
    last_push_at: Option<Instant>,
    accepted_bytes: u64,
    dropped_bytes: u64,
    gap_events: u64,
}

impl Coalescer {
    /// Create a coalescer with the default 16–64 KiB / 4 ms configuration.
    #[must_use]
    pub fn new() -> Self {
        Self::with_config(CoalesceConfig::default()).expect("the default config is valid")
    }

    /// Create a coalescer with an explicit configuration (the throughput harness varies it).
    pub fn with_config(config: CoalesceConfig) -> Result<Self, String> {
        config.validate()?;
        let capacity = config.target_chunk_bytes;
        Ok(Self {
            config,
            pending: Vec::with_capacity(capacity),
            last_push_at: None,
            accepted_bytes: 0,
            dropped_bytes: 0,
            gap_events: 0,
        })
    }

    /// The active configuration.
    #[must_use]
    pub fn config(&self) -> &CoalesceConfig {
        &self.config
    }

    /// Bytes waiting for the next flush.
    #[must_use]
    pub fn pending_len(&self) -> usize {
        self.pending.len()
    }

    /// Total bytes accepted (including any later dropped).
    #[must_use]
    pub fn accepted_bytes(&self) -> u64 {
        self.accepted_bytes
    }

    /// Total bytes dropped by the overflow rule.
    #[must_use]
    pub fn dropped_bytes(&self) -> u64 {
        self.dropped_bytes
    }

    /// Number of gap notices emitted.
    #[must_use]
    pub fn gap_events(&self) -> u64 {
        self.gap_events
    }

    /// Append output. Returns a chunk when the target size is reached.
    ///
    /// Ordering: `bytes` are appended after anything already pending, so the returned prefix is
    /// always a contiguous prefix of the session's output stream.
    pub fn push(&mut self, bytes: &[u8], now: Instant) -> Option<CoalescedChunk> {
        if bytes.is_empty() {
            return None;
        }
        self.accepted_bytes = self.accepted_bytes.saturating_add(bytes.len() as u64);
        self.last_push_at = Some(now);
        self.pending.extend_from_slice(bytes);
        if self.pending.len() >= self.config.target_chunk_bytes {
            return self.flush(FlushReason::TargetReached);
        }
        None
    }

    /// Flush pending bytes if the stream has been quiet for the configured interval. Called from the
    /// shell's pump loop on a short tick so a prompt (which is a few dozen bytes) is painted without
    /// waiting for a screen's worth of output.
    pub fn poll_quiet(&mut self, now: Instant) -> Option<CoalescedChunk> {
        if self.pending.is_empty() {
            return None;
        }
        let last = self.last_push_at?;
        if now.saturating_duration_since(last) >= self.config.quiet_flush {
            return self.flush(FlushReason::Quiet);
        }
        None
    }

    /// Drain whatever is pending, regardless of size (pane unmount / detach / test boundary).
    pub fn drain(&mut self) -> Option<CoalescedChunk> {
        if self.pending.is_empty() {
            return None;
        }
        self.flush(FlushReason::Drained)
    }

    /// Overflow accounting: `queued_bytes` is what the shell has already handed to the Channel but
    /// the webview has not drained yet. The bound covers **pending + queued**, so a stuck main thread
    /// eventually trips it. Drops the oldest pending bytes first and reports the exact count; the
    /// webview is told "output dropped" rather than silently losing a prefix of the stream.
    pub fn enforce_bound(&mut self, queued_bytes: usize) -> Option<GapNotice> {
        let total = self.pending.len().saturating_add(queued_bytes);
        if total <= self.config.max_pending_bytes {
            return None;
        }
        let mut excess = total - self.config.max_pending_bytes;
        // Prefer dropping the oldest pending bytes; queued bytes are already in flight and cannot be
        // recalled here, so a pathological case may still report a gap with pending exhausted.
        if self.pending.is_empty() {
            self.dropped_bytes = self.dropped_bytes.saturating_add(excess as u64);
            self.gap_events = self.gap_events.saturating_add(1);
            return Some(GapNotice {
                dropped_bytes: excess as u64,
                accepted_bytes: self.accepted_bytes,
            });
        }
        let drop_now = excess.min(self.pending.len());
        self.pending.drain(..drop_now);
        excess -= drop_now;
        self.dropped_bytes = self
            .dropped_bytes
            .saturating_add((drop_now + excess) as u64);
        self.gap_events = self.gap_events.saturating_add(1);
        Some(GapNotice {
            dropped_bytes: (drop_now + excess) as u64,
            accepted_bytes: self.accepted_bytes,
        })
    }

    /// Flush and enforce the pending bound in one step, the shape the shell's pump uses.
    pub fn pump(
        &mut self,
        incoming: &[u8],
        now: Instant,
        queued_bytes: usize,
    ) -> (Option<CoalescedChunk>, Option<GapNotice>) {
        let chunk = self.push(incoming, now);
        let gap = self.enforce_bound(queued_bytes);
        (chunk, gap)
    }
    fn flush(&mut self, reason: FlushReason) -> Option<CoalescedChunk> {
        if self.pending.is_empty() {
            return None;
        }
        let bytes = std::mem::replace(
            &mut self.pending,
            Vec::with_capacity(self.config.target_chunk_bytes),
        );
        Some(CoalescedChunk { bytes, reason })
    }
}

impl Default for Coalescer {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(millis: u64) -> Instant {
        // A monotonic base; only differences matter.
        Instant::now() + Duration::from_millis(millis)
    }

    #[test]
    fn default_config_is_the_16_to_64_kib_design() {
        let config = CoalesceConfig::default();
        assert!(config.validate().is_ok());
        assert_eq!(config.min_chunk_bytes, 16 * 1024);
        assert_eq!(config.target_chunk_bytes, 64 * 1024);
        assert_eq!(config.quiet_flush, Duration::from_millis(4));
        assert_eq!(config.max_pending_bytes, 4 * 1024 * 1024);
    }

    #[test]
    fn invalid_configs_are_refused() {
        let zero_minimum = CoalesceConfig {
            min_chunk_bytes: 0,
            ..CoalesceConfig::default()
        };
        assert!(zero_minimum.validate().is_err());
        let small_target = CoalesceConfig {
            target_chunk_bytes: 1024,
            ..CoalesceConfig::default()
        };
        assert!(small_target.validate().is_err());
        let small_bound = CoalesceConfig {
            max_pending_bytes: 1024,
            ..CoalesceConfig::default()
        };
        assert!(small_bound.validate().is_err());
        assert!(Coalescer::with_config(small_bound).is_err());
    }

    #[test]
    fn pushes_below_the_target_stay_pending_and_keep_order() {
        let mut coalescer = Coalescer::new();
        let base = at(0);
        assert!(coalescer.push(b"hello ", base).is_none());
        assert!(coalescer.push(b"world", base).is_none());
        assert_eq!(coalescer.pending_len(), 11);
        let chunk = coalescer.drain().expect("pending");
        assert_eq!(chunk.bytes, b"hello world");
        assert_eq!(chunk.reason, FlushReason::Drained);
        assert!(coalescer.drain().is_none());
    }

    #[test]
    fn a_full_target_flushes_immediately_and_preserves_the_contiguous_prefix() {
        let mut coalescer = Coalescer::new();
        let first = vec![b'a'; 40 * 1024];
        let second = vec![b'b'; 40 * 1024];
        let base = at(0);
        assert!(coalescer.push(&first, base).is_none());
        let chunk = coalescer.push(&second, base).expect("target reached");
        assert_eq!(chunk.reason, FlushReason::TargetReached);
        // The daemon order is first-then-second, and the flush is a prefix of it.
        assert_eq!(chunk.bytes.len(), 80 * 1024);
        assert!(chunk.bytes[..40 * 1024].iter().all(|b| *b == b'a'));
        assert!(chunk.bytes[40 * 1024..].iter().all(|b| *b == b'b'));
    }

    #[test]
    fn the_quiet_rule_flushes_a_small_prompt_after_one_frame() {
        let mut coalescer = Coalescer::new();
        let start = at(0);
        assert!(coalescer.push(b"$ ", start).is_none());
        assert!(
            coalescer
                .poll_quiet(start + Duration::from_millis(3))
                .is_none()
        );
        let chunk = coalescer
            .poll_quiet(start + Duration::from_millis(4))
            .expect("quiet flush");
        assert_eq!(chunk.bytes, b"$ ");
        assert_eq!(chunk.reason, FlushReason::Quiet);
        assert!(
            coalescer
                .poll_quiet(start + Duration::from_secs(10))
                .is_none()
        );
    }

    #[test]
    fn overflow_counts_pending_plus_in_flight_and_drops_the_oldest() {
        let mut coalescer = Coalescer::with_config(CoalesceConfig {
            min_chunk_bytes: 1024,
            target_chunk_bytes: 1024 * 1024,
            quiet_flush: Duration::from_millis(4),
            max_pending_bytes: 8192,
        })
        .expect("config");
        let base = at(0);
        // 6 KiB pending (below the 1 MiB target), 4 KiB already handed to the webview.
        assert!(coalescer.push(&vec![b'x'; 6144], base).is_none());
        let gap = coalescer.enforce_bound(4096).expect("gap");
        assert_eq!(
            gap.dropped_bytes, 2048,
            "6 KiB pending + 4 KiB in flight is 2 KiB over the 8 KiB bound"
        );
        assert_eq!(coalescer.pending_len(), 4096);
        assert_eq!(coalescer.dropped_bytes(), 2048);
        assert_eq!(coalescer.gap_events(), 1);
        // No further gap while under the bound.
        assert!(coalescer.enforce_bound(4096).is_none());
        // The gap is honest about what was accepted.
        assert_eq!(gap.accepted_bytes, 6144);
    }

    #[test]
    fn the_pump_reports_a_chunk_or_a_gap_but_never_both_silently() {
        let mut coalescer = Coalescer::with_config(CoalesceConfig {
            min_chunk_bytes: 1024,
            target_chunk_bytes: 4096,
            quiet_flush: Duration::from_millis(4),
            max_pending_bytes: 4096,
        })
        .expect("config");
        let base = at(0);
        // A single push at the target flushes immediately, so nothing is pending to drop.
        let (chunk, gap) = coalescer.pump(&vec![b'z'; 4096], base, 0);
        assert!(chunk.is_some(), "reaching the target flushes");
        assert!(gap.is_none(), "a flushed buffer cannot gap");
        // A push below target with in-flight bytes over the bound reports the gap.
        let (chunk, gap) = coalescer.pump(&vec![b'w'; 1024], base, 4096);
        assert!(chunk.is_none(), "below target stays pending");
        assert!(
            gap.is_some(),
            "1 KiB pending + 4 KiB in flight over a 4 KiB bound"
        );
    }

    #[test]
    fn a_four_mebibyte_push_flushes_and_drops_nothing() {
        let mut coalescer = Coalescer::new();
        let base = at(0);
        let chunk = coalescer
            .push(&vec![b'q'; 4 * 1024 * 1024], base)
            .expect("flush");
        assert_eq!(chunk.bytes.len(), 4 * 1024 * 1024);
        assert!(coalescer.drain().is_none());
        assert_eq!(coalescer.dropped_bytes(), 0);
    }

    /// A measured number for the step-9 evidence: the coalescer itself must be far above the
    /// 10 MB/s gate so the gate attributes any shortfall to the IPC hop, not our byte handling.
    #[test]
    fn coalescing_throughput_is_far_above_the_ipc_gate() {
        let mut coalescer = Coalescer::new();
        let chunk = vec![b'x'; 4096];
        let started = Instant::now();
        let mut total = 0usize;
        let mut guard = 0u64;
        while started.elapsed() < Duration::from_millis(200) {
            let now = Instant::now();
            if let Some(flushed) = coalescer.push(&chunk, now) {
                total += flushed.bytes.len();
            }
            guard += 1;
            if guard > 2_000_000 {
                break;
            }
        }
        if let Some(flushed) = coalescer.drain() {
            total += flushed.bytes.len();
        }
        let elapsed = started.elapsed().as_secs_f64();
        let mb_per_second = (total as f64 / (1024.0 * 1024.0)) / elapsed;
        eprintln!(
            "coalescer throughput: {mb_per_second:.1} MiB/s over {elapsed:.3}s ({total} bytes)"
        );
        assert!(
            mb_per_second > 100.0,
            "coalescing must be far above the 10 MB/s gate, measured {mb_per_second:.1} MiB/s"
        );
    }
}
