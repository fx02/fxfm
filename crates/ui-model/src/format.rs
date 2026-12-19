//! Numbers as the UI shows them (`ui/lib.mjs`: groupThousands, formatK, formatBytes).

/// 1234567 -> "1,234,567" (negative numbers keep their sign).
pub fn group_thousands(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3 + 1);
    if n < 0 {
        out.push('-');
    }
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Bytes as TC kilobytes: floor(bytes / 1024) with commas, e.g. "288,594,048 k".
pub fn format_k(bytes: u64) -> String {
    format!("{} k", group_thousands((bytes / 1024) as i64))
}

/// "512 B", "1.5 KB", "426.3 MB" (Help → Statistics).
pub fn format_bytes(n: f64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if n.is_nan() || n < 1024.0 {
        return format!("{} B", n.max(0.0).round() as u64);
    }
    let mut v = n;
    let mut u = 0;
    v /= 1024.0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    format!("{v:.1} {}", UNITS[u])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thousands_and_k() {
        assert_eq!(group_thousands(0), "0");
        assert_eq!(group_thousands(999), "999");
        assert_eq!(group_thousands(1000), "1,000");
        assert_eq!(group_thousands(-1234567), "-1,234,567");
        assert_eq!(format_k(295520305152), "288,594,048 k");
        assert_eq!(format_k(0), "0 k");
    }

    #[test]
    fn bytes() {
        assert_eq!(format_bytes(512.0), "512 B");
        assert_eq!(format_bytes(1536.0), "1.5 KB");
        assert_eq!(format_bytes(426.3 * 1024.0 * 1024.0), "426.3 MB");
        assert_eq!(format_bytes(f64::NAN), "0 B");
    }
}
