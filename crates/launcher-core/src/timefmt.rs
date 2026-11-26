//! UTC calendar helpers without a time-zone database (no extra dependency, research R7).

use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Date {
    pub(crate) year: i64,
    pub(crate) month: u32,
    pub(crate) day: u32,
}

impl fmt::Display for Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

fn unix_secs(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// UTC civil date (Howard Hinnant's `civil_from_days`).
pub(crate) fn utc_date(t: SystemTime) -> Date {
    let days = i64::try_from(unix_secs(t) / 86_400).unwrap_or(i64::MAX / 2);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    Date {
        year,
        month: u32::try_from(month).unwrap_or(1),
        day: u32::try_from(day).unwrap_or(1),
    }
}

/// RFC 3339 timestamp in UTC with second precision, e.g. `2026-11-25T12:00:00Z`.
pub(crate) fn rfc3339_utc(t: SystemTime) -> String {
    let secs = unix_secs(t) % 86_400;
    format!(
        "{}T{:02}:{:02}:{:02}Z",
        utc_date(t),
        secs / 3_600,
        secs % 3_600 / 60,
        secs % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn at(secs: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(secs)
    }

    #[test]
    fn civil_dates() {
        assert_eq!(utc_date(at(0)).to_string(), "1970-01-01");
        assert_eq!(utc_date(at(951_782_400)).to_string(), "2000-02-29");
        assert_eq!(utc_date(at(1_795_608_000)).to_string(), "2026-11-25");
        assert_eq!(utc_date(at(4_107_542_399)).to_string(), "2100-02-28");
    }

    #[test]
    fn rfc3339() {
        assert_eq!(
            rfc3339_utc(at(1_795_608_000 + 3_723)),
            "2026-11-25T13:02:03Z"
        );
    }
}
