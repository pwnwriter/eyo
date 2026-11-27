//! Drag and drop through the terminal: kitty's OSC 72 protocol.
//!
//! Drag files out of eyo into any app (a browser, an AI agent's window,
//! another eyo), and drop files onto eyo to copy them into the folder under
//! the pointer. Over SSH it still works: the terminal asks eyo for the bytes
//! of what was dragged, or hands eyo the bytes of what was dropped, through
//! the tty.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::fs::{self, File, Metadata};
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

use base64::Engine;
use base64::alphabet::STANDARD;
use base64::engine::general_purpose::STANDARD_NO_PAD;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use sha2::{Digest, Sha256};

use super::ops;
use super::state::Clip;
use crate::term::input::Dnd as Cmd;

const URI_LIST: &str = "text/uri-list";
const PLAIN: &str = "text/plain";
/// Raw bytes per data command: a multiple of 3, so base64 pieces join cleanly.
const PIECE: usize = 48 << 10;
/// Raw bytes streamed per turn of the event loop, so the screen stays live.
const BUDGET: usize = 1 << 20;
/// Data requests in flight at once while receiving a remote drop.
const IN_FLIGHT: usize = 32;

/// What the file manager tells us about the screen under a cell.
pub struct Here<'a> {
    /// The entry under the cell, and whether it is a folder.
    pub at: Option<(PathBuf, bool)>,
    pub marked: &'a BTreeSet<PathBuf>,
    pub dir: &'a Path,
}

#[derive(Default)]
pub struct Dnd {
    out: Vec<u8>,
    drag: Option<Drag>,
    drop: Option<Dropping>,
    /// For the status line.
    pub message: Option<String>,
    /// The folder a drop would land in, highlighted while hovering.
    pub hover: Option<PathBuf>,
    /// Set when dropped files arrived: the listing should be reloaded.
    pub changed: bool,
    /// Set when what is on screen changed (the drop target under the pointer).
    pub redraw: bool,
    progress: Option<std::time::Instant>,
}

struct Drag {
    paths: Vec<PathBuf>,
    plain: Vec<u8>,
    uris: Vec<u8>,
    dropped: bool,
    /// The terminal said the drag is over; let go once streaming ends.
    finished: bool,
    /// Items to stream to a remote terminal, breadth first.
    queue: VecDeque<Item>,
    current: Option<(Item, File)>,
    handles: i32,
}

struct Item {
    path: PathBuf,
    meta: Metadata,
    uri: usize,
    parent: i32,
    index: usize,
}

struct Dropping {
    target: PathBuf,
    offered: Vec<String>,
    /// 1-based index of text/uri-list in `offered`, once the drop happened.
    uri_index: i32,
    list: Vec<u8>,
    remote: bool,
    local: Option<Receiver<io::Result<usize>>>,
    tree: Option<Tree>,
}

/// A remote drop being received: entries keyed by (directory handle, index),
/// with handle 0 for the dropped items themselves.
#[derive(Default)]
struct Tree {
    entries: HashMap<(i32, i32), Incoming>,
    dirs: HashMap<i32, (PathBuf, usize)>,
    pending: VecDeque<(i32, i32)>,
    in_flight: usize,
    last: Option<(i32, i32)>,
    done: usize,
    /// Entries that could not be written here.
    failed: usize,
    bytes: u64,
}

struct Incoming {
    dest: PathBuf,
    kind: Option<i32>,
    file: Option<File>,
    buffer: Vec<u8>,
    carry: Vec<u8>,
}

impl Dnd {
    /// Offer drags and accept drops; terminals without the protocol ignore it.
    pub fn start(&mut self) {
        let id = machine_id();
        send(&mut self.out, b'a', &[], URI_LIST.as_bytes(), false);
        send(&mut self.out, b'a', &[(b'x', 1)], id.as_bytes(), false);
        send(&mut self.out, b'o', &[(b'x', 1)], id.as_bytes(), false);
    }

