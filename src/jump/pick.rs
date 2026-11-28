//! `zi`: pick a folder from a small list drawn under the prompt, like fzf
//! but inline, ranked by frecency, filtering as you type.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};

use crossterm::event::{
    self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind,
};
use crossterm::terminal;
use unicode_width::UnicodeWidthStr;

use super::{Dir, Hit};
use crate::ui::motion::{self, Cascade, Trail};
use crate::ui::theme::{self as theme, ansi};

struct Raw;

impl Raw {
    fn enter() -> io::Result<Self> {
        terminal::enable_raw_mode()?;
        Ok(Self)
    }
}

/// Clicks, the wheel and pointer motion (SGR encoding).
const MOUSE_ON: &str = "\x1b[?1000h\x1b[?1003h\x1b[?1006h";
const MOUSE_OFF: &str = "\x1b[?1006l\x1b[?1003l\x1b[?1000l";

impl Drop for Raw {
    fn drop(&mut self) {
        if let Ok(mut tty) = OpenOptions::new().write(true).open("/dev/tty") {
            let _ = tty.write_all(MOUSE_OFF.as_bytes());
        }
        let _ = terminal::disable_raw_mode();
    }
}

/// The chosen folder, or `None` when the user backs out.
pub fn run(dirs: &[Dir], query: &[String], now: u64) -> io::Result<Option<String>> {
    let here = std::env::var("PWD").ok();
    let dirs: Vec<Dir> = dirs
        .iter()
        .filter(|d| d.rank > 0.0 && Some(d.path) != here.as_deref() && super::exists(d.path))
        .copied()
        .collect();
    let mut tty = OpenOptions::new().read(true).write(true).open("/dev/tty")?;
    let _raw = Raw::enter()?;
    let (cols, rows) = terminal::size()?;
    let height = usize::from(rows / 2).clamp(4, 14).min(usize::from(rows));
    write!(tty, "{}\x1b[{}A\r{MOUSE_ON}", "\n".repeat(height - 1), height - 1)?;
    tty.flush()?;
    // Clicks arrive in screen rows; the search line is on this one.
    let first_row = crate::term::cursor_row(&mut tty).unwrap_or(0);

    let mut picker = Picker {
        query: query.join(" "),
        selected: 0,
        top: 0,
        trail: Trail::default(),
        cascade: Cascade::default(),
        pointed: None,
    };
    picker.cascade.start();
    let chosen = loop {
        let words: Vec<String> = picker.query.split_whitespace().map(str::to_owned).collect();
        let hits = super::matches(&dirs, &words, now);
        picker.selected = picker.selected.min(hits.len().saturating_sub(1));
        picker.draw(&mut tty, &hits, &words, dirs.len(), usize::from(cols), height)?;
        if (picker.trail.busy() || picker.cascade.busy()) && !event::poll(motion::FRAME)? {
            continue;
        }
        match event::read()? {
            Event::Key(key) if key.kind != KeyEventKind::Release => match picker.key(key) {
                Step::Stay => {}
                Step::Move(by) => picker.select(by, hits.len()),
                Step::Done => break hits.get(picker.selected).map(|h| h.dir.path.to_owned()),
                Step::Quit => break None,
            },
            // A click picks a row and a second click goes there; the wheel
            // moves; the row under the pointer lights up.
            Event::Mouse(m) => {
                let row = usize::from(m.row).checked_sub(usize::from(first_row) + 1);
                let index = row.filter(|&r| r < height - 1).map(|r| picker.top + r);
                let index = index.filter(|&i| i < hits.len());
                match m.kind {
                    MouseEventKind::ScrollUp => picker.select(-1, hits.len()),
                    MouseEventKind::ScrollDown => picker.select(1, hits.len()),
                    MouseEventKind::Down(MouseButton::Left) => match index {
                        Some(i) if i == picker.selected => break Some(hits[i].dir.path.to_owned()),
                        Some(i) => picker.selected = i,
                        None => {}
                    },
                    _ => {}
                }
                picker.pointed = index;
            }
            _ => {}
        }
    };
    write!(tty, "\r\x1b[J")?;
    tty.flush()?;
    Ok(chosen)
}

struct Picker {
    query: String,
    selected: usize,
    /// The first visible row.
    top: usize,
    trail: Trail,
    cascade: Cascade,
    /// The row under the pointer.
    pointed: Option<usize>,
}

enum Step {
    Stay,
    Move(isize),
    Done,
    Quit,
}

impl Picker {
    fn key(&mut self, KeyEvent { code, modifiers, .. }: KeyEvent) -> Step {
        let ctrl = modifiers.contains(KeyModifiers::CONTROL);
        match code {
            KeyCode::Enter => Step::Done,
            KeyCode::Esc => Step::Quit,
            KeyCode::Char('c' | 'g' | 'd') if ctrl => Step::Quit,
            KeyCode::Up | KeyCode::BackTab => Step::Move(-1),
            KeyCode::Down | KeyCode::Tab => Step::Move(1),
            KeyCode::Char('p' | 'k') if ctrl => Step::Move(-1),
            KeyCode::Char('n' | 'j') if ctrl => Step::Move(1),
            KeyCode::PageUp => Step::Move(-10),
            KeyCode::PageDown => Step::Move(10),
            KeyCode::Char('u') if ctrl => self.edit(String::clear),
            KeyCode::Char('w') if ctrl => self.edit(|q| {
                let keep = q.trim_end().rfind(' ').map_or(0, |i| i + 1);
                q.truncate(keep);
            }),
            KeyCode::Backspace => self.edit(|q| {
                q.pop();
            }),
            KeyCode::Char(c) if !ctrl => self.edit(|q| q.push(c)),
            _ => Step::Stay,
        }
    }

