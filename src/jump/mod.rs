//! Jump to the folders you use most, like zoxide: the same ranking and the
//! same matching, so habits carry over, and zoxide's database is imported on
//! first use.
//!
//! The database is an append-only log of `rank\tlast\tpath` lines. A visit is
//! one `O_APPEND` write under `flock`, with no read and no rewrite, so it costs
//! next to nothing and concurrent shells never lose each other's visits.
//! Reading folds the log; it is aged, pruned and rewritten once it grows.

mod import;
pub mod pick;

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const HOUR: u64 = 60 * 60;
const DAY: u64 = 24 * HOUR;
const WEEK: u64 = 7 * DAY;
/// Ranks are scaled down once they add up to more than this, like zoxide.
const MAX_AGE: f64 = 10_000.0;
/// Missing folders are forgotten once unvisited for this long.
const TTL: u64 = 90 * DAY;
/// A visit compacts the log past this size; a query compacts it sooner.
const COMPACT_AT: u64 = 1 << 20;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Dir<'a> {
    pub path: &'a str,
    pub rank: f64,
    pub last: u64,
}

impl Dir<'_> {
    /// zoxide's frecency: the rank, weighted by how recent the last visit was.
    pub fn score(&self, now: u64) -> f64 {
        let age = now.saturating_sub(self.last);
        self.rank
            * match age {
                _ if age < HOUR => 4.0,
                _ if age < DAY => 2.0,
                _ if age < WEEK => 0.5,
                _ => 0.25,
            }
    }
}

/// How well a path matched: exact keywords first, then abbreviations, then typos.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    Exact,
    Fuzzy,
    Typo,
}

pub struct Hit<'a> {
    pub dir: Dir<'a>,
    pub tier: Tier,
    pub score: f64,
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn db() -> io::Result<PathBuf> {
    crate::fs::data_dir()
        .map(|d| d.join("jump"))
        .ok_or_else(|| io::Error::other("no data directory: set EYO_DATA_DIR"))
}

/// One entry per path, in first-seen order. A torn last line is ignored.
pub fn fold(text: &str) -> Vec<Dir<'_>> {
    let text = text.rfind('\n').map_or("", |i| &text[..i]);
    let mut index: HashMap<&str, usize> = HashMap::with_capacity(text.len() / 48);
    let mut dirs: Vec<Dir> = Vec::with_capacity(text.len() / 48);
    for line in text.split('\n') {
        let mut parts = line.splitn(3, '\t');
        let (Some(rank), Some(last), Some(path)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let Ok(last) = last.parse::<u64>() else { continue };
        let rank = match rank {
            "-" => None,
            r => match r.parse::<f64>() {
                Ok(r) if r.is_finite() => Some(r),
                _ => continue,
            },
        };
        match index.get(path) {
            Some(&i) => {
                let dir = &mut dirs[i];
                dir.rank = rank.map_or(0.0, |r| dir.rank + r);
                dir.last = dir.last.max(last);
            }
            None => {
                index.insert(path, dirs.len());
                dirs.push(Dir { path, rank: rank.unwrap_or(0.0), last });
            }
        }
    }
    dirs
}

fn render(dirs: &[Dir]) -> String {
    let mut out = String::with_capacity(dirs.len() * 64);
    for d in dirs {
        out += &format!("{}\t{}\t{}\n", d.rank, d.last, d.path);
    }
    out
}

/// Count a visit to each folder.
pub fn add(paths: &[PathBuf]) -> io::Result<()> {
    let now = now();
    let exclude = Exclude::load();
    let mut lines = String::new();
    for path in paths {
        let path = crate::fs::normalize(&std::path::absolute(path)?);
        let Some(s) = path.to_str() else { continue };
        if s.contains(['\n', '\r']) || exclude.matches(s) {
            continue;
        }
        if !path.is_dir() {
            return Err(io::Error::other(format!("{s}: not a folder")));
        }
        lines += &format!("1\t{now}\t{s}\n");
    }
    if lines.is_empty() { Ok(()) } else { append(&lines) }
}

/// Count a visit to the shell's current folder, as the shell sees it
/// (`$PWD` keeps symlinks, like zoxide).
pub fn visit() -> io::Result<()> {
    let pwd = std::env::var_os("PWD").map(PathBuf::from).filter(|p| p.is_absolute());
    match pwd.or_else(|| std::env::current_dir().ok()) {
        Some(dir) => add(&[dir]),
        None => Ok(()),
    }
}