    pub fn stop(&mut self) {
        send(&mut self.out, b'A', &[], b"", false);
        send(&mut self.out, b'o', &[(b'x', 2)], b"", false);
    }

    /// Bytes to write to the terminal, in order.
    pub fn take_output(&mut self) -> Vec<u8> {
        let out = std::mem::take(&mut self.out);
        log(">", &out);
        out
    }

    /// Whether we have bytes of our own to stream, so the loop should not sleep.
    pub fn sending(&self) -> bool {
        self.drag.as_ref().is_some_and(|d| d.current.is_some() || !d.queue.is_empty())
    }

    pub fn handle(&mut self, cmd: Cmd, here: &Here) {
        log("<", format!("{cmd:?}").as_bytes());
        match cmd.t {
            b'o' => self.drag_start(here),
            b'E' => self.drag_error(&cmd),
            b'e' => self.drag_event(&cmd),
            b'k' => self.remote_request(cmd.x - 1),
            b'm' | b'M' => self.hovering(&cmd, here),
            b'r' => self.dropped_data(cmd),
            b'R' => {
                let why = String::from_utf8_lossy(&cmd.payload).into_owned();
                self.message = Some(format!("Drop failed: {why}"));
                self.drop = None;
                self.hover = None;
            }
            _ => {}
        }
    }

    // ---- Dragging out ---------------------------------------------------

    fn drag_start(&mut self, here: &Here) {
        // A new gesture replaces a drag whose end we never heard of, but not
        // one still streaming to another machine.
        if self.sending() {
            return;
        }
        self.drag = None;
        let Some((path, _)) = &here.at else { return };
        let paths: Vec<PathBuf> = if here.marked.contains(path) {
            here.marked.iter().cloned().collect()
        } else {
            vec![path.clone()]
        };
        let mut uris = Vec::new();
        let mut plain = Vec::new();
        for p in &paths {
            let abs = std::path::absolute(p).unwrap_or_else(|_| p.clone());
            uris.extend_from_slice(file_uri(&abs, abs.is_dir()).as_bytes());
            uris.extend_from_slice(b"\r\n");
            if !plain.is_empty() {
                plain.push(b'\n');
            }
            plain.extend_from_slice(abs.as_os_str().as_bytes());
        }
        let label = match paths.as_slice() {
            [one] => one.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
            many => format!("{} items", many.len()),
        };
        let out = &mut self.out;
        send(out, b'o', &[(b'o', 1)], format!("{URI_LIST} {PLAIN}").as_bytes(), false);
        for (i, data) in [&uris, &plain].into_iter().enumerate() {
            send(out, b'p', &[(b'x', i as i32), (b'o', 1)], data, true);
            send(out, b'p', &[(b'x', i as i32), (b'o', 1)], b"", true);
        }
        let image = [(b'x', -1), (b'X', 2), (b'Y', 1)];
        send(out, b'p', &image, format!(" {label} ").as_bytes(), true);
        send(out, b'p', &image, b"", true);
        send(out, b'P', &[(b'x', -1)], b"", false);
        self.message = Some(format!("Dragging {label}"));
        self.drag = Some(Drag {
            paths,
            plain,
            uris,
            dropped: false,
            finished: false,
            queue: VecDeque::new(),
            current: None,
            handles: 2,
        });
    }

    fn drag_error(&mut self, cmd: &Cmd) {
        if cmd.payload != b"OK" && self.drag.take().is_some() {
            let why = String::from_utf8_lossy(&cmd.payload).into_owned();
            self.message = (why != "EPERM").then(|| format!("Drag failed: {why}"));
        }
    }

