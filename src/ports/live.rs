//! What the live view keeps between looks: CPU and memory per program, and
//! a stop or kill waiting for the program to actually exit.

use std::collections::HashMap;
use std::time::Instant;

use super::{Sig, Watch};

/// A stop or kill waiting for the program to actually exit.
pub struct Stopping {
    pub pid: u32,
    pub what: String,
    pub sig: Sig,
    pub since: Instant,
}

#[derive(Default)]
pub struct Live {
    pub stopping: Option<Stopping>,
    cpu: HashMap<u32, f32>,
    mem: HashMap<u32, u64>,
    host_mem: f64,
}

impl Live {
    /// Take the numbers from the latest look.
    pub fn update(&mut self, watch: &Watch) {
        self.cpu.clone_from(&watch.cpu);
        self.mem = watch.look.procs.values().map(|p| (p.pid, p.rss)).collect();
        let host = &watch.look.host;
        self.host_mem = host.mem_used as f64 / host.mem_total.max(1) as f64;
    }

    /// Whether to check back soon: a program is being stopped.
    pub fn busy(&self) -> bool {
        self.stopping.is_some()
    }

    pub fn cpu(&self, pid: u32) -> f32 {
        self.cpu.get(&pid).copied().unwrap_or(0.0).max(0.0)
    }

    pub fn mem(&self, pid: u32) -> u64 {
        self.mem.get(&pid).copied().unwrap_or(0)
    }

    pub fn host_mem(&self) -> f64 {
        self.host_mem
    }
}
