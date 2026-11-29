use std::io::{self, BufWriter, Stdout, Write};

use crossterm::terminal;

use super::kitty;

/// Alternate screen, hidden cursor, mouse clicks, drags and wheel (SGR encoding).
const ON: &[u8] = b"\x1b[?1049h\x1b[?25l\x1b[?1000h\x1b[?1002h\x1b[?1003h\x1b[?1006h\x1b[?2031h";
const OFF: &[u8] = b"\x1b[?2031l\x1b[?1006l\x1b[?1003l\x1b[?1002l\x1b[?1000l\x1b[?25h\x1b[?1049l";

/// Raw mode on the alternate screen, restored however we leave.
pub struct Screen {
    pub out: BufWriter<Stdout>,
}

impl Screen {
    pub fn enter() -> io::Result<Self> {
        super::attach_stdin();
        terminal::enable_raw_mode()?;
        let mut out = BufWriter::with_capacity(1 << 16, io::stdout());
        out.write_all(ON)?;
        out.flush()?;
        Ok(Self { out })
    }

    fn leave(&mut self) -> io::Result<()> {
        kitty::free(&mut self.out)?;
        self.out.write_all(OFF)?;
        self.out.flush()?;
        terminal::disable_raw_mode()
    }

    /// Hand the terminal to a foreground program, then take it back.
    pub fn suspend(&mut self, run: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
        self.leave()?;
        let result = run();
        terminal::enable_raw_mode()?;
        self.out.write_all(ON)?;
        result
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        let _ = self.leave();
    }
}