    fn drag_event(&mut self, cmd: &Cmd) {
        let Some(drag) = &mut self.drag else { return };
        match cmd.x {
            3 => drag.dropped = true,
            4 => {
                let n = drag.paths.len();
                let dropped = drag.dropped && cmd.y != 1;
                // Keep streaming a remote copy that is still under way.
                if drag.current.is_none() && drag.queue.is_empty() {
                    self.drag = None;
                } else {
                    drag.finished = true;
                }
                self.message =
                    dropped.then(|| format!("Dropped {}", crate::ui::fmt::count(n, "item")));
            }
            5 => {
                let data = match cmd.y {
                    0 => drag.uris.clone(),
                    1 => drag.plain.clone(),
                    _ => {
                        send(&mut self.out, b'E', &[(b'y', cmd.y)], b"ENOENT", false);
                        return;
                    }
                };
                let encoded = STANDARD_NO_PAD.encode(data);
                send(&mut self.out, b'e', &[(b'y', cmd.y)], encoded.as_bytes(), false);
                send(&mut self.out, b'e', &[(b'y', cmd.y)], b"", false);
            }
            _ => {}
        }
    }

    /// The terminal is on another machine and wants the bytes of item `i`.
    fn remote_request(&mut self, i: i32) {
        let Some(drag) = &mut self.drag else { return };
        let Some(path) = usize::try_from(i).ok().and_then(|i| drag.paths.get(i)).cloned() else {
            send(&mut self.out, b'E', &[], b"EINVAL", false);
            return;
        };
        match fs::symlink_metadata(&path) {
            Ok(meta) => {
                let i = i as usize;
                drag.queue.push_back(Item { path, meta, uri: i, parent: 0, index: i });
                self.message = Some("Sending…".into());
            }
            Err(_) => send(&mut self.out, b'E', &[], b"EIO", false),
        }
    }

    /// Stream some of a remote drag or finish a local drop; call every turn.
    pub fn pump(&mut self) {
        self.pump_drag();
        self.pump_local_drop();
        self.show_progress();
    }

    /// "Receiving… 12 MB", a few times a second while a remote drop streams in.
    fn show_progress(&mut self) {
        let Some(Dropping { tree: Some(tree), .. }) = &self.drop else { return };
        let now = std::time::Instant::now();
        if self.progress.is_some_and(|at| now.duration_since(at).as_millis() < 200) {
            return;
        }
        self.progress = Some(now);
        self.message = Some(format!("Receiving… {}", crate::ui::fmt::size(tree.bytes)));
    }

    fn pump_drag(&mut self) {
        let Some(drag) = &mut self.drag else { return };
        let mut sent = 0;
        while sent < BUDGET {
            if let Some((item, file)) = &mut drag.current {
                let mut piece = vec![0u8; PIECE];
                match read_full(file, &mut piece) {
                    // A read error ends the file where it stopped.
                    Ok(0) | Err(_) => {
                        remote_item(&mut self.out, item, 0, b"");
                        drag.current = None;
                    }
                    Ok(n) => {
                        let encoded = STANDARD_NO_PAD.encode(&piece[..n]);
                        remote_item(&mut self.out, item, 0, encoded.as_bytes());
                        sent += n;
                    }
                }
                continue;
            }
            let Some(item) = drag.queue.pop_front() else { break };
            if item.meta.is_dir() {
                let handle = drag.handles;
                drag.handles += 1;
                // Only entries we can stat are listed, so every name listed
                // is one the terminal will get.
                let mut names = Vec::new();
                let readable = fs::read_dir(&item.path).into_iter().flatten().flatten();
                let children =
                    readable.filter_map(|e| Some((e.path().symlink_metadata().ok()?, e)));
                for (i, (meta, entry)) in children.enumerate() {
                    if i > 0 {
                        names.push(0);
                    }
                    names.extend_from_slice(entry.file_name().as_bytes());
                    drag.queue.push_back(Item {
                        path: entry.path(),
                        meta,
                        uri: item.uri,
                        parent: handle,
                        index: i,
                    });
                }
                let encoded = STANDARD_NO_PAD.encode(&names);
                remote_item(&mut self.out, &item, handle, encoded.as_bytes());
                remote_item(&mut self.out, &item, handle, b"");
            } else if item.meta.file_type().is_symlink() {
                let target = fs::read_link(&item.path).unwrap_or_default();
                let encoded = STANDARD_NO_PAD.encode(target.as_os_str().as_bytes());
                remote_item(&mut self.out, &item, 1, encoded.as_bytes());
                remote_item(&mut self.out, &item, 1, b"");
            } else {
                match File::open(&item.path) {
                    Ok(file) => drag.current = Some((item, file)),
                    // One unreadable file arrives empty rather than failing
                    // the whole folder.
                    Err(_) => remote_item(&mut self.out, &item, 0, b""),
                }
            }
        }
        if drag.current.is_none() && drag.queue.is_empty() {
            if self.message.as_deref() == Some("Sending…") {
                self.message =
                    Some(format!("Sent {}", crate::ui::fmt::count(drag.paths.len(), "item")));
            }
            if drag.finished {
                self.drag = None;
            }
        }
    }

