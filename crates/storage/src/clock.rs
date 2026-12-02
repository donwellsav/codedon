//! The clock, in one place.
//!
//! Storage is the IO layer, so reading the system clock here is allowed (the model crate is the
//! pure crate; `codedon-storage` is not). Every timestamp written to SQLite or into a file header
//! is Unix milliseconds, converted to the model's validated [`codedon_model::Timestamp`] at the
//! boundary.

use std::time::{SystemTime, UNIX_EPOCH};

use codedon_model::Timestamp;

use crate::error::{Result, StorageError};

/// Unix milliseconds for "now", saturating to 0 for a pre-epoch clock.
pub(crate) fn now_unix_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        })
}

/// "Now" as a validated model timestamp.
pub(crate) fn now_timestamp() -> Result<Timestamp> {
    Timestamp::from_unix_millis(now_unix_millis()).map_err(|error| StorageError::Sqlite {
        message: format!("the system clock is not representable: {error}"),
    })
}

/// Unix milliseconds for a [`SystemTime`], or 0 when it predates the epoch.
pub(crate) fn unix_millis_of(system_time: SystemTime) -> i64 {
    system_time.duration_since(UNIX_EPOCH).map_or(0, |elapsed| {
        i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
    })
}

/// A filename-safe UTC stamp (`20261202T123315975Z`), used for snapshots and exports.
pub(crate) fn timestamp_for_filename(timestamp: Timestamp) -> String {
    let digits: String = timestamp
        .to_string()
        .chars()
        .filter(char::is_ascii_digit)
        .collect();
    format!("{digits}Z")
}
