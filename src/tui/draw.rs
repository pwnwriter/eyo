use std::io::{self, Write};
use std::path::PathBuf;

use unicode_width::UnicodeWidthStr;

use super::images::Placement;
use super::keys::Action;
use super::preview;
use super::state::{Clip, Pane, Prompt, State};
use super::tabs::Tabs;
use super::{Hit, Tap, Ui, clipboard};
use crate::fs::{Entry, SortKey};
use crate::ui::button::{self, Look};
use crate::ui::{ansi, fmt};
use crate::view::Ctx;

const TILE: u16 = 14;
const GAP: u16 = 3;
const MIN_COLS: u16 = 30;
const MIN_ROWS: u16 = 10;
/// Narrower than this, the screen is laid out for a phone: one column,
/// compact toolbar, fewer table columns.
const NARROW: u16 = 60;
/// Rows of the phone dock: icons over labels.
const DOCK: u16 = 2;
/// The toolbar's row. Terminals that paint the edge rows' background out into
/// the window padding (Ghostty, Rex) would smear a filled button there, so
/// the first and last rows stay blank.
pub const BAR: u16 = 2;

pub fn frame<'s>(
    out: &mut Vec<u8>,
    tabs: &mut Tabs,
    ui: &mut Ui,
    ctx: &'s Ctx,
    scope: &rayon::Scope<'s>,
) -> io::Result<()> {
    let (w, h) = (ui.geo.cols, ui.geo.rows);
    let mut placements = Vec::new();
    ui.buttons.clear();
    ui.crumbs.clear();
    ui.tabs.clear();

    if w < MIN_COLS || h < MIN_ROWS {
        ui.layout = Hit::None;
        let message = "make the window a little bigger";
        let (row, col) = (h / 2 + 1, (w.saturating_sub(message.len() as u16) / 2).max(1));
        out.extend_from_slice(b"\x1b[?2026h\x1b[H\x1b[2J");
        ui.images.hide(out)?;
        write!(out, "\x1b[{row};{col}H{}{message}{}\x1b[?2026l", ansi::subtle(), ansi::RESET)?;
        return Ok(());
    }

    // Erase line by line: clearing the whole screen also wipes images in some
    // terminals, and the ones that did not move should stay.
    out.extend_from_slice(b"\x1b[?2026h");
    for row in 1..=h {
        write!(out, "\x1b[{row};1H\x1b[2K")?;
    }
    // A blank first row, then the toolbar and the tabs when there are several;
    // the status or action bar sits above a blank last row; the view gets the rest.
    let top = BAR + if tabs.len() > 1 { 2 } else { 1 };
    // On a phone the buttons live in a dock at the bottom, under the thumb and
    // away from the top edge, which the system keeps for its own gestures.
    let dock = if w < NARROW { DOCK } else { 0 };
    let foot = dock.max(1);
    let body = h.saturating_sub(top + foot);
    if tabs.len() > 1 {
        tab_bar(out, tabs, ui, w)?;
    }
    let state = tabs.current();
    ui.motion.observe(state);
    toolbar(out, state, ui, w)?;
    match state.pane {
        Pane::Icons => grid(out, state, ui, ctx, scope, top, body, &mut placements)?,
        Pane::List => table(out, state, ui, ctx, scope, top, body, &mut placements)?,
        Pane::Columns => columns(out, state, ui, ctx, scope, top, body, &mut placements)?,
        Pane::Gallery => gallery(out, state, ui, ctx, scope, top, body, &mut placements)?,
    }
    bottom(out, state, ui, w, h - foot)?;
    if dock > 0 {
        dock_bar(out, state, ui, w, h)?;
    }

    ui.images.show(out, &ctx.thumbs, &placements)?;
    out.extend_from_slice(b"\x1b[?2026l");
    Ok(())
}

/// A clickable label at a 1-based cell, lit up under the pointer; returns
/// its width.
fn button(
    out: &mut impl Write,
    ui: &mut Ui,
    (row, col): (u16, u16),
    label: &str,
    look: Look,
    tap: Tap,
) -> io::Result<u16> {
    let width = label.width() as u16;
    let style = button::style(look, button::over(ui.hover, row - 1, col - 1, col - 1 + width));
    write!(out, "\x1b[{row};{col}H{style}{label}{}", ansi::RESET)?;
    ui.buttons.push((row - 1, col - 1, col - 1 + width, tap));
    Ok(width)
}

