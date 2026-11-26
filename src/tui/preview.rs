use std::fs::File;
use std::io::Read;
use std::path::PathBuf;

use std::collections::BTreeMap;

use crate::fs::{self, Entry, Kind, Order, SortKey, archive};
use crate::render::highlight::Highlighter;
use crate::ui::fmt;
use crate::ui::theme::{self, ansi};

/// Text shown in the preview pane, rebuilt only when the target changes.
#[derive(Default)]
pub struct Previews {
    key: Option<(PathBuf, u16, u16, bool)>,
    lines: Vec<String>,
}

impl Previews {
    pub fn lines(&mut self, entry: &Entry, width: u16, height: u16, hidden: bool) -> &[String] {
        let key = (entry.path.clone(), width, height, hidden);
        if self.key.as_ref() != Some(&key) {
            self.lines = match entry.kind() {
                Kind::Folder => folder(entry, width.into(), height.into(), hidden),
                Kind::Archive => archive(entry, width.into(), height.into()),
                _ => text(entry, width.into(), height.into()),
            };
            self.key = Some(key);
        }
        &self.lines
    }

    pub fn invalidate(&mut self) {
        self.key = None;
    }
}

pub fn is_textual(entry: &Entry) -> bool {
    matches!(entry.kind(), Kind::Folder | Kind::Code | Kind::Prose | Kind::Empty)
        || archive::is_archive(&entry.path)
}

fn text(entry: &Entry, width: usize, height: usize) -> Vec<String> {
    let mut buf = Vec::with_capacity(16 << 10);
    if File::open(&entry.path).and_then(|f| f.take(128 << 10).read_to_end(&mut buf)).is_err() {
        return vec![format!("{}cannot read{}", ansi::DIM, ansi::RESET)];
    }
    let text = String::from_utf8_lossy(&buf);
    let muted = ansi::fg(theme::get().muted);
    let number_w = height.to_string().len();
    let mut hl = Highlighter::new(&entry.path, &text);
    text.lines()
        .take(height)
        .enumerate()
        .map(|(i, line)| {
            let (code, _) = hl.cut(line, width.saturating_sub(number_w + 2));
            format!("{muted}{:>number_w$}{}  {code}{}", i + 1, ansi::RESET, ansi::RESET)
        })
        .collect()
}

fn folder(entry: &Entry, width: usize, height: usize, hidden: bool) -> Vec<String> {
    let Ok(mut children) = fs::list(&entry.path, hidden) else {
        return vec![format!("{}no access{}", ansi::DIM, ansi::RESET)];
    };
    if children.is_empty() {
        return vec![format!("{}empty folder{}", ansi::subtle(), ansi::RESET)];
    }
    Order { key: SortKey::Name, reverse: false }.sort(&mut children);
    let more = children.len().saturating_sub(height);
    let mut lines: Vec<String> = children
        .iter()
        .take(if more > 0 { height - 1 } else { height })
        .map(|child| {
            let icon = if child.is_dir() { "▸" } else { " " };
            let name = fmt::ellipsize(&child.name, width.saturating_sub(2));
            format!("{}{icon} {}{name}{}", ansi::subtle(), fmt::name_style(child), ansi::RESET)
        })
        .collect();
    if more > 0 {
        lines.push(format!("{}  … {more} more{}", ansi::subtle(), ansi::RESET));
    }
    lines
}

/// What's inside, top level first, without unpacking anything.
fn archive(entry: &Entry, width: usize, height: usize) -> Vec<String> {
    let (subtle, reset) = (ansi::subtle(), ansi::RESET);
    let items = match archive::list(&entry.path, 50_000) {
        Ok(items) if !items.is_empty() => items,
        Ok(_) => return vec![format!("{subtle}empty archive{reset}")],
        Err(e) => return vec![format!("{subtle}can't read archive: {e}{reset}")],
    };
    let files = items.iter().filter(|i| !i.dir).count();
    let bytes: u64 = items.iter().map(|i| i.size).sum();

    // A lone top folder ("project-1.0/") is the common case: look inside it.
    let tops = |strip: &str| -> BTreeMap<String, (bool, u64, usize)> {
        let mut tops = BTreeMap::new();
        for item in &items {
            let rest = item.path.strip_prefix(strip).unwrap_or(&item.path).trim_start_matches("./");
            let (head, nested) = match rest.split_once('/') {
                Some((head, tail)) => (head, !tail.is_empty()),
                None if !rest.is_empty() => (rest, false),
                None => continue,
            };
            let slot = tops.entry(head.to_owned()).or_insert((false, 0, 0));
            slot.0 |= nested || item.dir;
            slot.1 += item.size;
            slot.2 += usize::from(nested);
        }
        tops
    };
    let mut prefix = String::new();
    let mut level = tops("");
    if level.len() == 1
        && let Some((name, (true, _, _))) = level.iter().next()
    {
        prefix = format!("{name}/");
        level = tops(&prefix);
    }

    let mut lines = vec![
        format!("{subtle}{} · {} unpacked{reset}", fmt::count(files, "file"), fmt::size(bytes)),
        if prefix.is_empty() { String::new() } else { format!("{subtle}in {prefix}{reset}") },
    ];
    let mut rows: Vec<_> = level.into_iter().collect();
    rows.sort_by(|(a, (da, ..)), (b, (db, ..))| db.cmp(da).then_with(|| fs::natural(a, b)));
    let room = height.saturating_sub(lines.len());
    let more = rows.len().saturating_sub(room);
    let folder = ansi::folder();
    for (name, (dir, size, count)) in rows.iter().take(if more > 0 { room - 1 } else { room }) {
        let meta = if *dir { fmt::count(*count, "item") } else { fmt::size(*size) };
        let name = fmt::ellipsize(name, width.saturating_sub(meta.len() + 4));
        let gap = width.saturating_sub(name.chars().count() + meta.len() + 3);
        let (icon, style) = if *dir { ("▸", folder.as_str()) } else { (" ", "") };
        lines.push(format!(
            "{subtle}{icon}{reset} {style}{name}{reset}{:gap$}{subtle}{meta}{reset}",
            ""
        ));
    }
    if more > 0 {
        lines.push(format!("{subtle}  … {more} more{reset}"));
    }
    lines
}
