//! Ported from `ui/lib.mjs`: hex dump and the viewer's status lines.

use crate::format::{format_bytes, group_thousands};
use crate::listing::local_utc_offset;

/// Hex dump rows, 16 bytes each: `00000000  48 65 6c …  |Hel…|`. `offset` is the file offset
/// of bytes[0].
pub fn hex_lines(bytes: &[u8], offset: u64) -> Vec<String> {
    bytes
        .chunks(16)
        .enumerate()
        .map(|(n, chunk)| {
            let cells: Vec<String> = (0..16)
                .map(|k| chunk.get(k).map_or("  ".into(), |b| format!("{b:02x}")))
                .collect();
            let hex = format!("{}  {}", cells[..8].join(" "), cells[8..].join(" "));
            let ascii: String = chunk
                .iter()
                .map(|&b| {
                    if (0x20..0x7f).contains(&b) {
                        b as char
                    } else {
                        '.'
                    }
                })
                .collect();
            format!("{:08x}  {hex}  |{ascii}|", offset + (n * 16) as u64)
        })
        .collect()
}

/// What F3 knows about an image.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ImageInfo {
    pub path: String,
    /// Pixel size, once the image has loaded.
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub size: Option<f64>,
    /// Unix seconds.
    pub created: Option<i64>,
    pub modified: Option<i64>,
}

/// "dd.MM.yyyy HH:mm" in the zone `tz_offset` (seconds east of UTC; None: the system zone).
fn format_date(unix_secs: i64, tz_offset: Option<i64>) -> String {
    let off = tz_offset.unwrap_or_else(|| local_utc_offset(unix_secs));
    crate::listing::format_date(unix_secs, off)
}

/// F3 status line of an image: path, pixel dimensions (once loaded), file size and the
/// creation date (the last change when the file system keeps no creation time). `tz_offset`
/// is the zone in seconds east of UTC (None: the system zone; the JS takes a zone name, only
/// tests pass one).
pub fn image_status(info: &ImageInfo, tz_offset: Option<i64>) -> String {
    let mut parts = vec![info.path.clone()];
    if let (Some(w), Some(h)) = (info.width, info.height) {
        if w != 0 && h != 0 {
            parts.push(format!("{w} × {h} px"));
        }
    }
    if let Some(size) = info.size {
        parts.push(format_bytes(size));
    }
    if let Some(c) = info.created {
        parts.push(format!("Created {}", format_date(c, tz_offset)));
    } else if let Some(m) = info.modified {
        parts.push(format!("Modified {}", format_date(m, tz_offset)));
    }
    parts.join(" · ")
}

/// Viewer status line, e.g. `UTF-8 · 12,345 bytes (truncated)`.
pub fn format_view_status(encoding: &str, bytes: i64, truncated: bool) -> String {
    format!(
        "{encoding} · {} bytes{}",
        group_thousands(bytes),
        if truncated { " (truncated)" } else { "" }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_lines_rows() {
        assert_eq!(
            hex_lines(&[72, 101, 108, 108, 111], 0),
            vec![format!(
                "00000000  48 65 6c 6c 6f{}  |Hello|",
                " ".repeat(34)
            )]
        );
        let bytes: Vec<u8> = (0..17).map(|i| i + 0x41).collect();
        let rows = hex_lines(&bytes, 0x10);
        assert_eq!(rows.len(), 2);
        assert_eq!(
            rows[0],
            "00000010  41 42 43 44 45 46 47 48  49 4a 4b 4c 4d 4e 4f 50  |ABCDEFGHIJKLMNOP|"
        );
        assert_eq!(&rows[1][..12], "00000020  51");
        assert!(hex_lines(&[0, 0x7f, 0x20], 0)[0].ends_with("|.. |"));
    }

    #[test]
    fn format_view_status_cases() {
        assert_eq!(
            format_view_status("UTF-8", 12345, false),
            "UTF-8 · 12,345 bytes"
        );
        assert_eq!(
            format_view_status("windows-1250", 5, true),
            "windows-1250 · 5 bytes (truncated)"
        );
    }

    #[test]
    fn image_status_cases() {
        let base = ImageInfo {
            path: "/p/a.png".into(),
            size: Some(2_516_582.0),
            created: Some(1_764_756_000),
            modified: Some(1_764_759_600),
            ..Default::default()
        };
        let utc = Some(0);
        let with_dims = ImageInfo {
            width: Some(1920),
            height: Some(1080),
            ..base.clone()
        };
        assert_eq!(
            image_status(&with_dims, utc),
            "/p/a.png · 1920 × 1080 px · 2.4 MB · Created 03.12.2025 10:00"
        );
        assert_eq!(
            image_status(&base, utc),
            "/p/a.png · 2.4 MB · Created 03.12.2025 10:00"
        );
        let no_created = ImageInfo {
            created: None,
            width: Some(2),
            height: Some(3),
            ..base
        };
        assert_eq!(
            image_status(&no_created, utc),
            "/p/a.png · 2 × 3 px · 2.4 MB · Modified 03.12.2025 11:00"
        );
        let bare = ImageInfo {
            path: "/p/b.png".into(),
            ..Default::default()
        };
        assert_eq!(image_status(&bare, None), "/p/b.png");
    }
}
