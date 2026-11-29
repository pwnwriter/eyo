use std::fmt::Write as _;
use std::sync::LazyLock;
use std::time::SystemTime;

use jiff::ZonedDateTime;
use jiff::tz::TimeZone;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use super::theme::{self, ansi};
use crate::fs::Entry;

pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["B", "kB", "MB", "GB", "TB", "PB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    match unit {
        0 => format!("{bytes} B"),
        _ if value < 10.0 => format!("{value:.1} {}", UNITS[unit]),
        _ => format!("{value:.0} {}", UNITS[unit]),
    }
}

static TZ: LazyLock<TimeZone> = LazyLock::new(TimeZone::system);

/// Finder-style dates: "Today at 14:32", "Yesterday at 09:10",
/// "12 Nov at 08:00", "3 Mar 2024".
pub fn date(time: SystemTime) -> String {
    let Ok(ts) = jiff::Timestamp::try_from(time) else {
        return "—".to_owned();
    };
    let when = ts.to_zoned_datetime(TZ.clone());
    let now = ZonedDateTime::now().with_time_zone(TZ.clone());
    let clock = when.strftime("%H:%M");
    if when.date() == now.date() {
        format!("Today at {clock}")
    } else if now.date().yesterday().is_ok_and(|y| y == when.date()) {
        format!("Yesterday at {clock}")
    } else if when.year() == now.year() {
        format!("{} at {clock}", when.strftime("%-d %b"))
    } else {
        when.strftime("%-d %b %Y").to_string()
    }
}

/// Full timestamp for Quick Look's info panel.
pub fn date_long(time: SystemTime) -> String {
    jiff::Timestamp::try_from(time).map_or_else(
        |_| "—".to_owned(),
        |ts| ts.to_zoned_datetime(TZ.clone()).strftime("%-d %B %Y at %H:%M").to_string(),
    )
}

/// `rwxr-xr-x` from a Unix mode.
pub fn permissions(mode: u32) -> String {
    const BITS: [(u32, char); 9] = [
        (0o400, 'r'),
        (0o200, 'w'),
        (0o100, 'x'),
        (0o040, 'r'),
        (0o020, 'w'),
        (0o010, 'x'),
        (0o004, 'r'),
        (0o002, 'w'),
        (0o001, 'x'),
    ];
    BITS.iter().map(|&(bit, c)| if mode & bit != 0 { c } else { '-' }).collect()
}

/// Display width of text, with its escape sequences left out.
pub fn visible_width(s: &str) -> usize {
    let mut width = 0;
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            chars.by_ref().find(|c| c.is_ascii_alphabetic());
        } else {
            width += c.width().unwrap_or(0);
        }
    }
    width
}

/// Finder-style middle truncation: `a_very_lo…name.rs`.
pub fn ellipsize(text: &str, max: usize) -> String {
    if text.width() <= max {
        return text.to_owned();
    }
    let budget = max.saturating_sub(1);
    let tail_budget = budget / 2;
    let head_budget = budget - tail_budget;
    let take = |chars: &mut dyn Iterator<Item = char>, budget: usize| {
        let mut used = 0;
        chars
            .take_while(|c| {
                used += c.width().unwrap_or(0);
                used <= budget
            })
            .collect::<String>()
    };
    let head = take(&mut text.chars(), head_budget);
    let tail: String = take(&mut text.chars().rev(), tail_budget).chars().rev().collect();
    format!("{head}…{tail}")
}

/// Pad or truncate to exactly `width` columns, aligned left or right.
pub fn fit(text: &str, width: usize, right: bool) -> String {
    let text = ellipsize(text, width);
    let pad = width.saturating_sub(text.width());
    if right { format!("{:pad$}{text}", "") } else { format!("{text}{:pad$}", "") }
}

/// SGR prefix for an entry's name.
pub fn name_style(entry: &Entry) -> String {
    let t = theme::get();
    // From metadata alone: drawing a row never opens the file.
    if entry.is_hidden() {
        ansi::DIM.to_owned()
    } else if entry.is_dir() {
        ansi::folder()
    } else if entry.meta.is_none() {
        format!("\x1b[9m{}", ansi::fg(t.red))
    } else if entry.symlink {
        format!("\x1b[3m{}", ansi::fg(t.cyan))
    } else if entry.is_exec() {
        ansi::fg(t.green)
    } else {
        String::new()
    }
}

/// Finder-coloured dots for tags, then `after`; returns them and their width.
pub fn tag_dots(tags: &[String], after: &str) -> (String, usize) {
    if tags.is_empty() {
        return (String::new(), 0);
    }
    let t = theme::get();
    let mut out = String::new();
    for tag in tags {
        let color = match tag.to_lowercase().as_str() {
            "red" => t.red,
            "orange" => t.orange,
            "yellow" => t.yellow,
            "green" => t.green,
            "blue" => t.blue,
            "purple" => t.purple,
            "gray" | "grey" => t.muted,
            _ => t.cyan,
        };
        write!(out, "{}●", ansi::fg(color)).unwrap();
    }
    write!(out, "{after} ").unwrap();
    (out, tags.len() + 1)
}

/// `12345` → `12,345`.
pub fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// A bar `width` cells wide at `fraction` full, in eighths: `█████▍`.
pub fn bar(fraction: f64, width: usize) -> String {
    const PARTS: [char; 8] = [' ', '▏', '▎', '▍', '▌', '▋', '▊', '▉'];
    let eighths = (fraction.clamp(0.0, 1.0) * (width * 8) as f64).round() as usize;
    let mut out = "█".repeat(eighths / 8);
    if !eighths.is_multiple_of(8) {
        out.push(PARTS[eighths % 8]);
    }
    let used = out.chars().count();
    out + &" ".repeat(width.saturating_sub(used))
}

pub fn count(n: usize, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}

/// An OSC 8 hyperlink, so the terminal can open `path` on click.
pub fn link(path: &std::path::Path, text: &str) -> String {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut url = String::from("file://");
    for &b in path.as_os_str().as_encoded_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'.' | b'_' | b'~' => {
                url.push(char::from(b));
            }
            _ => write!(url, "%{b:02X}").unwrap(),
        }
    }
    format!("\x1b]8;;{url}\x1b\\{text}\x1b]8;;\x1b\\")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ellipsis_fits() {
        assert_eq!(ellipsize("short", 10), "short");
        let e = ellipsize("a_rather_long_file_name.rs", 12);
        assert_eq!(e.width(), 12);
        assert!(e.starts_with("a_rath") && e.ends_with("e.rs"));
    }

    #[test]
    fn sizes() {
        assert_eq!(size(999), "999 B");
        assert_eq!(size(2_400_000), "2.4 MB");
        assert_eq!(size(48_000_000), "48 MB");
    }

    #[test]
    fn perms() {
        assert_eq!(permissions(0o755), "rwxr-xr-x");
        assert_eq!(permissions(0o640), "rw-r-----");
    }

    #[test]
    fn links_escape_paths() {
        let l = link(std::path::Path::new("/tmp/a b%"), "x");
        assert_eq!(l, "\x1b]8;;file:///tmp/a%20b%25\x1b\\x\x1b]8;;\x1b\\");
    }
}
