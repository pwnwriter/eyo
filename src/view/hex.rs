use std::fs::File;
use std::io::{self, BufReader, Read, Write};
use std::path::PathBuf;

use crate::fs;
use crate::ui::theme::{self, ansi};

/// Byte classes, coloured like hexyl.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Null,
    Printable,
    Space,
    Control,
    High,
}

impl Class {
    fn of(b: u8) -> Self {
        match b {
            0 => Self::Null,
            b' ' | b'\t' | b'\n' | b'\r' => Self::Space,
            0x21..=0x7e => Self::Printable,
            0x01..=0x7f => Self::Control,
            _ => Self::High,
        }
    }

    fn color(self) -> String {
        let t = theme::get();
        ansi::fg(match self {
            Self::Null => t.muted,
            Self::Printable => t.cyan,
            Self::Space => t.green,
            Self::Control => t.purple,
            Self::High => t.orange,
        })
    }

    fn glyph(self, b: u8) -> char {
        match self {
            Self::Null => '⋄',
            Self::Printable => char::from(b),
            Self::Space if b == b' ' => ' ',
            Self::Space => '_',
            Self::Control => '•',
            Self::High => '×',
        }
    }
}

/// `hexyl`: offset, two groups of eight bytes, and the characters they make.
pub fn paths(out: &mut impl Write, paths: &[PathBuf]) -> io::Result<bool> {
    let mut ok = true;
    for (i, path) in paths.iter().enumerate() {
        match File::open(path) {
            Ok(file) => {
                if paths.len() > 1 {
                    if i > 0 {
                        writeln!(out)?;
                    }
                    writeln!(out, "  {}{}{}", ansi::BOLD, path.display(), ansi::RESET)?;
                }
                dump(out, BufReader::with_capacity(1 << 16, file))?;
            }
            Err(e) => {
                eprintln!("eyo: {}", fs::explain(path, &e));
                ok = false;
            }
        }
    }
    Ok(ok)
}

fn dump(out: &mut impl Write, mut input: impl Read) -> io::Result<()> {
    let (subtle, reset) = (ansi::subtle(), ansi::RESET);
    let colors: Vec<String> =
        [Class::Null, Class::Printable, Class::Space, Class::Control, Class::High]
            .map(Class::color)
            .into();
    let color = |c: Class| colors[c as usize].as_str();

    let mut row = [0u8; 16];
    let (mut offset, mut previous, mut squeezed) = (0u64, None::<[u8; 16]>, false);
    loop {
        let n = read_full(&mut input, &mut row)?;
        if n == 0 {
            break;
        }
        if n == 16 && previous == Some(row) {
            if !squeezed {
                writeln!(out, "  {subtle}*{reset}")?;
                squeezed = true;
            }
            offset += 16;
            continue;
        }
        squeezed = false;
        previous = (n == 16).then_some(row);

        let mut line = format!("  {subtle}{offset:08x}{reset}  ");
        for (i, &b) in row.iter().enumerate() {
            if i == 8 {
                line.push(' ');
            }
            if i < n {
                line += &format!("{}{b:02x}{reset} ", color(Class::of(b)));
            } else {
                line += "   ";
            }
        }
        line += &format!(" {subtle}│{reset}");
        for &b in &row[..n] {
            let class = Class::of(b);
            line += &format!("{}{}", color(class), class.glyph(b));
        }
        writeln!(out, "{line}{reset}{:pad$}{subtle}│{reset}", "", pad = 16 - n)?;
        offset += n as u64;
    }
    writeln!(out, "  {subtle}{offset:08x}{reset}")
}

fn read_full(input: &mut impl Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match input.read(&mut buf[filled..])? {
            0 => break,
            n => filled += n,
        }
    }
    Ok(filled)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dumps_and_squeezes() {
        crate::ui::theme::init(crate::ui::theme::Mode::Dark, crate::ui::theme::Colors::default());
        let mut data = b"hi\n".to_vec();
        data.extend([0u8; 13 + 48]);
        let mut out = Vec::new();
        dump(&mut out, &data[..]).unwrap();
        let plain = String::from_utf8(out).unwrap();
        let plain: String = strip(&plain);
        assert!(plain.contains("00000000  68 69 0a 00"), "{plain}");
        assert!(plain.contains("│hi_⋄"), "{plain}");
        assert_eq!(plain.matches('*').count(), 1, "identical rows collapse");
        assert!(plain.trim_end().ends_with("00000040"));
    }

    fn strip(s: &str) -> String {
        let mut out = Vec::new();
        let mut p = crate::term::Plain::new(&mut out);
        p.write_all(s.as_bytes()).unwrap();
        String::from_utf8(out).unwrap()
    }
}
