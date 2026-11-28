//! The file manager's motion: a folder's rows arrive top to bottom, the
//! cursor leaves a short trail, a new file (pasted, created, dropped) glows
//! as it appears, and messages type themselves out.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::state::State;
use crate::ui::motion::{self, Cascade, Trail, progress};

const BORN: Duration = Duration::from_millis(1800);

#[derive(Default)]
pub struct Motion {
    pub trail: Trail,
    pub cascade: Cascade,
    born: HashMap<PathBuf, Instant>,
    dir: Option<PathBuf>,
    paths: HashSet<PathBuf>,
    message: Option<(String, Instant)>,
}

impl Motion {
    /// Compare with the last frame: a new folder cascades in, a moved
    /// cursor trails, new entries glow, a new message starts typing.
    pub fn observe(&mut self, state: &State) {
        let all = state.all();
        if self.dir.as_ref() != Some(&state.dir) {
            self.dir = Some(state.dir.clone());
            self.cascade.start();
            self.trail.reset(state.cursor);
            self.born.clear();
            self.paths = all.iter().map(|e| e.path.clone()).collect();
        } else {
            self.trail.follow(state.cursor);
            if all.len() != self.paths.len() {
                let now = Instant::now();
                let fresh: Vec<PathBuf> = all
                    .iter()
                    .filter(|e| !self.paths.contains(&e.path))
                    .map(|e| e.path.clone())
                    .collect();
                if motion::enabled() {
                    self.born.extend(fresh.into_iter().map(|p| (p, now)));
                }
                self.paths = all.iter().map(|e| e.path.clone()).collect();
            }
        }
        self.born.retain(|_, at| progress(*at, BORN) < 1.0);
        match (&state.message, &self.message) {
            (Some(m), Some((seen, _))) if m == seen => {}
            (Some(m), _) => self.message = Some((m.clone(), Instant::now())),
            (None, _) => self.message = None,
        }
    }

    /// How strongly a just-arrived entry glows, from 1 down to 0.
    pub fn glow(&self, path: &PathBuf) -> f32 {
        self.born.get(path).map_or(0.0, |&at| 1.0 - progress(at, BORN))
    }

    /// The message as much as it has been typed.
    pub fn message(&self, text: &str) -> String {
        match &self.message {
            Some((m, at)) if m == text => motion::typed(text, *at),
            _ => text.to_owned(),
        }
    }

    pub fn busy(&self) -> bool {
        self.trail.busy()
            || self.cascade.busy()
            || !self.born.is_empty()
            || self.message.as_ref().is_some_and(|(_, at)| progress(*at, motion::TYPE) < 1.0)
    }
}
