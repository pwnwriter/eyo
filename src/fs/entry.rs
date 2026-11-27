use std::fs::{self, Metadata};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::SystemTime;

use super::Kind;

#[derive(Debug, Clone)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    /// Target metadata with symlinks followed; `None` when dangling.
    pub meta: Option<Metadata>,
    pub symlink: bool,
    kind: OnceLock<Kind>,
}

impl Entry {
    pub fn new(path: PathBuf, name: String) -> Self {
        let link = fs::symlink_metadata(&path).ok();
        let symlink = link.as_ref().is_some_and(Metadata::is_symlink);
        let meta = if symlink { fs::metadata(&path).ok() } else { link };
        Self { path, name, meta, symlink, kind: OnceLock::new() }
    }

    pub fn kind(&self) -> Kind {
        *self.kind.get_or_init(|| Kind::of(self))
    }

    pub fn is_dir(&self) -> bool {
        self.meta.as_ref().is_some_and(Metadata::is_dir)
    }

    pub fn is_hidden(&self) -> bool {
        self.name.starts_with('.')
    }

    pub fn is_exec(&self) -> bool {
        self.meta.as_ref().is_some_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }

    pub fn len(&self) -> u64 {
        self.meta.as_ref().map_or(0, Metadata::len)
    }

    pub fn modified(&self) -> SystemTime {
        self.meta.as_ref().and_then(|m| m.modified().ok()).unwrap_or(SystemTime::UNIX_EPOCH)
    }

    pub fn extension(&self) -> String {
        self.path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
    }

    /// Freedesktop tags (`user.xdg.tags`), as Dolphin and `setfattr` write them.
    pub fn tags(&self) -> Vec<String> {
        let mut buf = [0u8; 512];
        let Ok(n) = rustix::fs::getxattr(&self.path, "user.xdg.tags", &mut buf) else {
            return Vec::new();
        };
        String::from_utf8_lossy(&buf[..n])
            .split(',')
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_owned)
            .collect()
    }

    /// Visible children, for folders.
    pub fn item_count(&self, all: bool) -> Option<usize> {
        let dir = fs::read_dir(&self.path).ok()?;
        Some(
            dir.filter_map(Result::ok)
                .filter(|d| all || !d.file_name().as_encoded_bytes().starts_with(b"."))
                .count(),
        )
    }
}
