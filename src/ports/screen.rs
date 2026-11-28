//! The live view, laid out like btop: a summary, the ports, then the chosen
//! program with its CPU and memory over time. Every action is a key and a
//! button, so it works with a mouse or a thumb as well.

use std::collections::HashMap;
use std::io::{self, Write};
use std::time::{Duration, Instant};

use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use unicode_width::UnicodeWidthStr;

use super::anim::{self, Anim, ease, progress};
use super::sys::{self, Proto, State};
use super::{Key, Port, Sig, Watch, age, alive, signal};
use crate::fs;
use crate::term::input::{Input, Reader};
use crate::term::{Geometry, Screen};
use crate::tui::ops;
use crate::ui::button::{self, Look};
use crate::ui::fmt;
use crate::ui::theme::{self, ansi};
use crate::view::Ctx;

const NARROW: u16 = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sort {
    Port,
    Program,
    Cpu,
    Mem,
    Clients,
    Age,
}

impl Sort {
    const ALL: [Self; 6] =
        [Self::Port, Self::Program, Self::Cpu, Self::Mem, Self::Clients, Self::Age];

    fn name(self) -> &'static str {
        match self {
            Self::Port => "Port",
            Self::Program => "Program",
            Self::Cpu => "CPU",
            Self::Mem => "Memory",
            Self::Clients => "Clients",
            Self::Age => "Uptime",
        }
    }

    fn next(self) -> Self {
        let i = Self::ALL.iter().position(|&s| s == self).unwrap_or(0);
        Self::ALL[(i + 1) % Self::ALL.len()]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Overview,
    Connections,
    Files,
    Environment,
}

impl Tab {
    const ALL: [Self; 4] = [Self::Overview, Self::Connections, Self::Files, Self::Environment];