/// Finder's toolbar: back and forward, where we are, then the view switcher,
/// sort, search and select. On a phone only the path stays up here; the
/// buttons move to the dock.
fn toolbar(out: &mut impl Write, state: &State, ui: &mut Ui, w: u16) -> io::Result<()> {
    if w < NARROW {
        return path(out, state, ui, (2, w.saturating_sub(1)));
    }
    let mut col = 1;
    for (label, back) in [(" ‹ ", true), (" › ", false)] {
        let look = if state.can_go(back) { Look::Quiet } else { Look::Off };
        let tap = if back { Tap::Back } else { Tap::Forward };
        col += button(out, ui, (BAR, col), label, look, tap)?;
    }

    // The right-hand cluster, measured first so the path gets what is left.
    // The views are one filled bar, like Finder's segmented control, with
    // the current one lit. Sort and search say what they do when there's room.
    let roomy = w >= 100;
    let mut right: Vec<(String, Look, Tap, u16)> = Pane::ALL
        .into_iter()
        .map(|pane| {
            let look = if pane == state.pane { Look::On } else { Look::Plain };
            // Words when there's room: the icons are tiny in most fonts.
            let label = if w >= 120 { pane.name() } else { pane.icon() };
            (format!(" {label} "), look, Tap::View(pane), 0)
        })
        .collect();
    if let Some(last) = right.last_mut() {
        last.3 = 2;
    }
    let sort = match state.order.key {
        SortKey::Name => "Name",
        SortKey::Time => "Date",
        SortKey::Size => "Size",
        SortKey::Ext => "Kind",
    };
    let (sort, search) =
        if roomy { (format!(" ⇅ {sort} "), " ⌕ Search ") } else { (" ⇅ ".into(), " ⌕ ") };
    right.push((sort, Look::Quiet, Tap::Act(Action::Sort), 1));
    right.push((search.into(), Look::Quiet, Tap::Act(Action::Filter), 1));
    let (select, look) =
        if ui.selecting { (" Done ", Look::On) } else { (" Select ", Look::Plain) };
    right.push((select.into(), look, Tap::Select, 0));
    let right_w: u16 = right.iter().map(|(l, .., gap)| l.width() as u16 + gap).sum();
    let start = w.saturating_sub(right_w);
    let mut x = start;
    for (label, look, tap, gap) in right {
        x += button(out, ui, (BAR, x), &label, look, tap)? + gap;
    }
    path(out, state, ui, (col + 1, start.saturating_sub(1)))
}

/// The phone dock: six equal buttons across the bottom, an icon over a label,
/// each answering a tap anywhere in its two rows.
fn dock_bar(out: &mut impl Write, state: &State, ui: &mut Ui, w: u16, h: u16) -> io::Result<()> {
    let (bold, subtle, accent, reset) = (ansi::BOLD, ansi::subtle(), ansi::accent(), ansi::RESET);
    let sort = match state.order.key {
        SortKey::Name => "Name",
        SortKey::Time => "Date",
        SortKey::Size => "Size",
        SortKey::Ext => "Kind",
    };
    let pane = state.pane;
    let (select_icon, select_label) =
        if ui.selecting { ("✓", "Done") } else { ("☐", "Select") };
    let items = [
        ("‹", ("Back", "Back"), Tap::Back, state.can_go(true), false),
        ("›", ("Forward", "Fwd"), Tap::Forward, state.can_go(false), false),
        (pane.icon(), (pane.name(), "View"), Tap::View(pane.next()), true, false),
        ("⇅", (sort, sort), Tap::Act(Action::Sort), true, false),
        ("⌕", ("Search", "Find"), Tap::Act(Action::Filter), true, false),
        (select_icon, (select_label, select_label), Tap::Select, true, ui.selecting),
    ];
    let band = ansi::stripe().unwrap_or_default();
    let selection = ansi::selection();
    let (icon_row, label_row) = (h - 1, h);
    for row in [icon_row, label_row] {
        write!(out, "\x1b[{row};1H{band}{:width$}{reset}", "", width = usize::from(w))?;
    }
    let n = items.len() as u16;
    for (i, (icon, label, tap, enabled, on)) in items.into_iter().enumerate() {
        let i = i as u16;
        let (from, to) = (i * w / n, (i + 1) * w / n);
        let width = usize::from(to - from);
        let hot = button::over(ui.hover, icon_row - 1, from, to)
            || button::over(ui.hover, label_row - 1, from, to);
        let lit;
        let bg = if enabled && hot {
            lit = button::style(if on { Look::On } else { Look::Plain }, true);
            lit.as_str()
        } else if on {
            selection.as_str()
        } else {
            band.as_str()
        };
        let fg = match (enabled, on) {
            (false, _) => subtle.clone(),
            (true, true) => format!("{bold}{accent}"),
            (true, false) => bold.to_owned(),
        };
        // The full word when it fits with a space to spare, else the short one.
        let (long, short) = label;
        let label = if long.width() < width { long } else { short };
        let label = fmt::ellipsize(label, width.saturating_sub(1));
        for (row, text, style) in [(icon_row, icon, &fg), (label_row, label.as_str(), &subtle)] {
            let pad = width.saturating_sub(text.width());
            let (l, r) = (pad / 2, pad - pad / 2);
            write!(
                out,
                "\x1b[{row};{}H{bg}{:l$}{style}{text}{reset}{bg}{:r$}{reset}",
                from + 1,
                "",
                ""
            )?;
            ui.buttons.push((row - 1, from, to, tap.clone()));
        }
    }
    Ok(())
}

