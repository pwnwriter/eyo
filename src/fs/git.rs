use std::collections::HashMap;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Added,
    Modified,
    /// Lines were removed just below this one.
    Removed,
}

/// Working-tree state of every changed path under `dir`, keyed by absolute
/// path; `None` outside a repository.
pub fn status(dir: &Path) -> Option<HashMap<PathBuf, &'static str>> {
    let git = |args: &[&str]| {
        let out = Command::new("git").arg("-C").arg(dir).args(args).stderr(Stdio::null()).output();
        out.ok().filter(|o| o.status.success()).map(|o| o.stdout)
    };
    let top = git(&["rev-parse", "--show-toplevel"])?;
    let top = PathBuf::from(String::from_utf8_lossy(&top).trim_end());
    let out = git(&["status", "--porcelain=v1", "-z", "--ignored", "--", "."])?;

    let mut map = HashMap::new();
    let mut records = out.split(|&b| b == 0);
    while let Some(record) = records.next() {
        let [x, y, b' ', path @ ..] = record else { continue };
        if matches!(x, b'R' | b'C') {
            records.next();
        }
        let state = match (x, y) {
            (b'?', _) => "untracked",
            (b'!', _) => "ignored",
            (b'U', _) | (_, b'U') => "conflicted",
            (b'A', _) => "added",
            (b'D', _) | (_, b'D') => "deleted",
            (b'R', _) => "renamed",
            _ => "modified",
        };
        map.insert(top.join(OsStr::from_bytes(path)), state);
    }
    Some(map)
}

/// Per-line change marks against `HEAD`, indexed from 0. Empty outside a repo.
pub fn marks(path: &Path, lines: usize) -> Vec<Option<Mark>> {
    let mut marks = vec![None; lines];
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else { return marks };
    let dir = if dir.as_os_str().is_empty() { Path::new(".") } else { dir };
    let Ok(out) = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["diff", "--no-color", "--no-ext-diff", "-U0", "HEAD", "--"])
        .arg(name)
        .stderr(Stdio::null())
        .output()
    else {
        return marks;
    };

    for hunk in String::from_utf8_lossy(&out.stdout).lines().filter_map(parse_hunk) {
        let (old_len, start, len) = hunk;
        let mark = match (old_len, len) {
            (_, 0) => {
                if let Some(m) = marks.get_mut(start.saturating_sub(1)) {
                    *m = Some(Mark::Removed);
                }
                continue;
            }
            (0, _) => Mark::Added,
            _ => Mark::Modified,
        };
        for m in marks.iter_mut().skip(start.saturating_sub(1)).take(len) {
            *m = Some(mark);
        }
    }
    marks
}

/// `@@ -a[,b] +c[,d] @@` → (b, c, d).
fn parse_hunk(line: &str) -> Option<(usize, usize, usize)> {
    let mut parts = line.strip_prefix("@@ ")?.split(' ');
    let range = |s: &str| -> Option<(usize, usize)> {
        let (start, len) = s.split_once(',').unwrap_or((s, "1"));
        Some((start.parse().ok()?, len.parse().ok()?))
    };
    let (_, old_len) = range(parts.next()?.strip_prefix('-')?)?;
    let (start, len) = range(parts.next()?.strip_prefix('+')?)?;
    Some((old_len, start, len))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hunks() {
        assert_eq!(parse_hunk("@@ -3,0 +4,2 @@ fn x"), Some((0, 4, 2)));
        assert_eq!(parse_hunk("@@ -10 +10 @@"), Some((1, 10, 1)));
        assert_eq!(parse_hunk("@@ -7,2 +6,0 @@"), Some((2, 6, 0)));
    }
}