    fn name(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Connections => "Connections",
            Self::Files => "Files",
            Self::Environment => "Environment",
        }
    }

    fn step(self, by: isize) -> Self {
        let i = Self::ALL.iter().position(|&t| t == self).unwrap_or(0) as isize;
        Self::ALL[(i + by).rem_euclid(Self::ALL.len() as isize) as usize]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Act {
    Stop,
    Kill,
    Pause,
    Open,
    Inspect,
    Back,
    Find,
    Sort,
    Proto,
    Folder,
    Copy,
    Reveal,
    Freeze,
    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Tap {
    Act(Act),
    Sort(Sort),
    Tab(Tab),
    Answer(bool),
}

struct Inspect {
    pid: u32,
    tab: Tab,
    scroll: usize,
    files: Vec<String>,
    env: Option<Vec<(String, String)>>,
    reveal: bool,
}

struct Ask {
    sig: Sig,
    pid: u32,
    what: String,
}

struct App {
    watch: Watch,
    rows: Vec<Port>,
    cursor: usize,
    scroll: usize,
    chosen: Option<Key>,
    sort: Sort,
    reverse: bool,
    proto: Option<Proto>,
    filter: String,
    typing: bool,
    only: Vec<u16>,
    ask: Option<Ask>,
    message: Option<(String, Instant)>,
    frozen: bool,
    every: Duration,
    inspect: Option<Inspect>,
    buttons: Vec<(u16, u16, u16, Tap)>,
    /// The pointer: the button under it lights up.
    hover: Option<(u16, u16)>,
    /// First screen row of the table body and how many rows it shows.
    table: (u16, u16),
    last_click: Option<(usize, Instant)>,
    anim: Anim,
}

pub fn run(only: &[u16], ctx: &Ctx) -> io::Result<()> {
    let mut app = App {
        watch: Watch::new(),
        rows: Vec::new(),
        cursor: 0,
        scroll: 0,
        chosen: None,
        sort: Sort::Port,
        reverse: false,
        proto: None,
        filter: String::new(),
        typing: false,
        only: only.to_vec(),
        ask: None,
        message: None,
        frozen: false,
        every: Duration::from_secs(1),
        inspect: None,
        buttons: Vec::new(),
        hover: None,
        table: (0, 0),
        last_click: None,
        anim: Anim::new(),
    };
    app.arrange();
    app.anim.intro(&app.rows);
    let mut screen = Screen::enter()?;
    let mut input = Reader::new();
    let mut next = Instant::now() + app.every;
    let mut frame = Vec::with_capacity(64 << 10);
    let mut draw = true;
    loop {
        if draw {
            frame.clear();
            let geo = Geometry::detect();
            app.draw(&mut frame, Geometry { rows: geo.rows.saturating_sub(2), ..geo })?;
            screen.out.write_all(&frame)?;
            screen.out.flush()?;
        }
        draw = true;

        let mut wait = next.saturating_duration_since(Instant::now());
        if app.anim.busy() {
            wait = wait.min(anim::FRAME);
        }
        if input.poll(wait)? {
            // A moving pointer only redraws when it crosses a button.
            let mut idle = true;
            while input.poll(Duration::ZERO)? {
                let event = match input.read()? {
                    // Rows count from under the blank first row.
                    Input::Event(Event::Mouse(mut m)) => {
                        m.row = m.row.checked_sub(1).unwrap_or(u16::MAX);
                        Input::Event(Event::Mouse(m))
                    }
                    other => other,
                };
                if let Input::Event(Event::Mouse(m)) = &event {
                    let crossed = app.point(m.row, m.column);
                    if m.kind == MouseEventKind::Moved {
                        idle &= !crossed;
                        continue;
                    }
                }
                idle = false;
                let quit = match event {
                    Input::Event(Event::Key(k)) if k.kind != KeyEventKind::Release => {
                        app.key(k, &mut screen, ctx)?
                    }
                    Input::Event(Event::Mouse(m)) => app.mouse(m, &mut screen, ctx)?,
                    Input::Event(Event::Resize(..)) => {
                        input.settle_resize(Duration::from_millis(40))?;
                        false
                    }
                    Input::Paste(text) if app.typing => {
                        app.filter.push_str(text.lines().next().unwrap_or(""));
                        app.arrange();
                        false
                    }
                    _ => false,
                };
                if quit {
                    return Ok(());
                }
            }
            draw = !idle || app.anim.busy();
        }
        // Due even while the pointer keeps moving.
        if Instant::now() >= next {
            draw = true;
            if !app.frozen {
                app.reload();
            }
            next = Instant::now() + app.every;
        }
        app.tick();
        if app.message.as_ref().is_some_and(|(_, at)| at.elapsed() > MESSAGE) {
            app.message = None;
            draw = true;
        }
    }
}

const MESSAGE: Duration = Duration::from_secs(4);

impl App {
    /// Note where the pointer is; true when it moved onto or off a button.
    fn point(&mut self, row: u16, col: u16) -> bool {
        let hot = |a: &Self| {
            a.buttons.iter().position(|&(r, from, to, _)| button::over(a.hover, r, from, to))
        };
        let before = hot(self);
        self.hover = Some((row, col));
        before != hot(self)
    }

    /// The SGR for a button at `row`, `from..to`, lit when the pointer is on it.
    fn look(&self, look: Look, (row, from, to): (u16, u16, u16)) -> String {
        button::style(look, button::over(self.hover, row, from, to))
    }

    /// Look again, noting which ports opened and closed.
    fn reload(&mut self) {
        let before = self.watch.ports.clone();
        let names: HashMap<u32, String> =
            self.watch.look.procs.values().map(|p| (p.pid, p.name.clone())).collect();
        self.watch.refresh();
        self.anim.changed(&before, &names, &self.watch.ports);
        self.arrange();
    }

    /// One frame of motion, and the check on a program being stopped.
    fn tick(&mut self) {
        if self.anim.step(&self.watch) {
            self.arrange();
        }
        let Some(s) = &self.anim.stopping else { return };
        if !alive(s.pid) {
            let s = self.anim.stopping.take().expect("checked above");
            self.reload();
            self.say(format!("✓ {} {}", s.sig.verb(), s.what));
        } else if s.since.elapsed() > Duration::from_secs(5) {
            let s = self.anim.stopping.take().expect("checked above");
            match s.sig {
                Sig::Stop => self.say(format!("{} is still running: X force-kills it", s.what)),
                _ => self.say(format!("{} won't exit", s.what)),
            }
        }
    }

    /// Filter and sort the ports, keeping the cursor on the same one.
    fn arrange(&mut self) {
        let needle = self.filter.to_lowercase();
        let watch = &self.watch;
        let mut rows: Vec<Port> = watch
            .ports
            .iter()
            .filter(|p| self.only.is_empty() || self.only.contains(&p.port))
            .filter(|p| self.proto.is_none_or(|proto| p.proto == proto))
            .filter(|p| needle.is_empty() || haystack(watch, p).contains(&needle))
            .cloned()
            .collect();
        let cpu = |p: &Port| p.pid.and_then(|pid| watch.cpu.get(&pid)).copied().unwrap_or(0.0);
        let proc = |p: &Port| watch.proc(p.pid);
        match self.sort {
            Sort::Port => rows.sort_by_key(|p| (p.port, p.proto)),
            Sort::Program => rows.sort_by_key(|p| (proc(p).map(|p| p.name.to_lowercase()), p.port)),
            Sort::Cpu => rows.sort_by(|a, b| cpu(b).total_cmp(&cpu(a)).then(a.port.cmp(&b.port))),
            Sort::Mem => rows.sort_by_key(|p| (std::cmp::Reverse(proc(p).map(|p| p.rss)), p.port)),
            Sort::Clients => rows.sort_by_key(|p| (std::cmp::Reverse(p.peers.len()), p.port)),
            Sort::Age => rows.sort_by_key(|p| (std::cmp::Reverse(proc(p).map(|p| p.age)), p.port)),
        }
        if self.reverse {
            rows.reverse();
        }
        // Closed ports stay a moment where they were, fading out.
        for g in &self.anim.ghosts {
            let p = &g.port;
            let shown = (self.only.is_empty() || self.only.contains(&p.port))
                && self.proto.is_none_or(|proto| p.proto == proto)
                && (needle.is_empty() || format!(":{} {}", p.port, g.name).contains(&needle));
            if shown && !rows.iter().any(|r| r.key() == p.key()) {
                let at = self
                    .rows
                    .iter()
                    .position(|r| r.key() == p.key())
                    .unwrap_or(rows.len())
                    .min(rows.len());
                rows.insert(at, p.clone());
            }
        }
        self.rows = rows;
        if let Some(key) = self.chosen
            && let Some(i) = self.rows.iter().position(|p| p.key() == key)
        {
            self.cursor = i;
        }
        self.cursor = self.cursor.min(self.rows.len().saturating_sub(1));
        self.chosen = self.rows.get(self.cursor).map(Port::key);
    }

    fn current(&self) -> Option<&Port> {
        self.rows.get(self.cursor)
    }

    fn pid(&self) -> Option<u32> {
        match &self.inspect {
            Some(i) => Some(i.pid),
            None => self.current()?.pid,
        }
    }

    fn move_to(&mut self, i: isize) {
        let last = self.rows.len().saturating_sub(1) as isize;
        let to = i.clamp(0, last.max(0)) as usize;
        if to != self.cursor {
            self.anim.trail = Some((self.cursor, Instant::now()));
        }
        self.cursor = to;
        self.chosen = self.rows.get(self.cursor).map(Port::key);
    }

    fn say(&mut self, text: impl Into<String>) {
        self.message = Some((text.into(), Instant::now()));
    }

    fn key(&mut self, key: KeyEvent, screen: &mut Screen, ctx: &Ctx) -> io::Result<bool> {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && key.code == KeyCode::Char('c') {
            return Ok(true);
        }
        if self.ask.is_some() {
            let yes = matches!(key.code, KeyCode::Char('y' | 'Y') | KeyCode::Enter);
            self.answer(yes);
            return Ok(false);
        }
        if self.typing {
            match key.code {
                KeyCode::Char(c) => self.filter.push(c),
                KeyCode::Backspace => {
                    self.filter.pop();
                }
                KeyCode::Esc => {
                    self.filter.clear();
                    self.typing = false;
                }
                KeyCode::Enter | KeyCode::Down | KeyCode::Up => self.typing = false,
                _ => {}
            }
            self.arrange();
            return Ok(false);
        }
        let page = self.table.1.max(1) as isize;
        if let Some(inspect) = &mut self.inspect {
            match key.code {
                KeyCode::Tab | KeyCode::Right | KeyCode::Char('l') => {
                    let tab = inspect.tab.step(1);
                    self.open_tab(tab);
                }
                KeyCode::BackTab | KeyCode::Left => {
                    let tab = inspect.tab.step(-1);
                    self.open_tab(tab);
                }
                KeyCode::Char(c @ '1'..='4') => self.open_tab(Tab::ALL[c as usize - '1' as usize]),
                KeyCode::Char('j') | KeyCode::Down => inspect.scroll += 1,
                KeyCode::Char('k') | KeyCode::Up => {
                    inspect.scroll = inspect.scroll.saturating_sub(1)
                }
                KeyCode::PageDown | KeyCode::Char(' ') => inspect.scroll += page as usize,
                KeyCode::PageUp => inspect.scroll = inspect.scroll.saturating_sub(page as usize),
                KeyCode::Char('g') | KeyCode::Home => inspect.scroll = 0,
                KeyCode::Char('v') => return self.act(Act::Reveal, screen, ctx),
                KeyCode::Esc | KeyCode::Char('h' | 'i') | KeyCode::Backspace => {
                    return self.act(Act::Back, screen, ctx);
                }
                KeyCode::Char('q') => return Ok(true),
                _ => return self.common(key, screen, ctx),
            }
            return Ok(false);
        }
        match key.code {
            KeyCode::Char('j') | KeyCode::Down => self.move_to(self.cursor as isize + 1),
            KeyCode::Char('k') | KeyCode::Up => self.move_to(self.cursor as isize - 1),
            KeyCode::PageDown => self.move_to(self.cursor as isize + page),
            KeyCode::PageUp => self.move_to(self.cursor as isize - page),
            KeyCode::Char('g') | KeyCode::Home => self.move_to(0),
            KeyCode::Char('G') | KeyCode::End => self.move_to(isize::MAX),
            KeyCode::Enter | KeyCode::Char('i' | 'l') => {
                return self.act(Act::Inspect, screen, ctx);
            }
            KeyCode::Char('/') => return self.act(Act::Find, screen, ctx),
            KeyCode::Char('s') => return self.act(Act::Sort, screen, ctx),
            KeyCode::Char('S') => {
                self.reverse = !self.reverse;
                self.arrange();
            }
            KeyCode::Tab => return self.act(Act::Proto, screen, ctx),
            KeyCode::Esc if !self.filter.is_empty() => {
                self.filter.clear();
                self.arrange();
            }
            KeyCode::Char('q') | KeyCode::Esc => return Ok(true),
            _ => return self.common(key, screen, ctx),
        }
        Ok(false)
    }

    /// Keys that mean the same in the list and the inspector.
    fn common(&mut self, key: KeyEvent, screen: &mut Screen, ctx: &Ctx) -> io::Result<bool> {
        let act = match key.code {
            KeyCode::Char('x') | KeyCode::Delete => Act::Stop,
            KeyCode::Char('X' | 'K') => Act::Kill,
            KeyCode::Char('p') => Act::Pause,
            KeyCode::Char('o') => Act::Open,
            KeyCode::Char('f') => Act::Folder,
            KeyCode::Char('c' | 'y') => Act::Copy,
            KeyCode::Char(' ') => Act::Freeze,
            KeyCode::Char('+' | '=') => {
                self.every = (self.every / 2).max(Duration::from_millis(250));
                self.say(format!("Every {:.2}s", self.every.as_secs_f32()));
                return Ok(false);
            }
            KeyCode::Char('-') => {
                self.every = (self.every * 2).min(Duration::from_secs(8));
                self.say(format!("Every {:.2}s", self.every.as_secs_f32()));
                return Ok(false);
            }
            _ => return Ok(false),
        };
        self.act(act, screen, ctx)
    }

    fn open_tab(&mut self, tab: Tab) {
        let Some(inspect) = &mut self.inspect else { return };
        inspect.tab = tab;
        inspect.scroll = 0;
        match tab {
            Tab::Files => inspect.files = sys::files(inspect.pid),
            Tab::Environment => inspect.env = sys::environment(inspect.pid),
            _ => {}
        }
    }

    fn act(&mut self, act: Act, screen: &mut Screen, ctx: &Ctx) -> io::Result<bool> {
        let pid = self.pid();
        let name = pid.and_then(|p| self.watch.proc(Some(p))).map(|p| p.name.clone());
        let label = |pid: u32| format!("{} ({pid})", name.as_deref().unwrap_or("?"));
        match act {
            Act::Stop | Act::Kill => match pid {
                Some(pid) => {
                    let sig = if act == Act::Kill { Sig::Kill } else { Sig::Stop };
                    self.ask = Some(Ask { sig, pid, what: label(pid) });
                }
                None => self.say("Owned by another user: run sudo eyo ports to manage it"),
            },
            Act::Pause => {
                if let Some(pid) = pid {
                    let paused = self.watch.proc(Some(pid)).is_some_and(|p| p.stopped);
                    let sig = if paused { Sig::Resume } else { Sig::Pause };
                    self.send(sig, pid, &label(pid));
                }
            }
            Act::Open => match self.current().and_then(Port::url) {
                Some(url) => {
                    let _ = ops::open(std::path::Path::new(&url));
                    self.say(format!("Opening {url}"));
                }
                None => self.say("Nothing to open: it isn't a TCP port"),
            },
            Act::Copy => {
                let text = self.current().and_then(Port::url).or(pid.map(|p| p.to_string()));
                if let Some(text) = text {
                    screen.out.write_all(ops::clipboard(&text).as_bytes())?;
                    self.say(format!("Copied {text}"));
                }
            }
            Act::Folder => {
                match pid.and_then(|p| self.watch.proc(Some(p))).and_then(|p| p.cwd.clone()) {
                    Some(dir) => screen.suspend(|| crate::tui::run(&dir, ctx, None, None))?,
                    None => self.say("Its folder isn't visible to you"),
                }
            }
            Act::Inspect => {
                if let Some(pid) = pid {
                    self.anim.tab = None;
                    self.inspect = Some(Inspect {
                        pid,
                        tab: Tab::Overview,
                        scroll: 0,
                        files: Vec::new(),
                        env: None,
                        reveal: false,
                    });
                } else if self.current().is_some() {
                    self.say("Owned by another user: run sudo eyo ports to inspect it");
                }
            }
            Act::Back => self.inspect = None,
            Act::Reveal => {
                if let Some(i) = &mut self.inspect {
                    if i.tab != Tab::Environment {
                        self.open_tab(Tab::Environment);
                    } else {
                        i.reveal = !i.reveal;
                    }
                }
            }
            Act::Find => {
                self.inspect = None;
                self.typing = true;
            }
            Act::Sort => {
                self.sort = self.sort.next();
                self.reverse = false;
                self.arrange();
                self.say(format!("Sorted by {}", self.sort.name()));
            }
            Act::Proto => {
                self.proto = match self.proto {
                    None => Some(Proto::Tcp),
                    Some(Proto::Tcp) => Some(Proto::Udp),
                    Some(Proto::Udp) => None,
                };
                self.arrange();
            }
            Act::Freeze => {
                self.frozen = !self.frozen;
                self.say(if self.frozen { "Paused updates" } else { "Updating again" });
            }
            Act::Quit => return Ok(true),
        }
        Ok(false)
    }

    fn answer(&mut self, yes: bool) {
        let Some(ask) = self.ask.take() else { return };
        if yes {
            self.send(ask.sig, ask.pid, &ask.what);
            if matches!(ask.sig, Sig::Stop | Sig::Kill) {
                self.inspect = None;
            }
        }
    }

    fn send(&mut self, sig: Sig, pid: u32, what: &str) {
        match signal(pid, sig) {
            // Stopping takes a moment: a spinner runs until it has exited.
            Ok(()) if matches!(sig, Sig::Stop | Sig::Kill) => {
                self.message = None;
                let what = what.to_owned();
                self.anim.stopping = Some(anim::Stopping { pid, what, sig, since: Instant::now() });
            }
            Ok(()) => {
                self.say(format!("{} {what}", sig.verb()));
                self.reload();
            }
            Err(e) => self.say(format!("{what}: {e}")),
        }
    }

    fn mouse(&mut self, m: MouseEvent, screen: &mut Screen, ctx: &Ctx) -> io::Result<bool> {
        let (row, col) = (m.row, m.column);
        match m.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                let tap = self.buttons.iter().find(|b| b.0 == row && (b.1..b.2).contains(&col));
                if let Some(&(.., tap)) = tap {
                    return match tap {
                        Tap::Act(act) => self.act(act, screen, ctx),
                        Tap::Sort(sort) => {
                            if self.sort == sort {
                                self.reverse = !self.reverse;
                            } else {
                                (self.sort, self.reverse) = (sort, false);
                            }
                            self.arrange();
                            Ok(false)
                        }
                        Tap::Tab(tab) => {
                            self.open_tab(tab);
                            Ok(false)
                        }
                        Tap::Answer(yes) => {
                            self.answer(yes);
                            Ok(false)
                        }
                    };
                }
                let (top, height) = self.table;
                if self.inspect.is_none() && row >= top && row < top + height {
                    let i = self.scroll + usize::from(row - top);
                    if i < self.rows.len() {
                        // A second tap on the same row opens it.
                        let again = self.last_click.is_some_and(|(j, at)| {
                            j == i && at.elapsed() < Duration::from_millis(600)
                        }) || (i == self.cursor && self.last_click.is_none());
                        self.move_to(i as isize);
                        self.last_click = Some((i, Instant::now()));
                        if again {
                            self.last_click = None;
                            return self.act(Act::Inspect, screen, ctx);
                        }
                    }
                }
            }
            MouseEventKind::ScrollDown => match &mut self.inspect {
                Some(i) => i.scroll += 3,
                None => self.move_to(self.cursor as isize + 1),
            },
            MouseEventKind::ScrollUp => match &mut self.inspect {
                Some(i) => i.scroll = i.scroll.saturating_sub(3),
                None => self.move_to(self.cursor as isize - 1),
            },
            _ => {}
        }
        Ok(false)
    }
}