/// Where we are, on row 1 between two columns: the clickable path, clipped
/// from the left, then the item count and the filter.
fn path(
    out: &mut impl Write,
    state: &State,
    ui: &mut Ui,
    (from, to): (u16, u16),
) -> io::Result<()> {
    let (bold, subtle, accent, reset) = (ansi::BOLD, ansi::subtle(), ansi::accent(), ansi::RESET);
    let filter = match &state.prompt {
        Some(Prompt::Filter(f)) => format!("  {accent}/{f}{reset}"),
        _ if !state.filter.is_empty() => format!("  {accent}/{}{reset}", state.filter),
        _ => String::new(),
    };
    let count = if ui.geo.cols < NARROW { String::new() } else { fmt::count(state.len(), "item") };
    let room = usize::from(to.saturating_sub(from + 1))
        .saturating_sub(count.width() + 2 + fmt::visible_width(&filter));
    let mut crumbs = crumbs(state);
    let width = |c: &[(String, PathBuf)]| c.iter().map(|(l, _)| l.width() + 3).sum::<usize>();
    let clipped = width(&crumbs) > room;
    while crumbs.len() > 1 && width(&crumbs) + 2 > room {
        crumbs.remove(0);
    }
    let mut col = from;
    write!(out, "\x1b[{BAR};{col}H")?;
    if clipped {
        write!(out, "{subtle}… {reset}")?;
        col += 2;
    }
    let last = crumbs.len().saturating_sub(1);
    for (i, (label, path)) in crumbs.into_iter().enumerate() {
        let label = fmt::ellipsize(&label, room.saturating_sub(2).max(4));
        let end = col + label.width() as u16;
        let hot = button::over(ui.hover, BAR - 1, col - 1, end - 1);
        let style = match (hot, i == last) {
            (true, _) => format!("\x1b[4m{accent}{bold}"),
            (false, true) => bold.to_owned(),
            (false, false) => String::new(),
        };
        write!(out, "{style}{label}{reset}")?;
        ui.crumbs.push((col - 1, end - 1, path));
        col = end;
        if i < last {
            write!(out, "{subtle} › {reset}")?;
            col += 3;
        }
    }
    if !count.is_empty() {
        write!(out, "  {subtle}{count}{reset}")?;
    }
    write!(out, "{filter}")
}

/// Tabs share the second row evenly, so each is an easy target.
fn tab_bar(out: &mut impl Write, tabs: &Tabs, ui: &mut Ui, w: u16) -> io::Result<()> {
    let (bold, subtle, reset) = (ansi::BOLD, ansi::subtle(), ansi::RESET);
    let labels = tabs.labels();
    let each = (w.saturating_sub(2) / labels.len() as u16).max(4);
    ui.tab_row = BAR;
    for (i, label) in labels.iter().enumerate() {
        let x = 2 + i as u16 * each;
        let text = fmt::ellipsize(&format!("{} {label}", i + 1), usize::from(each - 2));
        let pad = usize::from(each).saturating_sub(text.width());
        let (lpad, rpad) = (pad / 2, pad - pad / 2);
        let style = if i == tabs.active() {
            format!("{}{bold}", ansi::selection())
        } else {
            subtle.clone()
        };
        write!(out, "\x1b[{};{x}H{style}{:lpad$}{text}{:rpad$}{reset}", BAR + 1, "", "")?;
        ui.tabs.push((x - 1, x - 1 + each));
    }
    Ok(())
}
fn crumbs(state: &State) -> Vec<(String, PathBuf)> {
    let (outer, inner) = match state.inside() {
        Some((archive, inner)) => (archive.parent().unwrap_or(&state.dir), Some((archive, inner))),
        None => (state.dir.as_path(), None),
    };
    let home = std::env::home_dir();
    let mut out = Vec::new();
    let mut path = PathBuf::new();
    for part in outer.components() {
        path.push(part);
        if home.as_deref() == Some(path.as_path()) {
            out = vec![("~".to_owned(), path.clone())];
        } else {
            let label = part.as_os_str().to_string_lossy();
            out.push((if label == "/" { "/".into() } else { label.into_owned() }, path.clone()));
        }
    }
    if let Some((archive, inner)) = inner
        && let Some((_, root)) = state.archives.last()
    {
        let name = archive.file_name().unwrap_or_default().to_string_lossy();
        out.push((format!("{name} ⊞"), root.clone()));
        let mut path = root.clone();
        for part in inner.components() {
            path.push(part);
            out.push((part.as_os_str().to_string_lossy().into_owned(), path.clone()));
        }
    }
    out
}

/// One row of a file list: the mark, the icon, the name and, flush right,
/// `right` (already styled). `bg` is re-applied after every reset.
#[allow(clippy::too_many_arguments)]
fn entry_row<'s>(
    out: &mut impl Write,
    state: &State,
    ui: &mut Ui,
    ctx: &'s Ctx,
    scope: &rayon::Scope<'s>,
    (entry, i): (&Entry, usize),
    (row, x, width): (u16, u16, u16),
    bg: &str,
    right: &str,
    placements: &mut Vec<Placement>,
) -> io::Result<()> {
    // A folder just opened shows its rows one after another.
    if !ui.motion.cascade.shows(i.saturating_sub(state.scroll)) {
        return Ok(());
    }
    // A folder under a drag that would receive the drop lights up.
    let target = ui.dnd.hover.as_ref() == Some(&entry.path);
    let selection = ansi::selection();
    let t = crate::ui::theme::get();
    let (born, trail) = (ui.motion.glow(&entry.path), ui.motion.trail.glow(i));
    let glow;
    let bg = if i == state.cursor || target {
        selection.as_str()
    } else if born > 0.0 {
        glow = ansi::tint(t.green, 0.40 * born);
        glow.as_str()
    } else if trail > 0.0 {
        glow = ansi::tint(t.blue, 0.22 * trail);
        glow.as_str()
    } else {
        bg
    };
    let mark = if target {
        format!("{}{}⇣", ansi::BOLD, ansi::accent())
    } else if state.marked.contains(&entry.path) {
        format!("{}▌", ansi::accent())
    } else if ui.selecting {
        format!("{}·", ansi::subtle())
    } else {
        " ".into()
    };
    let right_w = fmt::visible_width(right);
    let name = fmt::ellipsize(&entry.name, usize::from(width).saturating_sub(6 + right_w));
    let gap = usize::from(width).saturating_sub(4 + name.width() + right_w + 1);
    let reset = ansi::RESET;
    let right = right.replace(reset, &format!("{reset}{bg}"));
    write!(
        out,
        "\x1b[{row};{x}H{bg}{mark}{reset}{bg}   {}{name}{reset}{bg}{:gap$}{right} {reset}",
        fmt::name_style(entry),
        ""
    )?;
    if let Some(key) = ui.images.want(scope, &ctx.thumbs, entry, ui.geo.px(2, 1)) {
        placements.push(Placement { key, row, col: x + 1, cols: 2, rows: 1 });
    }
    Ok(())
}

