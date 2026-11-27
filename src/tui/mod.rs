mod clipboard;
mod draw;
mod images;
mod keys;
mod ops;
mod preview;
mod state;
mod tabs;

pub use ops::{clipboard, edit};

use std::collections::HashMap;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crossterm::event::{self, Event, KeyEventKind, MouseButton, MouseEvent, MouseEventKind};

use self::images::Images;
use self::keys::{Action, Edit};
use self::preview::Previews;
use self::state::{Clip, Pane, Prompt, State};
use self::tabs::Tabs;
use crate::fs::{Entry, Kind, archive};
use crate::render::highlight;
use crate::term::{self, Geometry, Resume, Screen};
use crate::ui::fmt;
use crate::view::{Ctx, summary};

pub struct Ui {
    geo: Geometry,
    images: Images,
    previews: Previews,
    summaries: HashMap<PathBuf, String>,
    per_row: usize,
    layout: Hit,
    crumbs: Vec<(u16, u16, PathBuf)>,
    tabs: Vec<(u16, u16)>,
    opening: Option<Opening>,
}

/// An archive being unpacked in the background, so a big one never freezes
/// the screen. It is entered when done, unless the user moved on.
struct Opening {
    archive: PathBuf,
    from: PathBuf,
    done: std::sync::mpsc::Receiver<io::Result<PathBuf>>,
}

impl Ui {
    /// Enter the archive once it is unpacked; true when the screen changed.
    fn opened(&mut self, state: &mut State) -> bool {
        let Some(opening) = &self.opening else { return false };
        let result = match opening.done.try_recv() {
            Ok(result) => result,
            Err(std::sync::mpsc::TryRecvError::Empty) => return false,
            Err(_) => Err(io::Error::other("unpacking stopped")),
        };
        let Opening { archive, from, .. } = self.opening.take().expect("checked above");
        if state.dir != from {
            state.message = None;
            return true;
        }
        state.message = match result.and_then(|root| state.entered(archive, root)) {
            Ok(()) => None,
            Err(e) => Some(e.to_string()),
        };
        true
    }
}

/// Where the last frame put things, for mouse hit-testing (0-based cells).
#[derive(Debug, Clone, Copy, Default)]
pub enum Hit {
    #[default]
    None,
    List {
        width: u16,
        top: u16,
        height: u16,
    },
    Grid {
        top: u16,
        left: u16,
        tile: u16,
        pitch: u16,
        tile_h: u16,
        label_h: u16,
        per_row: usize,
    },
}

impl Ui {
    fn summary(&mut self, entry: &Entry, hidden: bool) -> String {
        self.summaries.entry(entry.path.clone()).or_insert_with(|| summary(entry, hidden)).clone()
    }

    fn crumb_at(&self, row: u16, col: u16) -> Option<PathBuf> {
        (row == 0)
            .then(|| self.crumbs.iter().find(|(from, to, _)| (*from..*to).contains(&col)))
            .flatten()
            .map(|(.., path)| path.clone())
    }

    fn tab_at(&self, row: u16, col: u16) -> Option<usize> {
        (row == 0).then(|| self.tabs.iter().position(|(from, to)| (*from..*to).contains(&col)))?
    }

    fn entry_at(&self, row: u16, col: u16, scroll: usize, len: usize) -> Option<usize> {
        let index = match self.layout {
            Hit::List { width, top, height } => (col < width && (top..top + height).contains(&row))
                .then(|| scroll + usize::from(row - top)),
            Hit::Grid { top, left, tile, pitch, tile_h, label_h, per_row } => {
                let (y, x) = (row.checked_sub(top)?, col.checked_sub(left)?);
                let slot = usize::from(x / pitch);
                (x % pitch < tile && y % tile_h < label_h && slot < per_row)
                    .then(|| (scroll + usize::from(y / tile_h)) * per_row + slot)
            }
            Hit::None => None,
        }?;
        (index < len).then_some(index)
    }
}

