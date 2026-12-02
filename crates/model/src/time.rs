//! Timestamps.
//!
//! The model has no clock (§3.2 rule 5: pure crates inject IO), so this type only *formats,
//! parses and compares* instants that the engine supplies. The wire and JSONL forms are
//! RFC 3339 in UTC with millisecond precision (`2026-12-02T11:41:42.123Z`).
//!
//! Deliberate limits, all fail-closed on parse:
//!
//! - UTC only. A numeric offset (`+02:00`) is refused rather than converted, because the wire
//!   is a single canonical form and a timestamp is never a local time in this product.
//! - Millisecond precision, matching the SQLite/JSONL storage granularity. A fraction of
//!   1–3 digits is accepted; anything finer is refused (it could not be stored faithfully).
//! - No leap seconds (seconds 0–59). A `60` is refused rather than smeared.
//! - Years 1–9999. Outside that range formatting would stop being four digits.
//!
//! Internally the instant is Unix milliseconds, which makes ordering total and cheap.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Smallest representable instant: `0001-01-01T00:00:00.000Z`.
const MIN_MILLIS: i64 = -62_135_596_800_000;
/// Largest representable instant: `9999-12-31T23:59:59.999Z`.
const MAX_MILLIS: i64 = 253_402_300_799_999;

/// Why a string is not a valid canonical timestamp.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TimestampError {
    /// The instant is outside years 1–9999.
    #[error("timestamp is outside the representable range (years 1-9999)")]
    OutOfRange,
    /// The string is not shaped like `YYYY-MM-DDTHH:MM:SS[.fff]Z`.
    #[error("expected an RFC 3339 UTC timestamp `YYYY-MM-DDTHH:MM:SS[.fff]Z`, found {found:?}")]
    Format {
        /// The input, truncated for display.
        found: String,
    },
    /// The fields are shaped correctly but name an instant that does not exist (month 13,
    /// day 30 February, hour 24, …).
    #[error("timestamp field out of range: {field} = {value}")]
    Field {
        /// Which field is invalid.
        field: &'static str,
        /// The invalid value.
        value: u32,
    },
}

/// An instant, stored as Unix milliseconds.
///
/// `Ord` is chronological; serialization is the canonical RFC 3339 UTC string.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp(i64);

impl Timestamp {
    /// The Unix epoch.
    pub const EPOCH: Self = Self(0);

    /// Build from Unix milliseconds (may be negative for instants before 1970).
    pub fn from_unix_millis(millis: i64) -> Result<Self, TimestampError> {
        if (MIN_MILLIS..=MAX_MILLIS).contains(&millis) {
            Ok(Self(millis))
        } else {
            Err(TimestampError::OutOfRange)
        }
    }

    /// Build from Unix seconds, truncating toward zero (whole seconds only).
    pub fn from_unix_seconds(seconds: i64) -> Result<Self, TimestampError> {
        let millis = seconds
            .checked_mul(1_000)
            .ok_or(TimestampError::OutOfRange)?;
        Self::from_unix_millis(millis)
    }

    /// Unix milliseconds since the epoch.
    #[must_use]
    pub fn as_unix_millis(self) -> i64 {
        self.0
    }

    /// Unix seconds since the epoch, truncated toward negative infinity.
    #[must_use]
    pub fn as_unix_seconds(self) -> i64 {
        self.0.div_euclid(1_000)
    }