/// What the filter searches: port, program, command, folder, user.
fn haystack(watch: &Watch, p: &Port) -> String {
    let mut text = format!(":{} {} {} ", p.port, p.proto.name(), p.bind());
    if let Some(proc) = watch.proc(p.pid) {
        text += &proc.name;
        text.push(' ');
        text += &proc.cmd.join(" ");
        if let Some(cwd) = &proc.cwd {
            text.push(' ');
            text += &fs::pretty(cwd);
        }
    }
    text.push(' ');
    text += &watch.user(p.uid);
    text.to_lowercase()
}

// ---------------------------------------------------------------- drawing

/// Draws one row down: Ghostty and Rex paint the edge rows' background out
/// into the window padding, so the first and last rows stay blank.
struct Pen<'a> {
    out: &'a mut Vec<u8>,
}

impl Pen<'_> {
    fn at(&mut self, row: u16, col: u16, text: &str) -> io::Result<()> {
        write!(self.out, "\x1b[{};{}H{text}", row + 2, col + 1)
    }

    /// A rounded box with a title in its top edge, like btop's.
    fn frame(
        &mut self,
        (x, y, w, h): (u16, u16, u16, u16),
        title: &str,
        right: &str,
    ) -> io::Result<()> {
        if w < 4 || h < 2 {
            return Ok(());
        }
        let (edge, bold, reset) = (border(), ansi::BOLD, ansi::RESET);
        let inner = usize::from(w - 2);
        let title = fmt::ellipsize(title, inner.saturating_sub(4));
        let right = if title.width() + fmt::visible_width(right) + 8 <= inner { right } else { "" };
        let used =
            title.width() + 3 + if right.is_empty() { 0 } else { fmt::visible_width(right) + 3 };
        let fill = "─".repeat(inner.saturating_sub(used));
        let right =
            if right.is_empty() { String::new() } else { format!(" {reset}{right}{edge} ─") };
        self.at(
            y,
            x,
            &format!("{edge}╭─ {reset}{bold}{title}{reset}{edge} {fill}{right}╮{reset}"),
        )?;
        for r in 1..h - 1 {
            self.at(y + r, x, &format!("{edge}│{reset}"))?;
            self.at(y + r, x + w - 1, &format!("{edge}│{reset}"))?;
        }
        self.at(y + h - 1, x, &format!("{edge}╰{}╯{reset}", "─".repeat(inner)))
    }
}

