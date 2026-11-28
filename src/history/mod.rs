//! Shell history that remembers more than the words: where each command ran,
//! whether it worked, how long it took and in which shell. The shell hook
//! appends one line per command; Ctrl+R opens the picker over it.
//!
//! The log is `time\tms\texit\tsession\tdir\tcommand` lines, appended with
//! `O_APPEND` so shells never lose each other's lines. Tabs, newlines and
//! backslashes in a command are escaped. Whatever the shell's own history file
//! gained since the last look is taken in when the picker opens, so it is full
//! from the start and has what was typed without the hook.

pub mod pick;

use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::jump::now;

#[derive(Debug, Clone, PartialEq)]
pub struct Run<'a> {
    pub time: u64,
    pub took: Option<u64>,
    pub exit: Option<i32>,
    pub session: &'a str,
    pub dir: &'a str,
    pub command: String,
}

/// One command, however often it ran: the latest run, and how many there were.
#[derive(Debug, Clone)]
pub struct Entry<'a> {
    pub last: Run<'a>,
    pub count: usize,
}

fn log() -> io::Result<PathBuf> {
    crate::fs::data_dir()
        .map(|d| d.join("history"))
        .ok_or_else(|| io::Error::other("no data directory: set EYO_DATA_DIR"))
}

pub struct Add<'a> {
    pub command: &'a str,
    pub exit: Option<i32>,
    pub took: Option<u64>,
    pub session: &'a str,
    pub dir: &'a str,
}

/// Note one command. A leading space keeps it out, as in shells.
pub fn add(run: &Add) -> io::Result<()> {
    let command = run.command.trim_end();
    if command.is_empty() || command.starts_with(' ') {
        return Ok(());
    }
    let path = log()?;
    let exit = run.exit.map_or("-".to_owned(), |e| e.to_string());
    let took = run.took.map_or("-".to_owned(), |t| t.to_string());
    let line = format!(
        "{}\t{took}\t{exit}\t{}\t{}\t{}\n",
        now(),
        clean(run.session),
        clean(run.dir),
        escape(command)
    );
    append(&path, &line)
}

fn append(path: &std::path::Path, text: &str) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    OpenOptions::new().create(true).append(true).open(path)?.write_all(text.as_bytes())
}

/// The log's text, after taking in what the shell's history file gained.
pub fn load() -> io::Result<String> {
    let path = log()?;
    let read = || match std::fs::read(&path) {
        Ok(bytes) => Ok(String::from_utf8_lossy(&bytes).into_owned()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e),
    };
    let before = read()?;
    // A history file that can't be read never keeps the picker from opening.
    match sync(&path, &before) {
        Ok(true) => read(),
        _ => Ok(before),
    }
}

/// Every run, oldest first. Torn or foreign lines are skipped.
pub fn parse(text: &str) -> Vec<Run<'_>> {
    text.lines()
        .filter_map(|line| {
            let mut f = line.splitn(6, '\t');
            let time = f.next()?.parse().ok()?;
            let took = f.next()?.parse().ok();
            let exit = f.next()?.parse().ok();
            let session = f.next()?;
            let dir = f.next()?;
            let command = unescape(f.next()?);
            (!command.is_empty()).then_some(Run { time, took, exit, session, dir, command })
        })
        .collect()
}

/// Which runs to look at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    All,
    Here,
    Session,
}

impl Scope {
    pub const ALL: [Self; 3] = [Self::All, Self::Here, Self::Session];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Here => "Here",
            Self::Session => "Session",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::All => Self::Here,
            Self::Here => Self::Session,
            Self::Session => Self::All,
        }
    }
}