    fn edit(&mut self, f: impl FnOnce(&mut String)) -> Step {
        f(&mut self.query);
        self.selected = 0;
        self.top = 0;
        Step::Stay
    }

    fn select(&mut self, by: isize, len: usize) {
        if len > 0 {
            self.selected = self.selected.saturating_add_signed(by).min(len - 1);
        }
    }

    fn draw(
        &mut self,
        tty: &mut File,
        hits: &[Hit],
        words: &[String],
        total: usize,
        cols: usize,
        height: usize,
    ) -> io::Result<()> {
        let rows = height - 1;
        if self.selected < self.top {
            self.top = self.selected;
        } else if self.selected >= self.top + rows {
            self.top = self.selected + 1 - rows;
        }
        let (accent, subtle, bold, reset) =
            (ansi::accent(), ansi::subtle(), ansi::BOLD, ansi::RESET);
        let words: Vec<String> = words.iter().map(|w| w.to_lowercase()).collect();

        let count = format!("{}/{total}", hits.len());
        let query_width = self.query.width();
        let gap = cols.saturating_sub(4 + query_width + count.len() + 1);
        let mut s = format!(
            "\r\x1b[2K {accent}❯{reset} {}{}{subtle}{count}{reset}",
            self.query,
            " ".repeat(gap)
        );
        self.trail.follow(self.selected);
        for i in 0..rows {
            s += "\r\n\x1b[2K";
            if !self.cascade.shows(i) {
                continue;
            }
            let Some(hit) = hits.get(self.top + i) else {
                if i == 0 && hits.is_empty() {
                    let msg = if total == 0 {
                        "no folders yet: cd around and they show up here"
                    } else {
                        "nothing matches"
                    };
                    s += &format!("   {subtle}{msg}{reset}");
                }
                continue;
            };
            let on = self.top + i == self.selected;
            let score = format!("{:>6.1}", hit.score.clamp(0.0, 9999.0));
            let room = cols.saturating_sub(3 + score.len() + 2);
            let path = shorten(&crate::fs::pretty(hit.dir.path.as_ref()), room);
            let marks = marks(&words, &path);
            let name_at = path.rfind('/').map_or(0, |i| i + 1);
            s += if on { &accent } else { "" };
            let glow = self.trail.glow(self.top + i);
            // Under the pointer: half lit, so a click's target is clear.
            let glow = if self.pointed == Some(self.top + i) { glow.max(0.5) } else { glow };
            let fading;
            s += if on {
                " ▌ "
            } else if glow > 0.0 {
                fading = format!(" {}▌ ", ansi::fade(theme::get().card, theme::get().blue, glow));
                &fading
            } else {
                "   "
            };
            s += reset;
            for (j, c) in path.char_indices() {
                let base = match (j >= name_at, on) {
                    (true, true) => format!("{bold}{accent}"),
                    (true, false) => bold.to_owned(),
                    (false, _) => subtle.clone(),
                };
                let hl = if marks.get(j).copied().unwrap_or(false) { "\x1b[4m" } else { "" };
                s += &format!("{base}{hl}{c}{reset}");
            }
            let pad = cols.saturating_sub(3 + path.width() + score.len() + 1);
            s += &format!("{}{subtle}{score}{reset}", " ".repeat(pad));
        }
        s += &format!("\x1b[{rows}A\r\x1b[{}C", 3 + query_width);
        tty.write_all(s.as_bytes())?;
        tty.flush()
    }
}

/// Cut from the left so the folder's own name always shows.
pub fn shorten(path: &str, max: usize) -> String {
    if path.width() <= max {
        return path.to_owned();
    }
    let mut out: String = path.chars().rev().take(max.saturating_sub(1)).collect();
    out.push('…');
    out.chars().rev().collect()
}

/// Which bytes of `path` the keywords matched, to underline them.
fn marks(words: &[String], path: &str) -> Vec<bool> {
    let mut on = vec![false; path.len()];
    if !path.is_ascii() || words.is_empty() {
        return on;
    }
    let lower = path.to_ascii_lowercase();
    let mut end = lower.len();
    for w in words.iter().rev() {
        if let Some(i) = lower[..end].rfind(w.as_str()) {
            on[i..i + w.len()].iter_mut().for_each(|b| *b = true);
            end = i;
            continue;
        }
        let mut want = w.bytes().rev().peekable();
        for (i, b) in lower[..end].bytes().enumerate().rev() {
            if want.peek() == Some(&b) {
                on[i] = true;
                want.next();
                end = i;
            }
            if want.peek().is_none() {
                break;
            }
        }
    }
    on
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_name_when_shortening() {
        assert_eq!(shorten("~/a/very/long/path/name", 10), "…path/name");
        assert_eq!(shorten("~/short", 10), "~/short");
    }

    #[test]
    fn marks_matches() {
        let m = marks(&["src".into()], "~/eyo/src");
        assert_eq!(m.iter().filter(|&&b| b).count(), 3);
        assert!(m[6] && m[8] && !m[5]);
    }
}