    // ---- Dropping in ----------------------------------------------------

    fn hovering(&mut self, cmd: &Cmd, here: &Here) {
        let leaving = cmd.x < 0 || cmd.y < 0;
        if leaving && cmd.t == b'm' {
            if self.drop.as_ref().is_some_and(|d| d.uri_index == 0) {
                self.drop = None;
            }
            self.hover = None;
            self.message = None;
            return;
        }
        let target = match &here.at {
            Some((path, true)) => path.clone(),
            _ => here.dir.to_path_buf(),
        };
        let drop = self.drop.get_or_insert_with(|| Dropping {
            target: target.clone(),
            offered: Vec::new(),
            uri_index: 0,
            list: Vec::new(),
            remote: false,
            local: None,
            tree: None,
        });
        if drop.uri_index != 0 {
            return; // already receiving
        }
        if !cmd.payload.is_empty() {
            let text = String::from_utf8_lossy(&cmd.payload);
            if !cmd.more || drop.offered.is_empty() {
                drop.offered = text.split_whitespace().map(str::to_owned).collect();
            }
        }
        let accept = self.drag.is_none() && drop.offered.iter().any(|m| m == URI_LIST);
        let changed = drop.target != target || self.hover.is_none();
        drop.target = target.clone();
        if cmd.t == b'm' {
            if changed {
                let (op, mimes) = if accept { (1, URI_LIST.as_bytes()) } else { (0, &b""[..]) };
                send(&mut self.out, b'm', &[(b'o', op)], mimes, false);
            }
            let hover = accept.then(|| target.clone());
            self.redraw |= hover != self.hover;
            self.hover = hover;
            if accept {
                let name = target
                    .file_name()
                    .map_or_else(|| "here".into(), |n| n.to_string_lossy().into_owned());
                self.message = Some(format!("Drop to copy into {name}"));
            }
            return;
        }
        // The drop itself.
        self.hover = None;
        match drop.offered.iter().position(|m| m == URI_LIST) {
            Some(i) if accept => {
                drop.uri_index = i as i32 + 1;
                send(&mut self.out, b'r', &[(b'x', drop.uri_index)], b"", false);
                self.message = Some("Receiving…".into());
            }
            _ => {
                self.drop = None;
                self.message = None;
            }
        }
    }

    fn dropped_data(&mut self, cmd: Cmd) {
        if self.drop.as_ref().is_some_and(|d| d.tree.is_some()) {
            return self.remote_data(cmd);
        }
        let Some(drop) = &mut self.drop else { return };
        if cmd.x != drop.uri_index {
            return;
        }
        drop.remote |= cmd.xp == 1;
        if !cmd.payload.is_empty() || cmd.more {
            drop.list.extend_from_slice(&cmd.payload);
            return;
        }
        let list = decode(&drop.list);
        let uris = parse_uri_list(&String::from_utf8_lossy(&list));
        if drop.remote {
            let mut tree = Tree::default();
            for (i, uri) in uris.iter().enumerate() {
                let name = uri.file_name().map(|n| n.to_owned()).filter(|n| safe(n.as_bytes()));
                let Some(name) = name else { continue };
                let dest = ops::free_name(&drop.target.join(name));
                let key = (0, i as i32 + 1);
                tree.entries.insert(key, Incoming::new(dest));
                tree.pending.push_back(key);
            }
            drop.tree = Some(tree);
            self.request_more();
            self.finish_if_done();
        } else {
            let (tx, rx) = channel();
            let target = drop.target.clone();
            std::thread::spawn(move || {
                let _ = tx.send(ops::paste(Clip::Copy, &uris, &target));
            });
            drop.local = Some(rx);
        }
    }