/// One entry per command, newest first, within `scope`.
pub fn entries<'a>(runs: &[Run<'a>], scope: Scope, dir: &str, session: &str) -> Vec<Entry<'a>> {
    // Commands that differ only in spacing are one command.
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut out: Vec<Entry> = Vec::new();
    for run in runs.iter().rev() {
        let keep = match scope {
            Scope::All => true,
            Scope::Here => run.dir == dir,
            Scope::Session => !session.is_empty() && run.session == session,
        };
        if !keep {
            continue;
        }
        let key = run.command.split_whitespace().collect::<Vec<_>>().join(" ");
        match index.get(&key) {
            Some(&i) => out[i].count += 1,
            None => {
                index.insert(key, out.len());
                out.push(Entry { last: run.clone(), count: 1 });
            }
        }
    }
    out
}

/// How well `query` matches `command`, and which characters matched. Every
/// word must appear: as a whole piece it scores high, scattered it scores
/// lower; the start of the command and of words score more.
pub fn score(query: &[String], command: &str) -> Option<(i64, Vec<usize>)> {
    if query.is_empty() {
        return Some((0, Vec::new()));
    }
    let lower: Vec<char> = command.chars().flat_map(char::to_lowercase).collect();
    if lower.len() != command.chars().count() {
        // Odd case mappings: match on the original letters.
        return score_chars(query, &command.chars().collect::<Vec<_>>());
    }
    score_chars(query, &lower)
}

fn score_chars(query: &[String], text: &[char]) -> Option<(i64, Vec<usize>)> {
    let starts = |i: usize| i == 0 || !text[i - 1].is_alphanumeric();
    let mut total = 0;
    let mut marks = Vec::new();
    for word in query {
        let w: Vec<char> = word.chars().flat_map(char::to_lowercase).collect();
        if w.is_empty() {
            continue;
        }
        // Whole word first: the best of every place it appears.
        let best = (0..text.len().saturating_sub(w.len() - 1))
            .filter(|&i| text[i..i + w.len()] == w[..])
            .map(|i| {
                let mut s = 100 + 4 * w.len() as i64;
                if i == 0 {
                    s += 60;
                } else if starts(i) {
                    s += 25;
                }
                (s, i)
            })
            .max_by_key(|&(s, i)| (s, -(i as i64)));
        if let Some((s, i)) = best {
            total += s;
            marks.extend(i..i + w.len());
            continue;
        }
        // Then scattered, in order, with gaps costing.
        let mut at = 0;
        let mut s = 40;
        let mut last: Option<usize> = None;
        for &c in &w {
            let i = (at..text.len()).find(|&i| text[i] == c)?;
            s += if starts(i) { 6 } else { 0 };
            s -= last.map_or(0, |l| (i - l - 1).min(8) as i64);
            marks.push(i);
            last = Some(i);
            at = i + 1;
        }
        total += s;
    }
    marks.sort_unstable();
    marks.dedup();
    Some((total, marks))
}

/// Bring in what the shell's own history file gained since the last look,
/// so commands typed without the hook (or before it) still show up, as in
/// fzf's Ctrl+R. A marker notes which file, how far it was read, and the
/// newest time stamp taken from it.
fn sync(log: &Path, text: &str) -> io::Result<bool> {
    let Some(file) = histfile() else { return Ok(false) };
    let Ok(meta) = std::fs::metadata(&file) else { return Ok(false) };
    let marker = log.with_file_name("history.synced");
    let len = meta.len();
    let (mut from, mut after) = (0, 0);
    if let Ok(saved) = std::fs::read_to_string(&marker) {
        let mut f = saved.trim_end().splitn(3, '\t');
        let (bytes, time, path) = (f.next(), f.next(), f.next());
        if path == file.to_str() {
            let bytes: u64 = bytes.and_then(|b| b.parse().ok()).unwrap_or(0);
            if bytes == len {
                return Ok(false);
            }
            // Grown: read the new tail. Rewritten (shells trim it): read it
            // all again, keeping what is newer than the last import.
            if bytes < len {
                from = bytes;
            }
            after = time.and_then(|t| t.parse().ok()).unwrap_or(0);
        }
    }
    let bytes = read_from(&file, from)?;
    let raw = String::from_utf8_lossy(&bytes);
    let runs = if file.ends_with("fish_history") { from_fish(&raw) } else { from_sh(&raw) };
    // What the hook noted already: the same command, started within a few
    // seconds of the file's stamp.
    let mut hooked: HashMap<String, Vec<u64>> = HashMap::new();
    for r in parse(text).into_iter().filter(|r| r.session != "-") {
        let start = r.time.saturating_sub(r.took.unwrap_or(0) / 1000);
        hooked.entry(r.command).or_default().push(start);
    }
    let mut out = String::new();
    let mut newest = after;
    for (time, command) in runs {
        newest = newest.max(time);
        if from == 0 && after > 0 && time <= after {
            continue;
        }
        let seen = hooked.get(&command).is_some_and(|ts| ts.iter().any(|&t| t.abs_diff(time) <= 5));
        if !seen {
            out += &format!("{time}\t-\t-\t-\t\t{}\n", escape(&command));
        }
    }
    append(log, &out)?;
    std::fs::write(marker, format!("{len}\t{newest}\t{}\n", file.display()))?;
    Ok(!out.is_empty())
}

