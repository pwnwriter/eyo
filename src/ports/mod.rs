//! `eyo ports`: what is listening on which port, which program and folder it
//! belongs to, and a way to stop it.

mod live;
mod screen;
pub mod sys;

use std::collections::{HashMap, VecDeque};
use std::io::{self, Write};
use std::net::IpAddr;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process};

use crate::fs;
use crate::ui::{ansi, fmt};
pub use screen::run;
use sys::{Look, Proc, Proto, State};

/// One port being listened on by one program, its addresses merged.
#[derive(Debug, Clone)]
pub struct Port {
    pub proto: Proto,
    pub port: u16,
    pub addrs: Vec<IpAddr>,
    pub pid: Option<u32>,
    pub uid: Option<u32>,
    /// Connected peers, one per connection.
    pub peers: Vec<IpAddr>,
}

pub type Key = (Proto, u16, Option<u32>);

impl Port {
    pub fn key(&self) -> Key {
        (self.proto, self.port, self.pid)
    }

    /// Reachable from other machines, not just this one.
    pub fn public(&self) -> bool {
        self.addrs.iter().any(|a| !a.is_loopback())
    }

    /// `public`, `local`, or the one address it is bound to.
    pub fn bind(&self) -> String {
        if self.addrs.iter().any(IpAddr::is_unspecified) {
            "public".into()
        } else if self.addrs.iter().all(IpAddr::is_loopback) {
            "local".into()
        } else {
            self.addrs
                .iter()
                .find(|a| !a.is_loopback())
                .map(ToString::to_string)
                .unwrap_or_default()
        }
    }

    pub fn addresses(&self) -> String {
        let all: Vec<String> = self
            .addrs
            .iter()
            .map(|a| match a {
                a if a.is_unspecified() => "all interfaces".to_owned(),
                IpAddr::V6(v6) => format!("[{v6}]"),
                a => a.to_string(),
            })
            .collect();
        let mut all = all;
        all.dedup();
        all.join(", ")
    }

    /// Where a browser would reach it.
    pub fn url(&self) -> Option<String> {
        if self.proto != Proto::Tcp {
            return None;
        }
        let host = match self.addrs.iter().find(|a| !a.is_unspecified() && !a.is_loopback()) {
            Some(a) if !self.addrs.iter().any(|a| a.is_loopback() || a.is_unspecified()) => match a
            {
                IpAddr::V6(v6) => format!("[{v6}]"),
                a => a.to_string(),
            },
            _ => "localhost".into(),
        };
        Some(format!("http://{host}:{}", self.port))
    }
}

/// Merge sockets into ports: v4 and v6 of the same program become one row.
pub fn ports(look: &Look) -> Vec<Port> {
    let mut map: HashMap<Key, Port> = HashMap::new();
    for s in look.socks.iter().filter(|s| s.state == State::Listen) {
        let port = map.entry((s.proto, s.local.port(), s.pid)).or_insert_with(|| Port {
            proto: s.proto,
            port: s.local.port(),
            addrs: Vec::new(),
            pid: s.pid,
            uid: s.uid,
            peers: Vec::new(),
        });
        if !port.addrs.contains(&s.local.ip()) {
            port.addrs.push(s.local.ip());
        }
    }
    for s in look.socks.iter().filter(|s| s.state == State::Established && s.proto == Proto::Tcp) {
        if let (Some(port), Some(remote)) =
            (map.get_mut(&(Proto::Tcp, s.local.port(), s.pid)), s.remote)
        {
            port.peers.push(remote.ip());
        }
    }
    let mut ports: Vec<Port> = map.into_values().collect();
    for p in &mut ports {
        p.addrs.sort_by_key(|a| (!a.is_unspecified(), a.is_ipv6(), *a));
    }
    ports.sort_by_key(|p| (p.port, p.proto, p.pid));
    ports
}

const HISTORY: usize = 240;

#[derive(Debug, Default)]
pub struct History {
    pub cpu: VecDeque<f32>,
    pub mem: VecDeque<u64>,
}

