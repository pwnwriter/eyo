//! direnv, built in: load `.envrc` on the way into a folder, undo it on the
//! way out. Nix shells are cached and GC-rooted like nix-direnv does.

mod allow;
pub mod nix;
mod shell;

use std::collections::BTreeMap;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::UNIX_EPOCH;

use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};

pub use shell::Shell;

const STATE: &str = "EYO_ENV";
const WATCH: &str = "EYO_WATCH";
const STDLIB: &str = include_str!("stdlib.sh");

/// Never touched: the shell owns these.
const IGNORED: &[&str] = &[
    STATE,
    WATCH,
    "EYO_BIN",
    "OSC7577_TOKEN",
    "PWD",
    "OLDPWD",
    "SHLVL",
    "_",
    "PS1",
    "PS2",
    "SHELL",
    "SHELLOPTS",
    "BASHOPTS",
    "COMP_WORDBREAKS",
    "TERM",
];

type Env = BTreeMap<String, String>;

/// What is loaded, kept in `$EYO_ENV` between prompts.
#[derive(Default, Serialize, Deserialize)]
struct State {
    rc: Option<PathBuf>,
    /// Files whose change triggers a reload, with their mtimes.
    watch: Vec<(PathBuf, u64)>,
    /// Values to put back on unload; `None` means unset.
    prev: BTreeMap<String, Option<String>>,
    /// The blocked `.envrc` we already warned about.
    blocked: Option<(PathBuf, u64)>,
}

