//! Time helpers for the agent machine.
//!
//! The machine's pure parts take a [`Timestamp`] parameter (never read a clock); the IO half uses
//! [`now`]. This keeps the queue/state tests deterministic and the clock injectable.

pub use codedon_model::Timestamp;

/// The current UTC time, if the system clock is representable.
#[must_use]
pub fn now() -> Timestamp {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0);
    let millis = i64::try_from(millis).unwrap_or(0);
    Timestamp::from_unix_millis(millis).unwrap_or_else(|_| {
        Timestamp::parse("1970-01-01T00:00:00.000Z").expect("epoch timestamp is valid")
    })
}

/// A timestamp at `unix_seconds` (tests and the supervisor's injected clock).
#[must_use]
pub fn timestamp_at(unix_seconds: i64) -> Timestamp {
    Timestamp::from_unix_seconds(unix_seconds).unwrap_or_else(|_| now())
}

/// A fixed timestamp for tests and fixtures.
#[must_use]
pub fn timestamp() -> Timestamp {
    Timestamp::parse("2026-12-02T11:41:42.000Z").expect("fixture timestamp")
}
