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
