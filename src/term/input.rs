//! Terminal input for the file manager, read and parsed here rather than by
//! crossterm, because crossterm turns sequences it does not know into key
//! presses: an OSC 72 drag-and-drop message would arrive as `t`, `o`, `=`…
//! and trigger actions. This yields the same key and mouse events, plus
//! drag-and-drop commands and bracketed pastes.

use std::collections::VecDeque;
use std::io::{self, Read};
use std::os::fd::AsFd;
use std::time::{Duration, Instant};

use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers, MouseButton, MouseEvent,
    MouseEventKind,
};

use super::probe;
use crate::ui::theme::{Colors, Mode};

/// One parsed OSC 72 message (a chunk of one, when it carries `m=1`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Dnd {
    pub t: u8,
    pub more: bool,
    pub o: i32,
    pub x: i32,
    pub y: i32,
    pub xp: i32,
    pub yp: i32,
    pub payload: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Input {
    Event(Event),
    Dnd(Dnd),
    Paste(String),
    /// The terminal switched theme (mode 2031); `Some` says to which. Ask
    /// for its colours with `probe::ask_colors`: they arrive as `Colors`.
    Theme(Option<Mode>),
    Colors(Colors),
}

pub struct Reader {
    buf: Vec<u8>,
    ready: VecDeque<Input>,
    /// The first chunk of a chunked OSC 72 message: later chunks inherit it.
    chunked: Option<Dnd>,
    paste: Option<Vec<u8>>,
    size: Option<(u16, u16)>,
    /// Colour replies gathered until the device attributes that end them.
    colors: Option<Colors>,
}

/// A lone ESC is the Esc key once nothing follows it this quickly.
const ESC_WAIT: Duration = Duration::from_millis(25);

impl Reader {
    pub fn new() -> Self {
        Self {
            buf: Vec::new(),
            ready: VecDeque::new(),
            chunked: None,
            paste: None,
            size: size(),
            colors: None,
        }
    }

