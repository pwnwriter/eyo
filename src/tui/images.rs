use std::collections::{HashMap, HashSet};
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use crate::fs::Entry;
use crate::term::kitty;
use crate::view::{Pixels, Thumbs};

type Key = (PathBuf, (u32, u32));

/// Thumbnails rendered in the background, and the images currently on screen.
///
/// Frames are diffed: an image that stays put is left alone, a new one is sent
/// with its pixels under a fresh id, and one that went away is freed. Nothing
/// relies on the terminal keeping pixels that are no longer shown, which some
/// terminals don't.
pub struct Images {
    ready: HashMap<Key, Option<Pixels>>,
    shown: HashMap<(u16, u16), Shown>,
    next_id: u32,
    /// What the last frame asked for: a render still queued when the cursor
    /// has moved on is skipped, so a held key never piles up work.
    wanted: Arc<Mutex<HashSet<Key>>>,
    tx: Sender<(Key, Option<Pixels>)>,
    rx: Receiver<(Key, Option<Pixels>)>,
}

pub struct Placement {
    pub key: Key,
    pub row: u16,
    pub col: u16,
    pub cols: u16,
    pub rows: u16,
}

struct Shown {
    key: Key,
    size: (u16, u16),
    id: u32,
}

impl Images {
    pub fn new() -> Self {
        let (tx, rx) = channel();
        let wanted = Arc::default();
        Self { ready: HashMap::new(), shown: HashMap::new(), next_id: 1, wanted, tx, rx }
    }

    /// A new frame: only what it asks for is still worth rendering.
    pub fn begin(&mut self) {
        self.wanted.lock().expect("never poisoned").clear();
    }

    /// Queue a render if needed; `Some` once the thumbnail is ready.
    pub fn want<'s>(
        &mut self,
        scope: &rayon::Scope<'s>,
        thumbs: &'s Thumbs,
        entry: &Entry,
        px: (u32, u32),
    ) -> Option<Key> {
        let key = (entry.path.clone(), px);
        self.wanted.lock().expect("never poisoned").insert(key.clone());
        match self.ready.get(&key) {
            Some(Some(_)) => Some(key),
            Some(None) => None,
            None => {
                // Keep memory flat in long sessions: drop what is not on screen.
                if self.ready.len() > 768 {
                    let shown: Vec<&Key> = self.shown.values().map(|s| &s.key).collect();
                    let keep: std::collections::HashSet<Key> = shown.into_iter().cloned().collect();
                    self.ready.retain(|k, p| p.is_none() || keep.contains(k));
                }
                self.ready.insert(key.clone(), None);
                let (tx, entry, wanted) = (self.tx.clone(), entry.clone(), self.wanted.clone());
                scope.spawn(move |_| {
                    let still = wanted.lock().expect("never poisoned").contains(&key);
                    let _ = tx.send((key, still.then(|| thumbs.get(&entry, px))));
                });
                None
            }
        }
    }

    /// Take finished renders; true if any arrived.
    pub fn collect(&mut self) -> bool {
        let mut any = false;
        while let Ok((key, pixels)) = self.rx.try_recv() {
            match pixels {
                Some(pixels) => {
                    self.ready.insert(key, Some(pixels));
                    any = true;
                }
                // Skipped: asked for again if it comes back into view.
                None => {
                    self.ready.remove(&key);
                }
            }
        }
        any
    }

    /// Bring the screen in line with `placements`, touching only what changed.
    pub fn show(
        &mut self,
        out: &mut impl Write,
        thumbs: &Thumbs,
        placements: &[Placement],
    ) -> io::Result<()> {
        let mut next = HashMap::with_capacity(placements.len());
        for p in placements {
            let Some(Some(pixels)) = self.ready.get(&p.key) else { continue };
            if matches!(pixels, Pixels::None) {
                continue;
            }
            let (pos, size) = ((p.row, p.col), (p.cols, p.rows));
            if let Some(old) = self.shown.remove(&pos) {
                if old.key == p.key && old.size == size {
                    next.insert(pos, old);
                    continue;
                }
                kitty::delete(out, old.id)?;
            }
            let id = self.next_id;
            self.next_id = self.next_id.wrapping_add(1).max(1);
            write!(out, "\x1b[{};{}H", p.row, p.col)?;
            thumbs.show(out, id, pixels, p.cols, p.rows)?;
            next.insert(pos, Shown { key: p.key.clone(), size, id });
        }
        for (_, gone) in self.shown.drain() {
            kitty::delete(out, gone.id)?;
        }
        self.shown = next;
        Ok(())
    }

    /// Take every image off the screen, e.g. before a resize or another program.
    pub fn hide(&mut self, out: &mut impl Write) -> io::Result<()> {
        self.shown.clear();
        kitty::free(out)
    }

    /// Hide everything and forget rendered pixels, after files changed on disk.
    pub fn reset(&mut self, out: &mut impl Write) -> io::Result<()> {
        self.ready.retain(|_, pixels| pixels.is_none());
        self.hide(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::Medium;

    fn frame(images: &mut Images, at: &[(u16, &str)]) -> String {
        let thumbs = Thumbs { cache: None, medium: Medium::Direct };
        let placements: Vec<_> = at
            .iter()
            .map(|&(row, name)| Placement { key: key(name), row, col: 1, cols: 2, rows: 1 })
            .collect();
        let mut out = Vec::new();
        images.show(&mut out, &thumbs, &placements).unwrap();
        String::from_utf8(out).unwrap()
    }

    fn key(name: &str) -> Key {
        (PathBuf::from(name), (8, 8))
    }

    #[test]
    fn redraws_only_what_changed() {
        let mut images = Images::new();
        for name in ["a", "b", "c"] {
            images.ready.insert(key(name), Some(Pixels::Fresh(b"png".to_vec())));
        }
        let first = frame(&mut images, &[(1, "a"), (2, "b")]);
        assert_eq!(first.matches("a=T").count(), 2, "both sent with pixels");

        assert_eq!(frame(&mut images, &[(1, "a"), (2, "b")]), "", "nothing moved, nothing sent");

        let scrolled = frame(&mut images, &[(1, "b"), (2, "c")]);
        assert_eq!(scrolled.matches("a=T").count(), 2, "moved images are re-sent, never re-placed");
        assert_eq!(scrolled.matches("a=d,d=I").count(), 2, "and the old ones are freed");
    }
}
