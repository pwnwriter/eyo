//! The Ctrl+R picker: drawn under the prompt like fzf, but each command
//! comes coloured, with whether it worked, where it ran and how long ago,
//! and All · Here · Session a Tab apart.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::time::{Duration, UNIX_EPOCH};

use crossterm::event::{
    self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent,
    MouseEventKind,
};
use crossterm::terminal;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use super::{Entry, Run, Scope};
use crate::ui::button::{self, Look};
use crate::ui::fmt;
use crate::ui::motion::{self, Cascade, Trail};
use crate::ui::theme::{self, ansi};

struct Raw;

/// Clicks, the wheel and pointer motion (SGR encoding), so rows light up
/// under the pointer.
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

/// The chosen command, or `None` when the user backs out.
/// The chosen command, and whether to run it (Enter) or only put it on the
/// line to edit (→).
pub fn run(runs: &[Run], query: &str, session: &str) -> io::Result<Option<(String, bool)>> {
    let dir = std::env::var("PWD")
        .ok()
        .or_else(|| std::env::current_dir().ok().map(|d| d.display().to_string()))
        .unwrap_or_default();
    let mut tty = OpenOptions::new().read(true).write(true).open("/dev/tty")?;
    terminal::enable_raw_mode()?;
    let _raw = Raw;
    let (cols, rows) = terminal::size()?;
    // Below the prompt line, which the shell redraws afterwards: as tall as
    // the list needs, up to 3/5 of the screen.
    let most = super::entries(runs, Scope::All, &dir, session).len();
    let height = (usize::from(rows) * 3 / 5)
        .clamp(6, 24)
        .min(most + 2)
        .min(usize::from(rows).saturating_sub(1))
        .max(3);
    write!(tty, "\r\n{}\x1b[{}A\r{MOUSE_ON}", "\n".repeat(height - 1), height - 1)?;
    tty.flush()?;
    // Clicks arrive in screen rows; the search line is on this one.
    let first_row = crate::term::cursor_row(&mut tty).unwrap_or(0);

    let mut p = Picker {
        query: query.trim().to_owned(),
        scope: Scope::All,
        selected: 0,
        top: 0,
        trail: Trail::default(),
        cascade: Cascade::default(),
        now: crate::jump::now(),
        first_row,
        hover: None,
        targets: Vec::new(),
        rows: 0,
    };
    p.cascade.start();
    let mut entries = super::entries(runs, p.scope, &dir, session);
    let chosen = loop {
        let words: Vec<String> = p.query.split_whitespace().map(str::to_owned).collect();
        let mut hits: Vec<(i64, usize, Vec<usize>)> = entries
            .iter()
            .enumerate()
            .filter_map(|(i, e)| super::score(&words, &e.last.command).map(|(s, m)| (s, i, m)))
            .collect();
        // Best match first; among equals, the most recent.
        hits.sort_by_key(|&(s, i, _)| (-s, i));
        p.selected = p.selected.min(hits.len().saturating_sub(1));
        let (cols, rows) = terminal::size().unwrap_or((cols, rows));
        let height = height.min(usize::from(rows).saturating_sub(1)).max(3);
        p.draw(&mut tty, &entries, &hits, usize::from(cols), height)?;
        if (p.trail.busy() || p.cascade.busy()) && !event::poll(motion::FRAME)? {
            continue;
        }
        if !event::poll(Duration::from_secs(60))? {
            continue;
        }
        let step = match event::read()? {
            Event::Key(key) if key.kind != KeyEventKind::Release => p.key(key),
            Event::Mouse(m) => match p.mouse(m, hits.len()) {
                Some(step) => step,
                None => continue,
            },
            _ => continue,
        };
        match step {
            Step::Stay => {}
            Step::Pick(i) if i == p.selected => {
                break hits.get(i).map(|&(_, i, _)| (entries[i].last.command.clone(), true));
            }
            Step::Pick(i) => p.selected = i,
            Step::Set(scope) => {
                p.scope = scope;
                entries = super::entries(runs, p.scope, &dir, session);
                (p.selected, p.top) = (0, 0);
                p.cascade.start();
            }
            Step::Move(by) => {
                if !hits.is_empty() {
                    p.selected = p.selected.saturating_add_signed(by).min(hits.len() - 1);
                }
            }
            Step::Scope(by) => {
                let i = Scope::ALL.iter().position(|&s| s == p.scope).unwrap_or(0) as isize;
                p.scope = Scope::ALL[(i + by).rem_euclid(Scope::ALL.len() as isize) as usize];
                entries = super::entries(runs, p.scope, &dir, session);
                (p.selected, p.top) = (0, 0);
                p.cascade.start();
            }
            Step::Done(run) => {
                break hits
                    .get(p.selected)
                    .map(|&(_, i, _)| (entries[i].last.command.clone(), run));
            }
            Step::Quit => break None,
        }
    };
    write!(tty, "\r\x1b[J\x1b[A")?;
    tty.flush()?;
    Ok(chosen)
}