fn border() -> String {
    ansi::fg(fade_target())
}

/// The colour things fade into: the box edges, just above the background.
fn fade_target() -> u32 {
    match theme::get().mode {
        theme::Mode::Dark => 0x3e4452,
        theme::Mode::Light => 0xc8ccd4,
    }
}

/// The first `width` visible columns of a styled line, nothing added.
fn cut(line: &str, width: usize) -> String {
    let mut out = String::new();
    let mut used = 0;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            out.push(c);
            for c in chars.by_ref() {
                out.push(c);
                if c.is_ascii_alphabetic() {
                    break;
                }
            }
            continue;
        }
        let cw = unicode_width::UnicodeWidthChar::width(c).unwrap_or(0);
        if used + cw > width {
            break;
        }
        used += cw;
        out.push(c);
    }
    out + ansi::RESET
}

fn heat(pct: f32) -> String {
    let t = theme::get();
    ansi::fg(match pct {
        p if p >= 60.0 => t.red,
        p if p >= 20.0 => t.yellow,
        _ => t.green,
    })
}

/// One row of eighths: the last `width` samples, scaled to `top`.
fn spark(values: impl DoubleEndedIterator<Item = f32>, width: usize, top: f32) -> String {
    const BARS: [char; 9] = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    let mut cells: Vec<char> = values
        .rev()
        .take(width)
        .map(|v| {
            let level = (v / top.max(f32::EPSILON) * 8.0).round().clamp(0.0, 8.0) as usize;
            if v > 0.0 { BARS[level.max(1)] } else { BARS[0] }
        })
        .collect();
    cells.reverse();
    let pad = width - cells.len();
    format!("{:pad$}{}", "", cells.into_iter().collect::<String>())
}

