//! OSC 7577: ask the terminal to bring `eyo open` back after it restarts.

use std::fmt::Write as _;
use std::io::{self, Write};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::{Engine, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha256};

const TOKEN: &str = "OSC7577_TOKEN";

pub struct Resume {
    token: String,
    pid: u32,
    last: Option<Vec<String>>,
}

impl Resume {
    /// Takes the token out of the environment, so no child can ever see it.
    pub fn take() -> Option<Self> {
        let token = std::env::var(TOKEN).ok()?;
        // SAFETY: called first thing in `main`, before any thread exists.
        unsafe { std::env::remove_var(TOKEN) };
        let valid = (22..=64).contains(&token.len())
            && token.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
        valid.then(|| Self { token, pid: std::process::id(), last: None })
    }

    /// Report `argv` (run in `cwd`) as the way to resume us, once per change.
    pub fn report(
        &mut self,
        out: &mut impl Write,
        argv: Vec<String>,
        cwd: &Path,
    ) -> io::Result<()> {
        if self.last.as_ref() == Some(&argv) {
            return Ok(());
        }
        let cwd = cwd.to_str().filter(|c| clean(c));
        let fields = match cwd {
            Some(cwd) if argv.iter().all(|a| clean(a)) => {
                let argv: Vec<_> = argv.iter().map(|a| STANDARD.encode(a)).collect();
                format!("argv={}:cwd={}", argv.join(","), STANDARD.encode(cwd))
            }
            _ => "clear=1".into(),
        };
        self.last = Some(argv);
        self.send(out, &fields)
    }

    /// The user ended us on purpose: don't come back.
    pub fn clear(&mut self, out: &mut impl Write) -> io::Result<()> {
        self.last = None;
        self.send(out, "clear=1")
    }

    fn send(&self, out: &mut impl Write, fields: &str) -> io::Result<()> {
        let time = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let body = format!("pid={}:time={time}:{fields}", self.pid);
        write!(out, "\x1b]7577;{body}:mac={}\x1b\\", mac(&body, &self.token))
    }
}

/// How to start this same binary again: a bare name stays a PATH lookup.
pub fn program() -> String {
    let arg0 = std::env::args().next().unwrap_or_default();
    let path = Path::new(&arg0);
    if path.is_absolute() || (!arg0.is_empty() && !arg0.contains('/')) {
        return arg0;
    }
    std::path::absolute(path)
        .or_else(|_| std::env::current_exe())
        .map_or_else(|_| "eyo".into(), |p| p.to_string_lossy().into_owned())
}

fn clean(s: &str) -> bool {
    !s.is_empty() && !s.chars().any(char::is_control)
}

fn mac(body: &str, token: &str) -> String {
    let digest = Sha256::new().chain_update(body).chain_update(":").chain_update(token).finalize();
    digest.iter().fold(String::with_capacity(64), |mut hex, b| {
        let _ = write!(hex, "{b:02x}");
        hex
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resume() -> Resume {
        Resume { token: "dummy-token-replace-me".into(), pid: 74877, last: None }
    }

    #[test]
    fn spec_mac() {
        assert_eq!(
            mac("pid=74877:time=1795543200:clear=1", "dummy-token-replace-me"),
            "c30603369f98fef581a4098be889175b0c74f0641e49f8b25f4326cb38f97c93"
        );
    }

    #[test]
    fn reports_once_per_change() {
        let (mut r, mut out) = (resume(), Vec::new());
        let argv = || vec!["eyo".to_owned(), "open".into(), "/tmp".into()];
        r.report(&mut out, argv(), Path::new("/tmp")).unwrap();
        r.report(&mut out, argv(), Path::new("/tmp")).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert_eq!(text.matches("\x1b]7577;").count(), 1);
        assert!(text.contains(":argv=ZXlv,b3Blbg==,L3RtcA==:cwd=L3RtcA==:mac="));
    }

    #[test]
    fn unencodable_paths_clear() {
        let (mut r, mut out) = (resume(), Vec::new());
        r.report(&mut out, vec!["eyo".into(), "a\nb".into()], Path::new("/")).unwrap();
        assert!(String::from_utf8(out).unwrap().contains(":clear=1:mac="));
    }
}