pub fn forget(paths: &[PathBuf]) -> io::Result<()> {
    let now = now();
    let mut lines = String::new();
    for path in paths {
        let path = crate::fs::normalize(&std::path::absolute(path)?);
        if let Some(s) = path.to_str() {
            lines += &format!("-\t{now}\t{s}\n");
        }
    }
    append(&lines)
}

fn append(lines: &str) -> io::Result<()> {
    let path = db()?;
    loop {
        let file = match OpenOptions::new().append(true).open(&path) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                seed(&path)?;
                continue;
            }
            Err(e) => return Err(e),
        };
        let Some(meta) = lock(&file)? else { continue };
        (&file).write_all(lines.as_bytes())?;
        if meta.len() > COMPACT_AT {
            compact(&path)?;
        }
        return Ok(());
    }
}

/// Locks the log, unless a compaction replaced it meanwhile (then reopen).
fn lock(file: &File) -> io::Result<Option<std::fs::Metadata>> {
    rustix::fs::flock(file, rustix::fs::FlockOperation::LockExclusive)?;
    let meta = file.metadata()?;
    Ok((meta.nlink() > 0).then_some(meta))
}

/// Start the log, from zoxide's database (or z's) when there is one.
fn seed(path: &Path) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let (text, from) = import::any().unwrap_or_default();
    if let Some(from) = from {
        eprintln!("eyo: imported {} folders from {from}", text.lines().count());
    }
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&tmp, text)?;
    // A hard link never clobbers: if another shell seeded first, keep theirs.
    let linked = std::fs::hard_link(&tmp, path);
    std::fs::remove_file(&tmp)?;
    match linked {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => Err(e),
        _ => Ok(()),
    }
}

/// Fold, age and prune the log, then swap it in. The caller holds the lock.
fn compact(path: &Path) -> io::Result<()> {
    let bytes = std::fs::read(path)?;
    let text = String::from_utf8_lossy(&bytes);
    let mut dirs = fold(&text);
    prune(&mut dirs, now(), &Exclude::load());
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&tmp, render(&dirs))?;
    std::fs::rename(&tmp, path)
}

fn prune(dirs: &mut Vec<Dir>, now: u64, exclude: &Exclude) {
    let total: f64 = dirs.iter().map(|d| d.rank).sum();
    let (factor, floor) = if total > MAX_AGE { (0.9 * MAX_AGE / total, 1.0) } else { (1.0, 0.0) };
    dirs.retain_mut(|d| {
        d.rank *= factor;
        d.rank > 0.0
            && d.rank >= floor
            && !exclude.matches(d.path)
            && (d.last + TTL > now || Path::new(d.path).is_dir())
    });
}

/// Read and fold the log; compact it when it holds mostly repeats.
pub fn load() -> io::Result<String> {
    let path = db()?;
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            seed(&path)?;
            std::fs::read_to_string(&path)?
        }
        Err(e) => return Err(e),
    };
    let lines = memchr_count(text.as_bytes());
    if lines > 256 && lines > 2 * fold(&text).len() {
        let file = OpenOptions::new().append(true).open(&path)?;
        if lock(&file)?.is_some() {
            compact(&path)?;
        }
    }
    Ok(text)
}

fn memchr_count(bytes: &[u8]) -> usize {
    bytes.iter().filter(|&&b| b == b'\n').count()
}

/// Every folder that matches, best first. Matching is zoxide's: keywords
/// appear in order, case-insensitively, the last one in the folder's own name.
/// When nothing matches exactly, abbreviations (`dwnl` for Downloads) and
/// typos in the last keyword are tried too.
pub fn matches<'a>(dirs: &[Dir<'a>], keywords: &[String], now: u64) -> Vec<Hit<'a>> {
    let keywords: Vec<String> = keywords.iter().map(|k| k.to_lowercase()).collect();
    let mut lower = String::new();
    let mut hits: Vec<Hit> = dirs
        .iter()
        .filter(|d| d.rank > 0.0)
        .filter_map(|d| {
            lower.clear();
            lower.extend(d.path.chars().flat_map(char::to_lowercase));
            let tier = tier(&keywords, &lower)?;
            Some(Hit { dir: *d, tier, score: d.score(now) })
        })
        .collect();
    hits.sort_by(|a, b| a.tier.cmp(&b.tier).then(b.score.total_cmp(&a.score)));
    hits
}