/// A graph `rows` tall, the newest sample on the right; rows top first, each
/// coloured from green at the bottom to red at the top like btop's.
fn graph(values: &[f32], width: usize, rows: usize, top: f32) -> Vec<String> {
    const BARS: [char; 9] = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    let t = theme::get();
    let start = values.len().saturating_sub(width);
    let shown = &values[start..];
    let pad = width - shown.len();
    (0..rows)
        .rev()
        .map(|r| {
            let height = (r as f32 + 0.5) / rows as f32;
            let color = match height {
                h if h > 0.75 => t.red,
                h if h > 0.45 => t.yellow,
                _ => t.green,
            };
            let mut line = format!("{}{:pad$}", ansi::fg(color), "");
            for &v in shown {
                let eighths = (v / top.max(f32::EPSILON) * (rows * 8) as f32).round() as usize;
                let cell = eighths.saturating_sub(r * 8).min(8);
                line.push(if v > 0.0 && r == 0 && cell == 0 { '▁' } else { BARS[cell] });
            }
            line + ansi::RESET
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq)]
enum Col {
    Port,
    Proto,
    Bind,
    Program,
    Pid,
    User,
    Cpu,
    Mem,
    Clients,
    Up,
    Folder,
}

impl Col {
    fn spec(self) -> (&'static str, usize, bool, Option<Sort>) {
        match self {
            Self::Port => ("Port", 7, false, Some(Sort::Port)),
            Self::Proto => ("Proto", 5, false, None),
            Self::Bind => ("Bind", 15, false, None),
            Self::Program => ("Program", 14, false, Some(Sort::Program)),
            Self::Pid => ("PID", 7, true, None),
            Self::User => ("User", 8, false, None),
            Self::Cpu => ("CPU", 13, true, Some(Sort::Cpu)),
            Self::Mem => ("Memory", 8, true, Some(Sort::Mem)),
            Self::Clients => ("Clients", 7, true, Some(Sort::Clients)),
            Self::Up => ("Uptime", 8, true, Some(Sort::Age)),
            Self::Folder => ("Folder", 14, false, None),
        }
    }
}

/// The columns that fit, dropping the least useful first; Folder takes
/// what is left over.
fn columns(width: usize) -> Vec<(Col, usize)> {
    use Col::*;
    let order = [Port, Program, Cpu, Mem, Folder, Bind, Pid, Clients, User, Up, Proto];
    let shown = [Port, Proto, Bind, Program, Pid, User, Cpu, Mem, Clients, Up, Folder];
    let mut keep = Vec::new();
    let mut used = 0;
    for col in order {
        let w = col.spec().1 + 1;
        if used + w <= width {
            used += w;
            keep.push(col);
        }
    }
    let spare = width.saturating_sub(used);
    shown
        .into_iter()
        .filter(|c| keep.contains(c))
        .map(|c| {
            let w = c.spec().1;
            (c, if c == Folder { w + spare } else { w })
        })
        .collect()
}

impl App {
    fn draw(&mut self, out: &mut Vec<u8>, geo: Geometry) -> io::Result<()> {
        let (w, h) = (geo.cols, geo.rows);
        self.buttons.clear();
        out.extend_from_slice(b"\x1b[?2026h\x1b[H\x1b[2J");
        let narrow = w < NARROW;
        let dock = if narrow { 2 } else { 1 };
        let mut pen = Pen { out };
        let top = if h >= 24 && !narrow {
            self.header(&mut pen, w)?;
            3
        } else {
            self.header_line(&mut pen, w)?;
            1
        };
        let body = h.saturating_sub(top + dock);
        if self.inspect.is_some() {
            self.inspector(&mut pen, (0, top, w, body))?;
        } else {
            let detail = match (narrow, body) {
                (_, ..14) => 0,
                (true, _) => 8,
                (false, b) => (b * 2 / 5).clamp(9, 14),
            };
            self.list(&mut pen, (0, top, w, body - detail))?;
            if detail > 0 {
                let area = (0, top + body - detail, w, detail);
                if w >= 100 {
                    let left = w * 3 / 5;
                    self.program(&mut pen, (area.0, area.1, left, area.3))?;
                    self.activity(&mut pen, (left, area.1, w - left, area.3))?;
                } else {
                    self.program(&mut pen, area)?;
                }
            }
        }
        self.bottom(&mut pen, w, h, narrow)?;
        out.extend_from_slice(b"\x1b[?2026l");
        Ok(())
    }

    fn summary(&self) -> String {
        let n = self.watch.ports.len();
        let programs = {
            let mut pids: Vec<u32> = self.watch.ports.iter().filter_map(|p| p.pid).collect();
            pids.sort_unstable();
            pids.dedup();
            pids.len()
        };
        let public = self.watch.ports.iter().filter(|p| p.public()).count();
        let orange = ansi::fg(theme::get().orange);
        let mut text = format!(
            "{}{} · {}",
            ansi::BOLD,
            fmt::count(n, "port"),
            fmt::count(programs, "program")
        );
        if public > 0 {
            text += &format!(" · {orange}{public} open to the network");
        }
        text + ansi::RESET
    }

    /// A dot that lights up on every refresh and dims until the next.
    fn heartbeat(&self) -> String {
        let t = theme::get();
        let color = ansi::fade(t.green, fade_target(), ease(progress(self.anim.beat, anim::BEAT)));
        format!("{color}●{}", ansi::RESET)
    }

    fn header(&self, pen: &mut Pen, w: u16) -> io::Result<()> {
        let clock = jiff::ZonedDateTime::now().strftime("%H:%M:%S").to_string();
        let every = if self.frozen {
            format!("{}paused{}", ansi::fg(theme::get().yellow), ansi::RESET)
        } else {
            format!("{} every {}s", self.heartbeat(), trim(self.every.as_secs_f32()))
        };
        pen.frame((0, 0, w, 3), "eyo ports", &format!("{clock} · {every}"))?;
        let host = &self.watch.look.host;
        let subtle = ansi::subtle();
        let reset = ansi::RESET;
        let used = self.anim.host_mem();
        let bar_w = 12;
        let mem = format!(
            "{subtle}mem{reset} {}{}{reset} {}{subtle}/{}{reset}",
            "",
            meter(used, bar_w),
            fmt::size(host.mem_used),
            fmt::size(host.mem_total)
        );
        let [a, b, c] = host.load;
        let load = format!("{subtle}load{reset} {a:.2} {b:.2} {c:.2}");
        let up = format!("{subtle}up{reset} {}", age(host.uptime));
        let left = self.summary();
        let inner = usize::from(w.saturating_sub(4));
        let mut right = vec![mem, load, up];
        while !right.is_empty()
            && fmt::visible_width(&left)
                + right.iter().map(|r| fmt::visible_width(r) + 3).sum::<usize>()
                > inner
        {
            right.pop();
        }
        let right = right.join("   ");
        let gap = inner.saturating_sub(fmt::visible_width(&left) + fmt::visible_width(&right));
        pen.at(1, 2, &format!("{left}{:gap$}{right}", ""))
    }

    fn header_line(&mut self, pen: &mut Pen, w: u16) -> io::Result<()> {
        let accent = ansi::accent();
        let state =
            if self.frozen { " · paused".to_owned() } else { format!(" {}", self.heartbeat()) };
        let title = format!("{accent}{}ports{}{state}  ", ansi::BOLD, ansi::RESET);
        let left = format!("{title}{}", self.summary());
        let left = if fmt::visible_width(&left) > usize::from(w) - 1 { title } else { left };
        let quit = format!("{} ✕ {}", self.look(Look::Plain, (0, w - 4, w - 1)), ansi::RESET);
        self.buttons.push((0, w - 4, w, Tap::Act(Act::Quit)));
        pen.at(0, w - 4, &quit)?;
        pen.at(0, 1, &fmt::ellipsize(&left, usize::from(w).saturating_sub(6)))
    }

    fn list(&mut self, pen: &mut Pen, (x, y, w, h): (u16, u16, u16, u16)) -> io::Result<()> {
        let proto = match self.proto {
            None => "tcp + udp",
            Some(Proto::Tcp) => "tcp",
            Some(Proto::Udp) => "udp",
        };
        let title = if self.typing || !self.filter.is_empty() {
            let cursor = if self.typing { "█" } else { "" };
            format!("ports  /{}{cursor}", self.filter)
        } else {
            "ports".into()
        };
        let right = format!("{} · {proto}", self.rows.len());
        pen.frame((x, y, w, h), &title, &right)?;
        self.buttons.push((
            y,
            x + w.saturating_sub(right.width() as u16 + 4),
            x + w - 2,
            Tap::Act(Act::Proto),
        ));
        if h < 4 {
            self.table = (0, 0);
            return Ok(());
        }
        let inner = usize::from(w - 2);
        let cols = columns(inner.saturating_sub(1));
        let (subtle, bold, reset) = (ansi::subtle(), ansi::BOLD, ansi::RESET);
        let mut header = String::new();
        let mut cx = x + 2;
        for &(col, cw) in &cols {
            let (name, _, right, sort) = col.spec();
            let arrow = match sort {
                Some(s) if s == self.sort => {
                    if self.reverse {
                        "▴"
                    } else {
                        "▾"
                    }
                }
                _ => "",
            };
            let label = format!("{name}{arrow}");
            let hot = sort.is_some() && button::over(self.hover, y + 1, cx, cx + cw as u16);
            let style = match (hot, arrow.is_empty()) {
                (true, _) => button::style(Look::Quiet, true),
                (false, true) => subtle.clone(),
                (false, false) => bold.to_owned(),
            };
            header += &format!("{style}{}{reset} ", fmt::fit(&label, cw, right));
            if let Some(sort) = sort {
                self.buttons.push((y + 1, cx, cx + cw as u16, Tap::Sort(sort)));
            }
            cx += cw as u16 + 1;
        }
        pen.at(y + 1, x + 2, &header)?;

        let height = h - 3;
        self.table = (y + 2, height);
        let height = usize::from(height);
        if self.cursor < self.scroll {
            self.scroll = self.cursor;
        } else if self.cursor >= self.scroll + height {
            self.scroll = self.cursor + 1 - height;
        }
        self.scroll = self.scroll.min(self.rows.len().saturating_sub(height));
        if self.rows.is_empty() {
            let text = if !self.filter.is_empty() || !self.only.is_empty() {
                "Nothing matches"
            } else {
                "Nothing is listening"
            };
            return pen.at(y + 2, x + 2, &format!("{subtle}{text}{reset}"));
        }
        let t = theme::get();
        let selection = ansi::selection();
        let stripe = ansi::stripe();
        let stopping = self.anim.stopping.as_ref().map(|s| (s.pid, s.since));
        for (n, p) in self.rows.iter().enumerate().skip(self.scroll).take(height) {
            let ghost = self.anim.ghost(p.key());
            let born = self.anim.born.get(&p.key()).copied();
            // Rows of the opening cascade wait for their turn.
            if born.is_some_and(|at| at > Instant::now()) {
                continue;
            }
            let proc = if ghost.is_some() { None } else { self.watch.proc(p.pid) };
            let cpu = p.pid.map_or(0.0, |pid| self.anim.cpu(pid));
            let trail = self.anim.trail.filter(|&(i, _)| i == n).map(|(_, at)| at);
            let bg = if let Some(g) = ghost {
                ansi::tint(t.red, 0.40 * (1.0 - progress(g.at, anim::GHOST)))
            } else if let Some((_, since)) = stopping.filter(|&(pid, _)| p.pid == Some(pid)) {
                // A slow red pulse while it shuts down.
                let phase = since.elapsed().as_secs_f32() * std::f32::consts::TAU / 0.9;
                ansi::tint(t.red, 0.16 + 0.12 * phase.sin())
            } else if n == self.cursor {
                selection.clone()
            } else if let Some(at) = born {
                ansi::tint(t.green, 0.45 * (1.0 - progress(at, anim::FADE_IN)))
            } else if let Some(at) = trail {
                ansi::tint(t.blue, 0.22 * (1.0 - ease(progress(at, anim::TRAIL))))
            } else if n % 2 == 1 {
                stripe.clone().unwrap_or_default()
            } else {
                String::new()
            };
            let mut line = bg.clone();
            for &(col, cw) in &cols {
                let right = col.spec().2;
                let cell = match col {
                    Col::Port => format!("{bold}{}", fmt::fit(&format!(":{}", p.port), cw, right)),
                    Col::Proto => format!("{subtle}{}", fmt::fit(p.proto.name(), cw, right)),
                    Col::Bind => {
                        let color = if p.public() { ansi::fg(t.orange) } else { ansi::fg(t.green) };
                        format!("{color}{}", fmt::fit(&p.bind(), cw, right))
                    }
                    Col::Program => match proc {
                        Some(pr) if pr.stopped => format!(
                            "{}{}",
                            ansi::fg(t.yellow),
                            fmt::fit(&format!("‖ {}", pr.name), cw, right)
                        ),
                        Some(pr) => format!("{bold}{}", fmt::fit(&pr.name, cw, right)),
                        None => match ghost {
                            Some(g) => fmt::fit(&g.name, cw, right),
                            None => format!("{subtle}{}", fmt::fit("(another user)", cw, right)),
                        },
                    },
                    Col::Pid => format!(
                        "{subtle}{}",
                        fmt::fit(&p.pid.map_or("—".into(), |p| p.to_string()), cw, right)
                    ),
                    Col::User => fmt::fit(&self.watch.user(p.uid), cw, right),
                    Col::Cpu => {
                        let text = format!("{cpu:.1}%");
                        if cw >= 12 && proc.is_some() {
                            let line_w = cw - 7;
                            let history = p.pid.and_then(|pid| self.watch.history.get(&pid));
                            let s = history.map_or(" ".repeat(line_w), |h| {
                                spark(h.cpu.iter().copied(), line_w, peak(&h.cpu))
                            });
                            format!("{}{s} {}", heat(cpu), fmt::fit(&text, 6, true))
                        } else {
                            format!("{}{}", heat(cpu), fmt::fit(&text, cw, right))
                        }
                    }
                    Col::Mem => fmt::fit(
                        &proc.map_or("—".into(), |p| fmt::size(self.anim.mem(p.pid))),
                        cw,
                        right,
                    ),
                    Col::Clients => {
                        let n = p.peers.len();
                        let style = if n > 0 { ansi::fg(t.cyan) } else { subtle.clone() };
                        format!("{style}{}", fmt::fit(&n.to_string(), cw, right))
                    }
                    Col::Up => format!(
                        "{subtle}{}",
                        fmt::fit(&proc.map_or("—".into(), |p| age(p.age)), cw, right)
                    ),
                    Col::Folder => {
                        let folder = proc.and_then(|p| p.cwd.as_deref()).map(fs::pretty);
                        fmt::fit(folder.as_deref().unwrap_or(""), cw, right)
                    }
                };
                line += &cell;
                line += reset;
                line += &bg;
                line.push(' ');
            }
            let pad = inner.saturating_sub(1 + cols.iter().map(|c| c.1 + 1).sum::<usize>());
            line += &format!("{:pad$}{reset}", "");
            let mut line = format!("{bg} {reset}{line}");
            if let Some(g) = ghost {
                // Struck through and fading, then wiped away from the right.
                let t_ = progress(g.at, anim::GHOST);
                let color = ansi::fade(t.red, fade_target(), ease(t_));
                line = format!("{bg}{color}\x1b[9m{}{reset}", strip(&line));
                let keep = 1.0 - ease(((t_ - 0.6) / 0.4).max(0.0));
                line = cut(&line, (inner as f32 * keep) as usize);
            } else if let Some(at) = born {
                line = cut(&line, (inner as f32 * ease(progress(at, anim::WIPE))) as usize);
            }
            pen.at(y + 2 + (n - self.scroll) as u16, x + 1, &line)?;
        }
        Ok(())
    }

    /// The facts about the chosen program, one per line.
    fn facts(&mut self, width: usize) -> (String, Vec<(String, String)>) {
        let (subtle, reset) = (ansi::subtle(), ansi::RESET);
        let t = theme::get();
        let Some(port) = self.current().cloned().or_else(|| {
            let pid = self.inspect.as_ref()?.pid;
            self.watch.ports.iter().find(|p| p.pid == Some(pid)).cloned()
        }) else {
            return ("program".into(), Vec::new());
        };
        let pid = self.pid().or(port.pid);
        let Some(proc) = self.watch.proc(pid).cloned() else {
            let user = self.watch.user(port.uid);
            return (
                format!(":{}", port.port),
                vec![
                    ("Owner".into(), user),
                    (
                        "".into(),
                        format!(
                            "{subtle}Its program belongs to another user; sudo eyo ports shows it{reset}"
                        ),
                    ),
                    ("Address".into(), port.addresses()),
                ],
            );
        };
        let mut lines = Vec::new();
        let command = proc.cmd.join(" ");
        lines.push(("Command".into(), fmt::ellipsize(&command, width)));
        if let Some(cwd) = &proc.cwd {
            let branch = self
                .watch
                .branch(cwd)
                .map(|b| format!("  {} {b}{reset}", ansi::fg(t.purple)))
                .unwrap_or_default();
            lines.push(("Folder".into(), format!("{}{branch}", fs::pretty(cwd))));
        }
        let mine: Vec<String> = self
            .watch
            .ports
            .iter()
            .filter(|p| p.pid == Some(proc.pid))
            .map(|p| {
                let color = if p.public() { ansi::fg(t.orange) } else { ansi::fg(t.green) };
                format!(
                    "{}:{}{reset} {subtle}{} {color}{}{reset}",
                    ansi::BOLD,
                    p.port,
                    p.proto.name(),
                    p.bind()
                )
            })
            .collect();
        lines.push(("Listens".into(), mine.join(&format!("{subtle},{reset} "))));
        if port.addrs.iter().any(|a| !a.is_unspecified() && !a.is_loopback())
            || port.addrs.len() > 1
        {
            lines.push(("Address".into(), port.addresses()));
        }
        let all_peers: Vec<std::net::IpAddr> = self
            .watch
            .ports
            .iter()
            .filter(|p| p.pid == Some(proc.pid))
            .flat_map(|p| p.peers.iter().copied())
            .collect();
        let mut peers = all_peers.clone();
        peers.sort();
        peers.dedup();
        let clients = if all_peers.is_empty() {
            format!("{subtle}none connected{reset}")
        } else {
            let from: Vec<String> = peers.iter().take(4).map(ToString::to_string).collect();
            let more =
                if peers.len() > 4 { format!(" +{}", peers.len() - 4) } else { String::new() };
            format!("{} from {}{more}", all_peers.len(), from.join(", "))
        };
        lines.push(("Clients".into(), clients));
        let parent = self
            .watch
            .proc(Some(proc.ppid))
            .map_or(format!("{}", proc.ppid), |p| format!("{} ({})", p.name, p.pid));
        let state = if proc.stopped {
            format!("  {}‖ paused{reset}", ansi::fg(t.yellow))
        } else {
            String::new()
        };
        lines.push((
            "Runs".into(),
            format!(
                "as {} · up {} · parent {parent}{state}",
                self.watch.user(Some(proc.uid)),
                age(proc.age)
            ),
        ));
        lines.push((
            "Uses".into(),
            format!(
                "{} · {} · {}",
                fmt::size(proc.rss),
                fmt::count(proc.threads as usize, "thread"),
                fmt::count(proc.fds as usize, "open file")
            ),
        ));
        (format!("{} · {}", proc.name, proc.pid), lines)
    }

    fn program(&mut self, pen: &mut Pen, (x, y, w, h): (u16, u16, u16, u16)) -> io::Result<()> {
        let inner = usize::from(w.saturating_sub(4));
        let label_w = if w < NARROW { 0 } else { 9 };
        let (title, lines) = self.facts(inner.saturating_sub(label_w));
        let cpu = self.pid().map(|p| self.anim.cpu(p));
        let right =
            cpu.map(|c| format!("{}{c:.1}% cpu{}", heat(c), ansi::RESET)).unwrap_or_default();
        pen.frame((x, y, w, h), &title, &right)?;
        let subtle = ansi::subtle();
        let reset = ansi::RESET;
        let room = usize::from(h.saturating_sub(2));
        let narrow = w < NARROW || w < 100;
        // Without the activity box, a small CPU line goes first.
        let mut shown = 0;
        if narrow
            && let Some(history) = self.pid().and_then(|p| self.watch.history.get(&p))
            && room > lines.len()
        {
            let s = spark(history.cpu.iter().copied(), inner.min(60), 100.0);
            pen.at(y + 1, x + 2, &format!("{}{s}{reset}", heat(cpu.unwrap_or(0.0))))?;
            shown = 1;
        }
        for (i, (label, value)) in lines.into_iter().take(room - shown).enumerate() {
            let row = y + 1 + (i + shown) as u16;
            let text = if label_w == 0 {
                value
            } else {
                format!("{subtle}{}{reset}{value}", fmt::fit(&label, label_w, false))
            };
            let text = clip(&text, inner);
            pen.at(row, x + 2, &text)?;
        }
        Ok(())
    }

    fn activity(&self, pen: &mut Pen, (x, y, w, h): (u16, u16, u16, u16)) -> io::Result<()> {
        pen.frame((x, y, w, h), "activity", "")?;
        let Some(history) = self.pid().and_then(|p| self.watch.history.get(&p)) else {
            return Ok(());
        };
        let inner = usize::from(w.saturating_sub(4));
        let rows = usize::from(h.saturating_sub(2));
        let (subtle, reset) = (ansi::subtle(), ansi::RESET);
        // CPU moves, so it gets the graph, scaled to its own peak; memory
        // barely does, so it gets a line measured against the machine's.
        let graph_rows = rows.saturating_sub(2).max(1);
        let cpu: Vec<f32> = history.cpu.iter().copied().collect();
        let top = peak(&history.cpu);
        for (i, line) in graph(&cpu, inner, graph_rows, top).into_iter().enumerate() {
            pen.at(y + 1 + i as u16, x + 2, &line)?;
        }
        let now = self.pid().map_or(0.0, |p| self.anim.cpu(p));
        pen.at(y + 1, x + 2, &format!("{subtle}cpu {reset}{}{now:.1}%{reset}", heat(now)))?;
        let scale = format!("{subtle}{}%{reset}", top.round());
        pen.at(y + 1, x + w - 2 - fmt::visible_width(&scale) as u16, &scale)?;
        if rows >= 3 {
            let mem = history.mem.back().copied().unwrap_or(0);
            let most = history.mem.iter().copied().max().unwrap_or(mem);
            let total = self.watch.look.host.mem_total.max(1);
            let share = mem as f64 / total as f64;
            let text = format!(
                "{subtle}mem {reset}{} {subtle}· {:.1}% of RAM · peak {}{reset}",
                fmt::size(mem),
                share * 100.0,
                fmt::size(most)
            );
            pen.at(y + h - 2, x + 2, &clip(&text, inner))?;
        }
        Ok(())
    }

    fn inspector(&mut self, pen: &mut Pen, (x, y, w, h): (u16, u16, u16, u16)) -> io::Result<()> {
        let Some(pid) = self.inspect.as_ref().map(|i| i.pid) else { return Ok(()) };
        let inner = usize::from(w.saturating_sub(4));
        let (title, facts) = self.facts(inner.saturating_sub(10));
        let alive = self.watch.look.procs.contains_key(&pid);
        let right = if alive {
            let cpu = self.anim.cpu(pid);
            format!("{}{cpu:.1}% cpu{}", heat(cpu), ansi::RESET)
        } else {
            format!("{}exited{}", ansi::fg(theme::get().red), ansi::RESET)
        };
        pen.frame((x, y, w, h), &title, &right)?;
        let Some(inspect) = &self.inspect else { return Ok(()) };
        let tab = inspect.tab;
        // The tabs, as a segmented control.
        let (subtle, bold, reset) = (ansi::subtle(), ansi::BOLD, ansi::RESET);
        let on = format!("{bold}{}", ansi::accent());
        let mut cx = x + 2;
        let short = w < 70;
        for t in Tab::ALL {
            let name = if short { &t.name()[..4.min(t.name().len())] } else { t.name() };
            let label = format!(" {name} ");
            let lw = label.width() as u16;
            let style = if t == tab {
                on.clone()
            } else if button::over(self.hover, y + 1, cx, cx + lw) {
                button::style(Look::Quiet, true)
            } else {
                subtle.clone()
            };
            pen.at(y + 1, cx, &format!("{style}{label}{reset}"))?;
            self.buttons.push((y + 1, cx, cx + lw, Tap::Tab(t)));
            if t == tab {
                self.anim.tab_to = (f32::from(cx), f32::from(lw));
            }
            cx += lw + 1;
        }
        // The underline glides to the chosen tab, in eighths of a cell.
        let (ux, uw) = *self.anim.tab.get_or_insert(self.anim.tab_to);
        pen.at(
            y + 2,
            x + 1,
            &format!("{}{}", ansi::accent(), underline(ux - f32::from(x + 1), uw, w - 2)),
        )?;
        pen.at(y + 2, x + 1, reset)?;

        let mut lines: Vec<String> = Vec::new();
        let label = |l: &str| format!("{subtle}{}{reset}", fmt::fit(l, 10, false));
        let proc = self.watch.proc(Some(pid)).cloned();
        match tab {
            Tab::Overview => {
                for (l, v) in facts {
                    if l == "Command" {
                        continue;
                    }
                    lines.push(format!("{}{v}", label(&l)));
                }
                if let Some(proc) = &proc {
                    lines.push(String::new());
                    lines.push(format!("{subtle}Command{reset}"));
                    for chunk in wrap(&proc.cmd.join(" "), inner.saturating_sub(2)) {
                        lines.push(format!("  {chunk}"));
                    }
                }
                if let Some(history) = self.watch.history.get(&pid) {
                    let cpu: Vec<f32> = history.cpu.iter().copied().collect();
                    let top = peak(&history.cpu);
                    lines.push(String::new());
                    let now = self.anim.cpu(pid);
                    lines.push(format!("{subtle}CPU{reset} {}{now:.1}%{reset}", heat(now)));
                    lines.extend(graph(&cpu, inner, 4, top));
                }
            }
            Tab::Connections => {
                let socks: Vec<&sys::Sock> =
                    self.watch.look.socks.iter().filter(|s| s.pid == Some(pid)).collect();
                lines.push(format!(
                    "{subtle}{} {} {} {}{reset}",
                    fmt::fit("Proto", 5, false),
                    fmt::fit("Local", 28, false),
                    fmt::fit("Remote", 28, false),
                    "State"
                ));
                for s in socks {
                    let state = match s.state {
                        State::Listen if s.proto == Proto::Udp => "bound",
                        State::Listen => "listening",
                        State::Established => "connected",
                        State::Other(o) => o,
                    };
                    let remote = s.remote.map_or("—".into(), |r| r.to_string());
                    lines.push(format!(
                        "{} {} {} {state}",
                        fmt::fit(s.proto.name(), 5, false),
                        fmt::fit(&s.local.to_string(), 28, false),
                        fmt::fit(&remote, 28, false)
                    ));
                }
            }
            Tab::Files => {
                if inspect.files.is_empty() {
                    lines.push(format!("{subtle}No open files you are allowed to see{reset}"));
                }
                for f in &inspect.files {
                    lines.push(f.clone());
                }
            }
            Tab::Environment => match &inspect.env {
                None => lines.push(format!("{subtle}Its environment isn't readable by you{reset}")),
                Some(vars) => {
                    let hint = if inspect.reveal { "v hides values" } else { "v shows values" };
                    lines.push(format!(
                        "{subtle}{} · {hint}{reset}",
                        fmt::count(vars.len(), "variable")
                    ));
                    for (k, v) in vars {
                        let v = if inspect.reveal {
                            v.clone()
                        } else {
                            "•".repeat(v.chars().count().min(12))
                        };
                        lines.push(format!("{bold}{k}{reset}{subtle}={reset}{v}"));
                    }
                }
            },
        }

        let room = usize::from(h.saturating_sub(4));
        let scroll = inspect.scroll.min(lines.len().saturating_sub(room));
        if let Some(i) = &mut self.inspect {
            i.scroll = scroll;
        }
        for (i, line) in lines.iter().skip(scroll).take(room).enumerate() {
            pen.at(y + 3 + i as u16, x + 2, &clip(line, inner))?;
        }
        if lines.len() > room {
            let pos =
                format!("{}–{} of {}", scroll + 1, (scroll + room).min(lines.len()), lines.len());
            pen.at(y + h - 1, x + w - pos.width() as u16 - 3, &format!("{subtle} {pos} {reset}"))?;
        }
        Ok(())
    }

    /// The last rows: a question, a message, or the buttons.
    fn bottom(&mut self, pen: &mut Pen, w: u16, h: u16, narrow: bool) -> io::Result<()> {
        let (subtle, reset) = (ansi::subtle(), ansi::RESET);
        let row = h - 1;
        if let Some(ask) = &self.ask {
            let q = match ask.sig {
                Sig::Kill => format!("Force-kill {}?", ask.what),
                _ => format!("Stop {}?", ask.what),
            };
            let q = fmt::ellipsize(&q, usize::from(w).saturating_sub(16));
            let red = ansi::fg(theme::get().red);
            pen.at(row, 1, &format!("{red}{}{q}{reset}", ansi::BOLD))?;
            let mut cx = 1 + q.width() as u16 + 2;
            for (label, yes) in [(" Yes ", true), (" No ", false)] {
                let lw = label.width() as u16;
                let look = if yes { Look::Danger } else { Look::Plain };
                let hot = button::over(self.hover, row, cx, cx + lw)
                    || narrow && button::over(self.hover, row - 1, cx, cx + lw);
                pen.at(row, cx, &format!("{}{label}{reset}", button::style(look, hot)))?;
                self.buttons.push((row, cx, cx + lw, Tap::Answer(yes)));
                if narrow {
                    self.buttons.push((row - 1, cx, cx + lw, Tap::Answer(yes)));
                }
                cx += lw + 1;
            }
            return Ok(());
        }
        let paused = self.watch.proc(self.pid()).is_some_and(|p| p.stopped);
        let pause = if paused { ("▶", "Resume") } else { ("‖", "Pause") };
        let mut items: Vec<(&str, &str, Act)> = Vec::new();
        if self.inspect.is_some() {
            items.push(("‹", "Back", Act::Back));
        }
        items.extend([
            ("■", "Stop", Act::Stop),
            ("✕", "Kill", Act::Kill),
            (pause.0, pause.1, Act::Pause),
            ("↗", "Open", Act::Open),
        ]);
        if self.inspect.is_none() {
            items.push(("≡", if narrow { "Info" } else { "Inspect" }, Act::Inspect));
            items.push(("/", "Find", Act::Find));
            items.push(("⇅", self.sort.name(), Act::Sort));
        } else if self.inspect.as_ref().is_some_and(|i| i.tab == Tab::Environment) {
            items.push(("◐", "Reveal", Act::Reveal));
        } else {
            items.push(("⌂", "Folder", Act::Folder));
        }
        if narrow {
            // A two-row dock of equal buttons, big enough for a thumb.
            let items: Vec<_> = items.into_iter().take(6).collect();
            let n = items.len() as u16;
            let band = ansi::stripe().unwrap_or_default();
            for r in [row - 1, row] {
                pen.at(r, 0, &format!("{band}{:w$}{reset}", "", w = usize::from(w)))?;
            }
            for (i, (icon, label, act)) in items.into_iter().enumerate() {
                let i = i as u16;
                let (from, to) = (i * w / n, (i + 1) * w / n);
                let cw = usize::from(to - from);
                let label = fmt::ellipsize(label, cw.saturating_sub(1));
                let danger = matches!(act, Act::Stop | Act::Kill);
                let color = if danger { ansi::fg(theme::get().red) } else { ansi::BOLD.to_owned() };
                let hot = button::over(self.hover, row - 1, from, to)
                    || button::over(self.hover, row, from, to);
                let lit = button::style(if danger { Look::Danger } else { Look::Plain }, true);
                let bg = if hot { &lit } else { &band };
                for (r, text, st) in [(row - 1, icon, &color), (row, label.as_str(), &subtle)] {
                    let pad = cw.saturating_sub(text.width());
                    let (l, rr) = (pad / 2, pad - pad / 2);
                    pen.at(
                        r,
                        from,
                        &format!("{bg}{:l$}{st}{text}{reset}{bg}{:rr$}{reset}", "", ""),
                    )?;
                    self.buttons.push((r, from, to, Tap::Act(act)));
                }
            }
            if let Some(text) = self.notice(usize::from(w) - 2) {
                pen.at(row - 2, 1, &text)?;
            }
            return Ok(());
        }
        let mut cx = 1;
        let hints = format!("{subtle}q quit{reset}");
        let limit = w.saturating_sub(10);
        for (icon, label, act) in items {
            let text = format!(" {icon} {label} ");
            let lw = text.width() as u16;
            if cx + lw > limit {
                break;
            }
            let danger = matches!(act, Act::Stop | Act::Kill);
            let look = if danger { Look::Danger } else { Look::Plain };
            let st = self.look(look, (row, cx, cx + lw));
            pen.at(row, cx, &format!("{st}{text}{reset}"))?;
            self.buttons.push((row, cx, cx + lw, Tap::Act(act)));
            cx += lw + 1;
        }
        if let Some(text) = self.notice(usize::from(w.saturating_sub(cx + 9))) {
            pen.at(row, cx + 1, &text)?;
        }
        self.buttons.push((row, w - 7, w - 1, Tap::Act(Act::Quit)));
        if button::over(self.hover, row, w - 7, w - 1) {
            return pen.at(
                row,
                w - 7,
                &format!("{}q quit{reset}", button::style(Look::Quiet, true)),
            );
        }
        pen.at(row, w - 7, &hints)
    }

    /// The spinner while a program stops, else the message: typed out as
    /// it arrives, faded as it leaves.
    fn notice(&self, room: usize) -> Option<String> {
        let t = theme::get();
        let reset = ansi::RESET;
        if let Some(s) = &self.anim.stopping {
            const SPIN: [char; 10] = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];
            let elapsed = s.since.elapsed();
            let frame = SPIN[(elapsed.as_millis() / 80) as usize % SPIN.len()];
            let verb = if s.sig == Sig::Kill { "Killing" } else { "Stopping" };
            let text = format!("{frame} {verb} {}… {:.1}s", s.what, elapsed.as_secs_f32());
            return Some(format!("{}{}{reset}", ansi::fg(t.yellow), fmt::ellipsize(&text, room)));
        }
        let (text, at) = self.message.as_ref()?;
        let age = at.elapsed().as_secs_f32();
        let typed = ease(age / 0.25);
        let shown: String =
            text.chars().take((text.chars().count() as f32 * typed).ceil() as usize).collect();
        let leaving = ((age - (MESSAGE.as_secs_f32() - 0.6)) / 0.6).clamp(0.0, 1.0);
        let base = if text.starts_with('✓') { t.green } else { t.blue };
        let color = ansi::fade(base, fade_target(), leaving);
        Some(format!("{color}{}{reset}", fmt::ellipsize(&shown, room)))
    }
}

