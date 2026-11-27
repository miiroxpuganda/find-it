//! Human-readable formatting helpers for file sizes and timestamps (zero external crates).

/// Format a byte count into a concise human-readable string (`""` for directories).
pub fn format_size(bytes: u64, is_dir: bool) -> String {
    if is_dir {
        return String::new();
    }
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    const TB: f64 = 1024.0 * 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if b < MB {
        format!("{:.1} KB", b / KB)
    } else if b < GB {
        format!("{:.1} MB", b / MB)
    } else if b < TB {
        format!("{:.2} GB", b / GB)
    } else {
        format!("{:.2} TB", b / TB)
    }
}

/// Convert Unix epoch nanoseconds to `YYYY-MM-DD HH:MM` (UTC). Returns `""` if 0.
pub fn format_unix_ns(ns: u64) -> String {
    if ns == 0 {
        return String::new();
    }
    let secs = (ns / 1_000_000_000) as i64;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let hour = rem / 3600;
    let min = (rem % 3600) / 60;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{min:02}")
}

/// Howard Hinnant's exact civil-date-from-days algorithm (1970-01-01 = day 0).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    (year, m as u32, d as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_formatting() {
        assert_eq!(format_size(1234, true), "");
        assert_eq!(format_size(0, false), "0 B");
        assert_eq!(format_size(512, false), "512 B");
        assert_eq!(format_size(2048, false), "2.0 KB");
        assert_eq!(format_size(5 * 1024 * 1024, false), "5.0 MB");
    }

    #[test]
    fn timestamp_formatting() {
        assert_eq!(format_unix_ns(0), "");
        // 2026-01-01 00:00 UTC = 1_767_225_600 s
        assert_eq!(format_unix_ns(1_767_225_600 * 1_000_000_000), "2026-01-01 00:00");
        // 1970-01-01 00:00 UTC = 0 (use 60s -> 00:01)
        assert_eq!(format_unix_ns(60 * 1_000_000_000), "1970-01-01 00:01");
    }
}