    fn pump_local_drop(&mut self) {
        let Some(drop) = &mut self.drop else { return };
        let Some(rx) = &drop.local else { return };
        let Ok(result) = rx.try_recv() else { return };
        let ok = result.is_ok();
        self.message = Some(match result {
            Ok(n) => format!("Copied {} here", crate::ui::fmt::count(n, "item")),
            Err(e) => format!("Drop failed: {e}"),
        });
        send(&mut self.out, b'r', &[(b'o', i32::from(ok))], b"", false);
        self.drop = None;
        self.changed = true;
    }

    fn request_more(&mut self) {
        let Some(Dropping { tree: Some(tree), uri_index, .. }) = &mut self.drop else { return };
        while tree.in_flight < IN_FLIGHT {
            let Some((handle, index)) = tree.pending.pop_front() else { break };
            let keys: Vec<(u8, i32)> = if handle == 0 {
                vec![(b'x', *uri_index), (b'y', index)]
            } else {
                vec![(b'Y', handle), (b'x', index)]
            };
            send(&mut self.out, b'r', &keys, b"", false);
            tree.in_flight += 1;
        }
    }

    fn remote_data(&mut self, cmd: Cmd) {
        let Some(Dropping { tree: Some(tree), .. }) = &mut self.drop else { return };
        let key = if cmd.x == 0 && cmd.y == 0 && cmd.yp == 0 {
            match tree.last {
                Some(k) => k,
                None => return,
            }
        } else if cmd.yp != 0 && cmd.yp != 1 {
            (cmd.yp, cmd.x)
        } else {
            (0, cmd.y)
        };
        tree.last = Some(key);
        let Some(entry) = tree.entries.get_mut(&key) else { return };
        if entry.kind.is_none() {
            entry.kind = Some(cmd.xp);
            if cmd.xp == 0 {
                entry.file = File::create_new(&entry.dest).ok();
                tree.failed += usize::from(entry.file.is_none());
            }
        }
        let bytes = entry.decode(&cmd.payload, !cmd.more && cmd.payload.is_empty());
        tree.bytes += bytes.len() as u64;
        match (entry.kind, &mut entry.file) {
            (Some(0), Some(file)) => {
                if file.write_all(&bytes).is_err() {
                    tree.failed += 1;
                    entry.file = None;
                }
            }
            (Some(0), None) => {}
            _ => entry.buffer.extend_from_slice(&bytes),
        }
        if cmd.more || !cmd.payload.is_empty() {
            return;
        }
        // This entry is complete.
        let entry = tree.entries.remove(&key).expect("present above");
        tree.in_flight -= 1;
        tree.done += 1;
        match entry.kind {
            Some(1) => {
                let target = PathBuf::from(std::ffi::OsStr::from_bytes(&entry.buffer));
                tree.failed +=
                    usize::from(std::os::unix::fs::symlink(target, &entry.dest).is_err());
            }
            Some(0) | None => {}
            Some(handle) => {
                let names: Vec<&[u8]> =
                    entry.buffer.split(|&b| b == 0).filter(|n| !n.is_empty()).collect();
                let made = fs::create_dir(&entry.dest).is_ok();
                tree.failed += usize::from(!made);
                if made {
                    for (i, name) in names.iter().enumerate() {
                        let key = (handle, i as i32 + 1);
                        if safe(name) {
                            let dest = entry.dest.join(std::ffi::OsStr::from_bytes(name));
                            tree.entries.insert(key, Incoming::new(dest));
                            tree.pending.push_back(key);
                        }
                    }
                }
                let children = tree.pending.iter().filter(|(h, _)| *h == handle).count();
                tree.dirs.insert(handle, (entry.dest.clone(), children));
                if children == 0 {
                    tree.dirs.remove(&handle);
                    send(&mut self.out, b'r', &[(b'Y', handle)], b"", false);
                }
            }
        }
        // Close a directory once all its children have arrived.
        if key.0 != 0
            && let Some((_, left)) = tree.dirs.get_mut(&key.0)
        {
            *left = left.saturating_sub(1);
            if *left == 0 {
                tree.dirs.remove(&key.0);
                send(&mut self.out, b'r', &[(b'Y', key.0)], b"", false);
            }
        }
        self.request_more();
        self.finish_if_done();
    }