/// A line of `width` cells with a bar from `x` (fractional, so it can glide)
/// `w` cells long.
fn underline(x: f32, w: f32, width: u16) -> String {
    let start = x;
    let end = start + w;
    (0..width)
        .map(|i| {
            let (a, b) = (f32::from(i), f32::from(i) + 1.0);
            let cover = (b.min(end) - a.max(start)).clamp(0.0, 1.0);
            if cover >= 0.5 { '▔' } else { ' ' }
        })
        .collect()
}

/// A bar on a visible track, coloured by how full it is.
fn meter(fraction: f64, width: usize) -> String {
    const PARTS: [char; 8] = [' ', '▏', '▎', '▍', '▌', '▋', '▊', '▉'];
    let eighths = (fraction.clamp(0.0, 1.0) * (width * 8) as f64).round() as usize;
    let (full, part) = (eighths / 8, eighths % 8);
    let track = border().replace("[38;", "[48;");
    let mut out = format!("{}{track}{}", heat((fraction * 100.0) as f32), "█".repeat(full));
    if part > 0 {
        out.push(PARTS[part]);
    }
    let rest = width.saturating_sub(full + usize::from(part > 0));
    out + &" ".repeat(rest) + ansi::RESET
}

/// The top of a sparkline: a quiet program still shows its small bumps.
fn peak(values: &std::collections::VecDeque<f32>) -> f32 {
    values.iter().copied().fold(10.0, f32::max)
}