/// Finder's column view: the parent folder, this folder, and a preview.
/// The parent goes first as the screen narrows, then the preview.
#[allow(clippy::too_many_arguments)]
fn columns<'s>(
    out: &mut impl Write,
    state: &mut State,
    ui: &mut Ui,
    ctx: &'s Ctx,
    scope: &rayon::Scope<'s>,
    top: u16,
    body: u16,
    placements: &mut Vec<Placement>,
) -> io::Result<()> {
    let w = ui.geo.cols;
    let at_root = state.archives.last().is_some_and(|(_, root)| *root == state.dir);
    let parent = state.dir.parent().filter(|_| w >= 100 && !at_root).map(PathBuf::from);
    let mut x = 1;
    if let Some(parent) = parent {
        let pw = (w * 18 / 100).clamp(16, 28);
        parent_column(out, state, ui, &parent, (top, body, pw))?;
        x = pw + 2;
    }
    let preview_shown = w >= NARROW;
    let width = if preview_shown {
        let share = if x > 1 { u32::from(w) * 30 / 100 } else { u32::from(w) * 38 / 100 };
        (share as u16).clamp(28, 64).min(w - x)
    } else {
        w - x + 1
    };
    ui.layout = Hit::List { left: x - 1, width, top: top - 1, height: body };
    state.follow(state.cursor, body.into());
    let state = &*state;
    for (i, entry) in state.entries().enumerate().skip(state.scroll).take(body.into()) {
        let row = top + (i - state.scroll) as u16;
        let summary = ui.summary(entry, state.hidden);
        let right = format!("{}{summary}{}", ansi::subtle(), ansi::RESET);
        entry_row(out, state, ui, ctx, scope, (entry, i), (row, x, width), "", &right, placements)?;
    }
    if ui.dnd.hover.as_deref() == Some(state.dir.as_path()) {
        drop_card(out, state, (x, width), (top, body))?;
    }
    if !preview_shown {
        return Ok(());
    }
    let sep = x + width;
    for row in top..top + body {
        write!(out, "\x1b[{row};{sep}H{}│{}", ansi::DIM, ansi::RESET)?;
    }
    let px = sep + 2;
    preview(out, state, ui, ctx, scope, (px, top, w.saturating_sub(px), body), placements)
}

/// The folder we came from, with this one highlighted; its folders are taps.
fn parent_column(
    out: &mut impl Write,
    state: &State,
    ui: &mut Ui,
    parent: &std::path::Path,
    (top, body, width): (u16, u16, u16),
) -> io::Result<()> {
    let fresh =
        ui.parent.as_ref().is_some_and(|(p, hidden, _)| p == parent && *hidden == state.hidden);
    if !fresh {
        let mut entries = crate::fs::list(parent, true).unwrap_or_default();
        entries.retain(|e| state.hidden || !e.is_hidden());
        state.order.sort(&mut entries);
        ui.parent = Some((parent.to_path_buf(), state.hidden, entries));
    }
    let Some((_, _, entries)) = ui.parent.take() else { return Ok(()) };
    let here = entries.iter().position(|e| e.path == state.dir).unwrap_or(0);
    let first =
        here.saturating_sub(usize::from(body) / 2).min(entries.len().saturating_sub(body.into()));
    let (subtle, reset) = (ansi::subtle(), ansi::RESET);
    for (i, entry) in entries.iter().enumerate().skip(first).take(body.into()) {
        let row = top + (i - first) as u16;
        let is_dir = entry.is_dir();
        let name = fmt::ellipsize(&entry.name, usize::from(width).saturating_sub(4));
        let pad = usize::from(width).saturating_sub(name.width() + 3);
        let (bg, style) = if i == here {
            (ansi::selection(), ansi::BOLD.to_owned())
        } else if is_dir {
            (String::new(), fmt::name_style(entry))
        } else {
            (String::new(), subtle.clone())
        };
        let chevron = if is_dir { "›" } else { " " };
        write!(
            out,
            "\x1b[{row};1H{bg} {style}{name}{reset}{bg}{:pad$}{subtle}{chevron}{reset}{bg} {reset}",
            ""
        )?;
        if is_dir {
            ui.buttons.push((row - 1, 0, width, Tap::Go(entry.path.clone())));
        }
    }
    for row in top..top + body {
        write!(out, "\x1b[{row};{}H{}│{}", width + 1, ansi::DIM, ansi::RESET)?;
    }
    ui.parent = Some((parent.to_path_buf(), state.hidden, entries));
    Ok(())
}

