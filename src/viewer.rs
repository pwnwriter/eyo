use std::fs::File;
use std::io::{self, Read, Write};
use std::time::Duration;

use crossterm::event::{
    self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent,
    MouseEventKind,
};
use unicode_width::UnicodeWidthStr;

use crate::fs::Entry;
use crate::fs::git::{self, Mark};
use crate::render::highlight::Highlighter;
use crate::term::{Geometry, Screen};
use crate::ui::button::{self, Look};
use crate::ui::theme::{self, ansi};
use crate::ui::{fmt, motion};
use crate::view::summary;

const PAD_X: u16 = 4;
const TOP: u16 = 5;
const CHROME: u16 = 8;
/// The most of one file the reader holds.
const MAX_BYTES: u64 = 64 << 20;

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
        // A scroll still gliding draws again soon.
        if view.gliding() && !event::poll(motion::FRAME)? {
            continue;
        }
        // Dragging past the top or bottom keeps scrolling while the mouse rests there.
        if let Some(edge) = view.drag.filter(|&e| e != 0)
            && !event::poll(Duration::from_millis(35))?
        {
            view.scroll = view.scroll.saturating_add_signed(edge);
            continue;
        }
        // A moving pointer only redraws when it crosses a button.
        let event = loop {
            let event = event::read()?;
            match event {
                Event::Mouse(m) if m.kind == MouseEventKind::Moved => {
                    if view.point(m.row, m.column) || view.gliding() {
                        break event;
                    }
                }
                _ => break event,
            }
        };
        let step = match event {
            Event::Key(key) if key.kind != KeyEventKind::Release => {
                view.notice = None;
                view.key(key, &mut doc, geo)
            }
            Event::Mouse(m) => view.mouse(m, &doc, geo),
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
            Step::Copy(text) => {
                screen.out.write_all(crate::tui::clipboard(&text).as_bytes())?;
                let n = text.lines().count().max(1);
                view.notice = Some(format!("copied {}", fmt::count(n, "line")));
            }
            Step::File(by) => {
                index = (index as isize + by).rem_euclid(entries.len() as isize) as usize;
                doc = Doc::load(&entries[index])?;
                view = View::default();
            }
            Step::Edit(line) => {
                let path = entries[index].path.clone();
                screen.suspend(|| crate::tui::edit(&path, Some(line)))?;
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
    /// Open the file in the editor at this 1-based line.
    Edit(usize),
    /// Put this on the clipboard.
    Copy(String),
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
        // A multi-gigabyte log should open, not exhaust memory: read the head.
        let mut bytes = Vec::new();
        File::open(&entry.path)?.take(MAX_BYTES).read_to_end(&mut bytes)?;
        let text = match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
        };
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
    /// Selected source lines: where it started, where it ends now.
    sel: Option<(usize, usize)>,
    /// While dragging: -1 or 1 when past the top or bottom edge, else 0.
    drag: Option<isize>,
    dragged: bool,
    /// The line a press landed on, and the selection before it: released
    /// without moving, the press was a tap.
    pressed: Option<(usize, Option<(usize, usize)>)>,
    notice: Option<String>,
    /// Just the text: no numbers, marks or margins, so the terminal's own
    /// selection (a long press on a phone) copies nothing else.
    plain: bool,
    /// Footer buttons from the last frame: (row, from, to, what).
    taps: Vec<(u16, u16, u16, Tap)>,
    /// The pointer (0-based): the button under it lights up.
    hover: Option<(u16, u16)>,
    /// The scroll position on screen, gliding towards `scroll`.
    glide: Option<f32>,
    drawn: Option<std::time::Instant>,
    /// While drawing: the real scroll, put back afterwards.
    target: Option<usize>,
}

/// A footer button.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Tap {
    CopyAll,
    CopySelection,
    Clear,
    Plain,
    Edit,
}