    /// Whether input is ready within `timeout`.
    pub fn poll(&mut self, timeout: Duration) -> io::Result<bool> {
        let deadline = Instant::now() + timeout;
        loop {
            if !self.ready.is_empty() {
                return Ok(true);
            }
            self.check_resize();
            if !self.ready.is_empty() {
                return Ok(true);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            let wait = if self.buf.is_empty() {
                left.min(Duration::from_millis(50))
            } else {
                left.min(ESC_WAIT)
            };
            if readable(wait)? {
                self.fill()?;
                self.parse(false);
            } else if !self.buf.is_empty() {
                // Nothing more came: what is left (a lone ESC) stands alone.
                self.parse(true);
                // A string still unfinished waits for more, but not past the
                // deadline: spinning here would freeze the screen.
                if self.ready.is_empty() && Instant::now() >= deadline {
                    return Ok(false);
                }
            } else if Instant::now() >= deadline {
                return Ok(!self.ready.is_empty());
            }
        }
    }

    pub fn read(&mut self) -> io::Result<Input> {
        loop {
            if let Some(input) = self.ready.pop_front() {
                return Ok(input);
            }
            self.poll(Duration::from_secs(3600))?;
        }
    }

    /// Skip further resizes until none comes for `quiet`; other input is kept.
    pub fn settle_resize(&mut self, quiet: Duration) -> io::Result<()> {
        let mut kept = VecDeque::new();
        while self.poll(quiet)? {
            while let Some(input) = self.ready.pop_front() {
                if !matches!(input, Input::Event(Event::Resize(..))) {
                    kept.push_back(input);
                }
            }
            if !kept.is_empty() {
                break;
            }
        }
        kept.append(&mut self.ready);
        self.ready = kept;
        Ok(())
    }

    fn fill(&mut self) -> io::Result<()> {
        let mut chunk = [0u8; 64 << 10];
        let n = io::stdin().lock().read(&mut chunk)?;
        self.buf.extend_from_slice(&chunk[..n]);
        Ok(())
    }

    fn check_resize(&mut self) {
        let now = size();
        if now.is_some() && now != self.size {
            self.size = now;
            if let Some((cols, rows)) = now {
                self.ready.push_back(Input::Event(Event::Resize(cols, rows)));
            }
        }
    }

    /// Turn buffered bytes into inputs; `flush` treats a trailing partial
    /// sequence as complete (a bare ESC becomes the Esc key).
    fn parse(&mut self, flush: bool) {
        loop {
            if self.buf.is_empty() {
                return;
            }
            if let Some(paste) = &mut self.paste {
                const END: &[u8] = b"\x1b[201~";
                if let Some(at) = find(&self.buf, END) {
                    paste.extend_from_slice(&self.buf[..at]);
                    self.buf.drain(..at + END.len());
                    let text = String::from_utf8_lossy(&self.paste.take().unwrap_or_default())
                        .into_owned();
                    self.ready.push_back(Input::Paste(text));
                    continue;
                }
                // Keep a possible partial end marker for the next read.
                let keep = self.buf.len().min(END.len() - 1);
                let take = self.buf.len() - keep;
                paste.extend(self.buf.drain(..take));
                return;
            }
            match parse_one(&self.buf, flush) {
                Parsed::Need => return,
                Parsed::Skip(n) => drop(self.buf.drain(..n)),
                Parsed::Event(n, event) => {
                    self.buf.drain(..n);
                    self.ready.push_back(Input::Event(event));
                }
                Parsed::PasteStart(n) => {
                    self.buf.drain(..n);
                    self.paste = Some(Vec::new());
                }
                Parsed::Osc(n, body) => {
                    self.buf.drain(..n);
                    if let Some(rest) = body.strip_prefix(b"72;") {
                        let cmd = self.dnd(rest);
                        self.ready.push_back(Input::Dnd(cmd));
                    } else {
                        self.color(&body);
                    }
                }
                Parsed::Theme(n, mode) => {
                    self.buf.drain(..n);
                    self.ready.push_back(Input::Theme(mode));
                }
                Parsed::Attributes(n) => {
                    self.buf.drain(..n);
                    let colors = self.colors.take().unwrap_or_default();
                    self.ready.push_back(Input::Colors(colors));
                }
            }
        }
    }

    /// A reply to `probe::ask_colors`: the background, text or a palette entry.
    fn color(&mut self, body: &[u8]) -> Option<()> {
        let body = std::str::from_utf8(body).ok()?;
        let reply = format!("\x1b]{body}\x1b\\");
        let mut fields = body.split(';');
        let key = fields.next()?;
        let colors = self.colors.get_or_insert_with(Colors::default);
        match key {
            "11" => colors.background = probe::parse_osc(&reply, "]11;"),
            "10" => colors.foreground = probe::parse_osc(&reply, "]10;"),
            "4" => {
                let i: usize = fields.next()?.parse().ok()?;
                *colors.palette.get_mut(i)? = probe::parse_osc(&reply, &format!("]4;{i};"));
            }
            _ => return None,
        }
        Some(())
    }

    fn dnd(&mut self, body: &[u8]) -> Dnd {
        let mut cmd = parse_dnd(body);
        if let Some(first) = &self.chunked {
            cmd = Dnd { more: cmd.more, payload: cmd.payload, ..first.clone() };
        }
        self.chunked =
            if cmd.more { Some(Dnd { payload: Vec::new(), ..cmd.clone() }) } else { None };
        cmd
    }
}

enum Parsed {
    Need,
    Skip(usize),
    Event(usize, Event),
    PasteStart(usize),
    Osc(usize, Vec<u8>),
    Theme(usize, Option<Mode>),
    /// Device attributes (`CSI ? … c`), which end a batch of queries.
    Attributes(usize),
}

fn key(code: KeyCode, modifiers: KeyModifiers) -> Event {
    Event::Key(KeyEvent { code, modifiers, kind: KeyEventKind::Press, state: KeyEventState::NONE })
}

fn parse_one(buf: &[u8], flush: bool) -> Parsed {
    let none = KeyModifiers::NONE;
    match buf[0] {
        0x1b => match buf.get(1) {
            None if flush => Parsed::Event(1, key(KeyCode::Esc, none)),
            None => Parsed::Need,
            // Alone, ESC [ is Alt+[, not the start of a sequence.
            Some(b'[') if flush && buf.len() == 2 => {
                Parsed::Event(2, key(KeyCode::Char('['), KeyModifiers::ALT))
            }
            Some(b'[') => csi(buf),
            // Replies the terminal sends: OSC starts with a number, kitty
            // graphics APC with G, DCS with a number or one of `+>=$|`.
            // Anything else after ESC is a key pressed with Alt.
            Some(&c @ (b']' | b'P' | b'_')) => match buf.get(2) {
                None if !flush => Parsed::Need,
                Some(&n)
                    if (c == b']' && n.is_ascii_digit())
                        || (c == b'_' && n == b'G')
                        || (c == b'P' && (n.is_ascii_digit() || b"+>=$|".contains(&n))) =>
                {
                    string(buf)
                }
                _ => Parsed::Event(2, key(KeyCode::Char(c as char), KeyModifiers::ALT)),
            },
            Some(b'O') => match buf.get(2) {
                None if flush => Parsed::Event(2, key(KeyCode::Char('O'), KeyModifiers::ALT)),
                None => Parsed::Need,
                Some(&c) => match cursor_key(c) {
                    Some(code) => Parsed::Event(3, key(code, none)),
                    None => Parsed::Skip(3),
                },
            },
            Some(0x1b) => Parsed::Event(1, key(KeyCode::Esc, none)),
            Some(_) => match parse_one(&buf[1..], flush) {
                Parsed::Event(n, Event::Key(mut k)) => {
                    k.modifiers |= KeyModifiers::ALT;
                    Parsed::Event(n + 1, Event::Key(k))
                }
                Parsed::Need => Parsed::Need,
                _ => Parsed::Skip(2),
            },
        },
        b'\r' | b'\n' => Parsed::Event(1, key(KeyCode::Enter, none)),
        b'\t' => Parsed::Event(1, key(KeyCode::Tab, none)),
        0x7f | 0x08 => Parsed::Event(1, key(KeyCode::Backspace, none)),
        0x00 => Parsed::Event(1, key(KeyCode::Char(' '), KeyModifiers::CONTROL)),
        c @ 0x01..=0x1a => {
            Parsed::Event(1, key(KeyCode::Char((c - 1 + b'a') as char), KeyModifiers::CONTROL))
        }
        c @ 0x1c..=0x1f => {
            Parsed::Event(1, key(KeyCode::Char((c - 0x1c + b'4') as char), KeyModifiers::CONTROL))
        }
        _ => {
            let len = utf8_len(buf[0]);
            if buf.len() < len {
                return Parsed::Need;
            }
            match std::str::from_utf8(&buf[..len]).ok().and_then(|s| s.chars().next()) {
                Some(c) => {
                    let mods = if c.is_uppercase() { KeyModifiers::SHIFT } else { none };
                    Parsed::Event(len, key(KeyCode::Char(c), mods))
                }
                None => Parsed::Skip(1),
            }
        }
    }
}

fn utf8_len(first: u8) -> usize {
    match first {
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf7 => 4,
        _ => 1,
    }
}

fn cursor_key(c: u8) -> Option<KeyCode> {
    Some(match c {
        b'A' => KeyCode::Up,
        b'B' => KeyCode::Down,
        b'C' => KeyCode::Right,
        b'D' => KeyCode::Left,
        b'H' => KeyCode::Home,
        b'F' => KeyCode::End,
        b'P'..=b'S' => KeyCode::F(c - b'P' + 1),
        _ => return None,
    })
}

/// xterm modifier parameter: 1 + (shift 1, alt 2, ctrl 4).
fn modifiers(param: Option<u16>) -> KeyModifiers {
    let bits = param.unwrap_or(1).saturating_sub(1);
    let mut m = KeyModifiers::NONE;
    if bits & 1 != 0 {
        m |= KeyModifiers::SHIFT;
    }
    if bits & 2 != 0 {
        m |= KeyModifiers::ALT;
    }
    if bits & 4 != 0 {
        m |= KeyModifiers::CONTROL;
    }
    m
}

fn csi(buf: &[u8]) -> Parsed {
    let Some(end) = buf[2..].iter().position(|b| (0x40..=0x7e).contains(b)).map(|i| i + 2) else {
        return Parsed::Need;
    };
    let n = end + 1;
    let body = &buf[2..end];
    let fin = buf[end];
    if let Some(sgr) = body.strip_prefix(b"<") {
        return mouse(sgr, fin).map_or(Parsed::Skip(n), |e| Parsed::Event(n, e));
    }
    let params: Vec<Option<u16>> = body
        .split(|&b| b == b';')
        .map(|p| std::str::from_utf8(p).ok().and_then(|s| s.parse().ok()))
        .collect();
    if let Some(private) = body.strip_prefix(b"?") {
        return match (fin, private) {
            (b'n', b"997;1") => Parsed::Theme(n, Some(Mode::Dark)),
            (b'n', b"997;2") => Parsed::Theme(n, Some(Mode::Light)),
            (b'n', p) if p.starts_with(b"997;") => Parsed::Theme(n, None),
            (b'c', _) => Parsed::Attributes(n),
            _ => Parsed::Skip(n),
        };
    }
    let first = params.first().copied().flatten();
    let mods = modifiers(params.get(1).copied().flatten());
    match fin {
        b'Z' => Parsed::Event(n, key(KeyCode::BackTab, KeyModifiers::SHIFT)),
        b'~' => match first {
            Some(200) => Parsed::PasteStart(n),
            Some(code) => {
                let k = match code {
                    1 | 7 => KeyCode::Home,
                    2 => KeyCode::Insert,
                    3 => KeyCode::Delete,
                    4 | 8 => KeyCode::End,
                    5 => KeyCode::PageUp,
                    6 => KeyCode::PageDown,
                    11..=15 => KeyCode::F((code - 10) as u8),
                    17..=21 => KeyCode::F((code - 11) as u8),
                    23 | 24 => KeyCode::F((code - 12) as u8),
                    _ => return Parsed::Skip(n),
                };
                Parsed::Event(n, key(k, mods))
            }
            None => Parsed::Skip(n),
        },
        c => match cursor_key(c) {
            Some(code) => Parsed::Event(n, key(code, mods)),
            None => Parsed::Skip(n),
        },
    }
}

/// SGR mouse: `CSI < b ; col ; row M|m`, 1-based.
fn mouse(body: &[u8], fin: u8) -> Option<Event> {
    let text = std::str::from_utf8(body).ok()?;
    let mut parts = text.split(';').map(|p| p.parse::<u16>().ok());
    let (b, col, row) = (parts.next()??, parts.next()??, parts.next()??);
    let mut modifiers = KeyModifiers::NONE;
    if b & 4 != 0 {
        modifiers |= KeyModifiers::SHIFT;
    }
    if b & 8 != 0 {
        modifiers |= KeyModifiers::ALT;
    }
    if b & 16 != 0 {
        modifiers |= KeyModifiers::CONTROL;
    }
    let button = match b & 0b11 {
        0 => MouseButton::Left,
        1 => MouseButton::Middle,
        _ => MouseButton::Right,
    };
    let kind = if b & 64 != 0 {
        match b & 0b11 {
            0 => MouseEventKind::ScrollUp,
            1 => MouseEventKind::ScrollDown,
            2 => MouseEventKind::ScrollLeft,
            _ => MouseEventKind::ScrollRight,
        }
    } else if b & 32 != 0 {
        if b & 0b11 == 3 { MouseEventKind::Moved } else { MouseEventKind::Drag(button) }
    } else if fin == b'm' {
        MouseEventKind::Up(button)
    } else {
        MouseEventKind::Down(button)
    };
    Some(Event::Mouse(MouseEvent {
        kind,
        column: col.saturating_sub(1),
        row: row.saturating_sub(1),
        modifiers,
    }))
}

/// OSC, DCS, APC and PM strings, up to BEL or ST. Only OSC bodies are kept.
fn string(buf: &[u8]) -> Parsed {
    let osc = buf[1] == b']';
    let mut i = 2;
    while i < buf.len() {
        match buf[i] {
            0x07 => return done(buf, osc, i, 1),
            0x1b if buf.get(i + 1) == Some(&b'\\') => return done(buf, osc, i, 2),
            0x1b if i + 1 == buf.len() => return Parsed::Need,
            _ => i += 1,
        }
    }
    Parsed::Need
}

fn done(buf: &[u8], osc: bool, at: usize, terminator: usize) -> Parsed {
    if osc {
        Parsed::Osc(at + terminator, buf[2..at].to_vec())
    } else {
        Parsed::Skip(at + terminator)
    }
}

/// Keeps a running screen in the desktop's light or dark theme: when the
/// terminal reports a switch, ask for its new colours and rebuild the theme.
#[derive(Default)]
pub struct FollowTheme {
    /// A switch was reported and its colours are on the way.
    asked: Option<Option<Mode>>,
}

impl FollowTheme {
    /// True once the theme changed and the screen should be drawn afresh.
    pub fn handle(&mut self, input: &Input, out: &mut impl io::Write) -> io::Result<bool> {
        match input {
            Input::Theme(hint) => {
                self.asked = Some(*hint);
                probe::ask_colors(out)?;
                Ok(false)
            }
            Input::Colors(colors) => match self.asked.take() {
                Some(hint) => {
                    crate::ui::theme::switch(*colors, hint);
                    Ok(true)
                }
                None => Ok(false),
            },
            _ => Ok(false),
        }
    }
}

/// `key=value:key=value;payload`, as kitty writes it.
pub fn parse_dnd(body: &[u8]) -> Dnd {
    let (meta, payload) = match body.iter().position(|&b| b == b';') {
        Some(i) => (&body[..i], body[i + 1..].to_vec()),
        None => (body, Vec::new()),
    };
    let mut cmd = Dnd { payload, ..Dnd::default() };
    for field in meta.split(|&b| b == b':') {
        let Some(eq) = field.iter().position(|&b| b == b'=') else { continue };
        let (k, v) = (&field[..eq], &field[eq + 1..]);
        if k.len() != 1 || v.is_empty() {
            continue;
        }
        let num = || std::str::from_utf8(v).ok().and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
        match k[0] {
            b't' => cmd.t = v[0],
            b'm' => cmd.more = v[0] == b'1',
            b'o' => cmd.o = num(),
            b'x' => cmd.x = num(),
            b'y' => cmd.y = num(),
            b'X' => cmd.xp = num(),
            b'Y' => cmd.yp = num(),
            _ => {}
        }
    }
    cmd
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn readable(timeout: Duration) -> io::Result<bool> {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    let stdin = io::stdin();
    let fd = stdin.as_fd();
    let mut fds = [PollFd::new(&fd, PollFlags::IN)];
    let ts = Timespec { tv_sec: timeout.as_secs() as _, tv_nsec: timeout.subsec_nanos() as _ };
    match poll(&mut fds, Some(&ts)) {
        Ok(n) => Ok(n > 0),
        Err(rustix::io::Errno::INTR) => Ok(false),
        Err(e) => Err(e.into()),
    }
}

fn size() -> Option<(u16, u16)> {
    let ws = rustix::termios::tcgetwinsize(io::stdout()).ok()?;
    (ws.ws_col > 0).then_some((ws.ws_col, ws.ws_row))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(bytes: &[u8]) -> Vec<Input> {
        let mut r = Reader {
            buf: bytes.to_vec(),
            ready: VecDeque::new(),
            chunked: None,
            paste: None,
            size: None,
            colors: None,
        };
        r.parse(true);
        r.ready.into_iter().collect()
    }

    fn k(code: KeyCode, m: KeyModifiers) -> Input {
        Input::Event(key(code, m))
    }

    #[test]
    fn keys_and_mouse() {
        let n = KeyModifiers::NONE;
        assert_eq!(
            all(b"jG\x1b[A\x1b[1;5C\x17\x1b[Z\x1b"),
            [
                k(KeyCode::Char('j'), n),
                k(KeyCode::Char('G'), KeyModifiers::SHIFT),
                k(KeyCode::Up, n),
                k(KeyCode::Right, KeyModifiers::CONTROL),
                k(KeyCode::Char('w'), KeyModifiers::CONTROL),
                k(KeyCode::BackTab, KeyModifiers::SHIFT),
                k(KeyCode::Esc, n),
            ]
        );
        let Input::Event(Event::Mouse(m)) = &all(b"\x1b[<0;10;5M")[0] else { panic!() };
        assert_eq!((m.kind, m.column, m.row), (MouseEventKind::Down(MouseButton::Left), 9, 4));
        let Input::Event(Event::Mouse(m)) = &all(b"\x1b[<65;1;1M")[0] else { panic!() };
        assert_eq!(m.kind, MouseEventKind::ScrollDown);
    }

    #[test]
    fn dnd_and_paste_never_become_keys() {
        let got = all(b"\x1b]72;t=o:x=3:y=7\x1b\\\x1b[200~/a b\n/c\x1b[201~q");
        assert_eq!(got.len(), 3);
        assert_eq!(got[0], Input::Dnd(Dnd { t: b'o', x: 3, y: 7, ..Dnd::default() }));
        assert_eq!(got[1], Input::Paste("/a b\n/c".into()));
        assert_eq!(got[2], k(KeyCode::Char('q'), KeyModifiers::NONE));
    }

    #[test]
    fn chunks_inherit_the_first_metadata() {
        let got = all(b"\x1b]72;t=r:x=2:m=1;QUJD\x1b\\\x1b]72;m=0;REVG\x1b\\");
        let Input::Dnd(second) = &got[1] else { panic!() };
        assert_eq!(
            (second.t, second.x, second.more, &second.payload[..]),
            (b'r', 2, false, &b"REVG"[..])
        );
    }

    #[test]
    fn a_pause_mid_sequence_loses_nothing() {
        let mut r = Reader {
            buf: b"\x1b]72;t=r:x=1;QUJD".to_vec(),
            ready: VecDeque::new(),
            chunked: None,
            paste: None,
            size: None,
            colors: None,
        };
        r.parse(true);
        assert!(r.ready.is_empty(), "a quiet moment is not the end of a sequence");
        r.buf.extend_from_slice(b"REVG\x1b\\");
        r.parse(false);
        let Some(Input::Dnd(cmd)) = r.ready.pop_front() else { panic!() };
        assert_eq!(cmd.payload, b"QUJDREVG");
    }

    #[test]
    fn alt_brackets_are_keys_not_sequences() {
        let alt = KeyModifiers::ALT;
        assert_eq!(
            all(b"\x1b]q\x1b["),
            [
                k(KeyCode::Char(']'), alt),
                k(KeyCode::Char('q'), KeyModifiers::NONE),
                k(KeyCode::Char('['), alt)
            ]
        );
    }

    #[test]
    fn a_paste_end_split_by_a_pause_still_ends_it() {
        let mut r = Reader {
            buf: b"\x1b[200~hello\x1b[20".to_vec(),
            ready: VecDeque::new(),
            chunked: None,
            paste: None,
            size: None,
            colors: None,
        };
        r.parse(true);
        assert!(r.ready.is_empty());
        r.buf.extend_from_slice(b"1~j");
        r.parse(false);
        assert_eq!(r.ready.len(), 2);
        assert_eq!(r.ready[0], Input::Paste("hello".into()));
    }

    #[test]
    fn partial_sequences_wait() {
        let mut r = Reader {
            buf: b"\x1b]72;t=o".to_vec(),
            ready: VecDeque::new(),
            chunked: None,
            paste: None,
            size: None,
            colors: None,
        };
        r.parse(false);
        assert!(r.ready.is_empty());
        r.buf.extend_from_slice(b":x=1\x1b\\");
        r.parse(false);
        assert_eq!(r.ready.len(), 1);
    }

    #[test]
    fn theme_switch_and_colour_replies() {
        assert_eq!(all(b"\x1b[?997;2n"), [Input::Theme(Some(Mode::Light))]);
        assert_eq!(all(b"\x1b[?997;1n"), [Input::Theme(Some(Mode::Dark))]);
        let got = all(b"\x1b]11;rgb:fdfd/f6f6/e3e3\x1b\\\x1b]4;4;rgb:26/8b/d2\x07\x1b[?62;22cj");
        let Input::Colors(colors) = &got[0] else { panic!("{got:?}") };
        assert_eq!(colors.background, Some([0xfd, 0xf6, 0xe3]));
        assert_eq!(colors.palette[4], Some([0x26, 0x8b, 0xd2]));
        assert_eq!(got.len(), 2, "the key after the replies still arrives");
    }
}
