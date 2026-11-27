//! Which `.envrc` contents the user approved. Same scheme as direnv
//! (sha256 of path, newline, content), so direnv approvals carry over.

use std::fmt::Write as _;
use std::io;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

pub fn is_allowed(rc: &Path) -> bool {
    hash(rc).is_ok_and(|h| dirs().iter().any(|d| d.join(&h).exists()))
}

pub fn allow(rc: &Path) -> io::Result<()> {
    let dir = dirs().into_iter().next().ok_or_else(|| io::Error::other("no data directory"))?;
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join(hash(rc)?), format!("{}\n", rc.display()))
}

pub fn deny(rc: &Path) -> io::Result<()> {
    let h = hash(rc)?;
    for dir in dirs() {
        match std::fs::remove_file(dir.join(&h)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(())
}

fn hash(rc: &Path) -> io::Result<String> {
    let content = std::fs::read(rc)?;
    let digest = Sha256::new()
        .chain_update(rc.as_os_str().as_encoded_bytes())
        .chain_update(b"\n")
        .chain_update(content)
        .finalize();
    Ok(digest.iter().fold(String::with_capacity(64), |mut hex, b| {
        let _ = write!(hex, "{b:02x}");
        hex
    }))
}

/// Ours first (where approvals are written), then the old and direnv's.
fn dirs() -> Vec<PathBuf> {
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::home_dir().map(|h| h.join(".local/share")));
    let ours = crate::fs::data_dir().map(|d| d.join("allow"));
    // `lx/allow`: approvals from before the rename to eyo.
    let others = data.into_iter().flat_map(|d| [d.join("lx/allow"), d.join("direnv/allow")]);
    ours.into_iter().chain(others).collect()
}
