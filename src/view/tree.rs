use std::collections::{HashMap, HashSet};
use std::io::{self, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use crate::fs::{self, git};
use crate::ui::fmt;
use crate::ui::theme::{self, ansi};

struct Node {
    depth: usize,
    path: PathBuf,
    name: String,
    meta: Option<std::fs::Metadata>,
}

/// `tree`, with git state and sizes, skipping what git ignores.
pub fn show(
    out: &mut impl Write,
    roots: &[PathBuf],
    depth: Option<usize>,
    all: bool,
) -> io::Result<bool> {
    let mut ok = true;
    for (i, root) in roots.iter().enumerate() {
        if i > 0 {
            writeln!(out)?;
        }
        match root.metadata() {
            Ok(meta) if meta.is_dir() => one(out, root, depth, all)?,
            Ok(_) => writeln!(out, "  {}", root.display())?,
            Err(e) => {
                eprintln!("eyo: {}", fs::explain(root, &e));
                ok = false;
            }
        }
    }
    Ok(ok)
}

fn one(out: &mut impl Write, root: &Path, depth: Option<usize>, all: bool) -> io::Result<()> {
    let mut walk = fs::walk::walker(root, all);
    walk.max_depth(depth)
        .sort_by_file_name(|a, b| fs::natural(&a.to_string_lossy(), &b.to_string_lossy()));
    let nodes: Vec<Node> = walk
        .build()
        .flatten()
        .filter(|e| e.depth() > 0)
        .map(|e| Node {
            depth: e.depth(),
            name: e.file_name().to_string_lossy().into_owned(),
            meta: e.metadata().ok(),
            path: e.into_path(),
        })
        .collect();

    let git = Git::new(root);
    let last = lasts(&nodes);
    let (bold, subtle, reset) = (ansi::BOLD, ansi::subtle(), ansi::RESET);
    let (dirs, files) = nodes.iter().fold((0, 0), |(d, f), n| {
        if n.meta.as_ref().is_some_and(|m| m.is_dir()) { (d + 1, f) } else { (d, f + 1) }
    });
    writeln!(out, "  {bold}{}{reset}{}", fs::pretty(root), git.mark(root, true))?;

    let mut open: Vec<bool> = Vec::new();
    for (node, &last) in nodes.iter().zip(&last) {
        open.truncate(node.depth - 1);
        let mut line = String::from("  ");
        for &more in &open {
            line += if more { "│   " } else { "    " };
        }
        line += if last { "└── " } else { "├── " };
        open.push(!last);

        let dir = node.meta.as_ref().is_some_and(|m| m.is_dir());
        let (style, suffix) = style(node, dir);
        let size = match &node.meta {
            Some(m) if !dir => format!("  {subtle}{}{reset}", fmt::size(m.len())),
            _ => String::new(),
        };
        let name = fmt::link(&node.path, &node.name);
        let mark = git.mark(&node.path, dir);
        writeln!(out, "{subtle}{line}{reset}{style}{name}{suffix}{reset}{mark}{size}")?;
    }
    writeln!(out, "  {subtle}{} · {}{reset}", fmt::count(dirs, "folder"), fmt::count(files, "file"))
}

fn style(node: &Node, dir: bool) -> (String, &'static str) {
    let t = theme::get();
    let meta = node.meta.as_ref();
    if dir {
        (ansi::folder(), "/")
    } else if meta.is_some_and(|m| m.file_type().is_symlink()) {
        (format!("\x1b[3m{}", ansi::fg(t.cyan)), "")
    } else if meta.is_some_and(|m| m.permissions().mode() & 0o111 != 0) {
        (ansi::fg(t.green), "")
    } else if node.name.starts_with('.') {
        (ansi::DIM.to_owned(), "")
    } else {
        (String::new(), "")
    }
}

/// Whether each node is the last child of its parent.
fn lasts(nodes: &[Node]) -> Vec<bool> {
    let mut later: Vec<bool> = Vec::new();
    let mut last = vec![false; nodes.len()];
    for (i, node) in nodes.iter().enumerate().rev() {
        later.truncate(node.depth + 1);
        later.resize(node.depth + 1, false);
        last[i] = !later[node.depth];
        later[node.depth] = true;
    }
    last
}

/// Changed files, and the folders that contain them.
struct Git {
    /// The root as given, and as git sees it.
    root: Option<(PathBuf, PathBuf)>,
    changes: HashMap<PathBuf, &'static str>,
    dirty: HashSet<PathBuf>,
}

impl Git {
    fn new(root: &Path) -> Self {
        let canon = std::fs::canonicalize(root).ok();
        let changes = canon.as_deref().and_then(git::status).unwrap_or_default();
        let dirty = changes
            .iter()
            .filter(|(_, s)| **s != "ignored")
            .flat_map(|(p, _)| p.ancestors().skip(1).map(Path::to_path_buf))
            .collect();
        Self { root: canon.map(|c| (root.to_path_buf(), c)), changes, dirty }
    }

    fn mark(&self, path: &Path, dir: bool) -> String {
        let Some((given, canon)) = &self.root else { return String::new() };
        let key = canon.join(path.strip_prefix(given).unwrap_or(path));
        let t = theme::get();
        let (symbol, color) = match self.changes.get(&key).copied() {
            Some("modified") => ("M", t.yellow),
            Some("added") => ("A", t.green),
            Some("untracked") => ("?", t.green),
            Some("deleted") => ("D", t.red),
            Some("renamed") => ("R", t.blue),
            Some("conflicted") => ("!", t.red),
            _ if dir && self.dirty.contains(&key) => ("•", t.yellow),
            _ => return String::new(),
        };
        format!("  {}{symbol}{}", ansi::fg(color), ansi::RESET)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(depth: usize) -> Node {
        Node { depth, path: PathBuf::new(), name: String::new(), meta: None }
    }

    #[test]
    fn finds_last_children() {
        // a/ { b, c/ { d } }, e
        let nodes: Vec<Node> = [1, 2, 2, 3, 1].into_iter().map(node).collect();
        assert_eq!(lasts(&nodes), [false, false, true, true, true]);
    }
}