/// Finder's list view: a table whose column headers sort it. On a phone
/// only the name and size are left.
#[allow(clippy::too_many_arguments)]
fn table<'s>(
    out: &mut impl Write,
    state: &mut State,
    ui: &mut Ui,
    ctx: &'s Ctx,
    scope: &rayon::Scope<'s>,
    top: u16,
    body: u16,
    placements: &mut Vec<Placement>,
) -> io::Result<()> {
    const DATE: usize = 20;
    const SIZE: usize = 11;
    const KIND: usize = 18;
    let w = ui.geo.cols;
    let (show_date, show_kind) = (w >= NARROW, w >= 90);
    let (bold, subtle, accent, reset) = (ansi::BOLD, ansi::subtle(), ansi::accent(), ansi::RESET);

    // The header: each title sorts by its column; again reverses.
    let arrow = if state.order.reverse { " ↑" } else { " ↓" };
    let title = |key: SortKey, name: &str| {
        let on = state.order.key == key;
        let text = format!("{name}{}", if on { arrow } else { "" });
        let style = if on { format!("{bold}{accent}") } else { format!("{bold}{subtle}") };
        (text, style)
    };
    let mut columns = Vec::new();
    let mut x = w.saturating_sub(1);
    if show_kind {
        x -= KIND as u16;
        columns.push((x, KIND, SortKey::Ext, "Kind"));
    }
    x -= SIZE as u16;
    columns.push((x, SIZE, SortKey::Size, "Size"));
    if show_date {
        x -= DATE as u16;
        columns.push((x, DATE, SortKey::Time, "Date Modified"));
    }
    let name_w = x.saturating_sub(1);
    columns.push((1, usize::from(name_w), SortKey::Name, "Name"));
    for &(cx, cw, key, name) in &columns {
        let (text, style) = title(key, name);
        let (label, col) = if key == SortKey::Size {
            // Sizes are flush right, and so is their title.
            let label = format!("{text:>width$}", width = cw - 2);
            (label, cx)
        } else if key == SortKey::Name {
            (format!("    {text}"), cx)
        } else {
            (text, cx)
        };
        // The whole column header is the target, not just its words, and
        // lights up under the pointer.
        let (from, to) = (col - 1, col - 1 + cw as u16);
        let hot = button::over(ui.hover, top - 1, from, to);
        let fill = if hot { button::style(Look::Quiet, true) } else { String::new() };
        let label = format!("{label:<width$}", width = cw.saturating_sub(1));
        write!(out, "\x1b[{top};{col}H{fill}{style}{label}{}", ansi::RESET)?;
        ui.buttons.push((top - 1, from, to, Tap::Sort(key)));
    }

    let rows = body.saturating_sub(1);
    ui.layout = Hit::List { left: 0, width: w, top, height: rows };
    state.follow(state.cursor, rows.into());
    let stripe = ansi::stripe().unwrap_or_default();
    let state = &*state;
    for (i, entry) in state.entries().enumerate().skip(state.scroll).take(rows.into()) {
        let row = top + 1 + (i - state.scroll) as u16;
        let mut right = String::new();
        if show_date {
            right += &format!(
                "{subtle}{:<DATE$}",
                fmt::ellipsize(&fmt::date(entry.modified()), DATE - 1)
            );
        }
        let size =
            if entry.is_dir() { ui.summary(entry, state.hidden) } else { fmt::size(entry.len()) };
        right +=
            &format!("{subtle}{:>width$}  ", fmt::ellipsize(&size, SIZE - 1), width = SIZE - 2);
        if show_kind {
            right += &format!("{subtle}{:<KIND$}", fmt::ellipsize(&entry.kind_name(), KIND - 1));
        }
        right += reset;
        let bg = if (i - state.scroll) % 2 == 1 { stripe.as_str() } else { "" };
        entry_row(out, state, ui, ctx, scope, (entry, i), (row, 1, w - 1), bg, &right, placements)?;
    }
    if ui.dnd.hover.as_deref() == Some(state.dir.as_path()) {
        drop_card(out, state, (1, w), (top + 1, rows))?;
    }
    Ok(())
}

/// Finder's gallery: the selection large, with its details, over a strip
/// of thumbnails to flick through.
#[allow(clippy::too_many_arguments)]
fn gallery<'s>(
    out: &mut impl Write,
    state: &mut State,
    ui: &mut Ui,
    ctx: &'s Ctx,
    scope: &rayon::Scope<'s>,
    top: u16,
    body: u16,
    placements: &mut Vec<Placement>,
) -> io::Result<()> {
    let w = ui.geo.cols;
    let tile: u16 = if w >= 80 { 12 } else { 9 };
    let pitch = tile + 1;
    let img_rows = ui.geo.rows_for(tile, 0.75).clamp(2, if body >= 24 { 5 } else { 3 });
    let strip_h = img_rows + 1;
    let len = state.len();
    let count = usize::from(w.saturating_sub(1) / pitch).clamp(1, len.max(1));
    let first = state.cursor.saturating_sub(count / 2).min(len.saturating_sub(count));
    let strip_top = top + body.saturating_sub(strip_h);
    let left = (w + 1).saturating_sub(count as u16 * pitch) / 2 + 1;
    ui.layout =
        Hit::Strip { top: strip_top - 1, left: left - 1, tile, pitch, rows: strip_h, first, count };
    state.scroll = first;

    let px = ui.geo.px(tile, img_rows);
    let selection = ansi::selection();
    let (subtle, reset) = (ansi::subtle(), ansi::RESET);
    for (slot, entry) in
        state.entries().enumerate().skip(first).take(count).map(|(i, e)| (i - first, e))
    {
        let col = left + slot as u16 * pitch;
        if let Some(key) = ui.images.want(scope, &ctx.thumbs, entry, px) {
            placements.push(Placement { key, row: strip_top, col, cols: tile, rows: img_rows });
        }
        let i = first + slot;
        let marked = if state.marked.contains(&entry.path) { "● " } else { "" };
        let label = fmt::ellipsize(&format!("{marked}{}", entry.name), usize::from(tile));
        let pad = usize::from(tile).saturating_sub(label.width());
        let (lpad, rpad) = (pad / 2, pad - pad / 2);
        let style =
            if i == state.cursor { format!("{selection}{}", ansi::BOLD) } else { subtle.clone() };
        write!(
            out,
            "\x1b[{};{col}H{style}{:lpad$}{label}{:rpad$}{reset}",
            strip_top + img_rows,
            "",
            ""
        )?;
    }
    if state.current().is_none() {
        let y = top + body / 3;
        return write!(out, "\x1b[{y};{}H{subtle}empty folder{reset}", w.saturating_sub(12) / 2);
    }
    let height = strip_top.saturating_sub(top + 1);
    // Details read best at a book's width, centred, however wide the window.
    let width = w.saturating_sub(4).min(80);
    let x = (w - width) / 2 + 1;
    preview(out, state, ui, ctx, scope, (x, top, width, height), placements)
}