pub fn run(
    start: &Path,
    ctx: &Ctx,
    cwd_file: Option<&Path>,
    mut resume: Option<Resume>,
) -> io::Result<()> {
    highlight::warm_up();
    let mut tabs = Tabs::new(State::open(start, ctx.all)?);
    let mut screen = Screen::enter()?;
    let mut ui = Ui {
        geo: Geometry::detect(),
        images: Images::new(),
        previews: Previews::new(),
        summaries: HashMap::new(),
        opening: None,
        per_row: 1,
        layout: Hit::None,
        crumbs: Vec::new(),
        tabs: Vec::new(),
    };

    let cd = rayon::in_place_scope(|scope| -> io::Result<bool> {
        let mut frame = Vec::with_capacity(64 << 10);
        loop {
            frame.clear();
            draw::frame(&mut frame, &mut tabs, &mut ui, ctx, scope)?;
            if let Some(resume) = &mut resume {
                let (argv, cwd) = resume_command(tabs.current());
                resume.report(&mut frame, argv, &cwd)?;
            }
            screen.out.write_all(&frame)?;
            screen.out.flush()?;

            loop {
                if event::poll(Duration::from_millis(16))? {
                    // Take every event already waiting before drawing again:
                    // a held key moves the cursor at full speed, and frames
                    // never queue up behind it.
                    let started = std::time::Instant::now();
                    loop {
                        let quit = match event::read()? {
                            Event::Key(key) if key.kind != KeyEventKind::Release => {
                                handle(key, &mut tabs, &mut ui, &mut screen)?
                            }
                            Event::Mouse(m) => mouse(m, &mut tabs, &mut ui, &mut screen)?,
                            Event::Resize(..) => {
                                settle_resize()?;
                                ui.images.hide(&mut screen.out)?;
                                ui.geo = Geometry::detect();
                                ui.previews.invalidate();
                                None
                            }
                            _ => None,
                        };
                        if let Some(cd) = quit {
                            return Ok(cd);
                        }
                        if started.elapsed() > Duration::from_millis(12)
                            || !event::poll(Duration::ZERO)?
                        {
                            break;
                        }
                    }
                    break;
                }
                let images = ui.images.collect();
                let opened = ui.opened(tabs.current());
                if ui.previews.collect() | images | opened {
                    break;
                }
            }
        }
    })?;

    if let Some(resume) = &mut resume {
        resume.clear(&mut screen.out)?;
    }
    drop(screen);
    if cd && let Some(file) = cwd_file {
        std::fs::write(file, tabs.current().dir.as_os_str().as_encoded_bytes())?;
    }
    Ok(())
}

/// `eyo open` reopened where we are now, for a terminal that restarts (OSC 7577).
fn resume_command(state: &State) -> (Vec<String>, PathBuf) {
    let dir = match state.inside() {
        Some((archive, _)) => archive.parent().unwrap_or(&state.dir),
        None => &state.dir,
    };
    let mut argv = vec![term::program(), "open".into()];
    if state.hidden {
        argv.push("-a".into());
    }
    argv.push(dir.to_string_lossy().into_owned());
    (argv, dir.to_path_buf())
}

/// A window drag sends a burst of resizes: wait for it to settle, then
/// redraw once at the final size.
fn settle_resize() -> io::Result<()> {
    while event::poll(Duration::from_millis(40))? {
        if !matches!(event::read()?, Event::Resize(..)) {
            break;
        }
    }
    Ok(())
}

/// Tap-friendly: a click selects, a click on the selection opens it (so a
/// double-click works, and so does a phone's single tap). A middle click opens
/// a folder in a new tab or closes a tab.
fn mouse(
    m: MouseEvent,
    tabs: &mut Tabs,
    ui: &mut Ui,
    screen: &mut Screen,
) -> io::Result<Option<bool>> {
    let (row, col) = (m.row, m.column);
    if let Some(i) = ui.tab_at(row, col) {
        match m.kind {
            MouseEventKind::Down(MouseButton::Left) => tabs.select(i),
            MouseEventKind::Down(MouseButton::Middle) => drop(tabs.close(i)),
            _ => {}
        }
        return Ok(None);
    }
    let state = tabs.current();
    let hit = ui.entry_at(row, col, state.scroll, state.len());
    let step = if state.pane == Pane::Grid { ui.per_row as isize } else { 3 };
    match (m.kind, hit) {
        (MouseEventKind::ScrollDown, _) => state.step(step),
        (MouseEventKind::ScrollUp, _) => state.step(-step),
        (MouseEventKind::Down(MouseButton::Left), None) => {
            if let Some(target) = ui.crumb_at(row, col) {
                state.cd(target)?;
            }
        }
        (MouseEventKind::Down(MouseButton::Left), Some(i)) if i == state.cursor => {
            activate(state, ui, screen)?;
        }
        (MouseEventKind::Down(MouseButton::Left), Some(i)) => state.cursor = i,
        (MouseEventKind::Down(MouseButton::Middle), Some(i)) => {
            state.cursor = i;
            if let Some(dir) = state.current().filter(|e| e.is_dir()).map(|e| e.path.clone()) {
                tabs.open(dir)?;
            }
        }
        (MouseEventKind::Down(MouseButton::Middle), None) => {
            if let Some(target) = ui.crumb_at(row, col) {
                tabs.open(target)?;
            }
        }
        (MouseEventKind::Down(MouseButton::Right), Some(i)) => {
            state.cursor = i;
            state.toggle_mark();
        }
        _ => return Ok(None),
    }
    tabs.current().message = None;
    Ok(None)
}

