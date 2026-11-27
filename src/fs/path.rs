use std::io;
use std::path::{Component, Path, PathBuf};

/// Absolute, lexically normalised, with `$HOME` folded to `~`.
pub fn pretty(path: &Path) -> String {
    let abs = normalize(&std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf()));
    if let Some(home) = std::env::home_dir()
        && let Ok(rest) = abs.strip_prefix(&home)
    {
        return if rest.as_os_str().is_empty() {
            "~".to_owned()
        } else {
            format!("~/{}", rest.display())
        };
    }
    abs.display().to_string()
}

/// `$EYO_DATA_DIR`, else `$XDG_DATA_HOME/eyo`: the jump database and approvals.
pub fn data_dir() -> Option<PathBuf> {
    let var = |k| std::env::var_os(k).map(PathBuf::from).filter(|p| p.is_absolute());
    var("EYO_DATA_DIR").or_else(|| {
        var("XDG_DATA_HOME")
            .or_else(|| std::env::home_dir().map(|h| h.join(".local/share")))
            .map(|d| d.join("eyo"))
    })
}

/// A short, actionable reason:`srx: no such file or directory (did you mean src?)`.
pub fn explain(path: &Path, e: &io::Error) -> String {
    let reason = match e.kind() {
        io::ErrorKind::NotFound => "no such file or directory".to_owned(),
        io::ErrorKind::PermissionDenied => "permission denied".to_owned(),
        _ => e.to_string(),
    };
    let hint = (e.kind() == io::ErrorKind::NotFound)
        .then(|| suggest(path))
        .flatten()
        .map(|s| format!(" (did you mean {}?)", s.display()))
        .unwrap_or_default();
    format!("{}: {reason}{hint}", path.display())
}

/// The closest sibling name, if it is close enough to be a typo.
fn suggest(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?.to_str()?.to_lowercase();
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let (cost, best) = std::fs::read_dir(parent)
        .ok()?
        .filter_map(|d| d.ok()?.file_name().into_string().ok())
        .map(|c| (distance(&name, &c.to_lowercase()), c))
        .min()?;
    (cost <= (name.chars().count() / 3).max(1)).then(|| path.with_file_name(best))
}

/// Levenshtein distance.
pub fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut diagonal = std::mem::replace(&mut row[0], i + 1);
        for (j, &cb) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = (diagonal + usize::from(ca != cb)).min(row[j] + 1).min(above + 1);
            diagonal = above;
        }
    }
    row[b.len()]
}

pub fn normalize(path: &Path) -> PathBuf {
    path.components().fold(PathBuf::new(), |mut out, part| {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalises() {
        assert_eq!(normalize(Path::new("/a/./b/../c")), Path::new("/a/c"));
    }

    #[test]
    fn suggests_typos() {
        assert_eq!(distance("srx", "src"), 1);
        assert_eq!(distance("kitten", "sitting"), 3);
        let e = io::Error::from(io::ErrorKind::NotFound);
        let here = Path::new(env!("CARGO_MANIFEST_DIR"));
        assert!(explain(&here.join("Cargo.tmol"), &e).ends_with("Cargo.toml?)"));
        assert!(!explain(&here.join("zzzzzzzz"), &e).contains("did you mean"));
    }
}