/// A card over the list while files hover above it: where they will land.
fn drop_card(
    out: &mut impl Write,
    state: &State,
    (x0, width): (u16, u16),
    (top, body): (u16, u16),
) -> io::Result<()> {
    let name =
        state.dir.file_name().map_or_else(|| "/".into(), |n| n.to_string_lossy().into_owned());
    let label = format!(
        "⇣  Drop to copy into {}",
        fmt::ellipsize(&name, usize::from(width).saturating_sub(26))
    );
    let inner = (label.width() as u16 + 4).min(width.saturating_sub(2));
    let x = x0 + (width.saturating_sub(inner + 2)) / 2;
    let y = top + body.saturating_sub(5) / 2;
    let (accent, bg, bold, reset) = (ansi::accent(), ansi::selection(), ansi::BOLD, ansi::RESET);
    let rule = "─".repeat(usize::from(inner));
    let pad = usize::from(inner).saturating_sub(label.width() + 2);
    let blank = " ".repeat(usize::from(inner));
    write!(out, "\x1b[{y};{x}H{bg}{accent}╭{rule}╮{reset}")?;
    write!(out, "\x1b[{};{x}H{bg}{accent}│{blank}│{reset}", y + 1)?;
    write!(
        out,
        "\x1b[{};{x}H{bg}{accent}│  {bold}{label}{reset}{bg}{:pad$}{accent}│{reset}",
        y + 2,
        ""
    )?;
    write!(out, "\x1b[{};{x}H{bg}{accent}│{blank}│{reset}", y + 3)?;
    write!(out, "\x1b[{};{x}H{bg}{accent}╰{rule}╯{reset}", y + 4)
}

#[allow(clippy::too_many_arguments)]
fn grid<'s>(
    out: &mut impl Write,
    state: &mut State,
    ui: &mut Ui,
    ctx: &'s Ctx,
    scope: &rayon::Scope<'s>,
    top: u16,
    body: u16,
    placements: &mut Vec<Placement>,
) -> io::Result<()> {
    let geo = ui.geo;
    // Smaller tiles on a phone, so two or three fit across.
    let (tile, gap) = if geo.cols < NARROW { (10, 2) } else { (TILE, GAP) };
    let img_rows = geo.rows_for(tile, 0.82).max(2);
    let tile_h = img_rows + 3;
    let per_row = usize::from(((geo.cols.saturating_sub(2) + gap) / (tile + gap)).max(1));
    let visible_rows = usize::from((body / tile_h).max(1));
    ui.per_row = per_row;
    ui.layout = Hit::Grid {
        top: top - 1,
        left: 2,
        tile,
        pitch: tile + gap,
        tile_h,
        label_h: img_rows + 2,
        per_row,
    };
    state.follow(state.cursor / per_row, visible_rows);

    let px = geo.px(tile, img_rows);
    let selection = ansi::selection();
    let first = state.scroll * per_row;
    for (i, entry) in state.entries().enumerate().skip(first).take(visible_rows * per_row) {
        let slot = i - first;
        let row = top + (slot / per_row) as u16 * tile_h;
        let col = 3 + (slot % per_row) as u16 * (tile + gap);
        if let Some(key) = ui.images.want(scope, &ctx.thumbs, entry, px) {
            placements.push(Placement { key, row, col, cols: tile, rows: img_rows });
        }

        let marked = state.marked.contains(&entry.path);
        let label = format!("{}{}", if marked { "● " } else { "" }, entry.name);
        let label = fmt::ellipsize(&label, tile.into());
        let pad = usize::from(tile).saturating_sub(label.width());
        let (lpad, rpad) = (pad / 2, pad - pad / 2);
        let bg = if i == state.cursor { selection.as_str() } else { "" };
        write!(
            out,
            "\x1b[{};{col}H{bg}{:lpad$}{}{label}{}{bg}{:rpad$}{}",
            row + img_rows,
            "",
            fmt::name_style(entry),
            ansi::RESET,
            "",
            ansi::RESET
        )?;
        let summary = fmt::ellipsize(&ui.summary(entry, state.hidden), tile.into());
        let indent = usize::from(tile).saturating_sub(summary.width()) / 2;
        write!(
            out,
            "\x1b[{};{}H{}{summary}{}",
            row + img_rows + 1,
            usize::from(col) + indent,
            ansi::subtle(),
            ansi::RESET
        )?;
    }
    Ok(())
}

