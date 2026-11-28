use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU32, Ordering};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;

/// How a PNG reaches the terminal.
#[derive(Clone, Copy)]
pub enum Source<'a> {
    /// A file the terminal reads and keeps (our cache).
    File(&'a Path),
    /// A temp file the terminal reads and then deletes.
    TempFile(&'a Path),
    /// Bytes streamed inline over the tty.
    Inline(&'a [u8]),
}

/// Transmit and display in one go, scaled into `cols`×`rows` cells. The
/// cursor stays put, so a row of tiles can be laid down in one pass.
pub fn place(out: &mut impl Write, src: Source, cols: u16, rows: u16) -> io::Result<()> {
    send(out, &format!("a=T,f=100,c={cols},r={rows},C=1,q=2"), src)
}

/// Like `place`, under `id`, so it can be removed on its own later.
pub fn show(out: &mut impl Write, id: u32, src: Source, cols: u16, rows: u16) -> io::Result<()> {
    send(out, &format!("a=T,f=100,i={id},c={cols},r={rows},C=1,q=2"), src)
}

/// Remove image `id` and free its pixels.
pub fn delete(out: &mut impl Write, id: u32) -> io::Result<()> {
    write!(out, "\x1b_Ga=d,d=I,i={id},q=2\x1b\\")
}

/// Remove every placement, keeping uploaded images for reuse.
pub fn clear(out: &mut impl Write) -> io::Result<()> {
    out.write_all(b"\x1b_Ga=d,d=a,q=2\x1b\\")
}

/// Remove placements and free the images behind them.
pub fn free(out: &mut impl Write) -> io::Result<()> {
    out.write_all(b"\x1b_Ga=d,d=A,q=2\x1b\\")
}

fn send(out: &mut impl Write, keys: &str, src: Source) -> io::Result<()> {
    match src {
        Source::File(p) | Source::TempFile(p) => {
            let medium = if matches!(src, Source::File(_)) { 'f' } else { 't' };
            let path = B64.encode(p.as_os_str().as_encoded_bytes());
            write!(out, "\x1b_G{keys},t={medium};{path}\x1b\\")
        }
        Source::Inline(png) => {
            // At most 4096 bytes of base64 per escape.
            let mut chunks = png.chunks(3072).peekable();
            let mut encoded = String::with_capacity(4096);
            let mut first = true;
            while let Some(chunk) = chunks.next() {
                let more = u8::from(chunks.peek().is_some());
                encoded.clear();
                B64.encode_string(chunk, &mut encoded);
                if std::mem::take(&mut first) {
                    write!(out, "\x1b_G{keys},t=d,m={more};{encoded}\x1b\\")?;
                } else {
                    write!(out, "\x1b_Gm={more};{encoded}\x1b\\")?;
                }
            }
            Ok(())
        }
    }
}

/// Where temp files the terminal will delete live: shared memory if we can.
static TEMP_DIR: LazyLock<PathBuf> = LazyLock::new(|| {
    let shm = Path::new("/dev/shm");
    if shm.is_dir() { shm.to_path_buf() } else { std::env::temp_dir() }
});

/// A unique temp path. Terminals only delete `t=t` files whose path contains
/// `tty-graphics-protocol`, so that's part of the name.
pub fn temp_path(tag: &str) -> PathBuf {
    static SEQ: AtomicU32 = AtomicU32::new(0);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    TEMP_DIR.join(format!("eyo-tty-graphics-protocol-{}-{tag}-{n}.png", std::process::id()))
}

/// One video frame of raw RGB under `id`, at the cursor, scaled into `cells`:
/// a temp file the terminal reads and deletes when it shares our disk,
/// else zlib-packed over the tty.
pub fn frame(
    out: &mut impl Write,
    id: u32,
    rgb: &[u8],
    (w, h): (u32, u32),
    (cols, rows): (u16, u16),
    local: bool,
) -> io::Result<()> {
    let keys = format!("a=T,f=24,s={w},v={h},i={id},p=1,c={cols},r={rows},q=2");
    if local {
        let path = temp_path("frame");
        std::fs::write(&path, rgb)?;
        return send(out, &keys, Source::TempFile(&path));
    }
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    z.write_all(rgb)?;
    send(out, &format!("{keys},o=z"), Source::Inline(&z.finish()?))
}

/// Send pixels under `id` without showing them; `put` places them later.
pub fn upload(out: &mut impl Write, id: u32, src: Source) -> io::Result<()> {
    send(out, &format!("a=t,f=100,i={id},q=2"), src)
}

/// Show image `id` at the cursor, replacing where it was shown before:
/// `crop` is the part to show in pixels (x, y, w, h), drawn at its own size
/// unless `cells` scales it into that many columns and rows.
pub fn put(
    out: &mut impl Write,
    id: u32,
    crop: Option<(u32, u32, u32, u32)>,
    cells: Option<(u16, u16)>,
) -> io::Result<()> {
    write!(out, "\x1b_Ga=p,i={id},p=1")?;
    if let Some((x, y, w, h)) = crop {
        write!(out, ",x={x},y={y},w={},h={}", w.max(1), h.max(1))?;
    }
    if let Some((c, r)) = cells {
        write!(out, ",c={c},r={r}")?;
    }
    // No C=1: kitty drops a placement that has it inside a synchronized
    // update on the alternate screen. Callers move the cursor themselves.
    out.write_all(b",q=2\x1b\\")
}

/// Take image `id` off the screen, keeping its pixels.
pub fn unplace(out: &mut impl Write, id: u32) -> io::Result<()> {
    write!(out, "\x1b_Ga=d,d=i,i={id},q=2\x1b\\")
}

/// Show image `id` at the cursor, nudged `offset` pixels into the cell and
/// scaled into `cells` if given; replaces where it was shown before.
pub fn put_at(
    out: &mut impl Write,
    id: u32,
    (x, y): (u32, u32),
    cells: Option<(u16, u16)>,
) -> io::Result<()> {
    write!(out, "\x1b_Ga=p,i={id},p=1,X={x},Y={y}")?;
    if let Some((c, r)) = cells {
        write!(out, ",c={c},r={r}")?;
    }
    out.write_all(b",q=2\x1b\\")
}
