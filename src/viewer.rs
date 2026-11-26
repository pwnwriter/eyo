use std::fs::File;
use std::io::{self, Read, Write};
use std::time::Duration;

use crossterm::event::{
    self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseEventKind,
};
use unicode_width::UnicodeWidthStr;

use crate::fs::Entry;
use crate::fs::git::{self, Mark};
use crate::render::highlight::Highlighter;
use crate::term::{Geometry, Screen};
use crate::ui::fmt;
use crate::ui::theme::{self, ansi};
use crate::view::summary;

const PAD_X: u16 = 4;
const TOP: u16 = 5;
const CHROME: u16 = 8;

/// A full-screen reader for one or more text files.
pub fn open(entries: &[Entry]) -> io::Result<()> {
    run(&mut Screen::enter()?, entries)
}

pub fn run(screen: &mut Screen, entries: &[Entry]) -> io::Result<()> {
    let mut index = 0;
    let mut doc = Doc::load(&entries[index])?;
    let mut view = View::default();
    loop {
        let geo = Geometry::detect();
        view.draw(&mut screen.out, &mut doc, geo, (index, entries.len()))?;
        screen.out.flush()?;
        let event = event::read()?;
        let step = match event {
            Event::Key(key) if key.kind != KeyEventKind::Release => view.key(key, &mut doc, geo),
            Event::Mouse(m) => match m.kind {
                MouseEventKind::ScrollDown => Step::Scroll(3),
                MouseEventKind::ScrollUp => Step::Scroll(-3),
                _ => Step::Stay,
            },
            Event::Resize(..) => {
                while event::poll(Duration::from_millis(40))?
                    && matches!(event::read()?, Event::Resize(..))
                {}
                doc.rewrap();
                Step::Stay
            }
            _ => Step::Stay,
        };
        match step {
            Step::Quit => return Ok(()),
            Step::Stay => {}
            Step::Scroll(by) => view.scroll = view.scroll.saturating_add_signed(by),
            Step::File(by) => {
                index = (index as isize + by).rem_euclid(entries.len() as isize) as usize;
                doc = Doc::load(&entries[index])?;
                view = View::default();
            }
            Step::Edit => {
                let path = entries[index].path.clone();
                screen.suspend(|| crate::tui::edit(&path))?;
                doc = Doc::load(&entries[index])?;
            }
        }
    }
}

enum Step {
    Stay,
    Quit,
    Scroll(isize),
    File(isize),
    Edit,
}

/// A file and its lazily highlighted, wrapped rows.
struct Doc {
    entry: Entry,
    text: String,
    marks: Vec<Option<Mark>>,
    rows: Rows,
}

#[derive(Default)]
struct Rows {
    width: usize,
    highlighter: Option<Highlighter>,
    /// (source line, ANSI text); the line is set on a line's first row.
    rows: Vec<(Option<usize>, String)>,
    first_row: Vec<usize>,
    lines_done: usize,
}

impl Doc {
    fn load(entry: &Entry) -> io::Result<Self> {
        let mut bytes = Vec::new();
        File::open(&entry.path)?.read_to_end(&mut bytes)?;
        let text = String::from_utf8_lossy(&bytes).into_owned();
        let marks = git::marks(&entry.path, text.lines().count());
        Ok(Self { entry: entry.clone(), text, marks, rows: Rows::default() })
    }

    fn line_count(&self) -> usize {
        self.marks.len()
    }

    fn rewrap(&mut self) {
        self.rows = Rows::default();
    }

    /// Highlight just far enough to have `wanted` rows at `width`.
    fn ensure(&mut self, wanted: usize, width: usize) {
        if self.rows.width != width {
            self.rows = Rows { width, ..Rows::default() };
        }
        let rows = &mut self.rows;
        let hl =
            rows.highlighter.get_or_insert_with(|| Highlighter::new(&self.entry.path, &self.text));
        for (i, line) in self.text.lines().enumerate().skip(rows.lines_done) {
            if rows.rows.len() >= wanted {
                break;
            }
            rows.first_row.push(rows.rows.len());
            for (n, row) in hl.wrapped(line, width).into_iter().enumerate() {
                rows.rows.push(((n == 0).then_some(i), row));
            }
            rows.lines_done = i + 1;
        }
    }

    fn complete(&self) -> bool {
        self.rows.lines_done >= self.line_count()
    }
}

#[derive(Default)]
struct View {
    scroll: usize,
    search: Option<String>,
    query: String,
    matches: Vec<usize>,
    current: usize,
}