fn preview<'s>(
    out: &mut impl Write,
    state: &State,
    ui: &mut Ui,
    ctx: &'s Ctx,
    scope: &rayon::Scope<'s>,
    (x, y, width, height): (u16, u16, u16, u16),
    placements: &mut Vec<Placement>,
) -> io::Result<()> {
    if width < 8 || height < 2 {
        return Ok(());
    }
    let Some(entry) = state.current() else {
        return write!(out, "\x1b[{y};{x}H{}nothing here{}", ansi::subtle(), ansi::RESET);
    };
    let hero = preview::hero_rows(height);
    let thumb_px = ui.geo.px(width, hero);

    // Build the neighbours too, so the next step of the cursor is instant.
    for i in [state.cursor + 1, state.cursor.wrapping_sub(1), state.cursor + 2] {
        if let Some(next) = state.entries().nth(i) {
            ui.previews.want(scope, next, width, height, state.hidden);
            if !preview::is_textual(next) {
                ui.images.want(scope, &ctx.thumbs, next, thumb_px);
            }
        }
    }

    let Some(found) = ui.previews.want(scope, entry, width, height, state.hidden) else {
        // Still building: the name and kind, which are already known.
        let summary = ui.summary(entry, state.hidden);
        let lines = [
            format!("{}{}{}{}", ansi::BOLD, fmt::name_style(entry), entry.name, ansi::RESET),
            format!("{}{} · {summary}{}", ansi::subtle(), entry.kind_name(), ansi::RESET),
        ];
        return centered(out, &lines, x, y + 1, width);
    };

    // The top: a thumbnail, or a card with the code or the folder's contents.
    let textual = preview::is_textual(entry);
    // Two title rows, a gap, "Information" and the rows; just the titles if cramped.
    let table_rows = found.fields.len() as u16 + 2;
    let info_rows = if height >= table_rows + 14 { table_rows + 2 } else { 2 };
    let top = if textual {
        let room = height.saturating_sub(info_rows + 1).max(3);
        let lines = found.body.len().min(usize::from(room - 2)) as u16;
        card(out, &found.body[..usize::from(lines)], x, y, width)?;
        lines + 2
    } else {
        if let Some(key) = ui.images.want(scope, &ctx.thumbs, entry, thumb_px) {
            placements.push(Placement { key, row: y, col: x, cols: width, rows: hero });
        }
        hero
    };

    // Below: the name and kind centred under it, then Information.
    let mut row = y + top + 1;
    centered(out, &found.titles, x, row, width)?;
    if info_rows <= 2 {
        return Ok(());
    }
    row += 3;
    let (bold, subtle, reset) = (ansi::BOLD, ansi::subtle(), ansi::RESET);
    write!(out, "\x1b[{row};{x}H{bold}Information{reset}")?;
    // Finder's layout: the label on the left, the value flush right.
    for (label, value) in &found.fields {
        row += 1;
        if row >= y + height {
            break;
        }
        let room = usize::from(width).saturating_sub(label.len() + 2);
        let value = fmt::ellipsize(value, room);
        let col = x + width.saturating_sub(value.width() as u16);
        write!(out, "\x1b[{row};{x}H{subtle}{label}{reset}\x1b[{row};{col}H{value}")?;
    }
    Ok(())
}

/// Lines centred in a column `width` wide.
fn centered(out: &mut impl Write, lines: &[String], x: u16, y: u16, width: u16) -> io::Result<()> {
    for (i, line) in lines.iter().enumerate() {
        let w = fmt::visible_width(line) as u16;
        let col = x + width.saturating_sub(w) / 2;
        write!(out, "\x1b[{};{col}H{line}{}", y + i as u16, ansi::RESET)?;
    }
    Ok(())
}

/// A rounded card around `lines`, like a document page in Finder's preview.
fn card(out: &mut impl Write, lines: &[String], x: u16, y: u16, width: u16) -> io::Result<()> {
    let (muted, reset) = (ansi::fg(crate::ui::theme::get().muted), ansi::RESET);
    let rule = "─".repeat(usize::from(width.saturating_sub(2)));
    let right = x + width.saturating_sub(1);
    write!(out, "\x1b[{y};{x}H{muted}╭{rule}╮{reset}")?;
    for (i, line) in lines.iter().enumerate() {
        let row = y + 1 + i as u16;
        write!(
            out,
            "\x1b[{row};{x}H{muted}│{reset} {line}{reset}\x1b[{row};{right}H{muted}│{reset}"
        )?;
    }
    let bottom = y + 1 + lines.len() as u16;
    write!(out, "\x1b[{bottom};{x}H{muted}╰{rule}╯{reset}")
}

