//! Who is listening where. Linux reads `/proc` directly; elsewhere (macOS,
//! the BSDs) `lsof` and `ps` answer the same questions.

use std::collections::HashMap;
use std::fs;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Proto {
    Tcp,
    Udp,
}

impl Proto {
    pub fn name(self) -> &'static str {
        match self {
            Self::Tcp => "tcp",
            Self::Udp => "udp",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// A TCP socket waiting for connections, or a bound UDP one.
    Listen,
    Established,
    Other(&'static str),
}

#[derive(Debug, Clone)]
pub struct Sock {
    pub proto: Proto,
    pub local: SocketAddr,
    pub remote: Option<SocketAddr>,
    pub state: State,
    pub uid: Option<u32>,
    /// Unknown when the socket belongs to someone we may not look at.
    pub pid: Option<u32>,
}

#[derive(Debug, Clone, Default)]
pub struct Proc {
    pub pid: u32,
    pub ppid: u32,
    pub name: String,
    pub cmd: Vec<String>,
    pub cwd: Option<PathBuf>,
    pub uid: u32,
    pub rss: u64,
    pub threads: u32,
    pub fds: u32,
    /// CPU time used so far; the difference between two looks is the load.
    pub cpu: Duration,
    pub age: Duration,
    /// `T`: stopped (paused with SIGSTOP).
    pub stopped: bool,
}

#[derive(Debug, Default)]
pub struct Host {
    pub load: [f32; 3],
    pub mem_total: u64,
    pub mem_used: u64,
    pub uptime: Duration,
}

#[derive(Debug, Default)]
pub struct Look {
    pub socks: Vec<Sock>,
    pub procs: HashMap<u32, Proc>,
    pub host: Host,
}

pub fn look() -> Look {
    if Path::new("/proc/net/tcp").exists() { procfs::look() } else { lsof::look() }
}

/// What `pid` has open besides sockets, for the inspector.
pub fn files(pid: u32) -> Vec<String> {
    if Path::new("/proc/self/fd").exists() { procfs::files(pid) } else { lsof::files(pid) }
}

/// `pid`'s environment; only our own processes (or root's view) have one.
pub fn environment(pid: u32) -> Option<Vec<(String, String)>> {
    let raw = fs::read(format!("/proc/{pid}/environ")).ok().or_else(|| lsof::environment(pid))?;
    let mut vars: Vec<(String, String)> = raw
        .split(|&b| b == 0)
        .filter(|v| !v.is_empty())
        .filter_map(|v| {
            let v = String::from_utf8_lossy(v);
            let (k, val) = v.split_once('=')?;
            Some((k.to_owned(), val.to_owned()))
        })
        .collect();
    vars.sort();
    Some(vars)
}

/// The branch checked out in the repository holding `dir`, read from
/// `.git/HEAD` without running git.
pub fn branch(dir: &Path) -> Option<String> {
    let git = dir.ancestors().map(|d| d.join(".git")).find(|g| g.exists())?;
    let git = if git.is_file() {
        let text = fs::read_to_string(&git).ok()?;
        let target = text.strip_prefix("gitdir:")?.trim();
        git.parent()?.join(target)
    } else {
        git
    };
    let head = fs::read_to_string(git.join("HEAD")).ok()?;
    let head = head.trim();
    Some(match head.strip_prefix("ref: refs/heads/") {
        Some(name) => name.to_owned(),
        None => head.get(..7)?.to_owned(),
    })
}

/// User names by uid, from `/etc/passwd`.
pub fn users() -> HashMap<u32, String> {
    let text = fs::read_to_string("/etc/passwd").unwrap_or_default();
    text.lines()
        .filter_map(|l| {
            let mut f = l.split(':');
            let name = f.next()?;
            let uid = f.nth(1)?.parse().ok()?;
            Some((uid, name.to_owned()))
        })
        .collect()
}

mod procfs {
    use super::*;

    pub fn look() -> Look {
        let mut socks = Vec::new();
        let mut inodes = HashMap::new();
        for (file, proto, v6) in [
            ("tcp", Proto::Tcp, false),
            ("tcp6", Proto::Tcp, true),
            ("udp", Proto::Udp, false),
            ("udp6", Proto::Udp, true),
        ] {
            let text = fs::read_to_string(format!("/proc/net/{file}")).unwrap_or_default();
            for line in text.lines().skip(1) {
                if let Some((sock, inode)) = parse_line(line, proto, v6) {
                    inodes.insert(inode, socks.len());
                    socks.push(sock);
                }
            }
        }

        let ticks = rustix::param::clock_ticks_per_second().max(1);
        let page = rustix::param::page_size() as u64;
        let uptime = read_uptime();
        let mut procs = HashMap::new();
        for entry in fs::read_dir("/proc").into_iter().flatten().flatten() {
            let Some(pid) = entry.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else {
                continue;
            };
            let Ok(dir) = fs::read_dir(entry.path().join("fd")) else { continue };
            let mut fds = 0;
            let mut owns = false;
            for fd in dir.flatten() {
                fds += 1;
                let Ok(target) = fs::read_link(fd.path()) else { continue };
                let target = target.as_os_str().as_encoded_bytes();
                let Some(inode) = target
                    .strip_prefix(b"socket:[")
                    .and_then(|t| t.strip_suffix(b"]"))
                    .and_then(|t| std::str::from_utf8(t).ok()?.parse::<u64>().ok())
                else {
                    continue;
                };
                if let Some(&i) = inodes.get(&inode) {
                    socks[i].pid.get_or_insert(pid);
                    owns = true;
                }
            }
            if owns && let Some(mut p) = process(pid, ticks, page, uptime) {
                p.fds = fds;
                procs.insert(pid, p);
            }
        }
        // Parents are named in the inspector, so look them up too.
        let parents: Vec<u32> = procs.values().map(|p| p.ppid).collect();
        for ppid in parents {
            if ppid > 0
                && !procs.contains_key(&ppid)
                && let Some(p) = process(ppid, ticks, page, uptime)
            {
                procs.insert(ppid, p);
            }
        }
        Look { socks, procs, host: host(uptime) }
    }

    pub fn parse_line(line: &str, proto: Proto, v6: bool) -> Option<(Sock, u64)> {
        let f: Vec<&str> = line.split_whitespace().collect();
        let (local, remote, st) = (addr(f.get(1)?, v6)?, addr(f.get(2)?, v6)?, f.get(3)?);
        let uid = f.get(7)?.parse().ok();
        let inode: u64 = f.get(9)?.parse().ok()?;
        let state = match (proto, *st) {
            (Proto::Tcp, "0A") | (Proto::Udp, "07") => State::Listen,
            (Proto::Tcp, "01") => State::Established,
            (Proto::Tcp, s) => State::Other(match s {
                "02" => "syn-sent",
                "03" => "syn-recv",
                "04" => "fin-wait-1",
                "05" => "fin-wait-2",
                "06" => "time-wait",
                "07" => "close",
                "08" => "close-wait",
                "09" => "last-ack",
                "0B" => "closing",
                _ => "unknown",
            }),
            (Proto::Udp, "01") => State::Established,
            (Proto::Udp, _) => State::Other("unknown"),
        };
        let remote = (remote.port() != 0).then_some(remote);
        Some((Sock { proto, local, remote, state, uid, pid: None }, inode))
    }

    /// `0100007F:1F90`: the address in the kernel's byte order, then the port.
    fn addr(field: &str, v6: bool) -> Option<SocketAddr> {
        let (ip, port) = field.split_once(':')?;
        let port = u16::from_str_radix(port, 16).ok()?;
        let word = |s: &str| u32::from_str_radix(s, 16).ok().map(u32::to_le_bytes);
        let ip = if v6 {
            let mut bytes = [0u8; 16];
            for (i, chunk) in bytes.chunks_mut(4).enumerate() {
                chunk.copy_from_slice(&word(ip.get(i * 8..i * 8 + 8)?)?);
            }
            let ip = Ipv6Addr::from(bytes);
            ip.to_ipv4_mapped().map_or(IpAddr::V6(ip), IpAddr::V4)
        } else {
            IpAddr::V4(Ipv4Addr::from(word(ip)?))
        };
        Some(SocketAddr::new(ip, port))
    }

    pub fn process(pid: u32, ticks: u64, page: u64, uptime: Duration) -> Option<Proc> {
        let base = PathBuf::from(format!("/proc/{pid}"));
        let stat = fs::read_to_string(base.join("stat")).ok()?;
        let (head, rest) = stat.rsplit_once(')')?;
        let comm = head.split_once('(')?.1.to_owned();
        let f: Vec<&str> = rest.split_whitespace().collect();
        let num = |i: usize| f.get(i).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
        let cmd: Vec<String> = fs::read(base.join("cmdline"))
            .unwrap_or_default()
            .split(|&b| b == 0)
            .filter(|a| !a.is_empty())
            .map(|a| String::from_utf8_lossy(a).into_owned())
            .collect();
        let uid = fs::read_to_string(base.join("status"))
            .ok()
            .and_then(|s| {
                let line = s.lines().find(|l| l.starts_with("Uid:"))?;
                line.split_whitespace().nth(1)?.parse().ok()
            })
            .unwrap_or(0);
        let started = Duration::from_millis(num(19) * 1000 / ticks);
        Some(Proc {
            pid,
            ppid: num(1) as u32,
            name: name(&comm, &cmd),
            cmd,
            cwd: fs::read_link(base.join("cwd")).ok(),
            uid,
            rss: num(21) * page,
            threads: num(17) as u32,
            fds: 0,
            cpu: Duration::from_millis((num(11) + num(12)) * 1000 / ticks),
            age: uptime.saturating_sub(started),
            stopped: matches!(f.first(), Some(&("T" | "t"))),
        })
    }

    fn read_uptime() -> Duration {
        let text = fs::read_to_string("/proc/uptime").unwrap_or_default();
        let secs = text.split_whitespace().next().and_then(|s| s.parse::<f64>().ok());
        Duration::from_secs_f64(secs.unwrap_or(0.0))
    }

    fn host(uptime: Duration) -> Host {
        let load = fs::read_to_string("/proc/loadavg").unwrap_or_default();
        let mut l = load.split_whitespace().map(|v| v.parse().unwrap_or(0.0));
        let load = [l.next().unwrap_or(0.0), l.next().unwrap_or(0.0), l.next().unwrap_or(0.0)];
        let mem = fs::read_to_string("/proc/meminfo").unwrap_or_default();
        let kb = |key: &str| -> u64 {
            mem.lines()
                .find(|l| l.starts_with(key))
                .and_then(|l| l.split_whitespace().nth(1)?.parse().ok())
                .unwrap_or(0)
                * 1024
        };
        let total = kb("MemTotal:");
        Host { load, mem_total: total, mem_used: total.saturating_sub(kb("MemAvailable:")), uptime }
    }

    pub fn files(pid: u32) -> Vec<String> {
        let mut out: Vec<String> = fs::read_dir(format!("/proc/{pid}/fd"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|fd| fs::read_link(fd.path()).ok())
            .map(|t| t.to_string_lossy().into_owned())
            .filter(|t| !t.starts_with("socket:") && !t.starts_with("anon_inode:"))
            .collect();
        out.sort();
        out.dedup();
        out
    }
}

/// The name people know a program by: the command's file name when the
/// kernel's short name is a thread's ("MainThread") or cut off at 15 bytes.
pub fn name(comm: &str, cmd: &[String]) -> String {
    let Some(arg0) = cmd.first() else { return comm.to_owned() };
    let base = Path::new(arg0.split_whitespace().next().unwrap_or(arg0))
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    // Nix wraps programs as `.name-wrapped`.
    let base = base.strip_prefix('.').and_then(|b| b.strip_suffix("-wrapped")).unwrap_or(&base);
    if base.is_empty() { comm.to_owned() } else { base.to_owned() }
}

mod lsof {
    use super::*;

    fn run(cmd: &str, args: &[&str]) -> Option<String> {
        let out = Command::new(cmd).args(args).stderr(Stdio::null()).output().ok()?;
        Some(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    pub fn look() -> Look {
        let text = run("lsof", &["-nP", "-iTCP", "-iUDP", "-FpcuPnT"]).unwrap_or_default();
        let socks = parse(&text);
        let mut pids: Vec<u32> = socks.iter().filter_map(|s| s.pid).collect();
        pids.sort_unstable();
        pids.dedup();
        let mut procs = processes(&pids);
        let cwds = run("lsof", &["-a", "-d", "cwd", "-Fn", "-p", &join(&pids)]).unwrap_or_default();
        for (pid, cwd) in parse_cwd(&cwds) {
            if let Some(p) = procs.get_mut(&pid) {
                p.cwd = Some(cwd);
            }
        }
        Look { socks, procs, host: host() }
    }

    fn join(pids: &[u32]) -> String {
        pids.iter().map(u32::to_string).collect::<Vec<_>>().join(",")
    }

    /// `lsof -F` output: a `p` line starts a process, an `f` line a file.
    pub fn parse(text: &str) -> Vec<Sock> {
        let mut socks = Vec::new();
        let (mut pid, mut uid) = (None, None);
        let mut proto = None;
        let mut name: Option<&str> = None;
        let mut state = None;
        let mut flush =
            |proto: Option<Proto>, name: Option<&str>, state: Option<&str>, pid, uid| {
                let (Some(proto), Some(name)) = (proto, name) else { return };
                let (local, remote) =
                    name.split_once("->").map_or((name, None), |(l, r)| (l, Some(r)));
                let Some(local) = sockaddr(local) else { return };
                let remote = remote.and_then(sockaddr);
                let state = match (proto, state) {
                    (_, Some("LISTEN")) => State::Listen,
                    (_, Some("ESTABLISHED")) => State::Established,
                    (Proto::Udp, _) if remote.is_none() => State::Listen,
                    (Proto::Udp, _) => State::Established,
                    (Proto::Tcp, _) => State::Other("other"),
                };
                socks.push(Sock { proto, local, remote, state, uid, pid });
            };
        for line in text.lines() {
            let (tag, value) = line.split_at(line.len().min(1));
            match tag {
                "p" | "f" => {
                    flush(proto.take(), name.take(), state.take(), pid, uid);
                    if tag == "p" {
                        pid = value.parse().ok();
                    }
                }
                "u" => uid = value.parse().ok(),
                "P" => {
                    proto = match value {
                        "TCP" => Some(Proto::Tcp),
                        "UDP" => Some(Proto::Udp),
                        _ => None,
                    }
                }
                "n" => name = Some(value),
                "T" => {
                    if let Some(st) = value.strip_prefix("ST=") {
                        state = Some(st);
                    }
                }
                _ => {}
            }
        }
        flush(proto, name, state, pid, uid);
        socks
    }

    /// `*:3000`, `127.0.0.1:3000`, `[::1]:3000`.
    fn sockaddr(text: &str) -> Option<SocketAddr> {
        let (host, port) = text.rsplit_once(':')?;
        let port = port.parse().ok()?;
        let host = host.trim_start_matches('[').trim_end_matches(']');
        let host = host.split('%').next()?;
        let ip = match host {
            "*" => IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            h => h.parse().ok()?,
        };
        Some(SocketAddr::new(ip, port))
    }

    fn parse_cwd(text: &str) -> Vec<(u32, PathBuf)> {
        let mut pid = None;
        let mut out = Vec::new();
        for line in text.lines() {
            if let Some(p) = line.strip_prefix('p') {
                pid = p.parse().ok();
            } else if let (Some(n), Some(pid)) = (line.strip_prefix('n'), pid) {
                out.push((pid, PathBuf::from(n)));
            }
        }
        out
    }

    fn processes(pids: &[u32]) -> HashMap<u32, Proc> {
        if pids.is_empty() {
            return HashMap::new();
        }
        let list = join(pids);
        let args = ["-o", "pid=,ppid=,uid=,rss=,time=,etime=,stat=,comm=", "-p", &list];
        let text = run("ps", &args).unwrap_or_default();
        let mut procs: HashMap<u32, Proc> = text.lines().filter_map(parse_ps).collect();
        let full = run("ps", &["-o", "pid=,args=", "-p", &list]).unwrap_or_default();
        for line in full.lines() {
            let line = line.trim_start();
            let Some((pid, args)) = line.split_once(' ') else { continue };
            if let Some(p) = pid.parse().ok().and_then(|pid: u32| procs.get_mut(&pid)) {
                p.cmd = args.split_whitespace().map(str::to_owned).collect();
                p.name = name(&p.name, &p.cmd);
            }
        }
        procs
    }

    pub fn parse_ps(line: &str) -> Option<(u32, Proc)> {
        let mut f = line.split_whitespace();
        let pid = f.next()?.parse().ok()?;
        let ppid = f.next()?.parse().ok()?;
        let uid = f.next()?.parse().ok()?;
        let rss = f.next()?.parse::<u64>().ok()? * 1024;
        let cpu = clock(f.next()?)?;
        let age = clock(f.next()?)?;
        let stopped = f.next()?.starts_with('T');
        let comm: Vec<&str> = f.collect();
        let comm = comm.join(" ");
        let name =
            Path::new(&comm).file_name().map_or(comm.clone(), |n| n.to_string_lossy().into());
        Some((pid, Proc { pid, ppid, name, uid, rss, cpu, age, stopped, ..Proc::default() }))
    }

    /// `[[dd-]hh:]mm:ss[.cc]`.
    pub fn clock(text: &str) -> Option<Duration> {
        let (days, rest) = text.split_once('-').unwrap_or(("0", text));
        let mut secs = 0.0;
        for part in rest.split(':') {
            secs = secs * 60.0 + part.parse::<f64>().ok()?;
        }
        Some(Duration::from_secs_f64(secs + days.parse::<f64>().ok()? * 86400.0))
    }

    fn host() -> Host {
        let sysctl = |key| run("sysctl", &["-n", key]).unwrap_or_default();
        let load: Vec<f32> = sysctl("vm.loadavg")
            .split_whitespace()
            .filter_map(|v| v.trim_matches(['{', '}']).parse().ok())
            .collect();
        let total = sysctl("hw.memsize").trim().parse().unwrap_or(0);
        let page: u64 = sysctl("hw.pagesize").trim().parse().unwrap_or(4096);
        let vm = run("vm_stat", &[]).unwrap_or_default();
        let pages = |key: &str| -> u64 {
            vm.lines()
                .find(|l| l.starts_with(key))
                .and_then(|l| l.rsplit(':').next()?.trim().trim_end_matches('.').parse().ok())
                .unwrap_or(0)
        };
        let used = (pages("Pages active") + pages("Pages wired down")) * page;
        let boot = sysctl("kern.boottime");
        let booted = boot
            .split("sec = ")
            .nth(1)
            .and_then(|s| s.split(',').next()?.trim().parse::<u64>().ok())
            .map(|s| std::time::UNIX_EPOCH + Duration::from_secs(s));
        let uptime = booted.and_then(|b| b.elapsed().ok()).unwrap_or_default();
        let load = [0, 1, 2].map(|i| load.get(i).copied().unwrap_or(0.0));
        Host { load, mem_total: total, mem_used: used, uptime }
    }

    pub fn files(pid: u32) -> Vec<String> {
        let text = run("lsof", &["-n", "-Fn", "-p", &pid.to_string()]).unwrap_or_default();
        let mut out: Vec<String> = text
            .lines()
            .filter_map(|l| l.strip_prefix('n'))
            .filter(|n| n.starts_with('/'))
            .map(str::to_owned)
            .collect();
        out.sort();
        out.dedup();
        out
    }

    /// `ps -E` prints the environment after the arguments; we cannot split
    /// it reliably, so outside Linux the inspector says so.
    pub fn environment(_pid: u32) -> Option<Vec<u8>> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_proc_net_lines() {
        let line = "   0: 0100007F:1F90 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 4242 1";
        let (s, inode) = procfs::parse_line(line, Proto::Tcp, false).unwrap();
        assert_eq!(s.local, "127.0.0.1:8080".parse().unwrap());
        assert_eq!((s.state, s.remote, s.uid, inode), (State::Listen, None, Some(1000), 4242));
        let v6 = "   1: 00000000000000000000000001000000:0BB8 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 77 1";
        let (s, _) = procfs::parse_line(v6, Proto::Tcp, true).unwrap();
        assert_eq!(s.local, "[::1]:3000".parse().unwrap());
        let mapped = "   2: 0000000000000000FFFF00000100007F:0050 0000000000000000FFFF00000100007F:D431 01 00000000:00000000 00:00000000 00000000     0        0 78 1";
        let (s, _) = procfs::parse_line(mapped, Proto::Tcp, true).unwrap();
        assert_eq!(s.local, "127.0.0.1:80".parse().unwrap(), "v4-mapped reads as v4");
        assert_eq!(s.state, State::Established);
        assert_eq!(s.remote, Some("127.0.0.1:54321".parse().unwrap()));
    }

    #[test]
    fn reads_lsof_and_ps() {
        let text = "p4021\ncnode\nu501\nf23\nPTCP\nn*:3000\nTST=LISTEN\nf24\nPTCP\nn127.0.0.1:3000->127.0.0.1:61000\nTST=ESTABLISHED\nf25\nPUDP\nn[::1]:5353\n";
        let socks = lsof::parse(text);
        assert_eq!(socks.len(), 3);
        assert_eq!(
            (socks[0].local.port(), socks[0].state, socks[0].pid),
            (3000, State::Listen, Some(4021))
        );
        assert_eq!(socks[1].state, State::Established);
        assert_eq!((socks[2].proto, socks[2].state), (Proto::Udp, State::Listen));
        let (pid, p) = lsof::parse_ps(
            "  4021     1   501  51200   0:03.50  1-02:03:04 S    /usr/local/bin/node",
        )
        .unwrap();
        assert_eq!((pid, p.rss, p.name.as_str()), (4021, 51200 * 1024, "node"));
        assert_eq!(p.age, Duration::from_secs(86400 + 2 * 3600 + 3 * 60 + 4));
        assert_eq!(lsof::clock("0:03.50"), Some(Duration::from_millis(3500)));
    }

    #[test]
    fn names_programs_like_people_do() {
        let cmd = |a: &[&str]| a.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(name("MainThread", &cmd(&["/usr/bin/node", "server.js"])), "node");
        assert_eq!(name("x", &cmd(&["/nix/store/abc/bin/.claude-wrapped"])), "claude");
        assert_eq!(name("kworker", &[]), "kworker");
    }
}
