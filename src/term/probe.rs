use std::fs::File;
use std::io::{self, Read, Write};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use rustix::termios::{self, OptionalActions, SpecialCodeIndex, Termios};

use super::{kitty, tty};

#[derive(Debug, Clone, Copy, Default)]
pub struct Caps {
    pub graphics: bool,
    /// The terminal can read pixels from paths we hand it.
    pub files: bool,
    pub background: Option<[u8; 3]>,
    /// The text colour and the 16 palette colours, so eyo wears the
    /// terminal's theme.
    pub foreground: Option<[u8; 3]>,
    pub palette: [Option<[u8; 3]>; 16],
}

/// One round trip: two graphics queries and the theme's colours,
/// fenced by a device-attributes request every terminal answers.
pub fn probe() -> Caps {
    query().unwrap_or_default()
}

fn query() -> io::Result<Caps> {
    let tty = tty().ok_or(io::ErrorKind::NotFound)?;
    let probe_file = kitty::temp_path("probe");
    std::fs::write(&probe_file, [0u8; 3])?;
    let file = B64.encode(probe_file.as_os_str().as_encoded_bytes());

    let palette: String = (0..16).map(|i| format!("\x1b]4;{i};?\x1b\\")).collect();
    let reply = {
        let _raw = RawMode::enter(&tty)?;
        let mut io = &tty;
        write!(
            io,
            "\x1b_Gi=4031,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\\
             \x1b_Gi=4032,s=1,v=1,a=q,t=t,f=24;{file}\x1b\\\
             \x1b]11;?\x1b\\\
             \x1b]10;?\x1b\\\
             {palette}\x1b[c"
        )?;
        io.flush()?;
        read_until_da1(io)?
    };
    let _ = std::fs::remove_file(&probe_file);

    let reply = String::from_utf8_lossy(&reply);
    Ok(Caps {
        graphics: reply.contains("i=4031;OK"),
        files: reply.contains("i=4032;OK"),
        background: parse_osc(&reply, "]11;"),
        foreground: parse_osc(&reply, "]10;"),
        palette: std::array::from_fn(|i| parse_osc(&reply, &format!("]4;{i};"))),
    })
}

/// Ask for the background, text and palette colours mid-run; the replies
/// come back through `input::Reader` as `Input::Colors`.
pub fn ask_colors(out: &mut impl Write) -> io::Result<()> {
    write!(out, "\x1b]11;?\x1b\\\x1b]10;?\x1b\\")?;
    for i in 0..16 {
        write!(out, "\x1b]4;{i};?\x1b\\")?;
    }
    write!(out, "\x1b[c")?;
    out.flush()
}

fn read_until_da1(mut io: &File) -> io::Result<Vec<u8>> {
    let deadline = Instant::now() + Duration::from_millis(1500);
    let mut reply = Vec::with_capacity(256);
    let mut buf = [0u8; 256];
    while Instant::now() < deadline && !da1_complete(&reply) {
        let n = io.read(&mut buf)?;
        reply.extend_from_slice(&buf[..n]);
    }
    Ok(reply)
}

fn da1_complete(reply: &[u8]) -> bool {
    reply
        .windows(3)
        .position(|w| w == b"\x1b[?")
        .is_some_and(|start| reply[start..].contains(&b'c'))
}

/// `ESC ] 11 ; rgb:RRRR/GGGG/BBBB` (after `key`, like `]11;`) → 8-bit channels.
pub(super) fn parse_osc(reply: &str, key: &str) -> Option<[u8; 3]> {
    let at = reply.find(&format!("{key}rgb:"))? + key.len() + 4;
    let rest = &reply[at..];
    let mut channels = rest.split(['/', '\x1b', '\x07']).map(|hex| {
        let max = (1u32 << (4 * hex.len())) - 1;
        Some((u32::from_str_radix(hex, 16).ok()? * 255 / max) as u8)
    });
    Some([channels.next()??, channels.next()??, channels.next()??])
}

struct RawMode<'a> {
    tty: &'a File,
    original: Termios,
}

impl<'a> RawMode<'a> {
    fn enter(tty: &'a File) -> io::Result<Self> {
        let original = termios::tcgetattr(tty)?;
        let mut raw = original.clone();
        raw.make_raw();
        raw.special_codes[SpecialCodeIndex::VMIN] = 0;
        raw.special_codes[SpecialCodeIndex::VTIME] = 1;
        termios::tcsetattr(tty, OptionalActions::Now, &raw)?;
        Ok(Self { tty, original })
    }
}

impl Drop for RawMode<'_> {
    fn drop(&mut self) {
        let _ = termios::tcsetattr(self.tty, OptionalActions::Now, &self.original);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn osc11() {
        assert_eq!(parse_osc("\x1b]11;rgb:ffff/8080/0000\x1b\\", "]11;"), Some([255, 128, 0]));
        assert_eq!(parse_osc("\x1b]11;rgb:1e/1e/2e\x07", "]11;"), Some([30, 30, 46]));
        assert_eq!(parse_osc("\x1b]4;12;rgb:61/af/ef\x1b\\", "]4;12;"), Some([0x61, 0xaf, 0xef]));
        assert_eq!(parse_osc("\x1b]4;1;rgb:61/af/ef\x1b\\", "]4;12;"), None);
        assert_eq!(parse_osc("nothing", "]11;"), None);
    }
}
