//! Zip and tar archives: list them, browse them, extract them tidily.

use std::fs::File;
use std::io::{self, BufReader, Read};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    Zip,
    Tar(Codec),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Codec {
    Plain,
    Gzip,
    Xz,
    Zstd,
    Bzip2,
}

#[derive(Debug, Clone)]
pub struct Item {
    pub path: String,
    pub size: u64,
    pub dir: bool,
}

/// What ended up on disk.
pub struct Summary {
    pub path: PathBuf,
    pub files: usize,
}

/// Longest first, so `.tar.gz` wins over `.tar`.
const SUFFIXES: &[(&str, Format)] = &[
    (".tar.gz", Format::Tar(Codec::Gzip)),
    (".tgz", Format::Tar(Codec::Gzip)),
    (".tar.xz", Format::Tar(Codec::Xz)),
    (".txz", Format::Tar(Codec::Xz)),
    (".tar.zst", Format::Tar(Codec::Zstd)),
    (".tzst", Format::Tar(Codec::Zstd)),
    (".tar.bz2", Format::Tar(Codec::Bzip2)),
    (".tbz2", Format::Tar(Codec::Bzip2)),
    (".tbz", Format::Tar(Codec::Bzip2)),
    (".tar", Format::Tar(Codec::Plain)),
    (".zip", Format::Zip),
    (".jar", Format::Zip),
    (".whl", Format::Zip),
    (".apk", Format::Zip),
    (".epub", Format::Zip),
];

fn format(path: &Path) -> Option<Format> {
    let name = path.file_name()?.to_string_lossy().to_lowercase();
    SUFFIXES.iter().find(|(suffix, _)| name.ends_with(suffix)).map(|&(_, f)| f)
}

pub fn is_archive(path: &Path) -> bool {
    format(path).is_some()
}

/// The name without its archive suffix: `site.tar.gz` → `site`.
pub fn stem(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let lower = name.to_lowercase();
    SUFFIXES.iter().find(|(suffix, _)| lower.ends_with(suffix)).map_or_else(
        || name.to_string(),
        |(suffix, _)| name[..name.len() - suffix.len()].to_owned(),
    )
}

/// Up to `limit` entries, read without extracting anything.
pub fn list(path: &Path, limit: usize) -> io::Result<Vec<Item>> {
    match format(path).ok_or(io::ErrorKind::Unsupported)? {
        Format::Zip => {
            let mut zip = zip::ZipArchive::new(BufReader::new(File::open(path)?))
                .map_err(io::Error::other)?;
            (0..zip.len().min(limit))
                .map(|i| {
                    let file = zip.by_index_raw(i).map_err(io::Error::other)?;
                    let path = file.name().map_err(io::Error::other)?.into_owned();
                    Ok(Item { path, size: file.size(), dir: file.is_dir() })
                })
                .collect()
        }
        Format::Tar(codec) => {
            let mut tar = tar::Archive::new(decoder(path, codec)?);
            tar.entries()?
                .take(limit)
                .map(|entry| {
                    let entry = entry?;
                    let header = entry.header();
                    Ok(Item {
                        path: entry.path()?.to_string_lossy().into_owned(),
                        size: header.size().unwrap_or(0),
                        dir: header.entry_type().is_dir(),
                    })
                })
                .collect()
        }
    }
}

/// Extract next to the archive (or into `into`) as exactly one new entry:
/// the archive's own top folder when it has one, else a folder named after
/// the archive. Nothing existing is ever overwritten.
pub fn unpack(path: &Path, into: &Path) -> io::Result<Summary> {
    let staging = into.join(format!(".eyo-unpack-{}-{}", std::process::id(), stem(path)));
    if let Err(e) = extract(path, &staging) {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(e);
    }
    let mut top: Vec<PathBuf> =
        std::fs::read_dir(&staging)?.map(|e| e.map(|e| e.path())).collect::<io::Result<_>>()?;
    let dest = if let [only] = top.as_mut_slice() {
        let dest = available(&into.join(only.file_name().unwrap_or_default()));
        std::fs::rename(&*only, &dest)?;
        std::fs::remove_dir(&staging)?;
        dest
    } else {
        let dest = available(&into.join(stem(path)));
        std::fs::rename(&staging, &dest)?;
        dest
    };
    Ok(Summary { files: count(&dest), path: dest })
}