fn trim(secs: f32) -> String {
    let s = format!("{secs:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// Escapes out, for recolouring a line.
fn strip(line: &str) -> String {
    let mut out = String::new();
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            chars.by_ref().find(|c| c.is_ascii_alphabetic());
        } else {
            out.push(c);
        }
    }
    out
}

/// Cut a styled line to `width` visible columns.
fn clip(line: &str, width: usize) -> String {
    if fmt::visible_width(line) <= width {
        return line.to_owned();
    }
    let mut out = String::new();
    let mut used = 0;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            out.push(c);
            for c in chars.by_ref() {
                out.push(c);
                if c.is_ascii_alphabetic() {
                    break;
                }
            }
            continue;
        }
        let cw = unicode_width::UnicodeWidthChar::width(c).unwrap_or(0);
        if used + cw + 1 > width {
            out.push('…');
            break;
        }
        used += cw;
        out.push(c);
    }
    out + ansi::RESET
}

fn wrap(text: &str, width: usize) -> Vec<String> {
    let width = width.max(10);
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split(' ') {
        if !line.is_empty() && line.width() + 1 + word.width() > width {
            lines.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line += word;
        while line.width() > width {
            let cut: String = line.chars().take(width).collect();
            line = line.chars().skip(width).collect();
            lines.push(cut);
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_fit_and_folder_takes_the_rest() {
        for width in [20, 40, 58, 80, 120, 200] {
            let cols = columns(width);
            let used: usize = cols.iter().map(|c| c.1 + 1).sum();
            assert!(used <= width + 1, "{width}: {used}");
            assert!(cols.iter().any(|c| c.0 == Col::Port));
        }
        assert!(columns(200).iter().any(|c| c.0 == Col::Proto), "wide screens show everything");
        assert!(!columns(40).iter().any(|c| c.0 == Col::Proto));
    }

    #[test]
    fn graphs_fill_from_the_bottom() {
        theme::init(theme::Mode::Dark, None);
        let rows = graph(&[0.0, 50.0, 100.0], 3, 2, 100.0);
        let plain: Vec<String> = rows.iter().map(|r| strip(r)).collect();
        assert_eq!(plain, ["  █", " ██"]);
        assert_eq!(strip(&spark([0.0, 100.0].into_iter(), 4, 100.0)), "   █");
    }

    #[test]
    fn clips_styled_text_by_what_shows() {
        let s = format!("{}hello{} world", ansi::BOLD, ansi::RESET);
        assert_eq!(fmt::visible_width(&clip(&s, 8)), 8);
        assert_eq!(clip("short", 10), "short");
    }
}