/// Enter a folder or archive, edit text, or open anything else.
fn activate(state: &mut State, ui: &mut Ui, screen: &mut Screen) -> io::Result<()> {
    let Some(entry) = state.current().cloned() else { return Ok(()) };
    let result = if entry.is_dir() {
        state.cd(entry.path)
    } else if archive::is_archive(&entry.path) {
        state.message = Some(format!("Opening {}…", entry.name));
        let (tx, done) = std::sync::mpsc::channel();
        let path = entry.path.clone();
        std::thread::spawn(move || drop(tx.send(archive::unpacked(&path))));
        ui.opening = Some(Opening { archive: entry.path, from: state.dir.clone(), done });
        Ok(())
    } else if matches!(entry.kind(), Kind::Code | Kind::Prose | Kind::Empty) {
        crate::viewer::run(screen, std::slice::from_ref(&entry))?;
        return refresh(state, ui, screen);
    } else {
        ops::open(&entry.path).map(|()| state.message = Some(format!("Opened {}", entry.name)))
    };
    if let Err(e) = result {
        state.message = Some(e.to_string());
    }
    Ok(())
}

/// Returns `Some(cd)` to quit.
fn handle(
    key: event::KeyEvent,
    tabs: &mut Tabs,
    ui: &mut Ui,
    screen: &mut Screen,
) -> io::Result<Option<bool>> {
    let state = tabs.current();
    state.message = None;
    if let Some(prompt) = state.prompt.take() {
        prompted(prompt, key, state, ui, screen)?;
        return Ok(None);
    }
    let Some(action) = keys::action(key) else { return Ok(None) };
    match action {
        Action::NewTab => {
            let dir = state
                .current()
                .filter(|e| e.is_dir())
                .map_or(state.dir.clone(), |e| e.path.clone());
            tabs.open(dir)?;
        }
        Action::CloseTab => {
            if !tabs.close(tabs.active()) {
                return Ok(Some(true));
            }
        }
        Action::NextTab => tabs.cycle(1),
        Action::PrevTab => tabs.cycle(-1),
        Action::GoTab(i) => tabs.select(i),
        _ => return act(action, tabs.current(), ui, screen),
    }
    Ok(None)
}