impl State {
    fn load() -> Self {
        std::env::var(STATE)
            .ok()
            .and_then(|s| STANDARD.decode(s).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    fn encode(&self) -> String {
        STANDARD.encode(serde_json::to_vec(self).unwrap_or_default())
    }

    fn fresh(&self) -> bool {
        self.watch.iter().all(|(path, at)| mtime(path) == *at)
    }
}

pub fn hook(shell: Shell) -> io::Result<()> {
    writeln!(io::stdout().lock(), "{}", shell.hook())
}

/// The statements that bring the shell to the right environment for `$PWD`.
/// Prints nothing at all when nothing changed, which is the common case.
pub fn diff(shell: Shell) -> io::Result<()> {
    let state = State::load();
    let rc = std::env::current_dir().ok().and_then(|d| find(&d));
    let current: Env = std::env::vars().collect();
    let base = restore(&current, &state.prev);

    let (next, target) = match rc {
        None if state.rc.is_none() && state.blocked.is_none() => return Ok(()),
        None => (State::default(), base),
        Some(rc) if state.rc.as_ref() == Some(&rc) && state.fresh() => return Ok(()),
        Some(rc) if !allow::is_allowed(&rc) => {
            let key = (rc.clone(), mtime(&rc));
            if state.blocked.as_ref() != Some(&key) {
                eprintln!(
                    "eyo: {} is blocked. Run `eyo env allow` to approve it",
                    crate::fs::pretty(&rc)
                );
            }
            (State { blocked: Some(key), ..State::default() }, base)
        }
        Some(rc) => match run(&rc, &base) {
            Ok((env, watch)) => {
                let prev = changes(&base, &env);
                let mut target = base.clone();
                for key in prev.keys() {
                    match env.get(key) {
                        Some(v) => target.insert(key.clone(), v.clone()),
                        None => target.remove(key),
                    };
                }
                loaded(&rc, &prev);
                (State { rc: Some(rc), watch, prev, blocked: None }, target)
            }
            Err(e) => {
                eprintln!("eyo: {}: {e}", crate::fs::pretty(&rc));
                // Watch it anyway, so a fix triggers a retry rather than every prompt.
                let watch = vec![(rc.clone(), mtime(&rc))];
                (State { watch, rc: Some(rc), ..State::default() }, base)
            }
        },
    };

    let mut out = String::new();
    for (key, value) in edits(&current, &target) {
        out += &match value {
            Some(v) => shell.export(&key, &v),
            None => shell.unset(&key),
        };
    }
    out += &if next.rc.is_some() || next.blocked.is_some() {
        shell.export(STATE, &next.encode())
    } else {
        shell.unset(STATE)
    };
    if state.rc.is_some() && next.rc.is_none() {
        eprintln!("eyo: unloaded");
    }
    writeln!(io::stdout().lock(), "{out}")
}

/// Print our own environment as JSON: the last step of running an `.envrc`.
pub fn dump() -> io::Result<()> {
    let env: Env = std::env::vars().collect();
    writeln!(io::stdout().lock(), "{}", serde_json::to_string(&env).map_err(io::Error::other)?)
}

/// Approve the `.envrc` for `path`, writing `use flake` first if there is a
/// flake but no `.envrc` yet.
pub fn allow(path: &Path) -> io::Result<()> {
    let dir = std::path::absolute(path)?;
    let rc = match find(&dir) {
        Some(rc) => rc,
        None if dir.join("flake.nix").exists() => {
            let rc = dir.join(".envrc");
            std::fs::write(&rc, "use flake\n")?;
            eprintln!("eyo: wrote {} with `use flake`", crate::fs::pretty(&rc));
            rc
        }
        None => return Err(io::Error::new(io::ErrorKind::NotFound, "no .envrc here or above")),
    };
    allow::allow(&rc)?;
    eprintln!("eyo: allowed {}", crate::fs::pretty(&rc));
    Ok(())
}

pub fn deny(path: &Path) -> io::Result<()> {
    let rc = find(&std::path::absolute(path)?)
        .ok_or_else(|| io::Error::other("no .envrc here or above"))?;
    allow::deny(&rc)?;
    eprintln!("eyo: blocked {}", crate::fs::pretty(&rc));
    Ok(())
}

/// Rebuild cached Nix shells and reload on the next prompt.
pub fn reload(path: &Path) -> io::Result<()> {
    let rc = find(&std::path::absolute(path)?)
        .ok_or_else(|| io::Error::other("no .envrc here or above"))?;
    if let Some(dir) = rc.parent() {
        nix::forget(dir)?;
    }
    std::fs::File::options().append(true).open(&rc)?.set_modified(std::time::SystemTime::now())
}

fn find(dir: &Path) -> Option<PathBuf> {
    dir.ancestors().map(|d| d.join(".envrc")).find(|rc| rc.is_file())
}

/// Source `rc` in bash, starting from `base`; the resulting environment and
/// the files to watch.
fn run(rc: &Path, base: &Env) -> io::Result<(Env, Vec<(PathBuf, u64)>)> {
    let dir = rc.parent().unwrap_or(Path::new("/"));
    let script = format!(
        "{STDLIB}\ncd -- \"$1\" || exit 1\nsource ./.envrc >&2 || exit 1\nexec \"$EYO_BIN\" env dump"
    );
    let out = Command::new("bash")
        .args(["--noprofile", "--norc", "-c", &script, "eyo-env"])
        .arg(dir)
        .env_clear()
        .envs(base)
        .env_remove("OSC7577_TOKEN")
        .env("EYO_BIN", std::env::current_exe()?)
        .stdin(Stdio::null())
        .stderr(Stdio::inherit())
        .output()?;
    if !out.status.success() {
        return Err(io::Error::other(format!("failed ({})", out.status)));
    }
    let mut env: Env = serde_json::from_slice(&out.stdout).map_err(io::Error::other)?;
    let mut watch = vec![rc.to_path_buf()];
    watch.extend(env.remove(WATCH).iter().flat_map(|w| w.split(':')).map(PathBuf::from));
    watch.sort();
    watch.dedup();
    Ok((env, watch.into_iter().map(|p| (mtime(&p), p)).map(|(m, p)| (p, m)).collect()))
}

/// The environment before anything was loaded.
fn restore(current: &Env, prev: &BTreeMap<String, Option<String>>) -> Env {
    let mut base = current.clone();
    for (key, value) in prev {
        match value {
            Some(v) => base.insert(key.clone(), v.clone()),
            None => base.remove(key),
        };
    }
    base
}

/// What the `.envrc` changed, as the values to put back.
fn changes(base: &Env, env: &Env) -> BTreeMap<String, Option<String>> {
    let mut prev = BTreeMap::new();
    for key in base.keys().chain(env.keys()) {
        if base.get(key) != env.get(key) && managed(key) {
            prev.insert(key.clone(), base.get(key).cloned());
        }
    }
    prev
}

fn edits(current: &Env, target: &Env) -> Vec<(String, Option<String>)> {
    let keys: std::collections::BTreeSet<&String> = current.keys().chain(target.keys()).collect();
    keys.into_iter()
        .filter(|k| managed(k) && current.get(*k) != target.get(*k))
        .map(|k| (k.clone(), target.get(k).cloned()))
        .collect()
}

fn managed(key: &str) -> bool {
    !IGNORED.contains(&key)
        && key.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// `eyo: loaded ~/proj/.envrc +FOO ~PATH`, like direnv.
fn loaded(rc: &Path, prev: &BTreeMap<String, Option<String>>) {
    let (mut added, mut changed): (Vec<_>, Vec<_>) = prev.iter().partition(|(_, v)| v.is_none());
    added.truncate(12);
    changed.truncate(12);
    let names: Vec<String> = added
        .iter()
        .map(|(k, _)| format!("+{k}"))
        .chain(changed.iter().map(|(k, _)| format!("~{k}")))
        .collect();
    let more = prev.len().saturating_sub(names.len());
    let more = if more > 0 { format!(" +{more} more") } else { String::new() };
    eprintln!("eyo: loaded {} {}{more}", crate::fs::pretty(rc), names.join(" "));
}

fn mtime(path: &Path) -> u64 {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos() as u64)
}
