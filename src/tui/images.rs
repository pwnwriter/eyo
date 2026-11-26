use std::collections::HashMap;
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};

use crate::fs::Entry;
use crate::term::kitty;
use crate::view::{Pixels, Thumbs};

type Key = (PathBuf, (u32, u32));

enum Slot {
    Pending,
    Ready { id: u32, pixels: Pixels, uploaded: bool },
}

/// Thumbnails rendered in the background, uploaded to the terminal once
/// under a stable id, then placed as often as frames need them.
pub struct Images {
    slots: HashMap<Key, Slot>,
    next_id: u32,
    tx: Sender<(Key, Pixels)>,
    rx: Receiver<(Key, Pixels)>,
}

pub struct Placement {
    pub key: Key,
    pub row: u16,
    pub col: u16,
    pub cols: u16,
    pub rows: u16,
}

impl Images {
    pub fn new() -> Self {
        let (tx, rx) = channel();
        Self { slots: HashMap::new(), next_id: 1, tx, rx }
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
        match self.slots.get(&key) {
            Some(Slot::Ready { .. }) => Some(key),
            Some(Slot::Pending) => None,
            None => {
                self.slots.insert(key.clone(), Slot::Pending);
                let (tx, entry) = (self.tx.clone(), entry.clone());
                scope.spawn(move |_| {
                    let _ = tx.send((key, thumbs.get(&entry, px)));
                });
                None
            }
        }
    }

    /// Take finished renders; true if any arrived.
    pub fn collect(&mut self) -> bool {
        let mut any = false;
        while let Ok((key, pixels)) = self.rx.try_recv() {
            let id = self.next_id;
            self.next_id += 1;
            self.slots.insert(key, Slot::Ready { id, pixels, uploaded: false });
            any = true;
        }
        any
    }

    pub fn place(
        &mut self,
        out: &mut impl Write,
        thumbs: &Thumbs,
        p: &Placement,
    ) -> io::Result<()> {
        let Some(Slot::Ready { id, pixels, uploaded }) = self.slots.get_mut(&p.key) else {
            return Ok(());
        };
        if matches!(pixels, Pixels::None) {
            return Ok(());
        }
        if !*uploaded {
            thumbs.transmit(out, *id, pixels)?;
            *uploaded = true;
        }
        write!(out, "\x1b[{};{}H", p.row, p.col)?;
        kitty::put(out, *id, p.cols, p.rows)
    }

    /// Forget everything, e.g. after files changed on disk.
    pub fn reset(&mut self, out: &mut impl Write) -> io::Result<()> {
        self.slots.retain(|_, slot| matches!(slot, Slot::Pending));
        kitty::free(out)
    }
}
