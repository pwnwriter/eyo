//! `cmd | eyo` and `eyo -`: what comes down the pipe is shown like a file.
//! It is spooled to a temp file named for what its bytes look like, so
//! highlighting, pictures, PDFs and videos all work as they do for files.

use std::fs::{self, File, OpenOptions};
use std::io::{self, IsTerminal, Read};
use std::path::{Path, PathBuf};

use crate::cli::Cli;

/// The spooled input, removed when dropped.
pub struct Spool(PathBuf);

impl Drop for Spool {
    fn drop(&mut self) {
        if let Some(dir) = self.0.parent() {
            let _ = fs::remove_dir_all(dir);
        }
    }
}

/// For the default command: no paths with data piped in means show the
/// pipe; `-` names it explicitly. Anything else is left alone.
pub fn take(cli: &mut Cli) -> io::Result<Option<Spool>> {
    if cli.command.is_some() {
        return Ok(None);
    }
    let paths = &mut cli.ls.paths;
    let dash = paths.iter().any(|p| p.as_os_str() == "-");
    if paths.is_empty() && !piped() {
        paths.push(".".into());
    }
    if !dash && !paths.is_empty() {
        return Ok(None);
    }
    let spool = spool()?;
    if paths.is_empty() {
        paths.push(spool.0.clone());
    }
    for path in paths.iter_mut().filter(|p| p.as_os_str() == "-") {
        path.clone_from(&spool.0);
    }
    Ok(Some(spool))
}

/// Data is coming: a pipe, a socket or a redirected file, but not a
/// terminal or `/dev/null`, so `eyo` from a script still lists the folder.
fn piped() -> bool {
    let stdin = io::stdin();
    if stdin.is_terminal() {
        return false;
    }
    rustix::fs::fstat(&stdin).is_ok_and(|st| {
        let kind = rustix::fs::FileType::from_raw_mode(st.st_mode);
        matches!(kind, rustix::fs::FileType::Fifo | rustix::fs::FileType::Socket)
            || (kind == rustix::fs::FileType::RegularFile && st.st_size > 0)
    })
}

fn spool() -> io::Result<Spool> {
    let dir = std::env::temp_dir().join(format!("eyo-stdin-{}", std::process::id()));
    fs::create_dir_all(&dir)?;
    let raw = dir.join("stdin");
    io::copy(&mut io::stdin().lock(), &mut File::create(&raw)?)?;
    let mut head = Vec::with_capacity(1024);
    File::open(&raw)?.take(1024).read_to_end(&mut head)?;
    let path = match sniff(&head) {
        Some(ext) => {
            let named = dir.join(format!("stdin.{ext}"));
            fs::rename(&raw, &named)?;
            named
        }
        None => raw,
    };
    Ok(Spool(path))
}

/// The usual extension for bytes that start like `head`.
fn sniff(head: &[u8]) -> Option<&'static str> {
    let at = |i: usize, magic: &[u8]| head.get(i..i + magic.len()) == Some(magic);
    let ext = match () {
        _ if at(0, b"\x89PNG") => "png",
        _ if at(0, b"\xff\xd8\xff") => "jpg",
        _ if at(0, b"GIF8") => "gif",
        _ if at(0, b"RIFF") && at(8, b"WEBP") => "webp",
        _ if at(0, b"RIFF") && at(8, b"AVI ") => "avi",
        _ if at(0, b"RIFF") && at(8, b"WAVE") => "wav",
        _ if at(0, b"%PDF") => "pdf",
        _ if at(4, b"ftyp") && (at(8, b"heic") || at(8, b"heix") || at(8, b"mif1")) => "heic",
        _ if at(4, b"ftyp") && at(8, b"avif") => "avif",
        _ if at(4, b"ftyp") && at(8, b"M4A ") => "m4a",
        _ if at(4, b"ftyp") && at(8, b"qt  ") => "mov",
        _ if at(4, b"ftyp") => "mp4",
        _ if at(0, b"\x1a\x45\xdf\xa3") => "mkv",
        _ if at(0, b"ID3") || at(0, b"\xff\xfb") => "mp3",
        _ if at(0, b"fLaC") => "flac",
        _ if at(0, b"OggS") => "ogg",
        _ if at(0, b"PK\x03\x04") => "zip",
        _ if at(0, b"\x1f\x8b") => "gz",
        _ if at(0, b"\xfd7zXZ\0") => "xz",
        _ if at(0, b"\x28\xb5\x2f\xfd") => "zst",
        _ if at(0, b"7z\xbc\xaf\x27\x1c") => "7z",
        _ if at(257, b"ustar") => "tar",
        _ => return text(head),
    };
    Some(ext)
}

fn text(head: &[u8]) -> Option<&'static str> {
    let s = String::from_utf8_lossy(head);
    let s = s.trim_start();
    if s.starts_with("<svg") || (s.starts_with("<?xml") && s.contains("<svg")) {
        Some("svg")
    } else if s.starts_with('{') || s.starts_with("[{") || s.starts_with("[\"") {
        Some("json")
    } else if s.starts_with("<!DOCTYPE html") || s.starts_with("<html") {
        Some("html")
    } else if s.starts_with("diff --git") || s.starts_with("--- ") {
        Some("diff")
    } else {
        None
    }
}

/// Full-screen views read keys from stdin; when that is a pipe (already
/// spooled, or meant for someone else), read them from the terminal.
pub fn keys_from_tty() {
    if io::stdin().is_terminal() {
        return;
    }
    if let Ok(tty) = OpenOptions::new().read(true).write(true).open(Path::new("/dev/tty")) {
        let _ = rustix::stdio::dup2_stdin(&tty);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sniffs_common_formats() {
        assert_eq!(sniff(b"\x89PNG\r\n\x1a\n"), Some("png"));
        assert_eq!(sniff(b"%PDF-1.7"), Some("pdf"));
        assert_eq!(sniff(b"\0\0\0\x20ftypisom"), Some("mp4"));
        assert_eq!(sniff(b"  {\"a\": 1}"), Some("json"));
        assert_eq!(sniff(b"fn main() {}"), None);
        assert_eq!(sniff(b""), None);
    }
}
