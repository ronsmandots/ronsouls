//! Clock access and UTC formatting of millisecond timestamps (std only).

use std::time::{SystemTime, UNIX_EPOCH};

/// Current time as Unix epoch milliseconds.
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Days since 1970-01-01 -> (year, month, day). Howard Hinnant's algorithm.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = (if z >= 0 { z } else { z - 146_096 }) / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

struct Parts {
    year: i64,
    month: u32,
    day: u32,
    hour: u64,
    minute: u64,
    second: u64,
    milli: u64,
}

fn split(ms: u64) -> Parts {
    let secs = ms / 1000;
    let (year, month, day) = civil_from_days((secs / 86_400) as i64);
    let rem = secs % 86_400;
    Parts {
        year,
        month,
        day,
        hour: rem / 3600,
        minute: (rem % 3600) / 60,
        second: rem % 60,
        milli: ms % 1000,
    }
}

/// `2026-12-01T12:59:03.417Z`
pub fn iso(ms: u64) -> String {
    let p = split(ms);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        p.year, p.month, p.day, p.hour, p.minute, p.second, p.milli
    )
}

/// `2026-12-01 12:59:03.417 UTC`
pub fn human(ms: u64) -> String {
    let p = split(ms);
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03} UTC",
        p.year, p.month, p.day, p.hour, p.minute, p.second, p.milli
    )
}

/// Sentence fragment for the editor's timestamp bar.
pub fn describe(ms: u64) -> String {
    if ms == 0 {
        "written at an unknown time (imported from plain text)".to_string()
    } else {
        format!("written {}", human(ms))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_instants() {
        assert_eq!(iso(1), "1970-01-01T00:00:00.001Z");
        assert_eq!(iso(1_000_000_000_000), "2001-09-09T01:46:40.000Z");
        assert_eq!(iso(951_782_400_000), "2000-02-29T00:00:00.000Z"); // leap day
        assert_eq!(iso(951_868_800_000), "2000-03-01T00:00:00.000Z");
        assert_eq!(human(1_000_000_000_123), "2001-09-09 01:46:40.123 UTC");
    }

    #[test]
    fn describes_unknown() {
        assert!(describe(0).contains("unknown"));
        assert!(describe(1_000_000_000_000).contains("2001-09-09"));
    }

    #[test]
    fn clock_is_sane() {
        // After 2024-01-01.
        assert!(now_ms() > 1_704_067_200_000);
    }
}