/// Only the matches of the best tier, as `jump -l` shows them.
pub fn top_tier(mut hits: Vec<Hit<'_>>) -> Vec<Hit<'_>> {
    let best = hits.first().map(|h| h.tier);
    hits.retain(|h| Some(h.tier) == best);
    hits
}

fn tier(keywords: &[String], path: &str) -> Option<Tier> {
    if exact(keywords, path) {
        Some(Tier::Exact)
    } else if fuzzy(keywords, path) {
        Some(Tier::Fuzzy)
    } else if typo(keywords, path) {
        Some(Tier::Typo)
    } else {
        None
    }
}

/// zoxide's rule, kept exactly.
pub fn exact(keywords: &[String], path: &str) -> bool {
    let Some((last, rest)) = keywords.split_last() else { return true };
    let Some(i) = path.rfind(last.as_str()) else { return false };
    if path[i + last.len()..].contains('/') {
        return false;
    }
    let mut path = &path[..i];
    for k in rest.iter().rev() {
        match path.rfind(k.as_str()) {
            Some(i) => path = &path[..i],
            None => return false,
        }
    }
    true
}

/// Each keyword's letters in order, the last keyword's within the folder's name.
fn fuzzy(keywords: &[String], path: &str) -> bool {
    let Some((last, rest)) = keywords.split_last() else { return true };
    let name_at = path.rfind('/').map_or(0, |i| i + 1);
    let Some(i) = subsequence(&path[name_at..], last) else { return false };
    let mut path = &path[..name_at + i];
    for k in rest.iter().rev() {
        match subsequence(path, k) {
            Some(i) => path = &path[..i],
            None => return false,
        }
    }
    true
}

/// Where the rightmost match of `needle` as a subsequence of `hay` starts.
fn subsequence(hay: &str, needle: &str) -> Option<usize> {
    let mut want = needle.chars().rev().peekable();
    want.peek()?;
    for (i, c) in hay.char_indices().rev() {
        if want.peek() == Some(&c) {
            want.next();
            if want.peek().is_none() {
                return Some(i);
            }
        }
    }
    None
}

/// The last keyword is a slightly misspelled folder name.
fn typo(keywords: &[String], path: &str) -> bool {
    let Some((last, rest)) = keywords.split_last() else { return true };
    let n = last.chars().count();
    if n < 4 {
        return false;
    }
    let name_at = path.rfind('/').map_or(0, |i| i + 1);
    crate::fs::distance(last, &path[name_at..]) <= (n / 4).max(1)
        && exact(rest, &path[..name_at.saturating_sub(1)])
}

/// The best match that exists and is not where we already are.
pub fn best<'a>(hits: &'a [Hit<'a>]) -> Option<&'a Hit<'a>> {
    let here = std::env::var("PWD").ok();
    hits.iter().filter(|h| Some(h.dir.path) != here.as_deref()).find(|h| exists(h.dir.path))
}

pub fn exists(path: &str) -> bool {
    Path::new(path).is_dir()
}

/// `$EYO_JUMP_EXCLUDE`: folders never counted. `dir/*` covers a whole subtree.
struct Exclude(Vec<String>);

impl Exclude {
    fn load() -> Self {
        let home = std::env::home_dir().map(|h| h.to_string_lossy().into_owned());
        let list = match std::env::var("EYO_JUMP_EXCLUDE") {
            Ok(v) => v
                .split(':')
                .filter(|p| !p.is_empty())
                .map(|p| match (p.strip_prefix('~'), &home) {
                    (Some(rest), Some(h)) => format!("{h}{rest}"),
                    _ => p.to_owned(),
                })
                .collect(),
            Err(_) => home.into_iter().collect(),
        };
        Self(list)
    }

    fn matches(&self, path: &str) -> bool {
        self.0.iter().any(|p| match p.strip_suffix("/*") {
            Some(base) => path.strip_prefix(base).is_some_and(|r| r.starts_with('/')),
            None => p == path,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kw(k: &[&str]) -> Vec<String> {
        k.iter().map(|s| s.to_lowercase()).collect()
    }

    /// zoxide's own matching cases.
    #[test]
    fn matches_like_zoxide() {
        let cases: &[(&[&str], &str, bool)] = &[
            (&["fOo", "bAr"], "/foo/bar", true),
            (&["ba"], "/foo/bar", true),
            (&["fo"], "/foo/bar", false),
            (&["foo/"], "/foo", false),
            (&["foo/"], "/foo/bar", true),
            (&["foo/"], "/foo/bar/baz", false),
            (&["foo", "/"], "/foo", false),
            (&["foo", "/"], "/foo/bar", true),
            (&["foo", "/"], "/foo/bar/baz", true),
            (&["/", "fo", "/", "ar"], "/foo/bar", true),
            (&["oo/ba"], "/foo/bar", true),
            (&["foo", "o", "bar"], "/foo/bar", false),
            (&["/foo/", "/bar"], "/foo/bar", false),
            (&["/foo/", "/bar"], "/foo/baz/bar", true),
        ];
        for (k, path, want) in cases {
            assert_eq!(exact(&kw(k), path), *want, "{k:?} {path}");
        }
    }

    #[test]
    fn forgives_abbreviations_and_typos() {
        assert!(fuzzy(&kw(&["dwnl"]), "/home/me/downloads"));
        assert!(!fuzzy(&kw(&["dwnl"]), "/home/downloads/x"));
        assert!(fuzzy(&kw(&["hm", "dwn"]), "/home/me/downloads"));
        assert!(typo(&kw(&["donwloads"]), "/home/me/downloads"));
        assert!(!typo(&kw(&["src"]), "/home/me/rsc"));
    }

    #[test]
    fn folds_the_log() {
        let log = "1\t10\t/a\n1\t20\t/b\n1\t30\t/a\n-\t40\t/b\n1\t50\t/b\n2.5\t5\t/c\n1\t9";
        let dirs = fold(log);
        assert_eq!(dirs[0], Dir { path: "/a", rank: 2.0, last: 30 });
        assert_eq!(dirs[1], Dir { path: "/b", rank: 1.0, last: 50 });
        assert_eq!(dirs[2], Dir { path: "/c", rank: 2.5, last: 5 });
        assert_eq!(dirs.len(), 3, "the torn last line is skipped");
    }

    #[test]
    fn ranks_by_frecency() {
        let now = 100 * DAY;
        let dirs = [
            Dir { path: "/old/proj", rank: 10.0, last: now - 2 * WEEK },
            Dir { path: "/new/proj", rank: 2.0, last: now - 60 },
            Dir { path: "/x/project-notes", rank: 50.0, last: now },
        ];
        let hits = matches(&dirs, &kw(&["proj"]), now);
        let paths: Vec<&str> = hits.iter().map(|h| h.dir.path).collect();
        assert_eq!(paths, ["/x/project-notes", "/new/proj", "/old/proj"]);
        assert!(matches(&dirs, &kw(&["prj"]), now).iter().all(|h| h.tier == Tier::Fuzzy));
        // Exact matches come before fuzzy ones, whatever their score.
        let dirs = [dirs[0], Dir { path: "/x/pr-oj", rank: 99.0, last: now }];
        let hits = matches(&dirs, &kw(&["proj"]), now);
        assert_eq!((hits.len(), hits[0].dir.path), (2, "/old/proj"));
        assert_eq!(top_tier(hits).len(), 1);
    }

    #[test]
    fn ages_and_prunes() {
        let mut dirs = vec![
            Dir { path: "/gone", rank: 5.0, last: 0 },
            Dir { path: "/", rank: 20_000.0, last: 0 },
            Dir { path: "/tiny", rank: 0.5, last: TTL * 2 },
        ];
        prune(&mut dirs, TTL * 2, &Exclude(vec![]));
        assert_eq!(dirs.len(), 1);
        assert!((dirs[0].rank - 20_000.0 * 0.9 * MAX_AGE / 20_005.5).abs() < 1e-6);
    }

    #[test]
    fn excludes() {
        let ex = Exclude(vec!["/home/me".into(), "/tmp/*".into()]);
        assert!(ex.matches("/home/me") && ex.matches("/tmp/x/y"));
        assert!(!ex.matches("/home/me/src") && !ex.matches("/tmp") && !ex.matches("/tmpfoo"));
    }
}
