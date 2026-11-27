use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;

use super::state::Clip;

pub fn trash(paths: &[PathBuf]) -> Result<(), String> {
    trash::delete_all(paths).map_err(|e| e.to_string())
}

pub fn rename(from: &Path, name: &str) -> io::Result<PathBuf> {
    let to = from.with_file_name(name);
    if to.exists() {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, format!("{name} already exists")));
    }
    fs::rename(from, &to)?;
    Ok(to)
}

/// A trailing `/` makes a folder; anything else an empty file.
pub fn create(dir: &Path, name: &str) -> io::Result<PathBuf> {
    let path = dir.join(name.trim_end_matches('/'));
    if name.ends_with('/') {
        fs::create_dir_all(&path)?;
    } else {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::File::create_new(&path)?;
    }
    Ok(path)
}

/// Copy or move into `dest`, never overwriting: clashes become
/// "name copy", "name copy 2", … like Finder.
pub fn paste(clip: Clip, sources: &[PathBuf], dest: &Path) -> io::Result<usize> {
    let inside = fs::canonicalize(dest)?;
    for src in sources {
        let Some(name) = src.file_name() else { continue };
        // Copying a folder into itself would never end.
        if src.is_dir() && fs::canonicalize(src).is_ok_and(|s| inside.starts_with(s)) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("can't put {} inside itself", name.to_string_lossy()),
            ));
        }
        let to = free_name(&dest.join(name));
        match clip {
            Clip::Copy => copy(src, &to)?,
            Clip::Cut => {
                if fs::rename(src, &to).is_err() {
                    copy(src, &to)?;
                    remove(src)?;
                }
            }
        }
    }
    Ok(sources.len())
}

fn copy(from: &Path, to: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(from)?;
    if meta.is_symlink() {
        std::os::unix::fs::symlink(fs::read_link(from)?, to)
    } else if meta.is_dir() {
        fs::create_dir(to)?;
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            copy(&entry.path(), &to.join(entry.file_name()))?;
        }
        Ok(())
    } else {
        fs::copy(from, to).map(drop)
    }
}

fn remove(path: &Path) -> io::Result<()> {
    if fs::symlink_metadata(path)?.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

pub fn free_name(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_path_buf();
    }
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (1..)
        .map(|n| match n {
            1 => path.with_file_name(format!("{stem} copy{ext}")),
            n => path.with_file_name(format!("{stem} copy {n}{ext}")),
        })
        .find(|p| !p.exists())
        .expect("an unbounded search finds a free name")
}

/// Open with the desktop's default app, detached.
pub fn open(path: &Path) -> io::Result<()> {
    let opener = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    Command::new(opener)
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(drop)
}

/// Run `$VISUAL`/`$EDITOR` in the foreground.
pub fn edit(path: &Path, line: Option<usize>) -> io::Result<()> {
    let editor = std::env::var("VISUAL")
        .or_else(|_| std::env::var("EDITOR"))
        .unwrap_or_else(|_| "vi".into());
    let mut parts = editor.split_whitespace();
    let program = parts.next().unwrap_or("vi");
    let mut command = Command::new(program);
    command.args(parts).args(at_line(program, path, line));
    command.status().map(drop)
}

/// The arguments that open `path` at `line` (1-based), in the spelling the
/// editor understands; an editor we don't know just gets the path.
fn at_line(program: &str, path: &Path, line: Option<usize>) -> Vec<std::ffi::OsString> {
    let name = Path::new(program).file_name().and_then(|n| n.to_str()).unwrap_or(program);
    let Some(line) = line.filter(|&l| l > 1) else { return vec![path.into()] };
    let joined = |sep: &str| {
        let mut arg = path.as_os_str().to_owned();
        arg.push(format!("{sep}{line}"));
        arg
    };
    match name {
        "vi" | "vim" | "nvim" | "gvim" | "nano" | "emacs" | "emacsclient" | "micro" | "kak"
        | "mg" | "joe" | "ne" => vec![format!("+{line}").into(), path.into()],
        "hx" | "helix" | "zed" | "subl" => vec![joined(":")],
        "code" | "codium" | "cursor" => vec!["--goto".into(), joined(":")],
        _ => vec![path.into()],
    }
}

/// Put `text` on the system clipboard through the terminal (OSC 52).
pub fn clipboard(text: &str) -> String {
    format!("\x1b]52;c;{}\x07", B64.encode(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finder_style_copies() {
        let dir = std::env::temp_dir().join(format!("eyo-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.txt");
        fs::write(&file, "x").unwrap();
        assert_eq!(free_name(&file), dir.join("a copy.txt"));
        fs::write(dir.join("a copy.txt"), "x").unwrap();
        assert_eq!(free_name(&file), dir.join("a copy 2.txt"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn never_copies_a_folder_into_itself() {
        let dir = std::env::temp_dir().join(format!("eyo-self-{}", std::process::id()));
        fs::create_dir_all(dir.join("inner")).unwrap();
        assert!(paste(Clip::Copy, std::slice::from_ref(&dir), &dir.join("inner")).is_err());
        assert!(paste(Clip::Cut, std::slice::from_ref(&dir), &dir).is_err());
        assert!(dir.join("inner").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn opens_editors_at_the_line() {
        let p = Path::new("/x/a.rs");
        let args = |program, line| -> Vec<String> {
            at_line(program, p, line).iter().map(|a| a.to_string_lossy().into_owned()).collect()
        };
        assert_eq!(args("nvim", Some(42)), ["+42", "/x/a.rs"]);
        assert_eq!(args("/usr/bin/vim", Some(42)), ["+42", "/x/a.rs"]);
        assert_eq!(args("hx", Some(42)), ["/x/a.rs:42"]);
        assert_eq!(args("code", Some(42)), ["--goto", "/x/a.rs:42"]);
        assert_eq!(args("someeditor", Some(42)), ["/x/a.rs"], "unknown editors get the path");
        assert_eq!(args("nvim", Some(1)), ["/x/a.rs"], "line 1 needs nothing");
    }
}
