pub mod input;
pub mod kitty;
mod plain;
mod probe;
mod resume;
mod screen;

use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::AsFd;

use rustix::termios;

pub use plain::Plain;
pub use probe::{Caps, probe};
pub use resume::{Resume, program};
pub use screen::Screen;

#[derive(Debug, Clone, Copy)]
pub struct Geometry {
    pub cols: u16,
    pub rows: u16,
    pub cell_w: u16,
    pub cell_h: u16,
}

impl Geometry {
    const FALLBACK: Self = Self { cols: 80, rows: 24, cell_w: 10, cell_h: 20 };

    pub fn detect() -> Self {
        let Some(ws) = termios::tcgetwinsize(io::stdout().as_fd())
            .ok()
            .filter(|w| w.ws_col > 0)
            .or_else(|| tty().and_then(|t| termios::tcgetwinsize(&t).ok()))
            .filter(|w| w.ws_col > 0)
        else {
            return Self::FALLBACK;
        };
        let (cols, rows) = (ws.ws_col.max(1), ws.ws_row.max(1));
        let (cell_w, cell_h) = match (ws.ws_xpixel / cols, ws.ws_ypixel / rows) {
            (w @ 1.., h @ 1..) => (w, h),
            _ => (Self::FALLBACK.cell_w, Self::FALLBACK.cell_h),
        };
        Self { cols, rows, cell_w, cell_h }
    }

    /// `cols`×`rows` cells in pixels.
    pub fn px(self, cols: u16, rows: u16) -> (u32, u32) {
        (u32::from(cols) * u32::from(self.cell_w), u32::from(rows) * u32::from(self.cell_h))
    }

    /// Rows needed for `cols` columns at the given height:width ratio.
    pub fn rows_for(self, cols: u16, ratio: f32) -> u16 {
        let width = f32::from(cols) * f32::from(self.cell_w);
        (width * ratio / f32::from(self.cell_h)).round().max(1.0) as u16
    }
}

fn tty() -> Option<File> {
    OpenOptions::new().read(true).write(true).open("/dev/tty").ok()
}

/// Whether there is a terminal to draw on, even with stdout captured.
pub fn tty_available() -> bool {
    tty().is_some()
}

/// The cursor's screen row (0-based), asked on `tty` itself: crossterm's
/// query goes to stdout, which a shell widget captures. In raw mode; gives
/// up after 200 ms.
pub fn cursor_row(tty: &mut File) -> Option<u16> {
    use std::io::{Read, Write};
    use std::time::{Duration, Instant};

    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    tty.write_all(b"\x1b[6n").ok()?;
    tty.flush().ok()?;
    let deadline = Instant::now() + Duration::from_millis(200);
    let mut reply = Vec::new();
    while !reply.contains(&b'R') {
        let left = deadline.checked_duration_since(Instant::now())?;
        let ts = Timespec { tv_sec: left.as_secs() as _, tv_nsec: left.subsec_nanos() as _ };
        let fd = tty.as_fd();
        if poll(&mut [PollFd::new(&fd, PollFlags::IN)], Some(&ts)).ok()? == 0 {
            return None;
        }
        let mut buf = [0u8; 32];
        let n = tty.read(&mut buf).ok()?;
        reply.extend_from_slice(&buf[..n]);
    }
    let start = reply.iter().rposition(|&b| b == b'[')? + 1;
    let end = reply.iter().rposition(|&b| b == b'R')?;
    let text = std::str::from_utf8(reply.get(start..end)?).ok()?;
    let row: u16 = text.split(';').next()?.parse().ok()?;
    row.checked_sub(1)
}
