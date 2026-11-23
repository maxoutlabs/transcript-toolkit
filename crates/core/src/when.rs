//! Dates for people: local time, and "3 days ago". No date library: the arithmetic is a few lines.

use std::sync::OnceLock;

/// Days since 1970 of a calendar date.
pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

/// (year, month, day, hour, minute) of a unix-millisecond time, in UTC.
pub fn civil_utc(ms: i64) -> (i64, i64, i64, i64, i64) {
    let secs = ms.div_euclid(1000);
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d, rem / 3600, rem % 3600 / 60)
}

#[cfg(windows)]
fn os_offset(ms: i64) -> i64 {
    #[repr(C)]
    #[derive(Default)]
    struct SystemTime {
        year: u16,
        month: u16,
        weekday: u16,
        day: u16,
        hour: u16,
        minute: u16,
        second: u16,
        millis: u16,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn SystemTimeToTzSpecificLocalTime(zone: *const core::ffi::c_void, utc: *const SystemTime, local: *mut SystemTime) -> i32;
    }
    let (y, mo, d, h, mi) = civil_utc(ms);
    let utc = SystemTime { year: y as u16, month: mo as u16, day: d as u16, hour: h as u16, minute: mi as u16, ..Default::default() };
    let mut local = SystemTime::default();
    // SAFETY: both pointers are to live, correctly laid out SYSTEMTIME values; a null zone means "the current one".
    if unsafe { SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) } == 0 {
        return 0;
    }
    let at = |t: &SystemTime| days_from_civil(t.year as i64, t.month as i64, t.day as i64) * 1440 + t.hour as i64 * 60 + t.minute as i64;
    at(&local) - at(&utc)
}

#[cfg(all(unix, target_pointer_width = "64"))]
fn os_offset(ms: i64) -> i64 {
    // `struct tm` as laid out on 64-bit Linux, macOS and the BSDs.
    #[repr(C)]
    struct Tm {
        fields: [i32; 9],
        gmtoff: i64,
        zone: *const core::ffi::c_char,
    }
    extern "C" {
        fn localtime_r(t: *const i64, out: *mut Tm) -> *mut Tm;
    }
    let secs = ms.div_euclid(1000);
    let mut tm = Tm { fields: [0; 9], gmtoff: 0, zone: std::ptr::null() };
    // SAFETY: `secs` and `tm` are live for the call, and `Tm` matches the C layout on these targets.
    if unsafe { localtime_r(&secs, &mut tm) }.is_null() {
        return 0;
    }
    tm.gmtoff / 60
}

#[cfg(not(any(windows, all(unix, target_pointer_width = "64"))))]
fn os_offset(_ms: i64) -> i64 {
    0
}

/// Minutes this machine's clock was ahead of UTC at the given moment. `TTK_TZ_MINUTES` fixes it, for tests.
pub fn offset_minutes(ms: i64) -> i64 {
    static FIXED: OnceLock<Option<i64>> = OnceLock::new();
    match FIXED.get_or_init(|| std::env::var("TTK_TZ_MINUTES").ok().and_then(|v| v.parse().ok())) {
        Some(m) => *m,
        None => os_offset(ms),
    }
}

/// (year, month, day, hour, minute) in local time.
pub fn civil(ms: i64) -> (i64, i64, i64, i64, i64) {
    civil_utc(ms + offset_minutes(ms) * 60_000)
}

/// `2026-11-12 10:31`
pub fn stamp(ms: i64) -> String {
    let (y, mo, d, h, mi) = civil(ms);
    format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}")
}

/// `2026-11-12`
pub fn day(ms: i64) -> String {
    let (y, mo, d, _, _) = civil(ms);
    format!("{y:04}-{mo:02}-{d:02}")
}

/// `11-12 10:31`, for lines where the year is already clear.
pub fn short(ms: i64) -> String {
    let (_, mo, d, h, mi) = civil(ms);
    format!("{mo:02}-{d:02} {h:02}:{mi:02}")
}

