use std::path::Path;
use std::process::{Command, Stdio};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Added,
    Modified,
    /// Lines were removed just below this one.
    Removed,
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
