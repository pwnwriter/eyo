use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

use super::state::Clip;
use crate::fs::cache;

/// One file shared by every `lx` session: yank in one, paste in another.
fn location() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(cache::home)
        .map(|dir| dir.join("lx-clipboard"))
}

pub fn store(clip: Clip, paths: &[PathBuf]) -> io::Result<()> {
    let file = location().ok_or(io::ErrorKind::NotFound)?;
    let mut bytes = match clip {
        Clip::Copy => b"copy\n".to_vec(),
        Clip::Cut => b"cut\n".to_vec(),
    };
    for path in paths {
        bytes.extend_from_slice(path.as_os_str().as_bytes());
        bytes.push(b'\n');
    }
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = file.with_extension(std::process::id().to_string());
    fs::write(&tmp, bytes)?;
    fs::rename(tmp, file)
}

pub fn load() -> Option<(Clip, Vec<PathBuf>)> {
    let bytes = fs::read(location()?).ok()?;
    let mut lines = bytes.split(|&b| b == b'\n').filter(|l| !l.is_empty());
    let clip = match lines.next()? {
        b"copy" => Clip::Copy,
        b"cut" => Clip::Cut,
        _ => return None,
    };
    let paths: Vec<PathBuf> = lines.map(|l| PathBuf::from(OsStr::from_bytes(l))).collect();
    (!paths.is_empty()).then_some((clip, paths))
}

pub fn clear() {
    if let Some(file) = location() {
        let _ = fs::remove_file(file);
    }
}
