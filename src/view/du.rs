use std::io::{self, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use rayon::prelude::*;
use unicode_width::UnicodeWidthStr;

use crate::fs;
use crate::ui::{ansi, fmt};

const BAR: usize = 20;

/// What takes the space in each folder, largest first, sized on every core.
pub fn show(out: &mut impl Write, roots: &[PathBuf], cols: u16) -> io::Result<bool> {
    let mut ok = true;
    for (i, root) in roots.iter().enumerate() {
        if i > 0 {
            writeln!(out)?;
        }
        if let Err(e) = one(out, root, cols) {
            eprintln!("eyo: {}", fs::explain(root, &e));
            ok = false;
        }
    }
    Ok(ok)
}

fn one(out: &mut impl Write, root: &Path, cols: u16) -> io::Result<()> {
    let mut rows: Vec<(String, bool, u64)> = std::fs::read_dir(root)?
        .flatten()
        .collect::<Vec<_>>()
        .par_iter()
        .map(|e| {
            let dir = e.file_type().is_ok_and(|t| t.is_dir());
            (e.file_name().to_string_lossy().into_owned(), dir, usage(&e.path()))
        })
        .collect();
    rows.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| fs::natural(&a.0, &b.0)));

    let total: u64 = rows.iter().map(|r| r.2).sum();
    let largest = rows.first().map_or(1, |r| r.2.max(1));
    let (bold, subtle, reset) = (ansi::BOLD, ansi::subtle(), ansi::RESET);
    writeln!(
        out,
        "  {bold}{}{reset}  {subtle}{} on disk{reset}",
        fs::pretty(root),
        fmt::size(total)
    )?;

    let longest = rows.iter().map(|r| r.0.width() + 1).max().unwrap_or(8);
    let name_w = longest.clamp(8, usize::from(cols).saturating_sub(BAR + 22).max(12));
    for (name, dir, bytes) in &rows {
        let label = fmt::ellipsize(&format!("{name}{}", if *dir { "/" } else { "" }), name_w);
        let pad = name_w.saturating_sub(label.width());
        let style = if *dir { ansi::folder() } else { String::new() };
        let share = if total > 0 { *bytes as f64 / total as f64 * 100.0 } else { 0.0 };
        writeln!(
            out,
            "  {style}{label}{reset}{:pad$}  {}{}{reset}  {:>8}  {subtle}{share:>3.0}%{reset}",
            "",
            ansi::accent(),
            fmt::bar(*bytes as f64 / largest as f64, BAR),
            fmt::size(*bytes),
        )?;
    }
    Ok(())
}

/// Disk usage like `du`: allocated blocks, symlinks not followed.
fn usage(path: &Path) -> u64 {
    let Ok(meta) = path.symlink_metadata() else { return 0 };
    let own = meta.blocks() * 512;
    if !meta.is_dir() {
        return own;
    }
    let children: Vec<PathBuf> = match std::fs::read_dir(path) {
        Ok(entries) => entries.flatten().map(|e| e.path()).collect(),
        Err(_) => return own,
    };
    own + children.par_iter().map(|c| usage(c)).sum::<u64>()
}
