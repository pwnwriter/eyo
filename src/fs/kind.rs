use std::fs::File;
use std::io::Read;
use std::path::Path;

use super::Entry;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Folder,
    Image,
    Vector,
    Code,
    Prose,
    Pdf,
    Video,
    Audio,
    Archive,
    Executable,
    Binary,
    Empty,
    Missing,
}

impl Kind {
    pub fn of(entry: &Entry) -> Self {
        let Some(meta) = &entry.meta else { return Self::Missing };
        if meta.is_dir() {
            return Self::Folder;
        }
        if meta.len() == 0 {
            return Self::Empty;
        }
        let text = || !dataless(meta) && looks_textual(&entry.path);
        match (entry.extension().as_str(), Self::by_extension(&entry.extension())) {
            ("ts", _) if !text() => Self::Video,
            (_, Some(kind)) => kind,
            _ if text() => Self::Code,
            _ if entry.is_exec() => Self::Executable,
            _ => Self::Binary,
        }
    }

    /// The kind an extension means, without opening the file (`.ts` reads as
    /// TypeScript; `of` checks for MPEG streams).
    pub fn by_extension(ext: &str) -> Option<Self> {
        Some(match ext {
            "png" | "jpg" | "jpeg" | "jpe" | "jfif" | "gif" | "webp" | "bmp" | "tif" | "tiff"
            | "ico" | "qoi" | "tga" | "pbm" | "pgm" | "ppm" | "pnm" => Self::Image,
            "svg" | "svgz" | "eps" | "ai" | "psd" | "heic" | "heif" | "avif" | "raw" | "cr2"
            | "nef" | "dng" => Self::Vector,
            "pdf" => Self::Pdf,
            "mp4" | "mkv" | "webm" | "mov" | "avi" | "m4v" | "wmv" | "flv" | "mpg" | "mpeg"
            | "3gp" => Self::Video,
            "mp3" | "flac" | "wav" | "ogg" | "opus" | "m4a" | "aac" | "wma" | "aiff" | "mid" => {
                Self::Audio
            }
            "zip" | "tar" | "gz" | "tgz" | "xz" | "zst" | "bz2" | "7z" | "rar" | "lz4" | "lzma"
            | "deb" | "rpm" | "jar" | "iso" | "dmg" | "apk" | "whl" | "nar" => Self::Archive,
            "md" | "markdown" | "txt" | "rst" | "org" | "adoc" | "tex" | "log" => Self::Prose,
            "rs" | "py" | "js" | "mjs" | "cjs" | "jsx" | "tsx" | "go" | "c" | "h" | "cpp"
            | "ts" | "cc" | "hpp" | "java" | "kt" | "swift" | "rb" | "php" | "lua" | "zig"
            | "nix" | "sh" | "bash" | "zsh" | "fish" | "toml" | "yaml" | "yml" | "json" | "css"
            | "scss" | "html" | "xml" | "sql" | "hs" | "ml" | "ex" | "exs" | "erl" | "clj"
            | "scala" | "dart" | "vue" | "svelte" => Self::Code,
            _ => return None,
        })
    }

    /// Previews that depend on the file's bytes, so must be cached per file.
    pub fn is_content(self) -> bool {
        matches!(self, Self::Image | Self::Code | Self::Prose | Self::Pdf | Self::Video)
    }