/// Unpack into `dest` exactly as stored; entries escaping it are refused.
pub fn extract(path: &Path, dest: &Path) -> io::Result<()> {
    std::fs::create_dir_all(dest)?;
    match format(path).ok_or(io::ErrorKind::Unsupported)? {
        Format::Zip => zip::ZipArchive::new(BufReader::new(File::open(path)?))
            .and_then(|mut zip| zip.extract(dest))
            .map_err(io::Error::other),
        Format::Tar(codec) => tar::Archive::new(decoder(path, codec)?).unpack(dest),
    }
}

/// Unpack once into the cache and reuse it while the archive is unchanged.
pub fn unpacked(path: &Path) -> io::Result<PathBuf> {
    let meta = path.metadata()?;
    let stamp = format!("{}:{}:{}", path.display(), meta.len(), meta.mtime());
    let home = super::cache::home().ok_or(io::ErrorKind::NotFound)?;
    let root = home.join("archives").join(format!("{:016x}", super::cache::fnv(stamp.as_bytes())));
    let done = root.join(".eyo-unpacked");
    if !done.exists() {
        if root.exists() {
            std::fs::remove_dir_all(&root)?;
        }
        extract(path, &root)?;
        File::create(done)?;
    }
    Ok(root)
}

fn decoder(path: &Path, codec: Codec) -> io::Result<Box<dyn Read>> {
    let file = BufReader::new(File::open(path)?);
    Ok(match codec {
        Codec::Plain => Box::new(file),
        Codec::Gzip => Box::new(flate2::read::MultiGzDecoder::new(file)),
        Codec::Xz => Box::new(lzma_rust2::XzReader::new(file, true)),
        Codec::Zstd => {
            Box::new(ruzstd::decoding::StreamingDecoder::new(file).map_err(io::Error::other)?)
        }
        Codec::Bzip2 => Box::new(bzip2::read::MultiBzDecoder::new(file)),
    })
}

/// `path`, or `path 2`, `path 3`, … whichever is free.
fn available(path: &Path) -> PathBuf {
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    std::iter::once(path.to_path_buf())
        .chain((2..).map(|n| path.with_file_name(format!("{name} {n}"))))
        .find(|p| p.symlink_metadata().is_err())
        .expect("an unbounded search finds a free name")
}

/// Files under `path`.
fn count(path: &Path) -> usize {
    match std::fs::read_dir(path) {
        Ok(entries) => entries.flatten().map(|e| count(&e.path())).sum(),
        Err(_) => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stems() {
        assert_eq!(stem(Path::new("a/site.tar.gz")), "site");
        assert_eq!(stem(Path::new("Photos.ZIP")), "Photos");
        assert!(!is_archive(Path::new("notes.txt")));
    }

    fn tarball(path: &Path, entries: &[&str]) {
        let gz = flate2::write::GzEncoder::new(File::create(path).unwrap(), Default::default());
        let mut tar = tar::Builder::new(gz);
        for name in entries {
            let mut header = tar::Header::new_gnu();
            header.set_size(5);
            header.set_mode(0o644);
            header.set_cksum();
            tar.append_data(&mut header, name, &b"hello"[..]).unwrap();
        }
        tar.into_inner().unwrap().finish().unwrap();
    }

    #[test]
    fn unpacks_into_one_tidy_folder() {
        let dir = std::env::temp_dir().join(format!("eyo-archive-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let site = dir.join("site.tar.gz");
        tarball(&site, &["site/index.html", "site/css/app.css"]);
        assert_eq!(list(&site, 100).unwrap()[0].path, "site/index.html");
        let got = unpack(&site, &dir).unwrap();
        assert_eq!((got.path.clone(), got.files), (dir.join("site"), 2), "no site/site nesting");
        assert_eq!(unpack(&site, &dir).unwrap().path, dir.join("site 2"), "never overwrites");

        let loose = dir.join("bundle.tar.gz");
        tarball(&loose, &["a.txt", "b.txt"]);
        assert_eq!(
            unpack(&loose, &dir).unwrap().path,
            dir.join("bundle"),
            "loose files get a folder"
        );
        assert!(!dir.join("a.txt").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