/// Repeated looks, so CPU use (a difference) and graphs have something to
/// draw from.
pub struct Watch {
    pub look: Look,
    pub ports: Vec<Port>,
    pub cpu: HashMap<u32, f32>,
    pub history: HashMap<u32, History>,
    pub users: HashMap<u32, String>,
    branches: HashMap<PathBuf, Option<String>>,
    taken: Instant,
}

impl Watch {
    pub fn new() -> Self {
        let look = sys::look();
        let mut watch = Self {
            ports: ports(&look),
            look,
            cpu: HashMap::new(),
            history: HashMap::new(),
            users: sys::users(),
            branches: HashMap::new(),
            taken: Instant::now(),
        };
        watch.record();
        watch
    }

    pub fn refresh(&mut self) {
        let look = sys::look();
        let secs = self.taken.elapsed().as_secs_f32().max(0.001);
        self.cpu = look
            .procs
            .values()
            .map(|p| {
                let before = self.look.procs.get(&p.pid).map_or(p.cpu, |old| old.cpu);
                (p.pid, p.cpu.saturating_sub(before).as_secs_f32() / secs * 100.0)
            })
            .collect();
        self.taken = Instant::now();
        self.ports = ports(&look);
        self.look = look;
        self.history.retain(|pid, _| self.look.procs.contains_key(pid));
        self.record();
    }

    fn record(&mut self) {
        for p in self.look.procs.values() {
            let h = self.history.entry(p.pid).or_default();
            h.cpu.push_back(self.cpu.get(&p.pid).copied().unwrap_or(0.0));
            h.mem.push_back(p.rss);
            if h.cpu.len() > HISTORY {
                h.cpu.pop_front();
                h.mem.pop_front();
            }
        }
    }

    pub fn proc(&self, pid: Option<u32>) -> Option<&Proc> {
        self.look.procs.get(&pid?)
    }

    pub fn user(&self, uid: Option<u32>) -> String {
        match uid {
            Some(uid) => self.users.get(&uid).cloned().unwrap_or_else(|| uid.to_string()),
            None => "?".into(),
        }
    }