impl View {
    fn key(&mut self, key: KeyEvent, doc: &mut Doc, geo: Geometry) -> Step {
        let page = isize::try_from(geo.rows.saturating_sub(CHROME)).unwrap_or(1).max(1);
        if let Some(text) = &mut self.search {
            match key.code {
                KeyCode::Esc => self.search = None,
                KeyCode::Enter => {
                    self.query = self.search.take().unwrap_or_default();
                    self.find(doc);
                    return self.jump(doc, geo);
                }
                KeyCode::Backspace => drop(text.pop()),
                KeyCode::Char(c) => text.push(c),
                _ => {}
            }
            return Step::Stay;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => Step::Quit,
            KeyCode::Char('c') if ctrl => Step::Quit,
            KeyCode::Char('d') if ctrl => Step::Scroll(page / 2),
            KeyCode::Char('u') if ctrl => Step::Scroll(-page / 2),
            KeyCode::Char('j') | KeyCode::Down | KeyCode::Enter => Step::Scroll(1),
            KeyCode::Char('k') | KeyCode::Up => Step::Scroll(-1),
            KeyCode::Char('d') => Step::Scroll(page / 2),
            KeyCode::Char('u') => Step::Scroll(-page / 2),
            KeyCode::Char(' ' | 'f') | KeyCode::PageDown => Step::Scroll(page),
            KeyCode::Char('b') | KeyCode::PageUp => Step::Scroll(-page),
            KeyCode::Char('g') | KeyCode::Home => {
                self.scroll = 0;
                Step::Stay
            }
            KeyCode::Char('G') | KeyCode::End => {
                self.scroll = usize::MAX;
                Step::Stay
            }
            KeyCode::Char('/') => {
                self.search = Some(String::new());
                Step::Stay
            }
            KeyCode::Char('n') if !self.matches.is_empty() => {
                self.current = (self.current + 1) % self.matches.len();
                self.jump(doc, geo)
            }
            KeyCode::Char('N') if !self.matches.is_empty() => {
                self.current = (self.current + self.matches.len() - 1) % self.matches.len();
                self.jump(doc, geo)
            }
            KeyCode::Char('e') => Step::Edit,
            KeyCode::Tab => Step::File(1),
            KeyCode::BackTab => Step::File(-1),
            _ => Step::Stay,
        }
    }

    fn find(&mut self, doc: &Doc) {
        let needle = self.query.to_lowercase();
        self.matches = if needle.is_empty() {
            Vec::new()
        } else {
            doc.text
                .lines()
                .enumerate()
                .filter(|(_, l)| l.to_lowercase().contains(&needle))
                .map(|(i, _)| i)
                .collect()
        };
        self.current = self.matches.iter().position(|&l| l >= self.top_line(doc)).unwrap_or(0);
    }

    fn top_line(&self, doc: &Doc) -> usize {
        doc.rows.rows.iter().take(self.scroll + 1).filter_map(|(l, _)| *l).next_back().unwrap_or(0)
    }

    /// Put the current match a third of the way down the page.
    fn jump(&mut self, doc: &mut Doc, geo: Geometry) -> Step {
        let Some(&line) = self.matches.get(self.current) else { return Step::Stay };
        let width = code_width(doc, geo);
        while doc.rows.first_row.len() <= line && !doc.complete() {
            doc.ensure(doc.rows.rows.len() + 512, width);
        }
        let row = doc.rows.first_row.get(line).copied().unwrap_or(0);
        self.scroll = row.saturating_sub(usize::from(geo.rows.saturating_sub(CHROME) / 3));
        Step::Stay
    }

