use std::fs::File;
use std::io::{self, Read, Write};
use std::path::PathBuf;

use super::{Ctx, look, summary};
use crate::cli::Paging;
use crate::fs::git::{self, Mark};
use crate::fs::{self, Entry, Kind};
use crate::render::highlight::Highlighter;
use crate::ui::fmt;
use crate::ui::theme::{self, ansi};
use crate::viewer;

/// `bat`, but images, PDFs and videos are shown rather than dumped.
pub fn paths(paths: &[PathBuf], ctx: &Ctx, paging: Paging) -> io::Result<bool> {
    let mut ok = true;
    let entries: Vec<Entry> = paths
        .iter()
        .filter_map(|path| match path.metadata() {
            Ok(_) => Some(Entry::new(path.clone(), name(path))),
            Err(e) => {
                eprintln!("eyo: {}: {e}", path.display());
                ok = false;
                None
            }
        })
        .collect();

    let mut stdout = io::stdout().lock();
    if !ctx.tty {
        for entry in &entries {
            io::copy(&mut File::open(&entry.path)?, &mut stdout)?;
        }
        return Ok(ok);
    }

    // One video or PDF: played or read full screen right here, as in `eyo open`.
    if let [entry] = entries.as_slice() {
        let medium = ctx.thumbs.medium;
        if entry.kind() == Kind::Video && crate::video::plays(medium) {
            crate::video::run(&mut crate::term::Screen::enter()?, &entry.path, medium)?;
            return Ok(ok);
        }
        if entry.kind() == Kind::Pdf && crate::media::shows(entry, medium) {
            crate::media::run(&mut crate::term::Screen::enter()?, &entries, 0, medium)?;
            return Ok(ok);
        }
    }

    if entries.iter().all(is_text) {
        let rows = usize::from(ctx.geo.rows);
        let lines: usize =
            entries.iter().map(|e| line_count(e, rows)).sum::<usize>() + 3 * entries.len();
        let open = match paging {
            Paging::Always => true,
            Paging::Never => false,
            Paging::Auto => lines > usize::from(ctx.geo.rows),
        };
        if open {
            viewer::open(&entries)?;
        } else {
            for entry in &entries {
                text(&mut stdout, entry, ctx.geo.cols.into())?;
            }
        }
    } else {
        for entry in &entries {
            if is_text(entry) {
                text(&mut stdout, entry, ctx.geo.cols.into())?;
            } else if fs::archive::is_archive(&entry.path) {
                contents(&mut stdout, entry, ctx.geo.cols.into())?;
            } else {
                look::show(&mut stdout, entry, ctx)?;
            }
        }
    }
    Ok(ok)
}

/// What an archive holds, as an indented tree, without extracting it.
fn contents(out: &mut impl Write, entry: &Entry, cols: usize) -> io::Result<()> {
    const LIMIT: usize = 400;
    let (bold, subtle, reset) = (ansi::BOLD, ansi::subtle(), ansi::RESET);
    let items = match fs::archive::list(&entry.path, LIMIT + 1) {
        Ok(items) => items,
        Err(e) => {
            return writeln!(out, "  {bold}{}{reset}  {subtle}can't read: {e}{reset}", entry.name);
        }
    };
    let files = items.iter().filter(|i| !i.dir).count();
    let total: u64 = items.iter().map(|i| i.size).sum();
    writeln!(
        out,
        "  {bold}{}{reset}  {subtle}{} · {} unpacked · eyo open to browse{reset}",
        entry.name,
        fmt::count(files, "file"),
        fmt::size(total)
    )?;
    for item in items.iter().take(LIMIT) {
        let path = item.path.trim_end_matches('/');
        let depth = path.matches('/').count();
        let name = path.rsplit('/').next().unwrap_or(path);
        let indent = "  ".repeat(depth + 2);
        let (style, size) = if item.dir {
            (ansi::folder(), String::new())
        } else {
            (String::new(), fmt::size(item.size))
        };
        let room = cols.saturating_sub(indent.len() + size.len() + 4);
        let name = fmt::ellipsize(name, room);
        let pad = room.saturating_sub(unicode_width::UnicodeWidthStr::width(name.as_str()));
        writeln!(out, "{indent}{style}{name}{reset}{:pad$}  {subtle}{size}{reset}", "")?;
    }
    if items.len() > LIMIT {
        writeln!(out, "    {subtle}… and more{reset}")?;
    }
    Ok(())
}

pub fn is_text(entry: &Entry) -> bool {
    matches!(entry.kind(), Kind::Code | Kind::Prose | Kind::Empty)
}

fn name(path: &std::path::Path) -> String {
    path.file_name().map_or_else(|| fs::pretty(path), |n| n.to_string_lossy().into_owned())
}

/// Writes a highlighted, numbered, git-marked file; returns rows written.
fn text(out: &mut impl Write, entry: &Entry, width: usize) -> io::Result<usize> {
    let mut bytes = Vec::new();
    File::open(&entry.path)?.read_to_end(&mut bytes)?;
    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<&str> = text.lines().collect();
    let marks = git::marks(&entry.path, lines.len());

    let t = theme::get();
    let (edge, subtle, bold, reset) = (ansi::fg(t.muted), ansi::subtle(), ansi::BOLD, ansi::RESET);
    let number_w = lines.len().to_string().len().max(3);
    let pad = " ".repeat(number_w + 2);
    let code_w = width.saturating_sub(number_w + 5).max(8);

    writeln!(
        out,
        "{pad}{edge}╭─{reset} {bold}{}{reset}  {subtle}{} · {}{reset}",
        entry.name,
        entry.kind_name(),
        summary(entry, false)
    )?;
    let mut rows = 2;
    let mut hl = Highlighter::new(&entry.path, &text);
    for (i, line) in lines.iter().enumerate() {
        let mark = match marks[i] {
            Some(Mark::Added) => format!("{}▎", ansi::fg(t.green)),
            Some(Mark::Modified) => format!("{}▎", ansi::fg(t.yellow)),
            Some(Mark::Removed) => format!("{}▁", ansi::fg(t.red)),
            None => " ".into(),
        };
        for (n, row) in hl.wrapped(line, code_w).iter().enumerate() {
            if n == 0 {
                write!(out, "{edge}{:>number_w$}{reset} {mark}{edge}│{reset} ", i + 1)?;
            } else {
                write!(out, "{pad}{edge}│{reset} ")?;
            }
            writeln!(out, "{row}{reset}")?;
            rows += 1;
        }
    }
    writeln!(out, "{pad}{edge}╰─{reset} {subtle}{}{reset}\n", fmt::count(lines.len(), "line"))?;
    Ok(rows + 1)
}

/// Lines in the file, counting no further than `cap`: enough to decide
/// whether it fits on screen without reading a huge file to the end.
fn line_count(entry: &Entry, cap: usize) -> usize {
    let Ok(mut file) = File::open(&entry.path) else { return 0 };
    let (mut buf, mut lines) = (vec![0u8; 64 << 10], 1);
    while lines <= cap {
        match file.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => lines += buf[..n].iter().filter(|&&c| c == b'\n').count(),
        }
    }
    lines
}