/// How long ago, in the largest unit that fits: `just now`, `40 min ago`, `5 h ago`, `yesterday`, `12 days ago`.
pub fn ago(ms: i64, now: i64) -> String {
    let mins = (now - ms) / 60_000;
    let plural = |n: i64, unit: &str| format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" });
    match mins {
        i64::MIN..=1 => "just now".to_string(),
        2..=59 => format!("{mins} min ago"),
        60..=1439 => format!("{} h ago", mins / 60),
        1440..=2879 => "yesterday".to_string(),
        2880..=20_159 => plural(mins / 1440, "day"),
        20_160..=86_399 => plural(mins / 10_080, "week"),
        86_400..=525_599 => plural(mins / 43_200, "month"),
        _ => plural(mins / 525_600, "year"),
    }
}

/// Turns `7d`, `12h`, `2w`, `3m` (months) or a date like `2026-11-01` into the unix-millisecond time it
/// means, counting back from `now`. None if it is none of those.
pub fn since(text: &str, now: i64) -> Option<i64> {
    let t = text.trim();
    let b = t.as_bytes();
    if b.len() >= 5 && b[4] == b'-' {
        // A date: exactly YYYY-MM-DD, and one that exists.
        if b.len() != 10 || b[7] != b'-' || !t.bytes().enumerate().all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit()) {
            return None;
        }
        let n = |a: usize, z: usize| t[a..z].parse::<i64>().ok();
        let (y, m, d) = (n(0, 4)?, n(5, 7)?, n(8, 10)?);
        let local_midnight = days_from_civil(y, m, d) * 86_400_000;
        let (yy, mm, dd, _, _) = civil_utc(local_midnight);
        if (yy, mm, dd) != (y, m, d) {
            return None;
        }
        return Some(local_midnight - offset_minutes(local_midnight) * 60_000);
    }
    let (num, unit) = t.split_at(t.find(|c: char| !c.is_ascii_digit())?);
    // More than a thousand years back is the same as all time, and keeps the arithmetic in range.
    let n: i64 = num.parse::<i64>().ok()?.min(365_000);
    let hours = match unit.trim() {
        "h" | "hour" | "hours" => 1,
        "d" | "day" | "days" => 24,
        "w" | "week" | "weeks" => 24 * 7,
        "m" | "mo" | "month" | "months" => 24 * 30,
        "y" | "year" | "years" => 24 * 365,
        _ => return None,
    };
    Some(now - n * hours * 3_600_000)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::parse_ts;

    #[test]
    fn civil_round_trips() {
        assert_eq!(civil_utc(parse_ts("2026-11-12T10:31:59Z")), (2026, 11, 12, 10, 31));
        assert_eq!(civil_utc(parse_ts("2024-02-29T23:59:00Z")), (2024, 2, 29, 23, 59));
        assert_eq!(civil_utc(0), (1970, 1, 1, 0, 0));
    }

    #[test]
    fn ago_picks_a_sensible_unit() {
        let now = parse_ts("2026-11-15T12:00:00Z");
        let back = |mins: i64| ago(now - mins * 60_000, now);
        assert_eq!(back(0), "just now");
        assert_eq!(back(40), "40 min ago");
        assert_eq!(back(5 * 60), "5 h ago");
        assert_eq!(back(30 * 60), "yesterday");
        assert_eq!(back(12 * 1440), "12 days ago");
        assert_eq!(back(15 * 1440), "2 weeks ago");
        assert_eq!(back(70 * 1440), "2 months ago");
        assert_eq!(back(800 * 1440), "2 years ago");
    }

    #[test]
    fn since_reads_spans() {
        let now = parse_ts("2026-11-15T12:00:00Z");
        assert_eq!(since("7d", now), Some(now - 7 * 86_400_000));
        assert_eq!(since("12h", now), Some(now - 12 * 3_600_000));
        assert_eq!(since("2w", now), Some(now - 14 * 86_400_000));
        assert_eq!(since("soon", now), None);
        assert_eq!(since("", now), None);
        assert!(since("2026-11-01", now).is_some());
        for bad in ["2026-13-45", "2026-02-30", "2026-11-01x", "2026-1-1", "2026-aa-01"] {
            assert_eq!(since(bad, now), None, "{bad}");
        }
        assert!(since("99999999999999999d", now).is_some(), "a huge span is all time, not an overflow");
    }
}