    pub fn branch(&mut self, dir: &std::path::Path) -> Option<String> {
        self.branches.entry(dir.to_path_buf()).or_insert_with(|| sys::branch(dir)).clone()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sig {
    /// SIGTERM: ask it to finish.
    Stop,
    /// SIGKILL: end it now.
    Kill,
    Pause,
    Resume,
}

impl Sig {
    pub fn verb(self) -> &'static str {
        match self {
            Self::Stop => "Stopped",
            Self::Kill => "Killed",
            Self::Pause => "Paused",
            Self::Resume => "Resumed",
        }
    }
}

pub fn signal(pid: u32, sig: Sig) -> Result<(), String> {
    let target = i32::try_from(pid).ok().and_then(Pid::from_raw).ok_or("no such process")?;
    let sig = match sig {
        Sig::Stop => Signal::TERM,
        Sig::Kill => Signal::KILL,
        Sig::Pause => Signal::STOP,
        Sig::Resume => Signal::CONT,
    };
    kill_process(target, sig).map_err(|e| match e {
        rustix::io::Errno::PERM => "not allowed: it isn't yours (try sudo)".to_owned(),
        rustix::io::Errno::SRCH => "it has already exited".to_owned(),
        e => e.to_string(),
    })
}

/// Still running: a zombie waiting for its parent counts as gone, since it
/// has already let go of its ports.
pub fn alive(pid: u32) -> bool {
    let Some(target) = i32::try_from(pid).ok().and_then(Pid::from_raw) else { return false };
    match rustix::process::test_kill_process(target) {
        Ok(()) | Err(rustix::io::Errno::PERM) => {}
        Err(_) => return false,
    }
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
    let state = stat.rsplit_once(')').and_then(|(_, rest)| rest.split_whitespace().next());
    state != Some("Z")
}

/// "2h 13m", "45s".
pub fn age(d: Duration) -> String {
    let s = d.as_secs();
    match s {
        0..60 => format!("{s}s"),
        60..3600 => format!("{}m", s / 60),
        3600..86400 => format!("{}h {}m", s / 3600, s % 3600 / 60),
        _ => format!("{}d {}h", s / 86400, s % 86400 / 3600),
    }
}

fn only(ports: Vec<Port>, wanted: &[u16]) -> Vec<Port> {
    if wanted.is_empty() {
        return ports;
    }
    ports.into_iter().filter(|p| wanted.contains(&p.port)).collect()
}

/// `eyo ports --list`, or any time output is piped.
pub fn list(out: &mut impl Write, wanted: &[u16]) -> io::Result<bool> {
    let mut watch = Watch::new();
    let rows = only(watch.ports.clone(), wanted);
    let (bold, subtle, reset) = (ansi::BOLD, ansi::subtle(), ansi::RESET);
    let orange = ansi::fg(crate::ui::theme::get().orange);
    writeln!(
        out,
        "{subtle}{:<7} {:<5} {:<15} {:<16} {:>7} {:<10} {:>8} {:>8} {:>7}  FOLDER{reset}",
        "PORT", "PROTO", "BIND", "PROGRAM", "PID", "USER", "MEM", "UP", "CLIENTS"
    )?;
    for p in &rows {
        let proc = watch.proc(p.pid).cloned();
        let name = proc.as_ref().map_or("?".to_owned(), |p| p.name.clone());
        let pid = p.pid.map_or("—".into(), |p| p.to_string());
        let user = watch.user(p.uid);
        let mem = proc.as_ref().map_or("—".into(), |p| fmt::size(p.rss));
        let up = proc.as_ref().map_or("—".into(), |p| age(p.age));
        let folder = match proc.as_ref().and_then(|p| p.cwd.clone()) {
            Some(cwd) => {
                let branch = watch.branch(&cwd).map(|b| format!(" {subtle}({b}){reset}"));
                format!("{}{}", fs::pretty(&cwd), branch.unwrap_or_default())
            }
            None => String::new(),
        };
        let bind = fmt::fit(&p.bind(), 15, false);
        let bind = if p.public() { format!("{orange}{bind}{reset}") } else { bind };
        writeln!(
            out,
            "{bold}{:<7}{reset} {:<5} {bind} {:<16} {:>7} {:<10} {:>8} {:>8} {:>7}  {folder}",
            format!(":{}", p.port),
            p.proto.name(),
            fmt::ellipsize(&name, 16),
            pid,
            fmt::ellipsize(&user, 10),
            mem,
            up,
            p.peers.len(),
        )?;
    }
    out.flush()?;
    if rows.is_empty() {
        let what = if wanted.is_empty() { "nothing is listening".into() } else { nothing(wanted) };
        eprintln!("eyo: {what}");
    } else if rows.iter().any(|p| p.pid.is_none()) {
        eprintln!("{subtle}eyo: some ports belong to other users; sudo eyo ports shows who{reset}");
    }
    Ok(!rows.is_empty())
}

fn nothing(wanted: &[u16]) -> String {
    let ports: Vec<String> = wanted.iter().map(|p| format!(":{p}")).collect();
    format!("nothing is listening on {}", ports.join(", "))
}

/// One JSON object per port.
pub fn json(out: &mut impl Write, wanted: &[u16]) -> io::Result<bool> {
    let mut watch = Watch::new();
    let rows = only(watch.ports.clone(), wanted);
    for p in &rows {
        let proc = watch.proc(p.pid).cloned();
        let cwd = proc.as_ref().and_then(|p| p.cwd.clone());
        let branch = cwd.as_deref().and_then(|c| watch.branch(c));
        let record = serde_json::json!({
            "port": p.port,
            "proto": p.proto.name(),
            "addresses": p.addrs.iter().map(ToString::to_string).collect::<Vec<_>>(),
            "public": p.public(),
            "pid": p.pid,
            "program": proc.as_ref().map(|p| &p.name),
            "command": proc.as_ref().map(|p| &p.cmd),
            "user": p.uid.map(|_| watch.user(p.uid)),
            "cwd": cwd,
            "branch": branch,
            "memory": proc.as_ref().map(|p| p.rss),
            "threads": proc.as_ref().map(|p| p.threads),
            "clients": p.peers.len(),
            "uptime": proc.as_ref().map(|p| p.age.as_secs()),
            "url": p.url(),
        });
        writeln!(out, "{record}")?;
    }
    if rows.is_empty() && !wanted.is_empty() {
        eprintln!("eyo: {}", nothing(wanted));
    }
    Ok(!rows.is_empty())
}

/// `eyo ports 3000 --kill`: stop whatever listens there.
pub fn kill(wanted: &[u16], force: bool) -> io::Result<bool> {
    let watch = Watch::new();
    let rows = only(watch.ports.clone(), wanted);
    if rows.is_empty() {
        eprintln!("eyo: {}", nothing(wanted));
        return Ok(false);
    }
    let sig = if force { Sig::Kill } else { Sig::Stop };
    let mut ok = true;
    let mut done = Vec::new();
    for p in &rows {
        let Some(pid) = p.pid else {
            eprintln!("eyo: :{} belongs to another user; try sudo", p.port);
            ok = false;
            continue;
        };
        if done.contains(&pid) {
            continue;
        }
        done.push(pid);
        let name = watch.proc(Some(pid)).map_or("?", |p| p.name.as_str());
        match signal(pid, sig) {
            Ok(()) => println!("{} {name} ({pid}) on :{}", sig.verb(), p.port),
            Err(e) => {
                eprintln!("eyo: {name} ({pid}) on :{}: {e}", p.port);
                ok = false;
            }
        }
    }
    Ok(ok)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sys::Sock;

    fn sock(proto: Proto, local: &str, remote: Option<&str>, state: State, pid: u32) -> Sock {
        Sock {
            proto,
            local: local.parse().unwrap(),
            remote: remote.map(|r| r.parse().unwrap()),
            state,
            uid: Some(1000),
            pid: Some(pid),
        }
    }

    #[test]
    fn merges_sockets_into_ports() {
        let look = Look {
            socks: vec![
                sock(Proto::Tcp, "0.0.0.0:3000", None, State::Listen, 7),
                sock(Proto::Tcp, "[::]:3000", None, State::Listen, 7),
                sock(Proto::Tcp, "127.0.0.1:3000", Some("127.0.0.1:50000"), State::Established, 7),
                sock(Proto::Tcp, "127.0.0.1:50000", Some("127.0.0.1:3000"), State::Established, 9),
                sock(Proto::Tcp, "127.0.0.1:5432", None, State::Listen, 8),
                sock(Proto::Udp, "0.0.0.0:5353", None, State::Listen, 8),
            ],
            ..Look::default()
        };
        let ports = ports(&look);
        assert_eq!(ports.len(), 3);
        let web = &ports[0];
        assert_eq!((web.port, web.addrs.len(), web.peers.len()), (3000, 2, 1));
        assert_eq!((web.bind(), web.public()), ("public".into(), true));
        assert_eq!(web.url().as_deref(), Some("http://localhost:3000"));
        assert_eq!((ports[1].port, ports[1].bind().as_str()), (5353, "public"));
        assert_eq!(ports[1].url(), None, "udp has no url");
        assert_eq!((ports[2].bind(), ports[2].public()), ("local".into(), false));
    }

    #[test]
    fn ages_read_like_people_say_them() {
        assert_eq!(age(Duration::from_secs(42)), "42s");
        assert_eq!(age(Duration::from_secs(7980)), "2h 13m");
        assert_eq!(age(Duration::from_secs(3 * 86400 + 4 * 3600)), "3d 4h");
    }
}
