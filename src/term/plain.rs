use std::io::{self, Write};

/// For pipes: drops escape sequences, turning column moves (`CSI n G`) into
/// spaces so tables stay aligned.
pub struct Plain<W> {
    inner: W,
    state: State,
    col: usize,
    param: usize,
}

#[derive(Clone, Copy)]
enum State {
    Text,
    Esc,
    Csi,
    /// OSC, APC and DCS strings, up to BEL or ST.
    Str,
    StrEsc,
}

impl<W: Write> Plain<W> {
    pub fn new(inner: W) -> Self {
        Self { inner, state: State::Text, col: 0, param: 0 }
    }
}

impl<W: Write> Write for Plain<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut out = Vec::with_capacity(buf.len());
        for &b in buf {
            self.state = match (self.state, b) {
                (State::Text, 0x1b) => State::Esc,
                (State::Text, b'\n' | b'\r') => {
                    self.col = 0;
                    out.push(b);
                    State::Text
                }
                (State::Text, _) => {
                    self.col += usize::from(b & 0xC0 != 0x80);
                    out.push(b);
                    State::Text
                }
                (State::Esc, b'[') => {
                    self.param = 0;
                    State::Csi
                }
                (State::Esc, b']' | b'_' | b'P') => State::Str,
                (State::Esc, _) => State::Text,
                (State::Csi, b'0'..=b'9') => {
                    self.param =
                        self.param.saturating_mul(10).saturating_add(usize::from(b - b'0'));
                    State::Csi
                }
                (State::Csi, b'G') => {
                    let target = self.param.saturating_sub(1).min(4096);
                    out.resize(out.len() + target.saturating_sub(self.col), b' ');
                    self.col = self.col.max(target);
                    State::Text
                }
                (State::Csi, 0x40..=0x7e) => State::Text,
                (State::Csi, _) => State::Csi,
                (State::Str, 0x07) | (State::StrEsc, _) => State::Text,
                (State::Str, 0x1b) => State::StrEsc,
                (State::Str, _) => State::Str,
            };
        }
        self.inner.write_all(&out)?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_and_aligns() {
        let mut p = Plain::new(Vec::new());
        p.write_all(
            b"\x1b[2K\x1b[3G\x1b[1mab\x1b[0m\x1b[7Gc\x1b]8;;file:///x\x1b\\d\x1b]8;;\x07\n",
        )
        .unwrap();
        assert_eq!(String::from_utf8(p.inner).unwrap(), "  ab  cd\n");
    }
}