    fn draw(
        &mut self,
        out: &mut impl Write,
        doc: &mut Doc,
        geo: Geometry,
        (index, files): (usize, usize),
    ) -> io::Result<()> {
        let (w, h) = (geo.cols, geo.rows);
        let height = usize::from(h.saturating_sub(CHROME)).max(1);
        let width = code_width(doc, geo);
        if self.scroll == usize::MAX {
            doc.ensure(usize::MAX, width);
        } else {
            doc.ensure(self.scroll + height, width);
        }
        let total = doc.rows.rows.len();
        if doc.complete() {
            self.scroll = self.scroll.min(total.saturating_sub(height));
        }

        let t = theme::get();
        let (bold, subtle, muted, accent, reset) =
            (ansi::BOLD, ansi::subtle(), ansi::fg(t.muted), ansi::accent(), ansi::RESET);
        let left = PAD_X + 1;
        let rule = "─".repeat(usize::from(w.saturating_sub(PAD_X * 2)));
        let number_w = number_width(doc);
        let lines = doc.line_count();

        write!(out, "\x1b[?2026h\x1b[H\x1b[2J")?;
        crate::term::kitty::clear(out)?;
        let meta = format!(
            "{} · {} · {}",
            doc.entry.kind_name(),
            summary(&doc.entry, false),
            fmt::count(lines, "line")
        );
        write!(out, "\x1b[2;{left}H{bold}{}{reset}   {subtle}{meta}{reset}", doc.entry.name)?;
        if files > 1 {
            let tag = format!("{} of {files}", index + 1);
            write!(
                out,
                "\x1b[2;{}H{subtle}{tag}{reset}",
                w.saturating_sub(PAD_X + tag.width() as u16) + 1
            )?;
        }
        write!(out, "\x1b[3;{left}H{muted}{rule}{reset}")?;

        let matching: std::collections::HashSet<usize> = self.matches.iter().copied().collect();
        for (r, (line, text)) in doc.rows.rows.iter().skip(self.scroll).take(height).enumerate() {
            let row = TOP + r as u16;
            write!(out, "\x1b[{row};{left}H")?;
            match line {
                Some(i) => {
                    let number = if matching.contains(i) {
                        format!("{accent}{bold}")
                    } else {
                        muted.clone()
                    };
                    let mark = match doc.marks.get(*i).copied().flatten() {
                        Some(Mark::Added) => format!("{}▎", ansi::fg(t.green)),
                        Some(Mark::Modified) => format!("{}▎", ansi::fg(t.yellow)),
                        Some(Mark::Removed) => format!("{}▁", ansi::fg(t.red)),
                        None => " ".into(),
                    };
                    write!(
                        out,
                        "{number}{:>number_w$}{reset} {mark}{reset}   {text}{reset}",
                        i + 1
                    )?;
                }
                None => write!(out, "{:number_w$}     {text}{reset}", "")?,
            }
        }

        write!(out, "\x1b[{};{left}H{muted}{rule}{reset}", h.saturating_sub(2))?;
        let footer_row = h.saturating_sub(1);
        if let Some(text) = &self.search {
            write!(out, "\x1b[{footer_row};{left}H{accent}/{reset}{text}█")?;
        } else {
            let hints = "j k scroll · space page · / search · e edit · q close";
            let hints = if files > 1 { format!("{hints} · tab next file") } else { hints.into() };
            write!(out, "\x1b[{footer_row};{left}H{subtle}{hints}{reset}")?;
        }
        let first = self.top_line(doc) + 1;
        let shown_last = doc
            .rows
            .rows
            .iter()
            .skip(self.scroll)
            .take(height)
            .filter_map(|(l, _)| *l)
            .next_back()
            .map_or(first, |l| l + 1);
        let mut position = format!("{first}–{shown_last} of {lines}");
        if !self.matches.is_empty() {
            position = format!("match {} of {} · {position}", self.current + 1, self.matches.len());
        }
        write!(
            out,
            "\x1b[{footer_row};{}H{subtle}{position}{reset}",
            w.saturating_sub(PAD_X + position.width() as u16) + 1
        )?;
        out.write_all(b"\x1b[?2026l")
    }
}

fn number_width(doc: &Doc) -> usize {
    doc.line_count().to_string().len().max(3)
}

fn code_width(doc: &Doc, geo: Geometry) -> usize {
    usize::from(geo.cols.saturating_sub(PAD_X * 2)).saturating_sub(number_width(doc) + 5).max(10)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn visible(s: &str) -> String {
        let mut out = String::new();
        let mut chars = s.chars();
        while let Some(c) = chars.next() {
            if c == '\x1b' {
                chars.by_ref().find(|c| c.is_ascii_alphabetic());
            } else {
                out.push(c);
            }
        }
        out
    }

    #[test]
    fn renders_padded_frame() {
        let path = std::path::PathBuf::from("Cargo.toml");
        let entry = Entry::new(path, "Cargo.toml".into());
        let mut doc = Doc::load(&entry).unwrap();
        let mut view = View::default();
        let geo = Geometry { cols: 60, rows: 20, cell_w: 10, cell_h: 20 };
        let mut out = Vec::new();
        view.draw(&mut out, &mut doc, geo, (0, 1)).unwrap();
        let screen = String::from_utf8(out).unwrap();
        assert!(screen.contains("\x1b[2;5H\x1b[1mCargo.toml"), "title sits inside the padding");
        assert!(visible(&screen).contains("[package]"));
        assert!(screen.contains(&format!("of {}", doc.line_count())));
        assert!(
            doc.rows.rows.len() >= usize::from(geo.rows - CHROME),
            "only the visible part is highlighted"
        );
        assert!(!doc.complete() || doc.line_count() < 12);

        view.key(KeyEvent::from(KeyCode::Char('G')), &mut doc, geo);
        view.draw(&mut Vec::new(), &mut doc, geo, (0, 1)).unwrap();
        assert!(doc.complete());
    }
}
