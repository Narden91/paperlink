//! Zero-dependency UTC RFC 3339 timestamp formatting using Howard Hinnant's
//! `civil_from_days` algorithm.

use std::time::{SystemTime, UNIX_EPOCH};

/// Return the current UTC wall-clock time formatted as `YYYY-MM-DDTHH:MM:SSZ`.
#[must_use]
pub fn now_utc_rfc3339() -> String {
    let secs = match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(dur) => i64::try_from(dur.as_secs()).unwrap_or(i64::MAX),
        Err(err) => {
            let neg = i64::try_from(err.duration().as_secs()).unwrap_or(0);
            -neg
        }
    };
    format_unix_secs_utc(secs)
}

/// Format Unix timestamp seconds (UTC) as `YYYY-MM-DDTHH:MM:SSZ`.
#[must_use]
pub fn format_unix_secs_utc(unix_secs: i64) -> String {
    const SECS_PER_DAY: i64 = 86_400;
    let days = unix_secs.div_euclid(SECS_PER_DAY);
    let secs_of_day = unix_secs.rem_euclid(SECS_PER_DAY);

    let (year, month, day) = civil_from_days(days);
    let hour = secs_of_day / 3600;
    let minute = (secs_of_day % 3600) / 60;
    let second = secs_of_day % 60;

    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Convert days since 1970-01-01 to proleptic Gregorian `(year, month, day)`.
///
/// Reference: Howard Hinnant, "chrono-Compatible Low-Level Date Algorithms".
#[must_use]
pub const fn civil_from_days(days_since_epoch: i64) -> (i64, u32, u32) {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    let year = if m <= 2 { y + 1 } else { y };
    (year, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_unix_epoch() {
        assert_eq!(format_unix_secs_utc(0), "1970-01-01T00:00:00Z");
    }

    #[test]
    fn formats_leap_days_and_non_leap_century() {
        // 2000-02-29T00:00:00Z = 11016 * 86400
        assert_eq!(
            format_unix_secs_utc(11_016 * 86_400),
            "2000-02-29T00:00:00Z"
        );
        // 2024-02-29T23:59:59Z
        assert_eq!(
            format_unix_secs_utc(19_782 * 86_400 + 86_399),
            "2024-02-29T23:59:59Z"
        );
        // 2100 is not a leap year: day 47540 is 2100-02-28, day 47541 is 2100-03-01
        assert_eq!(civil_from_days(47_540), (2100, 2, 28));
        assert_eq!(civil_from_days(47_541), (2100, 3, 1));
    }

    #[test]
    fn formats_known_2026_timestamp() {
        // 2026-12-23T13:45:00Z:
        // Days from 1970-01-01 to 2026-01-01 = 56 * 365 + 14 leap years (1972..2024) = 20454
        // Jan(31)+Feb(28)+Mar(31)+Apr(30)+May(31)+Jun(30)+Jul(31)+Aug(31)+Sep(30)+Oct(31)+Nov(30) = 334
        // + 22 days (Dec 23 is 0-indexed +22) = 20810
        let secs = 20_810 * 86_400 + 13 * 3_600 + 45 * 60;
        assert_eq!(format_unix_secs_utc(secs), "2026-12-23T13:45:00Z");
    }

    #[test]
    fn now_matches_rfc3339_shape() {
        let ts = now_utc_rfc3339();
        assert_eq!(ts.len(), 20);
        assert!(ts.ends_with('Z'));
        assert_eq!(&ts[4..5], "-");
        assert_eq!(&ts[7..8], "-");
        assert_eq!(&ts[10..11], "T");
        assert_eq!(&ts[13..14], ":");
        assert_eq!(&ts[16..17], ":");
    }
}