impl View {
    /// Note where the pointer is; true when it moved onto or off a button.
    fn point(&mut self, row: u16, col: u16) -> bool {
        let hot = |v: &Self| v.taps.iter().position(|&(r, a, b, _)| button::over(v.hover, r, a, b));
        let before = hot(self);
        self.hover = Some((row, col));
        before != hot(self)
    }

    /// A drag selects lines and copies them on release. Taps work too, for
    /// phones, where a finger drag scrolls: tap a line, tap another to select
    /// everything between, tap inside the selection to clear it, then Copy.
    /// What is copied is the source text, without numbers or marks.
    fn mouse(&mut self, m: MouseEvent, doc: &Doc, geo: Geometry) -> Step {
        let height = content_height(geo);
        let r = m.row as isize + 1 - TOP as isize;
        let edge = if r < 0 { -1 } else { isize::from(r >= height as isize) };
        let line = self.line_at(doc, r.clamp(0, height as isize - 1) as usize);
        if m.kind == MouseEventKind::Down(MouseButton::Left)
            && let Some(&(.., tap)) = self
                .taps
                .iter()
                .find(|(row, a, b, _)| *row == m.row && (*a..*b).contains(&m.column))
        {
            self.notice = None;
            return match tap {
                Tap::CopyAll => Step::Copy(doc.text.clone()),
                Tap::CopySelection => self.copy(doc),
                Tap::Clear => {
                    self.sel = None;
                    Step::Stay
                }
                Tap::Edit => Step::Edit(self.reading(doc)),
                Tap::Plain => {
                    self.plain = !self.plain;
                    Step::Stay
                }
            };
        }
        match m.kind {
            MouseEventKind::ScrollDown => Step::Scroll(3),
            MouseEventKind::ScrollUp => Step::Scroll(-3),
            MouseEventKind::Down(MouseButton::Left) if edge == 0 => {
                self.notice = None;
                match (line, self.sel) {
                    (Some(l), Some((a, _))) if m.modifiers.contains(KeyModifiers::SHIFT) => {
                        self.sel = Some((a, l));
                        return self.copy(doc);
                    }
                    (Some(l), before) => {
                        self.pressed = Some((l, before));
                        self.sel = Some((l, l));
                        self.drag = Some(0);
                        self.dragged = false;
                    }
                    (None, _) => self.sel = None,
                }
                Step::Stay
            }
            MouseEventKind::Drag(MouseButton::Left) if self.drag.is_some() => {
                self.drag = Some(edge);
                if let (Some(l), Some((a, head))) = (line, &mut self.sel) {
                    *head = l;
                    self.dragged |= l != *a;
                }
                Step::Stay
            }
            MouseEventKind::Up(MouseButton::Left) if self.drag.take().is_some() => {
                let pressed = self.pressed.take();
                if self.dragged {
                    return self.copy(doc);
                }
                // A tap: extend from the selection's anchor, or clear it when
                // the tap lands inside.
                if let Some((l, Some((a, b)))) = pressed {
                    self.sel = if (a.min(b)..=a.max(b)).contains(&l) { None } else { Some((a, l)) };
                }
                Step::Stay
            }
            _ => Step::Stay,
        }
    }

    fn copy(&self, doc: &Doc) -> Step {
        let Some((a, b)) = self.sel else { return Step::Stay };
        let (lo, hi) = (a.min(b), a.max(b));
        Step::Copy(doc.text.lines().skip(lo).take(hi - lo + 1).collect::<Vec<_>>().join("\n"))
    }

    /// The source line shown on content row `r`, counting wrapped rows.
    fn line_at(&self, doc: &Doc, r: usize) -> Option<usize> {
        let rows = &doc.rows.rows;
        let idx = (self.scroll + r).min(rows.len().checked_sub(1)?);
        rows[..=idx].iter().rev().find_map(|(l, _)| *l)
    }

