use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::mpsc;

use rayon::prelude::*;

use crate::fs::{Cache, Entry};
use crate::render;
use crate::term::kitty::{self, Source};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Medium {
    /// The terminal reads a path we hand it.
    File,
    /// Base64 over the tty (SSH, sandboxes).
    Direct,
    Off,
}

pub struct Thumbs {
    pub cache: Option<Cache>,
    pub medium: Medium,
}

pub enum Pixels {
    Cached(PathBuf),
    Fresh(Vec<u8>),
    None,
}

impl Thumbs {
    /// A cache hit costs one `stat`; a miss renders and stores.
    pub fn get(&self, entry: &Entry, (w, h): (u32, u32)) -> Pixels {
        if self.medium == Medium::Off {
            return Pixels::None;
        }
        let kind = entry.kind();
        let render = || render::png(entry, kind, w, h).ok();
        let Some(cache) = &self.cache else {
            return render().map_or(Pixels::None, Pixels::Fresh);
        };
        let key = Cache::key(entry, kind, (w, h));
        let path = cache.path(key);
        if path.try_exists().unwrap_or(false) {
            return Pixels::Cached(path);
        }
        render().map_or(Pixels::None, |png| {
            cache.store(key, &png).map_or(Pixels::Fresh(png), Pixels::Cached)
        })
    }

    /// Draw into `cols`×`rows` cells at the cursor, leaving it in place.
    pub fn place(&self, out: &mut impl Write, px: &Pixels, cols: u16, rows: u16) -> io::Result<()> {
        self.with_source(px, |src| kitty::place(out, src, cols, rows))
    }

    /// Send pixels under `id` without showing them yet.
    pub fn upload(&self, out: &mut impl Write, id: u32, px: &Pixels) -> io::Result<()> {
        self.with_source(px, |src| kitty::upload(out, id, src))
    }

    /// Like `place`, under `id` so it can be removed alone.
    pub fn show(
        &self,
        out: &mut impl Write,
        id: u32,
        px: &Pixels,
        cols: u16,
        rows: u16,
    ) -> io::Result<()> {
        self.with_source(px, |src| kitty::show(out, id, src, cols, rows))
    }

    fn with_source(
        &self,
        pixels: &Pixels,
        send: impl FnOnce(Source) -> io::Result<()>,
    ) -> io::Result<()> {
        let (temp, inline);
        send(match (pixels, self.medium) {
            (Pixels::None, _) | (_, Medium::Off) => return Ok(()),
            (Pixels::Cached(path), Medium::File) => Source::File(path),
            (Pixels::Fresh(png), Medium::File) => {
                temp = kitty::temp_path("tile");
                fs::write(&temp, png)?;
                Source::TempFile(&temp)
            }
            (Pixels::Cached(path), Medium::Direct) => {
                inline = fs::read(path)?;
                Source::Inline(&inline)
            }
            (Pixels::Fresh(png), Medium::Direct) => Source::Inline(png),
        })
    }
}

/// Build every item on all cores; hand `emit` consecutive chunks in order,
/// each the moment it's complete. `idle` is true on the last chunk of a
/// burst, when it's worth flushing.
pub fn stream<I: Sync, T: Send>(
    items: &[I],
    chunk: usize,
    build: impl Fn(&I) -> T + Sync,
    mut emit: impl FnMut(&[T], bool) -> io::Result<()>,
) -> io::Result<()> {
    let chunk = chunk.max(1);
    let (tx, rx) = mpsc::channel();
    std::thread::scope(|scope| {
        let build = &build;
        scope.spawn(move || {
            items.par_iter().enumerate().for_each_with(tx, |tx, (i, item)| {
                let _ = tx.send((i, build(item)));
            });
        });

        let mut slots: Vec<Option<T>> = items.iter().map(|_| None).collect();
        let mut done = 0;
        let mut next = rx.recv().ok();
        while let Some((i, value)) = next {
            slots[i] = Some(value);
            next = rx.try_recv().ok();
            let idle = next.is_none();
            let mut ready = Vec::new();
            loop {
                let end = (done + chunk).min(items.len());
                if done == end || slots[done..end].iter().any(Option::is_none) {
                    break;
                }
                ready
                    .push(slots[done..end].iter_mut().filter_map(Option::take).collect::<Vec<T>>());
                done = end;
            }
            let last = ready.len().saturating_sub(1);
            for (n, chunk) in ready.iter().enumerate() {
                emit(chunk, idle && n == last)?;
            }
            if next.is_none() {
                next = rx.recv().ok();
            }
        }
        Ok(())
    })
}
