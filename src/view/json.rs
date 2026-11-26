use std::collections::HashMap;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use rayon::prelude::*;
use serde::Serialize;

use crate::fs::{Entry, Group, Kind, git};

/// One entry, as scripts and agents see it.
#[derive(Serialize)]
struct Record<'a> {
    path: String,
    name: &'a str,
    kind: &'static str,
    #[serde(rename = "type")]
    description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    size: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    items: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    modified: Option<String>,
    hidden: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    symlink: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    executable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    lines: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    height: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    git: Option<&'static str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tags: Vec<String>,
}

/// NDJSON: one object per line, in display order, gathered in parallel.
pub fn groups(out: &mut impl Write, groups: &[Group], all: bool) -> io::Result<()> {
    for group in groups {
        let git = Git::of(&group.entries);
        let lines = group
            .entries
            .par_iter()
            .map(|e| serde_json::to_string(&record(e, all, &git)).map_err(io::Error::other))
            .collect::<io::Result<Vec<_>>>()?;
        lines.iter().try_for_each(|line| writeln!(out, "{line}"))?;
    }
    Ok(())
}

fn record<'a>(entry: &'a Entry, all: bool, git: &Git) -> Record<'a> {
    let kind = entry.kind();
    let folder = kind == Kind::Folder;
    let (width, height) =
        (kind == Kind::Image).then(|| image::image_dimensions(&entry.path).ok()).flatten().unzip();
    Record {
        path: entry.path.display().to_string(),
        name: &entry.name,
        kind: kind.id(),
        description: entry.kind_name(),
        size: (!folder && entry.meta.is_some()).then(|| entry.len()),
        items: folder.then(|| entry.item_count(all)).flatten(),
        modified: entry.meta.is_some().then(|| timestamp(entry)).flatten(),
        hidden: entry.is_hidden(),
        symlink: entry.symlink,
        executable: kind == Kind::Executable,
        lines: lines(entry, kind),
        width,
        height,
        git: git.state(entry, folder),
        tags: entry.tags(),
    }
}

fn timestamp(entry: &Entry) -> Option<String> {
    let at = jiff::Timestamp::try_from(entry.modified()).ok()?;
    Some(jiff::Timestamp::from_second(at.as_second()).ok()?.to_string())
}

fn lines(entry: &Entry, kind: Kind) -> Option<usize> {
    if !matches!(kind, Kind::Code | Kind::Prose) || entry.len() > 8 << 20 {
        return None;
    }
    let bytes = std::fs::read(&entry.path).ok()?;
    let breaks = bytes.iter().filter(|&&b| b == b'\n').count();
    Some(breaks + usize::from(bytes.last().is_some_and(|&b| b != b'\n')))
}

/// Git state for the folders these entries live in.
struct Git {
    changes: HashMap<PathBuf, &'static str>,
    repos: Vec<PathBuf>,
}

impl Git {
    fn of(entries: &[Entry]) -> Self {
        let mut dirs: Vec<PathBuf> = entries.iter().filter_map(|e| parent(&e.path)).collect();
        dirs.sort();
        dirs.dedup();
        let mut git = Self { changes: HashMap::new(), repos: Vec::new() };
        for dir in dirs {
            if let Some(changes) = git::status(&dir) {
                git.changes.extend(changes);
                git.repos.push(dir);
            }
        }
        git
    }

    fn state(&self, entry: &Entry, folder: bool) -> Option<&'static str> {
        let dir = parent(&entry.path)?;
        if !self.repos.contains(&dir) {
            return None;
        }
        let key = dir.join(&*entry.path.file_name()?.to_string_lossy());
        if let Some(&state) = self.changes.get(&key) {
            return Some(state);
        }
        let inherited = key.ancestors().skip(1).find_map(|a| {
            self.changes.get(a).copied().filter(|s| matches!(*s, "untracked" | "ignored"))
        });
        let dirty =
            || folder && self.changes.iter().any(|(p, s)| *s != "ignored" && p.starts_with(&key));
        Some(inherited.unwrap_or(if dirty() { "modified" } else { "clean" }))
    }
}

/// The canonical folder holding `path`, so it lines up with git's paths.
fn parent(path: &Path) -> Option<PathBuf> {
    let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    std::fs::canonicalize(dir).ok()
}