    /// Grow the selection by a line with J and K (shift-arrows too).
    fn extend(&mut self, doc: &Doc, geo: Geometry, by: isize) -> Step {
        let last = doc.line_count().saturating_sub(1);
        let (a, head) = self.sel.unwrap_or_else(|| {
            let top = self.top_line(doc);
            (top, top)
        });
        let head = head.saturating_add_signed(by).min(last);
        self.sel = Some((a, head));
        if head < self.top_line(doc) {
            Step::Scroll(-1)
        } else if self.line_at(doc, content_height(geo) - 1).is_some_and(|l| head > l) {
            Step::Scroll(1)
        } else {
            Step::Stay
        }
    }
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
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        match key.code {
            KeyCode::Esc if self.sel.is_some() => {
                self.sel = None;
                Step::Stay
            }
            KeyCode::Char('y') | KeyCode::Char('c') if !ctrl && self.sel.is_some() => {
                self.copy(doc)
            }
            KeyCode::Char('Y') => Step::Copy(doc.text.clone()),
            KeyCode::Char('#') => {
                self.plain = !self.plain;
                Step::Stay
            }
            KeyCode::Char('J') => self.extend(doc, geo, 1),
            KeyCode::Char('K') => self.extend(doc, geo, -1),
            KeyCode::Down if shift => self.extend(doc, geo, 1),
            KeyCode::Up if shift => self.extend(doc, geo, -1),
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
            KeyCode::Char('e' | 'o') => Step::Edit(self.reading(doc)),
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

    /// The line the editor should open at: the selection's first line, or
    /// the top of the screen.
    fn reading(&self, doc: &Doc) -> usize {
        self.sel.map_or_else(|| self.top_line(doc), |(a, b)| a.min(b)) + 1
    }

    fn top_line(&self, doc: &Doc) -> usize {
        doc.rows.rows.iter().take(self.scroll + 1).filter_map(|(l, _)| *l).next_back().unwrap_or(0)
    }

    /// Put the current match a third of the way down the page.
    fn jump(&mut self, doc: &mut Doc, geo: Geometry) -> Step {
        let Some(&line) = self.matches.get(self.current) else { return Step::Stay };
        let width = code_width(doc, geo, self.plain);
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
        files: (usize, usize),
    ) -> io::Result<()> {
        let result = self.paint(out, doc, geo, files);
        if let Some(target) = self.target.take() {
            self.scroll = target;
        }
        result
    }

    /// Still on its way to where it was scrolled.
    fn gliding(&self) -> bool {
        self.glide.is_some_and(|g| (g - self.scroll as f32).abs() >= 0.5)
    }

    /// Where to draw from this frame: a jump glides there instead of
    /// cutting, and a far one starts two screens short.
    fn glided(&mut self, target: usize, height: usize) -> usize {
        let now = std::time::Instant::now();
        let dt = self.drawn.map_or(motion::FRAME, |d| (now - d).min(motion::FRAME * 2));
        self.drawn = Some(now);
        let goal = target as f32;
        let mut at = match self.glide {
            Some(g) if motion::enabled() => g,
            _ => goal,
        };
        let far = height as f32 * 2.0;
        if (goal - at).abs() > far {
            at = goal - far.copysign(goal - at);
        }
        at += (goal - at) * motion::glide(dt, 16.0);
        if (goal - at).abs() < 0.5 {
            at = goal;
        }
        self.glide = Some(at);
        at.round() as usize
    }

    fn paint(
        &mut self,
        out: &mut impl Write,
        doc: &mut Doc,
        geo: Geometry,
        (index, files): (usize, usize),
    ) -> io::Result<()> {
        let (w, h) = (geo.cols, geo.rows);
        let height = usize::from(h.saturating_sub(CHROME)).max(1);
        let width = code_width(doc, geo, self.plain);
        if self.scroll == usize::MAX {
            doc.ensure(usize::MAX, width);
        } else {
            doc.ensure(self.scroll + height, width);
        }
        let total = doc.rows.rows.len();
        if doc.complete() {
            self.scroll = self.scroll.min(total.saturating_sub(height));
        }
        if self.scroll != usize::MAX {
            let target = self.scroll;
            self.scroll = self.glided(target, height);
            self.target = Some(target);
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
        let mut meta = format!(
            "{} · {} · {}",
            doc.entry.kind_name(),
            summary(&doc.entry, false),
            fmt::count(lines, "line")
        );
        if doc.entry.len() > MAX_BYTES {
            meta += &format!(" · showing the first {}", fmt::size(MAX_BYTES));
        }
        // Clip the details to the row, so a phone doesn't wrap them onto the rule.
        let tag = if files > 1 { format!("{} of {files}", index + 1) } else { String::new() };
        let room = usize::from(w.saturating_sub(PAD_X * 2))
            .saturating_sub(doc.entry.name.width() + 3 + tag.width() + 2);
        let meta = if room > 4 { fmt::ellipsize(&meta, room) } else { String::new() };
        let name = fmt::ellipsize(&doc.entry.name, usize::from(w.saturating_sub(PAD_X * 2)));
        write!(out, "\x1b[2;{left}H{bold}{name}{reset}   {subtle}{meta}{reset}")?;
        if files > 1 {
            write!(
                out,
                "\x1b[2;{}H{subtle}{tag}{reset}",
                w.saturating_sub(PAD_X + tag.width() as u16) + 1
            )?;
        }
        write!(out, "\x1b[3;{left}H{muted}{rule}{reset}")?;

        // Past an edge mid-drag, the selection follows the scroll.
        if let (Some(edge @ (-1 | 1)), Some((_, head))) = (self.drag, self.sel)
            && let Some(l) = self.line_at(doc, if edge < 0 { 0 } else { height - 1 })
        {
            self.sel = Some((self.sel.map_or(l, |s| s.0), l));
            self.dragged |= l != head || self.dragged;
        }
        let selected = self.sel.map(|(a, b)| a.min(b)..=a.max(b));
        let bg = ansi::selection();
        let full = number_w + 5 + width;

        let matching: std::collections::HashSet<usize> = self.matches.iter().copied().collect();
        let mut current = self.line_at(doc, 0);
        for (r, (line, text)) in doc.rows.rows.iter().skip(self.scroll).take(height).enumerate() {
            let row = TOP + r as u16;
            current = line.or(current);
            if self.plain {
                // From the first column with nothing beside it: whatever the
                // terminal selects is the file's text.
                let on =
                    matches!((&selected, current), (Some(range), Some(l)) if range.contains(&l));
                let tint = if on { bg.as_str() } else { "" };
                let body = if on {
                    text.replace(reset, &format!("{reset}{bg}"))
                        .replace("\x1b[0;", &format!("{reset}{bg}\x1b["))
                } else {
                    text.clone()
                };
                write!(out, "\x1b[{row};1H{tint}{body}{reset}")?;
                continue;
            }
            write!(out, "\x1b[{row};{left}H")?;
            if let (Some(range), Some(l)) = (&selected, current)
                && range.contains(&l)
            {
                let number = line.map_or_else(String::new, |i| (i + 1).to_string());
                // Tokens open with a full reset (`\x1b[0;…m`); put the tint back after each.
                let body = text
                    .replace(reset, &format!("{reset}{bg}"))
                    .replace("\x1b[0;", &format!("{reset}{bg}\x1b["));
                let pad = full.saturating_sub(number_w + 5 + fmt::visible_width(text));
                write!(
                    out,
                    "{bg}{accent}{number:>number_w$}{reset}{bg} {accent}▌{reset}{bg}   {body}{}{reset}",
                    " ".repeat(pad)
                )?;
                continue;
            }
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
        let position_at = w.saturating_sub(PAD_X + position.width() as u16) + 1;
        write!(out, "\x1b[{footer_row};{position_at}H{subtle}{position}{reset}")?;
        self.taps.clear();
        if self.search.is_none() {
            let room = position_at.saturating_sub(left + 2);
            self.footer(out, footer_row, left, room, selected.as_ref(), files)?;
        }
        out.write_all(b"\x1b[?2026l")
    }

    /// Buttons a thumb can hit, then whatever hints still fit: Copy and
    /// Clear for a selection, Copy all and the plain toggle otherwise.
    fn footer(
        &mut self,
        out: &mut impl Write,
        row: u16,
        left: u16,
        room: u16,
        selected: Option<&std::ops::RangeInclusive<usize>>,
        files: usize,
    ) -> io::Result<()> {
        let (accent, subtle, reset) = (ansi::accent(), ansi::subtle(), ansi::RESET);
        let (buttons, hint): (Vec<(String, Tap)>, String) = match (&self.notice, selected) {
            (Some(notice), _) => (Vec::new(), format!("✓ {notice}")),
            (None, Some(range)) => {
                let n = fmt::count(range.end() - range.start() + 1, "line");
                (
                    vec![
                        (format!(" Copy {n} "), Tap::CopySelection),
                        (" Clear ".into(), Tap::Clear),
                    ],
                    "tap a line to extend · J K · y copy".to_owned(),
                )
            }
            (None, None) => {
                let plain = if self.plain { " # Numbers " } else { " # Plain " };
                let mut hint =
                    "tap a line to select · drag to copy · / search · o edit · q close".to_owned();
                if files > 1 {
                    hint += " · tab next file";
                }
                (
                    vec![
                        (" Edit ".into(), Tap::Edit),
                        (" Copy all ".into(), Tap::CopyAll),
                        (plain.into(), Tap::Plain),
                    ],
                    hint,
                )
            }
        };
        let mut x = left;
        for (label, tap) in buttons {
            let width = label.width() as u16;
            if x + width > left + room {
                break;
            }
            let hot = button::over(self.hover, row - 1, x - 1, x - 1 + width);
            let look = if tap == Tap::CopySelection { Look::On } else { Look::Plain };
            write!(out, "\x1b[{row};{x}H{}{label}{reset}", button::style(look, hot))?;
            self.taps.push((row - 1, x - 1, x - 1 + width, tap));
            x += width + 1;
        }
        let space = usize::from((left + room).saturating_sub(x + 1));
        if space > 4 {
            let hint = fmt::ellipsize(&hint, space);
            let style = if self.notice.is_some() { accent } else { subtle };
            write!(out, "\x1b[{row};{}H{style}{hint}{reset}", x + 1)?;
        }
        Ok(())
    }
}

fn content_height(geo: Geometry) -> usize {
    usize::from(geo.rows.saturating_sub(CHROME)).max(1)
}

fn number_width(doc: &Doc) -> usize {
    doc.line_count().to_string().len().max(3)
}

fn code_width(doc: &Doc, geo: Geometry, plain: bool) -> usize {
    if plain {
        // Leave the last column free so no line touches the terminal's edge.
        return usize::from(geo.cols.saturating_sub(1)).max(10);
    }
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

    #[test]
    fn drag_copies_source_lines() {
        let entry = Entry::new("Cargo.toml".into(), "Cargo.toml".into());
        let mut doc = Doc::load(&entry).unwrap();
        let mut view = View::default();
        let geo = Geometry { cols: 100, rows: 30, cell_w: 10, cell_h: 20 };
        view.draw(&mut Vec::new(), &mut doc, geo, (0, 1)).unwrap();
        let at = |kind, row| MouseEvent {
            kind,
            column: 20,
            row: TOP - 1 + row,
            modifiers: KeyModifiers::NONE,
        };
        view.mouse(at(MouseEventKind::Down(MouseButton::Left), 0), &doc, geo);
        view.mouse(at(MouseEventKind::Drag(MouseButton::Left), 2), &doc, geo);
        let Step::Copy(text) = view.mouse(at(MouseEventKind::Up(MouseButton::Left), 2), &doc, geo)
        else {
            panic!("a drag copies on release");
        };
        let want: Vec<&str> = doc.text.lines().take(3).collect();
        assert_eq!(text, want.join("\n"));
        let mut out = Vec::new();
        view.draw(&mut out, &mut doc, geo, (0, 1)).unwrap();
        assert!(visible(&String::from_utf8(out).unwrap()).contains("Copy 3 lines"));
    }

    #[test]
    fn taps_select_without_dragging() {
        let entry = Entry::new("Cargo.toml".into(), "Cargo.toml".into());
        let mut doc = Doc::load(&entry).unwrap();
        let mut view = View::default();
        let geo = Geometry { cols: 44, rows: 30, cell_w: 10, cell_h: 20 };
        view.draw(&mut Vec::new(), &mut doc, geo, (0, 1)).unwrap();
        let at =
            |kind, row, column| MouseEvent { kind, column, row, modifiers: KeyModifiers::NONE };
        let tap = |view: &mut View, doc: &Doc, row, column| {
            let down =
                view.mouse(at(MouseEventKind::Down(MouseButton::Left), row, column), doc, geo);
            let up = view.mouse(at(MouseEventKind::Up(MouseButton::Left), row, column), doc, geo);
            if matches!(down, Step::Stay) { up } else { down }
        };
        // Tap line 1, then line 4: lines 1 to 4 are selected, nothing copied yet.
        assert!(matches!(tap(&mut view, &doc, TOP - 1, 20), Step::Stay));
        assert!(matches!(tap(&mut view, &doc, TOP + 2, 20), Step::Stay));
        assert_eq!(view.sel, Some((0, 3)));
        // The Copy button copies just those lines of the file.
        view.draw(&mut Vec::new(), &mut doc, geo, (0, 1)).unwrap();
        let &(row, from, ..) = view.taps.iter().find(|t| t.3 == Tap::CopySelection).unwrap();
        let Step::Copy(text) = tap(&mut view, &doc, row, from) else { panic!("Copy copies") };
        assert_eq!(text, doc.text.lines().take(4).collect::<Vec<_>>().join("\n"));
        // A tap inside the selection clears it.
        tap(&mut view, &doc, TOP, 20);
        assert_eq!(view.sel, None);
    }

    #[test]
    fn plain_mode_draws_only_the_text() {
        let entry = Entry::new("Cargo.toml".into(), "Cargo.toml".into());
        let mut doc = Doc::load(&entry).unwrap();
        let mut view = View { plain: true, ..View::default() };
        let geo = Geometry { cols: 60, rows: 20, cell_w: 10, cell_h: 20 };
        let mut out = Vec::new();
        view.draw(&mut out, &mut doc, geo, (0, 1)).unwrap();
        let screen = String::from_utf8(out).unwrap();
        let first = doc.text.lines().next().unwrap();
        assert!(
            visible(&screen).contains(first) && screen.contains(&format!("\x1b[{TOP};1H")),
            "the first line starts at column 1, with no number before it"
        );
    }

    #[test]
    fn o_opens_the_editor_where_you_are_reading() {
        let entry = Entry::new("Cargo.toml".into(), "Cargo.toml".into());
        let mut doc = Doc::load(&entry).unwrap();
        let mut view = View::default();
        let geo = Geometry { cols: 100, rows: 30, cell_w: 10, cell_h: 20 };
        view.draw(&mut Vec::new(), &mut doc, geo, (0, 1)).unwrap();
        let o = KeyEvent::from(KeyCode::Char('o'));
        assert!(matches!(view.key(o, &mut doc, geo), Step::Edit(1)));
        view.scroll = 5;
        let top = view.top_line(&doc) + 1;
        assert!(matches!(view.key(o, &mut doc, geo), Step::Edit(l) if l == top));
        view.sel = Some((12, 9));
        assert!(matches!(view.key(o, &mut doc, geo), Step::Edit(10)), "a selection's first line");
    }
}