    /// Parse the canonical RFC 3339 UTC form.
    pub fn parse(text: &str) -> Result<Self, TimestampError> {
        let malformed = || TimestampError::Format {
            found: truncate_for_error(text),
        };
        // The canonical form is ASCII; refusing non-ASCII up front also makes every byte
        // index below a character boundary, so the slicing cannot panic.
        if !text.is_ascii() {
            return Err(malformed());
        }
        let bytes = text.as_bytes();
        // YYYY-MM-DDTHH:MM:SSZ is 20 bytes; the optional fraction adds up to 4 more.
        if !(20..=24).contains(&bytes.len()) {
            return Err(malformed());
        }
        if bytes[4] != b'-' || bytes[7] != b'-' {
            return Err(malformed());
        }
        if bytes[10] != b'T' && bytes[10] != b't' {
            return Err(malformed());
        }
        if bytes[13] != b':' || bytes[16] != b':' {
            return Err(malformed());
        }
        let last = bytes[bytes.len() - 1];
        if last != b'Z' && last != b'z' {
            return Err(malformed());
        }

        let year = parse_u32(&bytes[0..4]).ok_or_else(malformed)?;
        let month = parse_u32(&bytes[5..7]).ok_or_else(malformed)?;
        let day = parse_u32(&bytes[8..10]).ok_or_else(malformed)?;
        let hour = parse_u32(&bytes[11..13]).ok_or_else(malformed)?;
        let minute = parse_u32(&bytes[14..16]).ok_or_else(malformed)?;
        let second = parse_u32(&bytes[17..19]).ok_or_else(malformed)?;

        let fraction_ms = match bytes.len() {
            20 => 0,
            22..=24 => {
                if bytes[19] != b'.' {
                    return Err(malformed());
                }
                let digits = &text[20..text.len() - 1];
                if !digits.bytes().all(|byte| byte.is_ascii_digit()) {
                    return Err(malformed());
                }
                match digits.len() {
                    1 => parse_u32(digits.as_bytes()).map(|value| value * 100),
                    2 => parse_u32(digits.as_bytes()).map(|value| value * 10),
                    3 => parse_u32(digits.as_bytes()),
                    _ => None,
                }
                .ok_or_else(malformed)?
            }
            _ => return Err(malformed()),
        };

        check(year, 1, 9999, "year")?;
        check(month, 1, 12, "month")?;
        check(hour, 0, 23, "hour")?;
        check(minute, 0, 59, "minute")?;
        check(second, 0, 59, "second")?;
        let max_day = days_in_month(year, month);
        check(day, 1, max_day, "day")?;

        let days = days_from_civil(i64::from(year), month, day);
        let millis = days
            .checked_mul(86_400_000)
            .and_then(|base| {
                i64::from(hour)
                    .checked_mul(3_600_000)
                    .and_then(|h| {
                        i64::from(minute)
                            .checked_mul(60_000)
                            .and_then(|m| h.checked_add(m))
                    })
                    .and_then(|hm| {
                        i64::from(second)
                            .checked_mul(1_000)
                            .and_then(|s| hm.checked_add(s))
                    })
                    .and_then(|hms| base.checked_add(hms))
            })
            .and_then(|base| base.checked_add(i64::from(fraction_ms)))
            .ok_or(TimestampError::OutOfRange)?;
        Self::from_unix_millis(millis)
    }

    /// The canonical RFC 3339 UTC form. Allocation-free formatting via [`fmt::Display`].
    #[must_use]
    pub fn format(self) -> String {
        self.to_string()
    }
}

fn check(value: u32, min: u32, max: u32, field: &'static str) -> Result<(), TimestampError> {
    if (min..=max).contains(&value) {
        Ok(())
    } else {
        Err(TimestampError::Field { field, value })
    }
}

fn is_leap_year(year: u32) -> bool {
    (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400)
}

fn days_in_month(year: u32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

fn parse_u32(bytes: &[u8]) -> Option<u32> {
    let mut value = 0_u32;
    for byte in bytes {
        if !byte.is_ascii_digit() {
            return None;
        }
        value = value * 10 + u32::from(byte - b'0');
    }
    Some(value)
}

fn truncate_for_error(value: &str) -> String {
    const MAX: usize = 48;
    let mut truncated: String = value.chars().take(MAX).collect();
    if value.chars().count() > MAX {
        truncated.push('…');
    }
    truncated
}

/// Days since 1970-01-01 for a civil date (Howard Hinnant's `days_from_civil`).
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let shifted_month = i64::from((month + 9) % 12);
    let day_of_year = (153 * shifted_month + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// Civil date for days since 1970-01-01 (Howard Hinnant's `civil_from_days`).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = shifted_month + if shifted_month < 10 { 3 } else { -9 };
    (year + i64::from(month <= 2), month as u32, day as u32)
}

impl fmt::Display for Timestamp {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let millis = self.0;
        let days = millis.div_euclid(86_400_000);
        let millis_of_day = millis.rem_euclid(86_400_000);
        let (year, month, day) = civil_from_days(days);
        let hour = millis_of_day / 3_600_000;
        let minute = (millis_of_day % 3_600_000) / 60_000;
        let second = (millis_of_day % 60_000) / 1_000;
        let fraction = millis_of_day % 1_000;
        write!(
            formatter,
            "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{fraction:03}Z"
        )
    }
}

impl FromStr for Timestamp {
    type Err = TimestampError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value)
    }
}