/// The last row: a prompt, a message, the actions for a selection, or the
/// status of the item under the cursor.
fn bottom(out: &mut impl Write, state: &State, ui: &mut Ui, w: u16, h: u16) -> io::Result<()> {
    let (subtle, accent, reset) = (ansi::subtle(), ansi::accent(), ansi::RESET);
    write!(out, "\x1b[{h};2H")?;
    match &state.prompt {
        Some(Prompt::Filter(text)) => return write!(out, "{accent}/{reset}{text}█"),
        Some(Prompt::Rename(text)) => return write!(out, "{accent}Rename:{reset} {text}█"),
        Some(Prompt::Create(text)) => {
            return write!(
                out,
                "{accent}New:{reset} {text}█  {subtle}end with / for a folder{reset}"
            );
        }
        Some(Prompt::Trash) => {
            let n = state.targets().len();
            return confirm(out, ui, h, &format!("Move {} to the Trash?", fmt::count(n, "item")));
        }
        Some(Prompt::Drop(paths)) => {
            let n = paths.len();
            return confirm(out, ui, h, &format!("Copy {} dropped here?", fmt::count(n, "item")));
        }
        None => {}
    }
    if let Some(message) = &state.message {
        return write!(out, "{accent}{}{reset}", ui.motion.message(message));
    }
    if ui.selecting || !state.marked.is_empty() {
        return actions(out, state, ui, w, h);
    }

    let narrow = w < NARROW;
    let mut right: Vec<(String, Option<Tap>)> = Vec::new();
    if let Some((clip, items)) = clipboard::peek() {
        let verb = if clip == Clip::Cut { "Move" } else { "Paste" };
        right.push((
            format!(" {verb} {} ", fmt::count(items, "item")),
            Some(Tap::Act(Action::Paste)),
        ));
    }
    if !narrow {
        if state.hidden {
            right.push(("hidden shown".into(), None));
        }
        if let Some(free) = available(&state.dir) {
            right.push((format!("{} available", fmt::size(free)), None));
        }
    }
    right.push((format!("{}/{}", (state.cursor + 1).min(state.len()), state.len()), None));
    let right_w: usize =
        right.iter().map(|(t, _)| t.width()).sum::<usize>() + 3 * (right.len() - 1);
    let mut x = w.saturating_sub(right_w as u16 + 1);
    let left = state.current().map(|e| details(e, narrow)).unwrap_or_default();
    let left = fmt::ellipsize(&left, usize::from(x.saturating_sub(3)));
    write!(out, "{subtle}{left}{reset}")?;
    for (i, (text, tap)) in right.into_iter().enumerate() {
        if i > 0 {
            write!(out, "\x1b[{h};{x}H{subtle} · {reset}")?;
            x += 3;
        }
        x += match tap {
            Some(tap) => button(out, ui, (h, x), &text, Look::Plain, tap)?,
            None => {
                write!(out, "\x1b[{h};{x}H{subtle}{text}{reset}")?;
                text.width() as u16
            }
        };
    }
    Ok(())
}

/// A yes/no question with tappable answers; y and n still work.
fn confirm(out: &mut impl Write, ui: &mut Ui, h: u16, question: &str) -> io::Result<()> {
    write!(out, "{}{question}{}", ansi::accent(), ansi::RESET)?;
    let x = 2 + question.width() as u16 + 2;
    let yes = button(out, ui, (h, x), " Yes ", Look::On, Tap::Answer(true))?;
    button(out, ui, (h, x + yes + 1), " No ", Look::Plain, Tap::Answer(false))?;
    Ok(())
}

/// What to do with the selection, as buttons big enough for a thumb. The
/// least important go first when the row is short.
fn actions(out: &mut impl Write, state: &State, ui: &mut Ui, w: u16, h: u16) -> io::Result<()> {
    let n = state.marked.len();
    let (subtle, reset) = (ansi::subtle(), ansi::RESET);
    let mut wanted: Vec<(&str, Action)> = vec![(" Copy ", Action::Yank), (" Cut ", Action::Cut)];
    if clipboard::peek().is_some() {
        wanted.push((" Paste ", Action::Paste));
    }
    if n == 1 {
        wanted.push((" Rename ", Action::Rename));
    }
    wanted.push((" Trash ", Action::Trash));
    wanted.push((" All ", Action::MarkAll));
    let done = if ui.selecting { " Done " } else { " Clear " };
    let count = if n == 0 { "Tap items to select".to_owned() } else { format!("{n} selected") };
    let width = |list: &[(&str, Action)]| list.iter().map(|(l, _)| l.width() + 1).sum::<usize>();
    let room = usize::from(w).saturating_sub(done.width() + 3);
    // Drop All, then Rename, then Paste, until the buttons fit.
    for drop in [" All ", " Rename ", " Paste "] {
        if width(&wanted) <= room {
            break;
        }
        wanted.retain(|(l, _)| *l != drop);
    }

    let mut x = 2;
    x += button(out, ui, (h, x), done, Look::On, Tap::Done)? + 1;
    let start = w.saturating_sub(width(&wanted) as u16);
    if usize::from(start.saturating_sub(x)) > count.width() + 1 {
        write!(out, "\x1b[{h};{}H{subtle}{count}{reset}", x + 1)?;
    }
    let mut x = start;
    for (label, action) in wanted {
        let look = if action == Action::Trash { Look::Danger } else { Look::Plain };
        x += button(out, ui, (h, x), label, look, Tap::Act(action))? + 1;
    }
    Ok(())
}

/// Free space on the disk holding `dir`, like Finder's status bar.
fn available(dir: &std::path::Path) -> Option<u64> {
    let stat = rustix::fs::statvfs(dir).ok()?;
    Some(stat.f_bavail.saturating_mul(stat.f_frsize))
}

fn details(entry: &Entry, short: bool) -> String {
    use std::os::unix::fs::PermissionsExt;
    if short {
        return format!("{}  {}", entry.kind_name(), fmt::size(entry.len()));
    }
    let perms =
        entry.meta.as_ref().map(|m| fmt::permissions(m.permissions().mode())).unwrap_or_default();
    format!(
        "{perms}  {}  {}  {}",
        entry.kind_name(),
        fmt::size(entry.len()),
        fmt::date(entry.modified())
    )
}