fn read_from(file: &Path, from: u64) -> io::Result<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(file)?;
    f.seek(SeekFrom::Start(from))?;
    let mut bytes = Vec::new();
    f.read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// The shell's history file: `$EYO_HISTFILE` (the Nix modules set it), or
/// `$HISTFILE` when the shell passes it (it is rarely exported), else the
/// newest of the usual places.
fn histfile() -> Option<PathBuf> {
    for var in ["EYO_HISTFILE", "HISTFILE"] {
        if let Some(f) = std::env::var_os(var).map(PathBuf::from).filter(|f| f.is_file()) {
            return Some(f);
        }
    }
    let home = std::env::home_dir()?;
    let env = |k: &str| std::env::var_os(k).map(PathBuf::from);
    let data = env("XDG_DATA_HOME").unwrap_or_else(|| home.join(".local/share"));
    let state = env("XDG_STATE_HOME").unwrap_or_else(|| home.join(".local/state"));
    let zdot = env("ZDOTDIR").unwrap_or_else(|| home.clone());
    let shell = std::env::var("SHELL").unwrap_or_default();
    let zsh = [
        zdot.join(".zsh_history"),
        zdot.join(".zhistory"),
        home.join(".zsh_history"),
        home.join(".zhistory"),
        home.join(".histfile"),
        data.join("zsh/history"),
        data.join("zsh/zsh_history"),
        state.join("zsh/history"),
        home.join(".config/zsh/.zsh_history"),
        home.join(".cache/zsh/history"),
    ];
    let bash = [home.join(".bash_history"), data.join("bash/history"), state.join("bash/history")];
    let fish = [data.join("fish/fish_history")];
    let groups: [&[PathBuf]; 3] = if shell.ends_with("bash") {
        [&bash, &zsh, &fish]
    } else if shell.ends_with("fish") {
        [&fish, &zsh, &bash]
    } else {
        [&zsh, &bash, &fish]
    };
    // The shell in use first; within it, the file written last.
    groups.into_iter().find_map(|files| {
        files
            .iter()
            .filter_map(|f| Some((std::fs::metadata(f).ok()?.modified().ok()?, f)))
            .filter(|(_, f)| f.is_file())
            .max_by_key(|(t, _)| *t)
            .map(|(_, f)| f.clone())
    })
}

/// zsh's `: 1700000000:0;command` (extended) or plain lines, as bash writes;
/// a trailing backslash continues a command on the next line.
fn from_sh(text: &str) -> Vec<(u64, String)> {
    let mut out: Vec<(u64, String)> = Vec::new();
    let mut time = 0;
    let mut pending: Option<(u64, String)> = None;
    for line in text.lines() {
        if let Some((t, mut cmd)) = pending.take() {
            cmd.push('\n');
            cmd.push_str(line.strip_suffix('\\').unwrap_or(line));
            if line.ends_with('\\') {
                pending = Some((t, cmd));
            } else {
                out.push((t, cmd));
            }
            continue;
        }
        if let Some(t) = line.strip_prefix('#').and_then(|t| t.parse().ok()) {
            time = t; // bash's HISTTIMEFORMAT stamps
            continue;
        }
        let (t, cmd) = match line.strip_prefix(": ").and_then(|l| l.split_once(';')) {
            Some((meta, cmd)) => {
                (meta.split(':').next().and_then(|t| t.parse().ok()).unwrap_or(time), cmd)
            }
            None => (time, line),
        };
        if let Some(cmd) = cmd.strip_suffix('\\') {
            pending = Some((t, cmd.to_owned()));
        } else if !cmd.trim().is_empty() {
            out.push((t, cmd.to_owned()));
        }
    }
    out
}