struct Picker {
    query: String,
    scope: Scope,
    selected: usize,
    top: usize,
    trail: Trail,
    cascade: Cascade,
    now: u64,
    /// The screen row of the search line.
    first_row: u16,
    /// The pointer, in screen cells.
    hover: Option<(u16, u16)>,
    /// What a click hits on the search and bottom lines: (row, from, to, what).
    targets: Vec<(u16, u16, u16, Target)>,
    /// How many list rows the last frame had.
    rows: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum Hot {
    Row(usize),
    Target(u16, u16, Target),
}

#[derive(Clone, Copy, PartialEq)]
enum Target {
    Scope(Scope),
    Done(bool),
    Quit,
}

enum Step {
    Stay,
    Move(isize),
    Scope(isize),
    Set(Scope),
    /// A click on a row: select it, or use it if it already is.
    Pick(usize),
    /// Use the selected command: run it, or only put it on the line.
    Done(bool),
    Quit,
}

impl Picker {
    fn key(&mut self, KeyEvent { code, modifiers, .. }: KeyEvent) -> Step {
        let ctrl = modifiers.contains(KeyModifiers::CONTROL);
        match code {
            KeyCode::Enter => Step::Done(true),
            KeyCode::Right => Step::Done(false),
            KeyCode::Char('e') if ctrl => Step::Done(false),
            KeyCode::Esc => Step::Quit,
            KeyCode::Char('c' | 'g') if ctrl => Step::Quit,
            KeyCode::Char('d') if ctrl && self.query.is_empty() => Step::Quit,
            KeyCode::Tab => Step::Scope(1),
            KeyCode::Char('r') if ctrl => Step::Scope(1),
            KeyCode::BackTab => Step::Scope(-1),
            KeyCode::Up => Step::Move(-1),
            KeyCode::Down => Step::Move(1),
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

    /// A click picks a row (again uses it), the wheel moves, and chips and
    /// hints are buttons. `None` when nothing changed, so no redraw.
    fn mouse(&mut self, m: MouseEvent, hits: usize) -> Option<Step> {
        let before = self.hot(hits);
        self.hover = Some((m.row, m.column));
        let hot = self.hot(hits);
        match m.kind {
            MouseEventKind::ScrollUp => Some(Step::Move(-1)),
            MouseEventKind::ScrollDown => Some(Step::Move(1)),
            MouseEventKind::Down(MouseButton::Left) => Some(match hot {
                Some(Hot::Row(i)) => Step::Pick(i),
                Some(Hot::Target(_, _, Target::Scope(s))) => Step::Set(s),
                Some(Hot::Target(_, _, Target::Done(run))) => Step::Done(run),
                Some(Hot::Target(_, _, Target::Quit)) => Step::Quit,
                None => Step::Stay,
            }),
            _ => (hot != before).then_some(Step::Stay),
        }
    }

    /// What the pointer is over.
    fn hot(&self, hits: usize) -> Option<Hot> {
        let (row, col) = self.hover?;
        if let Some(&(_, from, _, t)) =
            self.targets.iter().find(|&&(r, from, to, _)| r == row && (from..to).contains(&col))
        {
            return Some(Hot::Target(row, from, t));
        }
        let i = usize::from(row.checked_sub(self.first_row + 1)?);
        let index = self.top + i;
        (i < self.rows && index < hits).then_some(Hot::Row(index))
    }

    fn edit(&mut self, f: impl FnOnce(&mut String)) -> Step {
        f(&mut self.query);
        (self.selected, self.top) = (0, 0);
        Step::Stay
    }

    fn draw(
        &mut self,
        tty: &mut File,
        entries: &[Entry],
        hits: &[(i64, usize, Vec<usize>)],
        cols: usize,
        height: usize,
    ) -> io::Result<()> {
        let list = height.saturating_sub(2).max(1);
        if self.selected < self.top {
            self.top = self.selected;
        } else if self.selected >= self.top + list {
            self.top = self.selected + 1 - list;
        }
        self.trail.follow(self.selected);
        let t = theme::get();
        let (subtle, reset) = (ansi::subtle(), ansi::RESET);
        let narrow = cols < 64;

        self.rows = list;
        self.targets.clear();
        let row0 = self.first_row;

        // The search line: prompt, query, scope chips (buttons), count.
        let shown: Vec<(Scope, String)> = Scope::ALL
            .into_iter()
            .filter(|&s| !narrow || s == self.scope)
            .map(|s| (s, format!(" {} ", s.label())))
            .collect();
        let chips_w: usize = shown.iter().map(|(_, l)| l.width() + 1).sum();
        let count = fmt::thousands(hits.len() as u64);
        let query_w = self.query.width();
        let gap = cols.saturating_sub(4 + query_w + chips_w + count.len() + 2);
        let mut chips = String::new();
        let mut x = (3 + query_w + gap) as u16;
        for (scope, label) in shown {
            let w = label.width() as u16;
            // On a phone the one chip cycles through the scopes.
            let target = if narrow { self.scope.next() } else { scope };
            let hot = button::over(self.hover, row0, x, x + w);
            let look = if scope == self.scope { Look::On } else { Look::Quiet };
            let look = if look == Look::Quiet && !hot { Look::Off } else { look };
            chips += &format!("{}{label}{reset} ", button::style(look, hot));
            self.targets.push((row0, x, x + w, Target::Scope(target)));
            x += w + 1;
        }
        let mut s = format!(
            "\r\x1b[2K {}❯{reset} {}{}{chips} {subtle}{count}{reset}",
            ansi::accent(),
            self.query,
            " ".repeat(gap),
        );

        for i in 0..list {
            s += "\r\n\x1b[2K";
            if !self.cascade.shows(i) {
                continue;
            }
            let Some((_, at, marks)) = hits.get(self.top + i) else {
                if i == 0 && hits.is_empty() {
                    let msg = match (entries.is_empty(), self.scope) {
                        (false, _) => "nothing matches".to_owned(),
                        (true, Scope::All) => {
                            let shell = std::env::var("SHELL").unwrap_or_default();
                            let shell = shell.rsplit('/').next().filter(|s| !s.is_empty());
                            let shell = shell.unwrap_or("zsh");
                            format!(
                                "no history yet · eval \"$(eyo init {shell})\" records each command"
                            )
                        }
                        (true, Scope::Here) => {
                            "nothing run in this folder yet · Tab for more".into()
                        }
                        (true, Scope::Session) => {
                            "nothing run in this shell yet · Tab for more".into()
                        }
                    };
                    s += &format!("   {subtle}{msg}{reset}");
                }
                continue;
            };
            let e = &entries[*at];
            let on = self.top + i == self.selected;
            let glow = self.trail.glow(self.top + i);
            let pointed = self.hover.is_some_and(|(r, _)| r == row0 + 1 + i as u16);
            let bg = if on {
                ansi::selection()
            } else if pointed {
                ansi::tint(t.blue, 0.12)
            } else if glow > 0.0 {
                ansi::tint(t.blue, 0.16 * glow)
            } else {
                String::new()
            };
            let bar = if on { format!("{}▌", ansi::accent()) } else { " ".to_owned() };
            let dot = match e.last.exit {
                Some(0) => ansi::fg(t.green),
                Some(_) => ansi::fg(t.red),
                None => subtle.clone(),
            };
            let ago = ago(self.now.saturating_sub(e.last.time), e.last.time);
            let place = if narrow || e.last.dir.is_empty() {
                String::new()
            } else {
                crate::jump::pick::shorten(&crate::fs::pretty(e.last.dir.as_ref()), 22)
            };
            let right =
                if place.is_empty() { format!("{ago:>4}") } else { format!("{place}  {ago:>4}") };
            let room = cols.saturating_sub(5 + right.width() + 3);
            let (cmd, used) = paint(&e.last.command, marks, room, on);
            let pad = cols.saturating_sub(5 + used + right.width() + 1);
            s += &format!(
                "{bg} {bar}{reset}{bg} {dot}●{reset}{bg} {cmd}{bg}{}{subtle}{right}{reset}{bg} {reset}",
                " ".repeat(pad)
            );
        }

        // What we know about the one under the cursor.
        // Keys on the right, when there is room for both.
        s += "\r\n\x1b[2K";
        let bottom = row0 + 1 + list as u16;
        let parts = [
            ("⏎ run", Target::Done(true)),
            ("→ edit", Target::Done(false)),
            ("⇥ scope", Target::Scope(self.scope.next())),
            ("esc", Target::Quit),
        ];
        let hint_w =
            if narrow { 0 } else { parts.iter().map(|(l, _)| l.width() + 2).sum::<usize>() + 2 };
        let mut hint = String::new();
        let mut x = cols.saturating_sub(hint_w) as u16;
        for (label, target) in parts {
            let w = label.width() as u16 + 2;
            let hot = button::over(self.hover, bottom, x, x + w);
            let style = if hot { button::style(Look::Quiet, true) } else { subtle.clone() };
            hint += &format!("{style} {label} {reset}");
            self.targets.push((bottom, x, x + w, target));
            x += w;
        }
        let mut used = 0;
        if let Some((_, at, _)) = hits.get(self.selected) {
            let info = details(&entries[*at], cols.saturating_sub(4 + hint_w));
            used = fmt::visible_width(&info);
            s += &format!("   {info}");
        }
        if hint_w > 0 {
            s += &" ".repeat(cols.saturating_sub(3 + used + hint_w));
            s += &hint;
        }
        s += &format!("\x1b[{}A\r\x1b[{}C", list + 1, 3 + query_w);
        tty.write_all(s.as_bytes())?;
        tty.flush()
    }
}

/// The command coloured like a shell would: the program bold, flags,
/// strings, variables and operators each their own colour, matched letters
/// underlined in yellow. Cut to `width`; returns the text and its width.
fn paint(command: &str, marks: &[usize], width: usize, on: bool) -> (String, usize) {
    let t = theme::get();
    let mut out = String::new();
    let mut used = 0;
    let mut quote: Option<char> = None;
    let mut program = true;
    let mut word: Option<&str> = None; // the colour of the word we are in
    let colors = (
        ansi::fg(t.purple),
        ansi::fg(t.green),
        ansi::fg(t.orange),
        ansi::fg(t.cyan),
        ansi::fg(t.fg),
        if on {
            format!("\x1b[1m{}", ansi::fg(t.blue))
        } else {
            format!("\x1b[1m{}", ansi::fg(t.fg))
        },
    );
    let (op, string, var, flag, plain, prog) =
        (&colors.0, &colors.1, &colors.2, &colors.3, &colors.4, &colors.5);
    let mut in_var = false;
    let chars: Vec<char> = command.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        let shown = match c {
            '\n' => '↵',
            '\t' => ' ',
            c => c,
        };
        let w = shown.width().unwrap_or(0);
        if used + w > width.saturating_sub(1) && i + 1 < chars.len() {
            out += &format!("\x1b[22;24m{}…", ansi::subtle());
            used += 1;
            break;
        }
        let color: &str = if let Some(q) = quote {
            if c == q {
                quote = None;
            }
            string
        } else if c == '\'' || c == '"' {
            quote = Some(c);
            program = false;
            string
        } else if c == '$' {
            in_var = true;
            var
        } else if in_var && (c.is_alphanumeric() || matches!(c, '_' | '{' | '}')) {
            var
        } else if matches!(c, '|' | '&' | ';' | '(' | ')' | '<' | '>' | '\n') {
            in_var = false;
            word = None;
            if matches!(c, '|' | '&' | ';' | '(' | '\n') {
                program = true;
            }
            op
        } else if c.is_whitespace() {
            in_var = false;
            if word.is_some() {
                program = false;
            }
            word = None;
            plain
        } else {
            in_var = false;
            let kind = *word.get_or_insert(if program {
                "prog"
            } else if c == '-' {
                "flag"
            } else {
                "plain"
            });
            match kind {
                "prog" => prog,
                "flag" => flag,
                _ => plain,
            }
        };
        let hit = marks.binary_search(&i).is_ok();
        if hit {
            out += &format!("\x1b[1;4m{}{shown}\x1b[22;24m", ansi::fg(t.yellow));
        } else if c == '\n' {
            out += &format!("{}{shown}", ansi::subtle());
        } else {
            out += &format!("\x1b[22m{color}{shown}");
        }
        used += w;
    }
    out += "\x1b[22;24;39m";
    (out, used)
}

/// `✓ worked · 1.2s · 14 runs · ~/lx · Today at 18:02`, as much as fits.
fn details(e: &Entry, width: usize) -> String {
    let t = theme::get();
    let (subtle, reset) = (ansi::subtle(), ansi::RESET);
    let mut parts: Vec<String> = Vec::new();
    match e.last.exit {
        Some(0) => parts.push(format!("{}✓ worked{reset}", ansi::fg(t.green))),
        Some(code) => parts.push(format!("{}✗ exit {code}{reset}", ansi::fg(t.red))),
        None => {}
    }
    if let Some(ms) = e.last.took {
        parts.push(format!("{subtle}{}{reset}", took(ms)));
    }
    if e.count > 1 {
        parts.push(format!("{subtle}{} runs{reset}", e.count));
    }
    if !e.last.dir.is_empty() {
        parts.push(format!("{subtle}{}{reset}", crate::fs::pretty(e.last.dir.as_ref())));
    }
    if e.last.time > 0 {
        let when = UNIX_EPOCH + Duration::from_secs(e.last.time);
        parts.push(format!("{subtle}{}{reset}", fmt::date(when)));
    }
    if e.last.exit.is_none() && e.last.dir.is_empty() {
        parts.push(format!("{subtle}from your shell's history{reset}"));
    }
    let sep = format!("{subtle} · {reset}");
    let mut out = String::new();
    for part in parts {
        let extra = if out.is_empty() { 0 } else { 3 };
        if fmt::visible_width(&out) + extra + fmt::visible_width(&part) > width {
            break;
        }
        if !out.is_empty() {
            out += &sep;
        }
        out += &part;
    }
    out
}

/// `now`, `12s`, `3m`, `5h`, `2d`, `3w`, `8mo`, `2y`; blank if unknown.
fn ago(secs: u64, time: u64) -> String {
    if time == 0 {
        return String::new();
    }
    match secs {
        0..10 => "now".into(),
        10..60 => format!("{secs}s"),
        60..3600 => format!("{}m", secs / 60),
        3600..86400 => format!("{}h", secs / 3600),
        86400..604_800 => format!("{}d", secs / 86400),
        604_800..2_592_000 => format!("{}w", secs / 604_800),
        2_592_000..31_536_000 => format!("{}mo", secs / 2_592_000),
        _ => format!("{}y", secs / 31_536_000),
    }
}

/// `320ms`, `2.3s`, `4m 12s`, `1h 5m`.
fn took(ms: u64) -> String {
    match ms {
        0..1000 => format!("{ms}ms"),
        1000..60_000 => format!("{:.1}s", ms as f64 / 1000.0),
        60_000..3_600_000 => format!("{}m {}s", ms / 60_000, ms / 1000 % 60),
        _ => format!("{}h {}m", ms / 3_600_000, ms / 60_000 % 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn visible(s: &str) -> String {
        let mut out = String::new();
        let mut esc = false;
        for c in s.chars() {
            match (esc, c) {
                (false, '\x1b') => esc = true,
                (false, c) => out.push(c),
                (true, c) if c.is_ascii_alphabetic() => esc = false,
                _ => {}
            }
        }
        out
    }

    #[test]
    fn paints_and_cuts_commands() {
        let (text, used) = paint("git commit -m \"fix it\" | tee log", &[], 80, false);
        assert_eq!(visible(&text), "git commit -m \"fix it\" | tee log");
        assert_eq!(used, 32);
        let (text, used) = paint("cargo build --release", &[], 10, false);
        assert_eq!(visible(&text), "cargo bui…");
        assert_eq!(used, 10);
        let (text, _) = paint("make\ntest", &[], 80, false);
        assert_eq!(visible(&text), "make↵test");
    }

    #[test]
    fn short_times() {
        assert_eq!(ago(5, 1), "now");
        assert_eq!(ago(200, 1), "3m");
        assert_eq!(ago(90_000, 1), "1d");
        assert_eq!(ago(5, 0), "");
        assert_eq!(took(2345), "2.3s");
        assert_eq!(took(252_000), "4m 12s");
    }
}
