use std::collections::HashMap;
use std::io::{self, Write};
use std::path::PathBuf;

use rayon::prelude::*;
use unicode_width::UnicodeWidthStr;

use crate::fs;
use crate::render::highlight;
use crate::ui::{ansi, fmt};

#[derive(Default, Clone, Copy)]
struct Count {
    files: u64,
    lines: u64,
    blank: u64,
    bytes: u64,
}

impl std::ops::AddAssign for Count {
    fn add_assign(&mut self, o: Self) {
        (self.files, self.lines, self.blank, self.bytes) = (
            self.files + o.files,
            self.lines + o.lines,
            self.blank + o.blank,
            self.bytes + o.bytes,
        );
    }
}

/// Lines of code per language, like tokei, skipping what git ignores.
pub fn show(out: &mut impl Write, roots: &[PathBuf], all: bool) -> io::Result<bool> {
    let mut files: Vec<PathBuf> = Vec::new();
    let mut ok = true;
    for root in roots {
        if let Err(e) = root.metadata() {
            eprintln!("eyo: {}", fs::explain(root, &e));
            ok = false;
            continue;
        }
        let walk = fs::walk::walker(root, all).build();
        files.extend(
            walk.flatten()
                .filter(|e| e.file_type().is_some_and(|t| t.is_file()))
                .map(|e| e.into_path()),
        );
    }

    let by_language = files
        .par_iter()
        .filter_map(|path| Some((highlight::language(path)?, count(path)?)))
        .fold(HashMap::new, |mut map: HashMap<&str, Count>, (lang, c)| {
            *map.entry(lang).or_default() += c;
            map
        })
        .reduce(HashMap::new, |mut a, b| {
            for (lang, c) in b {
                *a.entry(lang).or_default() += c;
            }
            a
        });

    let mut rows: Vec<(&str, Count)> = by_language.into_iter().collect();
    rows.sort_by(|a, b| b.1.lines.cmp(&a.1.lines).then(a.0.cmp(b.0)));
    let mut total = Count::default();
    rows.iter().for_each(|(_, c)| total += *c);

    let (bold, subtle, reset) = (ansi::BOLD, ansi::subtle(), ansi::RESET);
    let lang_w = rows.iter().map(|(l, _)| l.width()).max().unwrap_or(8).max(8);
    let header = format!(
        "{:lang_w$}  {:>6}  {:>9}  {:>8}  {:>8}",
        "Language", "Files", "Lines", "Blank", "Size"
    );
    writeln!(out, "  {bold}{subtle}{header}{reset}")?;
    let row = |out: &mut dyn Write, lang: &str, c: &Count, style: &str| {
        let pad = lang_w.saturating_sub(lang.width());
        let share = if total.lines > 0 { c.lines as f64 / total.lines as f64 } else { 0.0 };
        writeln!(
            out,
            "  {style}{lang}{reset}{:pad$}  {:>6}  {:>9}  {subtle}{:>8}  {:>8}{reset}  {}{}{reset} {subtle}{:>3.0}%{reset}",
            "",
            fmt::thousands(c.files),
            fmt::thousands(c.lines),
            fmt::thousands(c.blank),
            fmt::size(c.bytes),
            ansi::accent(),
            fmt::bar(share, 12),
            share * 100.0,
        )
    };
    for (lang, c) in &rows {
        row(out, lang, c, "")?;
    }
    if rows.len() > 1 {
        writeln!(out, "  {subtle}{}{reset}", "─".repeat(header.width()))?;
        row(out, "Total", &total, bold)?;
    }
    Ok(ok)
}

/// Line counts for a text file; `None` for binaries and giants.
fn count(path: &std::path::Path) -> Option<Count> {
    let bytes = std::fs::read(path).ok().filter(|b| b.len() <= 16 << 20)?;
    if bytes[..bytes.len().min(8192)].contains(&0) {
        return None;
    }
    let (mut lines, mut blank) = (0, 0);
    for line in bytes.split(|&b| b == b'\n') {
        lines += 1;
        blank += u64::from(line.iter().all(u8::is_ascii_whitespace));
    }
    if bytes.last() == Some(&b'\n') {
        lines -= 1;
        blank -= 1;
    }
    Some(Count { files: 1, lines, blank, bytes: bytes.len() as u64 })
}