    fn finish_if_done(&mut self) {
        let Some(Dropping { tree: Some(tree), .. }) = &self.drop else { return };
        if tree.in_flight == 0 && tree.pending.is_empty() {
            let (n, failed) = (tree.done, tree.failed);
            send(&mut self.out, b'r', &[(b'o', i32::from(n == 0 || failed < n))], b"", false);
            let copied = crate::ui::fmt::count(n - failed.min(n), "item");
            self.message = Some(if failed == 0 {
                format!("Copied {copied} from the other machine")
            } else {
                format!("Copied {copied}; {failed} could not be written here")
            });
            self.drop = None;
            self.changed = true;
        }
    }
}

impl Incoming {
    fn new(dest: PathBuf) -> Self {
        Self { dest, kind: None, file: None, buffer: Vec::new(), carry: Vec::new() }
    }

    /// Decode base64 that may arrive split anywhere.
    fn decode(&mut self, piece: &[u8], last: bool) -> Vec<u8> {
        self.carry.extend_from_slice(piece);
        let whole = if last { self.carry.len() } else { self.carry.len() / 4 * 4 };
        let out = decode(&self.carry[..whole]);
        self.carry.drain(..whole);
        out
    }
}

/// `EYO_DND_LOG=/path`: every message in and out, for debugging terminals.
fn log(dir: &str, bytes: &[u8]) {
    if bytes.is_empty() {
        return;
    }
    if let Some(path) = std::env::var_os("EYO_DND_LOG")
        && let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(path)
    {
        let text = String::from_utf8_lossy(bytes).replace('\x1b', "ESC");
        let _ = writeln!(f, "{dir} {text}");
    }
}

/// Base64 with or without padding.
fn decode(data: &[u8]) -> Vec<u8> {
    const ANY: GeneralPurpose = GeneralPurpose::new(
        &STANDARD,
        GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
    );
    ANY.decode(data).unwrap_or_default()
}

/// A dropped name that cannot escape the target folder.
fn safe(name: &[u8]) -> bool {
    !name.is_empty() && name != b"." && name != b".." && !name.contains(&b'/')
}

fn read_full(file: &mut File, buf: &mut [u8]) -> io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match file.read(&mut buf[n..])? {
            0 => break,
            k => n += k,
        }
    }
    Ok(n)
}

/// One `t=k` message for a remote drag: `x` the dragged item, `X` its type
/// (0 file, 1 symlink, else a folder handle), `Y`/`y` its parent and place.
fn remote_item(out: &mut Vec<u8>, item: &Item, kind: i32, payload: &[u8]) {
    let mut keys = vec![(b'x', item.uri as i32 + 1), (b'X', kind)];
    if item.parent != 0 {
        keys.push((b'Y', item.parent));
        keys.push((b'y', item.index as i32 + 1));
    }
    send(out, b'k', &keys, payload, false);
}

