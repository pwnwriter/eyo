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

const SUFFIXES: &[(&str, Format)] = &[
    (".tar.gz", Format::Tar(Codec::Gzip)),
    (".tgz", Format::Tar(Codec::Gzip)),
    (".tar.xz", Format::Tar(Codec::Xz)),
    (".txz", Format::Tar(Codec::Xz)),
    (".tar.zst", Format::Tar(Codec::Zstd)),
    (".tzst", Format::Tar(Codec::Zstd)),
    (".tar.bz2", Format::Tar(Codec::Bzip2)),
    (".tbz2", Format::Tar(Codec::Bzip2)),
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

/// Unpack into `dest`; entries escaping it are refused by both readers.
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
    let done = root.join(".lx-unpacked");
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stems() {
        assert_eq!(stem(Path::new("a/site.tar.gz")), "site");
        assert_eq!(stem(Path::new("Photos.ZIP")), "Photos");
        assert!(!is_archive(Path::new("notes.txt")));
    }
}

#[cfg(test)]
mod roundtrip {
    use super::*;

    #[test]
    fn lists_and_extracts_tar_gz() {
        let dir = std::env::temp_dir().join(format!("lx-archive-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("site.tar.gz");
        {
            let gz =
                flate2::write::GzEncoder::new(File::create(&path).unwrap(), Default::default());
            let mut tar = tar::Builder::new(gz);
            let mut header = tar::Header::new_gnu();
            header.set_size(5);
            header.set_mode(0o644);
            header.set_cksum();
            tar.append_data(&mut header, "site/index.html", &b"hello"[..]).unwrap();
            tar.into_inner().unwrap().finish().unwrap();
        }
        let items = list(&path, 100).unwrap();
        assert_eq!(items[0].path, "site/index.html");
        assert_eq!(items[0].size, 5);
        extract(&path, &dir.join("out")).unwrap();
        assert_eq!(std::fs::read(dir.join("out/site/index.html")).unwrap(), b"hello");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
