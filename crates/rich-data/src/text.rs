//! Cell text shared by the columnar adapters (`arrow`, `polars`): dates,
//! times of day, sub-second digits and binary, written the same way
//! whichever adapter read them.

/// Seconds and the sub-second digits (as written, without trailing zeros)
/// of `raw`, a count of units `digits` decimal places below a second.
pub(crate) fn split(raw: i128, digits: u32) -> (i128, String) {
    if digits == 0 {
        return (raw, String::new());
    }
    let per_second = 10_i128.pow(digits);
    let fraction = format!(
        "{:0width$}",
        raw.rem_euclid(per_second),
        width = digits as usize
    );
    (
        raw.div_euclid(per_second),
        fraction.trim_end_matches('0').to_string(),
    )
}

/// `HH:MM:SS[.fff]` for seconds into a day.
pub(crate) fn time(seconds: i128, fraction: String) -> String {
    let mut out = format!(
        "{:02}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    );
    if !fraction.is_empty() {
        out.push('.');
        out.push_str(&fraction);
    }
    out
}

/// `YYYY-MM-DD` for days since 1970-01-01 (Howard Hinnant's
/// `civil_from_days`).
pub(crate) fn date(days: i64) -> String {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

/// `YYYY-MM-DDTHH:MM:SS[.fff]` (UTC) for `raw` units since the epoch, with
/// a `Z` when the type has a time zone.
pub(crate) fn timestamp(raw: i128, digits: u32, zoned: bool) -> String {
    let (seconds, fraction) = split(raw, digits);
    let days = seconds.div_euclid(86_400) as i64;
    let mut out = format!(
        "{}T{}",
        date(days),
        time(seconds.rem_euclid(86_400), fraction)
    );
    if zoned {
        out.push('Z');
    }
    out
}

/// `0x` and the bytes in lowercase hex.
pub(crate) fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(2 + bytes.len() * 2);
    out.push_str("0x");
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}