/// One OSC 72 command, chunked at 4096 bytes as the protocol requires. Zero
/// values are left out, as kitty does; `encode` base64s the payload.
fn send(out: &mut Vec<u8>, t: u8, keys: &[(u8, i32)], payload: &[u8], encode: bool) {
    let mut head = format!("\x1b]72;t={}", t as char);
    for &(k, v) in keys {
        if v != 0 {
            head += &format!(":{}={v}", k as char);
        }
    }
    if payload.is_empty() {
        out.extend_from_slice(head.as_bytes());
        out.extend_from_slice(b"\x1b\\");
        return;
    }
    let encoded;
    let payload = if encode {
        encoded = STANDARD_NO_PAD.encode(payload);
        encoded.as_bytes()
    } else {
        payload
    };
    let chunks: Vec<&[u8]> = payload.chunks(4096).collect();
    for (i, chunk) in chunks.iter().enumerate() {
        let more = u8::from(i + 1 < chunks.len());
        if i == 0 {
            write!(out, "{head}:m={more};").ok();
        } else {
            write!(out, "\x1b]72;m={more};").ok();
        }
        out.extend_from_slice(chunk);
        out.extend_from_slice(b"\x1b\\");
    }
}

/// `file:///abs/path`, percent-encoded; folders end in `/`.
fn file_uri(path: &Path, dir: bool) -> String {
    let mut uri = String::from("file://");
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            uri.push(b as char);
        } else {
            uri += &format!("%{b:02X}");
        }
    }
    if dir && !uri.ends_with('/') {
        uri.push('/');
    }
    uri
}

/// Paths from a text/uri-list (or, from a plain paste, one path per line).
pub fn parse_uri_list(text: &str) -> Vec<PathBuf> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| {
            let rest = l.strip_prefix("file://")?;
            // Skip an optional host part: file://host/path.
            let path = &rest[rest.find('/')?..];
            Some(PathBuf::from(std::ffi::OsStr::from_bytes(&unescape(path))))
        })
        .collect()
}

fn unescape(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && let Some(byte) = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(byte);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    out
}

/// Paths the terminal pasted when files were dropped on it without the
/// protocol: file URIs, or shell-quoted paths separated by spaces or lines.
pub fn pasted_paths(text: &str) -> Vec<PathBuf> {
    let uris = parse_uri_list(text);
    if !uris.is_empty() {
        return uris;
    }
    let mut paths = Vec::new();
    let mut word = String::new();
    let (mut quote, mut escape, mut any) = (None, false, false);
    for c in text.chars() {
        if escape {
            word.push(c);
            escape = false;
            continue;
        }
        match (c, quote) {
            ('\\', None | Some('"')) => escape = true,
            ('\'' | '"', None) => {
                quote = Some(c);
                any = true;
            }
            (c, Some(q)) if c == q => quote = None,
            (c, None) if c.is_whitespace() => {
                if any || !word.is_empty() {
                    paths.push(PathBuf::from(std::mem::take(&mut word)));
                }
                any = false;
            }
            (c, _) => word.push(c),
        }
    }
    if any || !word.is_empty() {
        paths.push(PathBuf::from(word));
    }
    paths
}

/// The protocol's machine id: HMAC-SHA256 of /etc/machine-id, so drags
/// between machines are told apart without revealing the id.
fn machine_id() -> String {
    // `EYO_DND_MACHINE_ID` pretends to be another machine, to try remote transfers locally.
    let raw =
        std::env::var("EYO_DND_MACHINE_ID").or_else(|_| fs::read_to_string("/etc/machine-id"));
    let Ok(raw) = raw else { return String::new() };
    let mac = hmac_sha256(b"tty-dnd-protocol-machine-id", raw.trim_end().as_bytes());
    let hex: String = mac.iter().map(|b| format!("{b:02x}")).collect();
    format!("1:{hex}")
}

fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    let mut block = [0u8; 64];
    if key.len() > 64 {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let pad = |byte: u8| block.map(|b| b ^ byte);
    let inner = Sha256::new().chain_update(pad(0x36)).chain_update(message).finalize();
    Sha256::new().chain_update(pad(0x5c)).chain_update(inner).finalize().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_matches_rfc4231() {
        // RFC 4231 test case 2.
        let mac = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
        let hex: String = mac.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843");
    }

    #[test]
    fn chunks_like_kitty() {
        let mut out = Vec::new();
        send(&mut out, b'p', &[(b'x', 0), (b'o', 1)], &vec![b'a'; 4000], true);
        let text = String::from_utf8(out).unwrap();
        assert!(text.starts_with("\x1b]72;t=p:o=1:m=1;"), "zero keys are left out");
        assert!(text.contains("\x1b\\\x1b]72;m=0;"), "later chunks carry only m");
        let mut out = Vec::new();
        send(&mut out, b'P', &[(b'x', -1)], b"", false);
        assert_eq!(out, b"\x1b]72;t=P:x=-1\x1b\\");
    }

    #[test]
    fn uris_round_trip() {
        let uri = file_uri(Path::new("/tmp/a b/ü.txt"), false);
        assert_eq!(uri, "file:///tmp/a%20b/%C3%BC.txt");
        assert_eq!(
            parse_uri_list(&format!("{uri}\r\nfile://host/x/\r\n# c\r\n")),
            [PathBuf::from("/tmp/a b/ü.txt"), PathBuf::from("/x/")]
        );
    }

    #[test]
    fn reads_pasted_drops() {
        assert_eq!(
            pasted_paths("/a\\ b.png '/c d' /e"),
            [PathBuf::from("/a b.png"), PathBuf::from("/c d"), PathBuf::from("/e")]
        );
    }

    #[test]
    fn rejects_escaping_names() {
        assert!(safe(b"a.txt") && !safe(b"..") && !safe(b"a/b") && !safe(b""));
    }

    #[test]
    fn receives_a_remote_folder() {
        let dir = std::env::temp_dir().join(format!("eyo-dnd-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let marked = BTreeSet::new();
        let here = Here { at: None, marked: &marked, dir: &dir };
        let mut dnd = Dnd::default();
        let cmd = |t, x, y, xp, yp, more, payload: &str| Cmd {
            t,
            x,
            y,
            xp,
            yp,
            more,
            payload: payload.as_bytes().to_vec(),
            ..Cmd::default()
        };
        dnd.handle(cmd(b'm', 1, 1, 0, 0, false, "text/plain text/uri-list"), &here);
        dnd.handle(cmd(b'M', 1, 1, 0, 0, false, "text/plain text/uri-list"), &here);
        assert!(String::from_utf8_lossy(&dnd.take_output()).contains("t=r:x=2"));
        let list = STANDARD_NO_PAD.encode("file:///far/away/proj/\r\n");
        dnd.handle(cmd(b'r', 2, 0, 1, 0, false, &list), &here);
        dnd.handle(cmd(b'r', 2, 0, 1, 0, false, ""), &here);
        // The folder, with one file and one symlink in it.
        dnd.handle(cmd(b'r', 2, 1, 7, 0, false, &STANDARD_NO_PAD.encode("a.txt\0link")), &here);
        dnd.handle(cmd(b'r', 2, 1, 7, 0, false, ""), &here);
        dnd.handle(cmd(b'r', 1, 0, 0, 7, true, &STANDARD_NO_PAD.encode("hel")), &here);
        dnd.handle(cmd(b'r', 1, 0, 0, 7, false, &STANDARD_NO_PAD.encode("lo")), &here);
        dnd.handle(cmd(b'r', 1, 0, 0, 7, false, ""), &here);
        dnd.handle(cmd(b'r', 2, 0, 1, 7, false, &STANDARD_NO_PAD.encode("a.txt")), &here);
        dnd.handle(cmd(b'r', 2, 0, 1, 7, false, ""), &here);
        let out = String::from_utf8_lossy(&dnd.take_output()).into_owned();
        assert!(out.contains("t=r:Y=7\x1b\\"), "the folder is closed: {out:?}");
        assert!(out.contains("t=r:o=1\x1b\\"), "the drop is finished");
        assert_eq!(fs::read_to_string(dir.join("proj/a.txt")).unwrap(), "hello");
        assert_eq!(fs::read_link(dir.join("proj/link")).unwrap(), PathBuf::from("a.txt"));
        assert!(dnd.changed);
        fs::remove_dir_all(&dir).unwrap();
    }
}
