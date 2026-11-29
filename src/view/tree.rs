use std::collections::{HashMap, HashSet};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::fs::{self, Entry, Order, SortKey, git};
use crate::ui::theme::{self, ansi};
use crate::ui::{fmt, icons};

struct Node {
    depth: usize,
    entry: Entry,
}

/// What a tree shows.
#[derive(Clone, Copy)]
pub struct Tree {
    /// Levels below the root; `None` for all of them.
    pub depth: Option<usize>,
    /// Dotfiles too (and, for `ignored`, what git ignores).
    pub all: bool,
    /// Leave out what git ignores, like `eyo tree`; plain `eyo` keeps it.
    pub ignored: bool,
    pub order: Order,
    /// Just the entries: no root line, no counts (plain `eyo`).
    pub bare: bool,
}

impl Tree {
    /// `eyo tree`: git-aware, every level unless told.
    pub fn tool(depth: Option<usize>, all: bool) -> Self {
        Self {
            depth,
            all,
            ignored: true,
            order: Order { key: SortKey::Name, reverse: false },
            bare: false,
        }
    }
}

/// `tree`, with icons, git state and sizes.
pub fn show(out: &mut impl Write, roots: &[PathBuf], tree: Tree) -> io::Result<bool> {
    let mut ok = true;
    for (i, root) in roots.iter().enumerate() {
        if i > 0 {
            writeln!(out)?;
        }
        match root.metadata() {
            Ok(meta) if meta.is_dir() => one(out, root, tree)?,
            Ok(_) => {
                let entry = Entry::new(root.clone(), fs::pretty(root));
                writeln!(
                    out,
                    "  {}{}{}{}",
                    icons::of(&entry),
                    style(&entry),
                    entry.name,
                    ansi::RESET
                )?
            }
            Err(e) => {
                eprintln!("eyo: {}", fs::explain(root, &e));
                ok = false;
            }
        }
    }
    Ok(ok)
}

fn one(out: &mut impl Write, root: &Path, tree: Tree) -> io::Result<()> {
    let walked: Vec<Node> = if tree.depth == Some(1) && !tree.ignored {
        // One level, nothing to match against .gitignore: a plain read_dir.
        fs::list(root, tree.all)?.into_iter().map(|entry| Node { depth: 1, entry }).collect()
    } else {
        let mut walk = fs::walk::walker(root, !tree.ignored || tree.all);
        walk.max_depth(tree.depth).hidden(!tree.all);
        walk.build()
            .flatten()
            .filter(|e| e.depth() > 0)
            .map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                Node { depth: e.depth(), entry: Entry::new(e.path().to_path_buf(), name) }
            })
            .collect()
    };
    let nodes = arrange(walked, tree.order);

    let git = Git::new(root);
    if tree.bare && tree.depth == Some(1) {
        return columns(out, &nodes, &git);
    }
    let last = lasts(&nodes);
    let (bold, subtle, reset) = (ansi::BOLD, ansi::subtle(), ansi::RESET);
    let (dirs, files) = nodes
        .iter()
        .fold((0, 0), |(d, f), n| if n.entry.is_dir() { (d + 1, f) } else { (d, f + 1) });
    if !tree.bare {
        writeln!(out, "  {bold}{}{reset}{}", fs::pretty(root), git.mark(root, true))?;
    }

    let mut open: Vec<bool> = Vec::new();
    for (node, &last) in nodes.iter().zip(&last) {
        open.truncate(node.depth - 1);
        let mut line = String::from(if tree.bare { "" } else { "  " });
        for &more in &open {
            line += if more { "│   " } else { "    " };
        }
        line += if last { "└── " } else { "├── " };
        open.push(!last);

        let entry = &node.entry;
        let dir = entry.is_dir();
        let suffix = if dir { "/" } else { "" };
        let size = if dir || entry.meta.is_none() {
            String::new()
        } else {
            format!("  {subtle}{}{reset}", fmt::size(entry.len()))
        };
        let name = fmt::link(&entry.path, &entry.name);
        let mark = git.mark(&entry.path, dir);
        let (icon, style) = (icons::of(entry), style(entry));
        writeln!(out, "{subtle}{line}{reset}{icon}{style}{name}{suffix}{reset}{mark}{size}")?;
    }
    if tree.bare {
        return Ok(());
    }
    writeln!(out, "  {subtle}{} · {}{reset}", fmt::count(dirs, "folder"), fmt::count(files, "file"))
}