fn act(
    action: Action,
    state: &mut State,
    ui: &mut Ui,
    screen: &mut Screen,
) -> io::Result<Option<bool>> {
    let page = isize::try_from(ui.geo.rows.saturating_sub(3)).unwrap_or(1).max(1);
    let row = ui.per_row as isize;
    let grid = state.pane == Pane::Grid;

    match action {
        Action::Quit { cd } => return Ok(Some(cd)),
        Action::Down => state.step(if grid { row } else { 1 }),
        Action::Up => state.step(if grid { -row } else { -1 }),
        Action::Right if grid => state.step(1),
        Action::Left if grid => state.step(-1),
        Action::PageDown => state.step(page / 2),
        Action::PageUp => state.step(-page / 2),
        Action::Top => state.cursor = 0,
        Action::Bottom => state.cursor = state.len().saturating_sub(1),
        Action::Parent | Action::Left => state.up()?,
        Action::Enter | Action::Right => activate(state, ui, screen)?,
        Action::Edit => {
            if let Some(path) = state.current().filter(|e| !e.is_dir()).map(|e| e.path.clone()) {
                screen.suspend(|| ops::edit(&path))?;
                refresh(state, ui, screen)?;
            }
        }
        Action::Extract => {
            if let Some(entry) = state.current().filter(|e| archive::is_archive(&e.path)) {
                let result = archive::unpack(&entry.path, &state.dir);
                refresh(state, ui, screen)?;
                let name = result
                    .as_ref()
                    .ok()
                    .and_then(|s| s.path.file_name())
                    .map(|n| n.to_string_lossy().into_owned());
                if let Some(name) = &name {
                    state.focus(name);
                }
                report(
                    state,
                    result.map(|s| {
                        format!(
                            "Extracted {} to {}",
                            fmt::count(s.files, "file"),
                            name.unwrap_or_default()
                        )
                    }),
                );
            }
        }
        Action::Open => {
            if let Some(entry) = state.current() {
                let name = entry.name.clone();
                report(state, ops::open(&entry.path.clone()).map(|()| format!("Opened {name}")));
            }
        }
        Action::Home => {
            if let Some(home) = std::env::home_dir() {
                state.cd(home)?;
            }
        }
        Action::Hidden => {
            state.hidden = !state.hidden;
            state.arrange();
            ui.summaries.clear();
        }
        Action::View => {
            state.pane = if grid { Pane::List } else { Pane::Grid };
            state.scroll = 0;
        }
        Action::Sort => state.cycle_sort(),
        Action::Reverse => {
            state.order.reverse = !state.order.reverse;
            state.arrange();
        }
        Action::Filter => state.prompt = Some(Prompt::Filter(state.filter.clone())),
        Action::Mark => {
            state.toggle_mark();
            state.step(1);
        }
        Action::MarkAll => state.mark_all(),
        Action::Yank | Action::Cut => {
            let items = state.targets();
            let clip = if action == Action::Cut { Clip::Cut } else { Clip::Copy };
            let verb = if clip == Clip::Cut { "Cut" } else { "Copied" };
            let message = format!("{verb} {}", fmt::count(items.len(), "item"));
            report(state, clipboard::store(clip, &items).map(|()| message));
            state.marked.clear();
        }
        Action::Paste => {
            if let Some((clip, items)) = clipboard::load() {
                let result = ops::paste(clip, &items, &state.dir);
                if clip == Clip::Cut && result.is_ok() {
                    clipboard::clear();
                }
                report(state, result.map(|n| format!("Pasted {}", fmt::count(n, "item"))));
                refresh(state, ui, screen)?;
            }
        }
        Action::Rename => {
            if let Some(entry) = state.current() {
                state.prompt = Some(Prompt::Rename(entry.name.clone()));
            }
        }
        Action::Create => state.prompt = Some(Prompt::Create(String::new())),
        Action::Trash if !state.targets().is_empty() => state.prompt = Some(Prompt::Trash),
        Action::Trash => {}
        Action::CopyPath => {
            let paths: Vec<String> =
                state.targets().iter().map(|p| p.display().to_string()).collect();
            screen.out.write_all(ops::clipboard(&paths.join("\n")).as_bytes())?;
            state.message =
                Some(format!("Copied {} to the clipboard", fmt::count(paths.len(), "path")));
        }
        Action::Escape => {
            state.marked.clear();
            if !state.filter.is_empty() {
                state.filter.clear();
                state.arrange();
            }
        }
        Action::Reload => refresh(state, ui, screen)?,
        Action::NewTab
        | Action::CloseTab
        | Action::NextTab
        | Action::PrevTab
        | Action::GoTab(_) => {}
    }
    Ok(None)
}

