use std::fs;
use std::hash::Hasher;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;

use super::{Entry, Kind};
use crate::ui::theme;

const VERSION: u64 = 4;

/// One PNG per (file identity, tile size, theme). The terminal is handed the
/// path, so warm runs never touch pixels.
pub struct Cache {
    root: PathBuf,
}

impl Cache {
    pub fn open() -> Option<Self> {
        let root = home()?.join(format!("v{VERSION}"));
        fs::create_dir_all(&root).ok()?;
        Some(Self { root })
    }

    /// Content previews key on the file; glyphs are shared per kind.
    pub fn key(entry: &Entry, kind: Kind, (w, h): (u32, u32)) -> u64 {
        let mut fnv = Fnv::default();
        fnv.write_u64(VERSION);
        fnv.write_u32(w);
        fnv.write_u32(h);
        fnv.write(format!("{kind:?}{:?}", theme::get().mode).as_bytes());
        match &entry.meta {
            Some(meta) if kind.is_content() => {
                fnv.write(entry.path.as_os_str().as_encoded_bytes());
                for n in [meta.dev(), meta.ino(), meta.len()] {
                    fnv.write_u64(n);
                }
                fnv.write_i64(meta.mtime());
                fnv.write_i64(meta.mtime_nsec());
            }
            _ => fnv.write_u8(entry.is_hidden().into()),
        }
        fnv.finish()
    }

    pub fn path(&self, key: u64) -> PathBuf {
        let hex = format!("{key:016x}");
        self.root.join(&hex[..2]).join(&hex[2..]).with_extension("png")
    }

    /// Atomic, so concurrent runs never read half a PNG.
    pub fn store(&self, key: u64, png: &[u8]) -> io::Result<PathBuf> {
        let path = self.path(key);
        let dir = path.parent().expect("cache paths have a parent");
        fs::create_dir_all(dir)?;
        let tmp = dir.join(format!(".{}.{key:016x}", std::process::id()));
        fs::write(&tmp, png)?;
        fs::rename(&tmp, &path)?;
        Ok(path)
    }
}

/// `$XDG_CACHE_HOME/eyo`.
pub fn home() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::home_dir().map(|h| h.join(".cache")))?;
    Some(base.join("eyo"))
}

/// A hash that stays stable across builds, for naming cache entries.
pub fn fnv(bytes: &[u8]) -> u64 {
    let mut h = Fnv::default();
    h.write(bytes);
    h.finish()
}

/// FNV-1a: stable across Rust releases, unlike `DefaultHasher`.
struct Fnv(u64);

impl Default for Fnv {
    fn default() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
}

impl Hasher for Fnv {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
    }
}