impl Serialize for Timestamp {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Timestamp {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = <String as Deserialize>::deserialize(deserializer)?;
        Self::parse(&raw).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::{Timestamp, TimestampError};

    fn ts(text: &str) -> Timestamp {
        Timestamp::parse(text).expect("valid timestamp")
    }

    #[test]
    fn epoch_round_trips() {
        assert_eq!(Timestamp::EPOCH.as_unix_millis(), 0);
        assert_eq!(Timestamp::EPOCH.to_string(), "1970-01-01T00:00:00.000Z");
        assert_eq!(ts("1970-01-01T00:00:00Z"), Timestamp::EPOCH);
        assert_eq!(ts("1970-01-01T00:00:00.000Z"), Timestamp::EPOCH);
    }

    #[test]
    fn known_instants_round_trip() {
        for text in [
            "2000-02-29T12:34:56.789Z",
            "1999-12-31T23:59:59.999Z",
            "2026-12-02T11:41:42.123Z",
            "0001-01-01T00:00:00.000Z",
            "9999-12-31T23:59:59.999Z",
            "1969-12-31T23:59:59.999Z",
        ] {
            let parsed = ts(text);
            assert_eq!(parsed.to_string(), text);
            assert_eq!(Timestamp::parse(&parsed.to_string()), Ok(parsed));
        }
    }

    #[test]
    fn day_and_month_boundaries_are_correct() {
        assert_eq!(
            ts("2000-03-01T00:00:00.000Z").as_unix_seconds(),
            951_868_800
        );
        assert_eq!(
            ts("2000-02-29T00:00:00.000Z").as_unix_seconds(),
            951_782_400
        );
        assert_eq!(ts("1970-01-02T00:00:00.000Z").as_unix_seconds(), 86_400);
        assert_eq!(ts("1969-12-31T23:59:59.999Z").as_unix_millis(), -1);
    }

    #[test]
    fn fraction_precision_is_milliseconds() {
        assert_eq!(
            ts("2026-12-02T11:41:42.1Z").to_string(),
            "2026-12-02T11:41:42.100Z"
        );
        assert_eq!(
            ts("2026-12-02T11:41:42.12Z").to_string(),
            "2026-12-02T11:41:42.120Z"
        );
        assert_eq!(
            Timestamp::parse("2026-12-02T11:41:42.123456Z"),
            Err(TimestampError::Format {
                found: "2026-12-02T11:41:42.123456Z".to_string()
            })
        );
    }

    #[test]
    fn malformed_and_out_of_range_inputs_are_refused() {
        for text in [
            "",
            "2026-12-02",
            "2026-12-02T11:41:42",
            "2026-12-02T11:41:42.123",
            "2026-12-02 11:41:42Z",
            "2026-13-02T11:41:42Z",
            "2026-12-32T11:41:42Z",
            "2026-02-30T11:41:42Z",
            "2026-12-02T24:00:00Z",
            "2026-12-02T11:60:00Z",
            "2026-12-02T11:41:60Z",
            "2026-12-02T11:41:42+02:00",
            "2026-12-02T11:41:42.1234Z",
            "abcd-12-02T11:41:42Z",
            "2026-12-02T11:41:42.Z",
        ] {
            assert!(Timestamp::parse(text).is_err(), "{text} must be refused");
        }
        assert_eq!(
            Timestamp::from_unix_millis(i64::MAX),
            Err(TimestampError::OutOfRange)
        );
    }

    #[test]
    fn serde_is_a_string_and_fails_closed() {
        let stamp = ts("2026-12-02T11:41:42.123Z");
        let json = serde_json::to_string(&stamp).expect("serialise");
        assert_eq!(json, "\"2026-12-02T11:41:42.123Z\"");
        let parsed: Timestamp = serde_json::from_str(&json).expect("deserialise");
        assert_eq!(parsed, stamp);
        assert!(serde_json::from_str::<Timestamp>("\"2026-12-02T11:41:42+01:00\"").is_err());
        assert!(serde_json::from_str::<Timestamp>("0").is_err());
    }

    #[test]
    fn ordering_is_chronological() {
        let earlier = ts("2026-12-02T11:41:42.122Z");
        let later = ts("2026-12-02T11:41:42.123Z");
        assert!(earlier < later);
        assert!(Timestamp::EPOCH > ts("1969-12-31T23:59:59.999Z"));
    }
}