/// One level the way `ls` lays it out: icons and names in columns, top to
/// bottom.
fn columns(out: &mut impl Write, nodes: &[Node], git: &Git) -> io::Result<()> {
    let icon_w = if icons::on() { 2 } else { 0 };
    let cells: Vec<(String, usize)> = nodes
        .iter()
        .map(|node| {
            let entry = &node.entry;
            let dir = entry.is_dir();
            let suffix = if dir { "/" } else { "" };
            let mark = git.mark(&entry.path, dir);
            let width =
                icon_w + fmt::visible_width(&entry.name) + suffix.len() + fmt::visible_width(&mark);
            let name = fmt::link(&entry.path, &entry.name);
            let (icon, style, reset) = (icons::of(entry), style(entry), ansi::RESET);
            (format!("{icon}{style}{name}{suffix}{reset}{mark}"), width)
        })
        .collect();
    let width = usize::from(crate::term::Geometry::detect().cols).max(20);
    let (rows, widths) = layout(&cells.iter().map(|c| c.1).collect::<Vec<_>>(), width);
    for row in 0..rows {
        let mut line = String::new();
        for (col, w) in widths.iter().enumerate() {
            let Some((text, len)) = cells.get(col * rows + row) else { break };
            line += text;
            if cells.get((col + 1) * rows + row).is_some() {
                line.extend(std::iter::repeat_n(' ', w - len + GAP));
            }
        }
        writeln!(out, "{line}")?;
    }
    Ok(())
}

const GAP: usize = 2;

/// The fewest rows whose columns fit in `width`, and each column's width.
fn layout(lens: &[usize], width: usize) -> (usize, Vec<usize>) {
    // Widest guess first; a screen holds few columns, so this stays quick
    // for folders of any size.
    let narrowest = lens.iter().copied().min().unwrap_or(0) + GAP;
    let most = (width / narrowest.max(1) + 1).min(lens.len()).max(1);
    for cols in (1..=most).rev() {
        let rows = lens.len().div_ceil(cols).max(1);
        let widths: Vec<usize> =
            lens.chunks(rows).map(|c| c.iter().copied().max().unwrap_or(0)).collect();
        let total = widths.iter().sum::<usize>() + GAP * widths.len().saturating_sub(1);
        if total <= width {
            return (rows, widths);
        }
    }
    (lens.len(), vec![lens.iter().copied().max().unwrap_or(0)])
}

fn style(entry: &Entry) -> String {
    fmt::name_style(entry)
}

/// The walk in tree order again, siblings sorted like everywhere else in
/// eyo: folders first, then by the chosen key.
fn arrange(walked: Vec<Node>, order: Order) -> Vec<Node> {
    // Children of each node (and of the root, at the end), by index.
    let mut kids: Vec<Vec<usize>> = vec![Vec::new(); walked.len() + 1];
    let root = walked.len();
    let mut parents: Vec<usize> = Vec::new();
    for (i, node) in walked.iter().enumerate() {
        parents.truncate(node.depth - 1);
        kids[parents.last().copied().unwrap_or(root)].push(i);
        parents.push(i);
    }
    for list in &mut kids {
        list.sort_by(|&a, &b| order.cmp(&walked[a].entry, &walked[b].entry));
    }
    let mut seq = Vec::with_capacity(walked.len());
    let mut stack: Vec<usize> = kids[root].iter().rev().copied().collect();
    while let Some(i) = stack.pop() {
        seq.push(i);
        stack.extend(kids[i].iter().rev());
    }
    let mut slots: Vec<Option<Node>> = walked.into_iter().map(Some).collect();
    seq.into_iter().filter_map(|i| slots[i].take()).collect()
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
        Node { depth, entry: Entry::new(PathBuf::from("/nonexistent"), String::new()) }
    }

    #[test]
    fn finds_last_children() {
        // a/ { b, c/ { d } }, e
        let nodes: Vec<Node> = [1, 2, 2, 3, 1].into_iter().map(node).collect();
        assert_eq!(lasts(&nodes), [false, false, true, true, true]);
    }

    #[test]
    fn lays_out_columns() {
        assert_eq!(layout(&[3, 3, 3], 20), (1, vec![3, 3, 3]));
        assert_eq!(layout(&[8, 2, 8, 2], 18), (2, vec![8, 8]));
        assert_eq!(layout(&[8, 2, 8, 2], 12), (4, vec![8]));
        assert_eq!(layout(&[30], 20), (1, vec![30]));
        assert_eq!(layout(&[], 20), (1, vec![]));
    }
}