fn prompted(
    prompt: Prompt,
    key: event::KeyEvent,
    state: &mut State,
    ui: &mut Ui,
    screen: &mut Screen,
) -> io::Result<()> {
    let Some(edit) = keys::edit(key) else {
        state.prompt = Some(prompt);
        return Ok(());
    };
    match (prompt, edit) {
        (Prompt::Trash, Edit::Insert('y' | 'Y')) => {
            let targets = state.targets();
            let n = targets.len();
            report(
                state,
                ops::trash(&targets)
                    .map(|()| format!("Moved {} to the Trash", fmt::count(n, "item")))
                    .map_err(io::Error::other),
            );
            state.marked.clear();
            refresh(state, ui, screen)?;
        }
        (Prompt::Trash, _) => {}
        (Prompt::Filter(_), Edit::Cancel) => {
            state.filter.clear();
            state.arrange();
        }
        (Prompt::Filter(_), Edit::Submit) => {}
        (Prompt::Filter(mut text), edit) => {
            match edit {
                Edit::Insert(c) => text.push(c),
                _ => drop(text.pop()),
            }
            state.filter.clone_from(&text);
            state.arrange();
            state.prompt = Some(Prompt::Filter(text));
        }
        (Prompt::Rename(_) | Prompt::Create(_), Edit::Cancel) => {}
        (Prompt::Rename(name), Edit::Submit) => {
            if let Some(path) = state.current().map(|e| e.path.clone()) {
                match ops::rename(&path, &name) {
                    Ok(_) => {
                        refresh(state, ui, screen)?;
                        state.focus(&name);
                    }
                    Err(e) => state.message = Some(e.to_string()),
                }
            }
        }
        (Prompt::Create(name), Edit::Submit) => match ops::create(&state.dir, &name) {
            Ok(_) => {
                refresh(state, ui, screen)?;
                state.focus(name.trim_end_matches('/'));
            }
            Err(e) => state.message = Some(e.to_string()),
        },
        (Prompt::Rename(mut text), edit) => {
            edit_text(&mut text, edit);
            state.prompt = Some(Prompt::Rename(text));
        }
        (Prompt::Create(mut text), edit) => {
            edit_text(&mut text, edit);
            state.prompt = Some(Prompt::Create(text));
        }
    }
    Ok(())
}

fn edit_text(text: &mut String, edit: Edit) {
    match edit {
        Edit::Insert(c) => text.push(c),
        Edit::Backspace => drop(text.pop()),
        Edit::Submit | Edit::Cancel => {}
    }
}

fn report(state: &mut State, result: io::Result<String>) {
    state.message = Some(result.unwrap_or_else(|e| e.to_string()));
}

/// Files changed on disk: re-read and drop stale pixels.
fn refresh(state: &mut State, ui: &mut Ui, screen: &mut Screen) -> io::Result<()> {
    state.reload();
    ui.summaries.clear();
    ui.previews.invalidate();
    ui.images.reset(&mut screen.out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ui(layout: Hit) -> Ui {
        Ui {
            geo: Geometry { cols: 100, rows: 30, cell_w: 10, cell_h: 20 },
            images: Images::new(),
            previews: Previews::new(),
            summaries: HashMap::new(),
            opening: None,
            per_row: 4,
            layout,
            crumbs: vec![(1, 2, PathBuf::from("/home")), (5, 9, PathBuf::from("/home/me"))],
            tabs: Vec::new(),
        }
    }

    #[test]
    fn list_clicks() {
        let ui = ui(Hit::List { width: 38, top: 1, height: 20 });
        assert_eq!(ui.entry_at(1, 5, 0, 50), Some(0));
        assert_eq!(ui.entry_at(4, 5, 10, 50), Some(13));
        assert_eq!(ui.entry_at(4, 60, 0, 50), None, "preview pane is not a row");
        assert_eq!(ui.entry_at(4, 5, 0, 2), None, "past the last entry");
        assert_eq!(ui.crumb_at(0, 6), Some(PathBuf::from("/home/me")));
        assert_eq!(ui.crumb_at(0, 3), None, "the separator is not a crumb");
        let ui = Ui { tabs: vec![(60, 70), (70, 78)], ..ui };
        assert_eq!(ui.tab_at(0, 72), Some(1));
        assert_eq!(ui.tab_at(1, 72), None, "tabs live in the header");
    }

    #[test]
    fn grid_clicks() {
        let layout =
            Hit::Grid { top: 1, left: 2, tile: 14, pitch: 17, tile_h: 10, label_h: 9, per_row: 4 };
        let ui = ui(layout);
        assert_eq!(ui.entry_at(1, 2, 0, 50), Some(0));
        assert_eq!(ui.entry_at(1, 20, 0, 50), Some(1));
        assert_eq!(ui.entry_at(11, 2, 0, 50), Some(4));
        assert_eq!(ui.entry_at(1, 17, 0, 50), None, "the gap between tiles");
        assert_eq!(ui.entry_at(11, 2, 1, 50), Some(8), "scrolled one row");
    }
}