    /// Stable lowercase name, for JSON.
    pub fn id(self) -> &'static str {
        match self {
            Self::Folder => "folder",
            Self::Image => "image",
            Self::Vector => "vector",
            Self::Code => "code",
            Self::Prose => "text",
            Self::Pdf => "pdf",
            Self::Video => "video",
            Self::Audio => "audio",
            Self::Archive => "archive",
            Self::Executable => "executable",
            Self::Binary => "binary",
            Self::Empty => "empty",
            Self::Missing => "broken-link",
        }
    }

    /// Finder's "group by kind" section, in display order.
    pub fn group(self) -> (u8, &'static str) {
        match self {
            Self::Folder => (0, "Folders"),
            Self::Image | Self::Vector => (1, "Images"),
            Self::Pdf | Self::Prose => (2, "Documents"),
            Self::Code => (3, "Code & Text"),
            Self::Video | Self::Audio => (4, "Media"),
            Self::Archive => (5, "Archives"),
            Self::Executable => (6, "Applications"),
            Self::Binary | Self::Empty | Self::Missing => (7, "Other"),
        }
    }

    fn generic_name(self) -> &'static str {
        match self {
            Self::Folder => "Folder",
            Self::Image | Self::Vector => "Image",
            Self::Code => "Text",
            Self::Prose | Self::Binary => "Document",
            Self::Pdf => "PDF document",
            Self::Video => "Movie",
            Self::Audio => "Audio",
            Self::Archive => "Archive",
            Self::Executable => "Unix executable",
            Self::Empty => "Empty document",
            Self::Missing => "Broken alias",
        }
    }
}

impl Entry {
    /// Finder-style description: "PNG image", "Rust source", "Folder".
    pub fn kind_name(&self) -> String {
        let ext = self.extension();
        let upper = || ext.to_uppercase();
        match ext.as_str() {
            "png" | "gif" | "bmp" | "tiff" | "tif" | "webp" | "qoi" | "tga" | "heic" | "avif"
            | "ico" | "psd" => format!("{} image", upper()),
            "jpg" | "jpeg" => "JPEG image".into(),
            "svg" => "SVG image".into(),
            "pdf" => "PDF document".into(),
            "md" | "markdown" => "Markdown".into(),
            "txt" => "Plain text".into(),
            "rs" => "Rust source".into(),
            "py" => "Python script".into(),
            "js" | "mjs" | "cjs" => "JavaScript".into(),
            "ts" | "tsx" if self.kind() == Kind::Code => "TypeScript".into(),
            "go" => "Go source".into(),
            "c" | "h" => "C source".into(),
            "cpp" | "cc" | "hpp" => "C++ source".into(),
            "nix" => "Nix expression".into(),
            "sh" | "bash" | "zsh" | "fish" => "Shell script".into(),
            "json" | "toml" | "yaml" | "yml" | "xml" | "csv" | "lock" | "ini" => {
                format!("{} file", upper())
            }
            "html" | "htm" => "HTML document".into(),
            "css" => "CSS stylesheet".into(),
            "mp4" | "m4v" => "MPEG-4 movie".into(),
            "mov" => "QuickTime movie".into(),
            "mkv" | "webm" | "avi" => format!("{} video", upper()),
            "mp3" | "flac" | "wav" | "ogg" | "opus" | "m4a" | "aac" => format!("{} audio", upper()),
            "zip" | "7z" | "rar" | "tar" | "gz" | "tgz" | "xz" | "zst" | "bz2" => {
                format!("{} archive", upper())
            }
            "ttf" | "otf" | "woff" | "woff2" => "Font".into(),
            _ => self.kind().generic_name().into(),
        }
    }
}

/// UTF-8 without NULs in the first KiB reads as text.
/// An iCloud file not downloaded yet: reading it would start a download
/// and wait for it, so its kind comes from the name alone.
#[cfg(target_os = "macos")]
fn dataless(meta: &std::fs::Metadata) -> bool {
    use std::os::macos::fs::MetadataExt;
    const SF_DATALESS: u32 = 0x4000_0000;
    meta.st_flags() & SF_DATALESS != 0
}

#[cfg(not(target_os = "macos"))]
fn dataless(_: &std::fs::Metadata) -> bool {
    false
}

fn looks_textual(path: &Path) -> bool {
    let mut buf = [0u8; 1024];
    let Ok(n) = File::open(path).and_then(|mut f| f.read(&mut buf)) else { return false };
    let head = &buf[..n];
    !head.contains(&0)
        && std::str::from_utf8(head)
            .map_or_else(|e| e.error_len().is_none() && e.valid_up_to() + 4 > n, |_| true)
}
