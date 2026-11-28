pub mod cat;
pub mod du;
pub mod grid;
pub mod hex;
pub mod json;
pub mod list;
pub mod look;
mod plain;
pub mod stats;
mod thumb;
pub mod tree;

use std::io::{self, Write};
use std::path::PathBuf;

use unicode_width::UnicodeWidthStr;

use crate::fs::{Entry, Group, Kind};
use crate::term::Geometry;
use crate::ui::{ansi, fmt};

pub use thumb::{Medium, Pixels, Thumbs};

pub const MARGIN: u16 = 2;

pub struct Ctx {
    pub geo: Geometry,
    pub thumbs: Thumbs,
    pub all: bool,
    pub tty: bool,
}

#[derive(Debug, Clone, Copy)]
pub enum Layout {
    Icons(u16),
    List,
    Plain,
}

pub fn groups(
    out: &mut impl Write,
    groups: Vec<Group>,
    layout: Layout,
    by_kind: bool,
    ctx: &Ctx,
) -> io::Result<()> {
    if let Layout::Plain = layout {
        return plain::groups(out, &groups, ctx);
    }
    // Like ls: a heading only when several folders are listed.
    let many = groups.len() > 1;
    for (i, group) in groups.into_iter().enumerate() {
        if i > 0 {
            writeln!(out)?;
        }
        if many {
            header(out, &group)?;
        }
        let sections = if by_kind { sections(group.entries) } else { vec![("", group.entries)] };
        for (label, entries) in &sections {
            if !label.is_empty() {
                let (accent, subtle, reset) = (ansi::accent(), ansi::subtle(), ansi::RESET);
                writeln!(out, "  {accent}{label}{reset}  {subtle}{}{reset}", entries.len())?;
            }
            if entries.is_empty() {
                writeln!(out, "  {}empty{}", ansi::DIM, ansi::RESET)?;
                continue;
            }
            match layout {
                Layout::Icons(cols) => grid::show(out, entries, cols, ctx)?,
                Layout::List => list::show(out, entries, ctx)?,
                Layout::Plain => unreachable!(),
            }
        }
    }
    Ok(())
}

fn header(out: &mut impl Write, group: &Group) -> io::Result<()> {
    let (dirs, files): (Vec<&Entry>, Vec<&Entry>) = group.entries.iter().partition(|e| e.is_dir());
    let bytes: u64 = files.iter().map(|e| e.len()).sum();
    let stats: Vec<String> = [
        (!dirs.is_empty()).then(|| fmt::count(dirs.len(), "folder")),
        (!files.is_empty()).then(|| fmt::count(files.len(), "file")),
        (!files.is_empty()).then(|| fmt::size(bytes)),
    ]
    .into_iter()
    .flatten()
    .collect();
    let (bold, subtle, reset) = (ansi::BOLD, ansi::subtle(), ansi::RESET);
    writeln!(out, "  {bold}{}{reset}  {subtle}{}{reset}", group.title(), stats.join(" · "))
}

/// Finder's "Use Groups": sections by kind, order kept within each.
fn sections(entries: Vec<Entry>) -> Vec<(&'static str, Vec<Entry>)> {
    let mut sections: Vec<((u8, &'static str), Vec<Entry>)> = Vec::new();
    for entry in entries {
        let key = entry.kind().group();
        match sections.iter_mut().find(|(k, _)| *k == key) {
            Some((_, items)) => items.push(entry),
            None => sections.push((key, vec![entry])),
        }
    }
    sections.sort_by_key(|((rank, _), _)| *rank);
    sections.into_iter().map(|((_, label), items)| (label, items)).collect()
}

/// Everything a view needs to draw one entry, gathered off the main thread.
struct Item {
    pixels: Pixels,
    path: PathBuf,
    name: String,
    style: String,
    tags: Vec<String>,
    summary: String,
}

impl Item {
    fn new(entry: &Entry, ctx: &Ctx, px: (u32, u32)) -> Self {
        Self {
            pixels: ctx.thumbs.get(entry, px),
            path: entry.path.clone(),
            name: entry.name.clone(),
            style: fmt::name_style(entry),
            tags: entry.tags(),
            summary: summary(entry, ctx.all),
        }
    }

    /// Tag dots plus styled name, fitted to `width`; returns its visible width.
    fn label(&self, width: usize, after: &str) -> (String, usize) {
        let (dots, dots_w) = fmt::tag_dots(&self.tags, after);
        let name = fmt::ellipsize(&self.name, width.saturating_sub(dots_w));
        let w = dots_w + name.width();
        (format!("{dots}{}{}{after}", self.style, fmt::link(&self.path, &name)), w)
    }
}

/// Item count for folders, size for files.
pub fn summary(entry: &Entry, all: bool) -> String {
    let link = if entry.symlink { "↗ " } else { "" };
    let body = match entry.kind() {
        Kind::Missing => "broken alias".into(),
        Kind::Folder => match entry.item_count(all) {
            Some(0) => "empty".into(),
            Some(n) => fmt::count(n, "item"),
            None => "no access".into(),
        },
        _ => fmt::size(entry.len()),
    };
    format!("{link}{body}")
}
