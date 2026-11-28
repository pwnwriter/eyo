//! Motion for the live view: rows glow in when a port opens and fade out
//! as red ghosts when one closes, numbers glide to their new values, and a
//! spinner runs while a program shuts down. Frames are only drawn quickly
//! while something moves; a still screen waits for the next refresh.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use super::{Key, Port, Sig, Watch};

pub const FADE_IN: Duration = Duration::from_millis(2200);
pub const WIPE: Duration = Duration::from_millis(320);
pub const GHOST: Duration = Duration::from_millis(1800);
pub const TRAIL: Duration = Duration::from_millis(220);
pub const BEAT: Duration = Duration::from_millis(900);
pub use crate::ui::motion::FRAME;

/// A port that just closed, drawn a little longer so you see it go.
pub struct Ghost {
    pub port: Port,
    pub name: String,
    pub at: Instant,
}

/// A stop or kill waiting for the program to actually exit.
pub struct Stopping {
    pub pid: u32,
    pub what: String,
    pub sig: Sig,
    pub since: Instant,
}

pub struct Anim {
    pub born: HashMap<Key, Instant>,
    pub ghosts: Vec<Ghost>,
    pub stopping: Option<Stopping>,
    /// The last refresh, for the heartbeat dot.
    pub beat: Instant,
    /// Where the cursor was, fading out behind it.
    pub trail: Option<(usize, Instant)>,
    /// The inspector's tab underline: where it is and where it goes.
    pub tab: Option<(f32, f32)>,
    pub tab_to: (f32, f32),
    cpu: HashMap<u32, f32>,
    mem: HashMap<u32, f64>,
    host_mem: f64,
    last: Instant,
    settled: bool,
}

pub use crate::ui::motion::{ease, progress};

impl Anim {
    pub fn new() -> Self {
        let now = Instant::now();
        Self {
            born: HashMap::new(),
            ghosts: Vec::new(),
            stopping: None,
            beat: now,
            trail: None,
            tab: None,
            tab_to: (0.0, 0.0),
            cpu: HashMap::new(),
            mem: HashMap::new(),
            host_mem: 0.0,
            last: now,
            settled: false,
        }
    }

    /// The first rows arrive one after another, top to bottom.
    pub fn intro(&mut self, rows: &[Port]) {
        let now = Instant::now();
        for (i, p) in rows.iter().enumerate() {
            let delay = Duration::from_millis(45 * i.min(30) as u64);
            self.born.insert(p.key(), now + delay);
        }
    }

    /// What changed between two looks: new ports glow, gone ones linger.
    pub fn changed(&mut self, before: &[Port], names: &HashMap<u32, String>, after: &[Port]) {
        let now = Instant::now();
        self.beat = now;
        for p in after {
            if !before.iter().any(|b| b.key() == p.key()) {
                self.born.insert(p.key(), now);
            }
        }
        for p in before {
            if !after.iter().any(|a| a.key() == p.key())
                && !self.ghosts.iter().any(|g| g.port.key() == p.key())
            {
                let name = p.pid.and_then(|pid| names.get(&pid)).cloned().unwrap_or_default();
                self.ghosts.push(Ghost { port: p.clone(), name, at: now });
            }
        }
    }

    pub fn ghost(&self, key: Key) -> Option<&Ghost> {
        self.ghosts.iter().find(|g| g.port.key() == key)
    }

    /// Advance one frame; true when ghosts expired and the rows must be
    /// arranged again.
    pub fn step(&mut self, watch: &Watch) -> bool {
        let now = Instant::now();
        let k = crate::ui::motion::glide(now.duration_since(self.last), 9.0);
        self.last = now;
        let mut moving = false;
        for (&pid, &target) in &watch.cpu {
            let v = self.cpu.entry(pid).or_insert(0.0);
            *v += (target - *v) * k;
            moving |= (target - *v).abs() > 0.05;
        }
        for p in watch.look.procs.values() {
            let v = self.mem.entry(p.pid).or_insert(0.0);
            let target = p.rss as f64;
            *v += (target - *v) * f64::from(k);
            moving |= (target - *v).abs() > target * 0.002 + 1024.0;
        }
        self.cpu.retain(|pid, _| watch.cpu.contains_key(pid));
        self.mem.retain(|pid, _| watch.look.procs.contains_key(pid));
        let host = &watch.look.host;
        let target = host.mem_used as f64 / host.mem_total.max(1) as f64;
        self.host_mem += (target - self.host_mem) * f64::from(k);
        moving |= (target - self.host_mem).abs() > 0.001;
        if let Some((x, w)) = &mut self.tab {
            *x += (self.tab_to.0 - *x) * (k * 1.6).min(1.0);
            *w += (self.tab_to.1 - *w) * (k * 1.6).min(1.0);
            moving |= (self.tab_to.0 - *x).abs() > 0.05 || (self.tab_to.1 - *w).abs() > 0.05;
        }
        self.settled = !moving;
        self.born.retain(|_, at| progress(*at, FADE_IN) < 1.0);
        let before = self.ghosts.len();
        self.ghosts.retain(|g| progress(g.at, GHOST) < 1.0);
        if self.trail.is_some_and(|(_, at)| progress(at, TRAIL) >= 1.0) {
            self.trail = None;
        }
        self.ghosts.len() != before
    }

    /// Whether the next frame should come soon.
    pub fn busy(&self) -> bool {
        !self.settled
            || !self.born.is_empty()
            || !self.ghosts.is_empty()
            || self.stopping.is_some()
            || self.trail.is_some()
            || progress(self.beat, BEAT) < 1.0
    }

    pub fn cpu(&self, pid: u32) -> f32 {
        self.cpu.get(&pid).copied().unwrap_or(0.0).max(0.0)
    }

    pub fn mem(&self, pid: u32) -> u64 {
        self.mem.get(&pid).copied().unwrap_or(0.0).max(0.0) as u64
    }

    pub fn host_mem(&self) -> f64 {
        self.host_mem
    }
}
