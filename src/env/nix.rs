//! nix-direnv's job: build a dev shell once, keep it safe from garbage
//! collection, and reuse it until its inputs change.

use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::SystemTime;

use crate::fs::cache;

pub enum Source<'a> {
    Flake(&'a str),
    File(&'a Path),
}

/// The cached dev-env script for `source`, rebuilt when its inputs changed.
pub fn env(source: &Source) -> io::Result<PathBuf> {
    let here = std::env::current_dir()?;
    let (label, inputs) = match source {
        Source::Flake(r) => {
            let local = local(r).map(|dir| here.join(dir));
            let inputs = local.map_or_else(Vec::new, |dir| {
                ["flake.nix", "flake.lock", "devshell.toml"].map(|f| dir.join(f)).into()
            });
            (format!("flake {r}"), inputs)
        }
        Source::File(f) => (format!("file {}", f.display()), vec![here.join(f)]),
    };
    let dir = cache::home()
        .ok_or_else(|| io::Error::other("no cache directory"))?
        .join("env")
        .join(format!("{:016x}", cache::fnv(format!("{}\n{label}", here.display()).as_bytes())));
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("dir"), here.as_os_str().as_encoded_bytes())?;
    let (rc, profile) = (dir.join("env.rc"), dir.join("profile"));

    let built = modified(&rc);
    let fresh = built.is_some_and(|at| inputs.iter().all(|i| modified(i).is_none_or(|m| m <= at)))
        && profile.exists();
    if fresh {
        return Ok(rc);
    }

    eprintln!("eyo: building the {label} dev shell…");
    let mut nix = Command::new("nix");
    nix.args(["--extra-experimental-features", "nix-command flakes", "print-dev-env", "--profile"])
        .arg(&profile)
        .stdin(Stdio::null())
        .stderr(Stdio::inherit());
    match source {
        Source::Flake(r) => nix.arg(r),
        Source::File(f) => nix.arg("--file").arg(f),
    };
    let out = nix.output()?;
    if out.status.success() {
        let tmp = dir.join("env.rc.tmp");
        std::fs::write(&tmp, &out.stdout)?;
        std::fs::rename(&tmp, &rc)?;
        Ok(rc)
    } else if built.is_some() {
        eprintln!("eyo: the build failed, keeping the previous environment");
        Ok(rc)
    } else {
        Err(io::Error::other("nix print-dev-env failed"))
    }
}

/// Forget cached shells built for `dir`, so the next load rebuilds them.
pub fn forget(dir: &Path) -> io::Result<()> {
    let Some(root) = cache::home().map(|h| h.join("env")) else { return Ok(()) };
    let Ok(entries) = std::fs::read_dir(&root) else { return Ok(()) };
    for entry in entries.flatten() {
        let rc = entry.path().join("env.rc");
        if rc.exists()
            && std::fs::read_to_string(entry.path().join("dir"))
                .is_ok_and(|d| Path::new(d.trim()) == dir)
        {
            std::fs::remove_file(rc)?;
        }
    }
    Ok(())
}

/// A flake reference that names a local directory.
fn local(reference: &str) -> Option<&str> {
    let path = reference.strip_prefix("path:").unwrap_or(reference);
    let path = path.split(['#', '?']).next()?;
    (path.is_empty() || path.starts_with(['.', '/'])).then_some(if path.is_empty() {
        "."
    } else {
        path
    })
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_flakes() {
        assert_eq!(local("."), Some("."));
        assert_eq!(local(".#dev"), Some("."));
        assert_eq!(local("path:./sub#x"), Some("./sub"));
        assert_eq!(local("github:nixos/nixpkgs"), None);
    }
}