/// fish's `- cmd: …` / `  when: …` records.
fn from_fish(text: &str) -> Vec<(u64, String)> {
    let mut out = Vec::new();
    let mut cmd: Option<String> = None;
    for line in text.lines() {
        if let Some(c) = line.strip_prefix("- cmd: ") {
            if let Some(c) = cmd.replace(c.replace("\\n", "\n").replace("\\\\", "\\")) {
                out.push((0, c));
            }
        } else if let Some(t) = line.trim().strip_prefix("when: ")
            && let Some(c) = cmd.take()
        {
            out.push((t.parse().unwrap_or(0), c));
        }
    }
    out.extend(cmd.map(|c| (0, c)));
    out
}

fn clean(field: &str) -> String {
    field.replace(['\t', '\n'], " ")
}

fn escape(command: &str) -> String {
    command.replace('\\', "\\\\").replace('\t', "\\t").replace('\n', "\\n")
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_awkward_commands() {
        let cmd = "printf 'a\\tb'\necho\tdone \\";
        assert_eq!(unescape(&escape(cmd)), cmd);
        let line = format!("1700000000\t12\t1\ts1\t/tmp\t{}\n", escape(cmd));
        let runs = parse(&line);
        assert_eq!(runs[0].command, cmd);
        assert_eq!((runs[0].exit, runs[0].took), (Some(1), Some(12)));
    }

    #[test]
    fn folds_repeats_newest_first() {
        let text = "1\t-\t0\ta\t/x\tls\n2\t-\t0\ta\t/y\tgit status\n3\t-\t1\tb\t/x\tls\n";
        let runs = parse(text);
        let all = entries(&runs, Scope::All, "/x", "a");
        assert_eq!(all.len(), 2);
        assert_eq!(
            (all[0].last.command.as_str(), all[0].count, all[0].last.exit),
            ("ls", 2, Some(1))
        );
        assert_eq!(entries(&runs, Scope::Here, "/y", "a").len(), 1);
        assert_eq!(entries(&runs, Scope::Session, "/x", "b")[0].last.time, 3);
    }

    #[test]
    fn whole_words_beat_scattered_letters() {
        let q = |s: &str| s.split_whitespace().map(str::to_owned).collect::<Vec<_>>();
        let (exact, marks) = score(&q("push"), "git push origin").unwrap();
        assert_eq!(marks, vec![4, 5, 6, 7]);
        let (loose, _) = score(&q("push"), "pnpm run stash").unwrap();
        assert!(exact > loose);
        assert!(score(&q("zzz"), "git push").is_none());
        assert!(score(&q("GIT"), "git status").is_some(), "case does not matter");
    }

    #[test]
    fn reads_zsh_bash_and_fish_history() {
        let zsh = ": 1700000000:0;git status\n: 1700000005:2;make \\\n  test\nls\n";
        let runs = from_sh(zsh);
        assert_eq!(runs[0], (1700000000, "git status".into()));
        assert_eq!(runs[1].1, "make \n  test");
        assert_eq!(runs[2].1, "ls");
        let fish =
            "- cmd: cargo build\n  when: 1700000100\n- cmd: echo a\\nb\n  when: 1700000200\n";
        assert_eq!(
            from_fish(fish),
            vec![(1700000100, "cargo build".into()), (1700000200, "echo a\nb".into())]
        );
    }
}
