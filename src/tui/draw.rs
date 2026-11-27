use std::io::{self, Write};

use unicode_width::UnicodeWidthStr;

use std::path::PathBuf;

use super::images::Placement;
use super::preview;
use super::state::{Clip, Pane, Prompt, State};
use super::tabs::Tabs;
use super::{Hit, Ui, clipboard};
use crate::fs::{Entry, SortKey};
use crate::ui::{ansi, fmt};
use crate::view::Ctx;

const TILE: u16 = 14;
const GAP: u16 = 3;
const MIN_COLS: u16 = 40;
const MIN_ROWS: u16 = 8;

pub fn frame<'s>(
    out: &mut Vec<u8>,
    tabs: &mut Tabs,
    ui: &mut Ui,
    ctx: &'s Ctx,
    scope: &rayon::Scope<'s>,
) -> io::Result<()> {
    let (w, h) = (ui.geo.cols, ui.geo.rows);
    let body = h.saturating_sub(2);
    let mut placements = Vec::new();

    if w < MIN_COLS || h < MIN_ROWS {
        ui.layout = Hit::None;
        ui.crumbs.clear();
        ui.tabs.clear();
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
    let bar = tab_bar(tabs, ui, w);
    let state = tabs.current();
    header(out, state, ui, w, &bar)?;
    match state.pane {
        Pane::List => list(out, state, ui, ctx, scope, body, &mut placements)?,
        Pane::Grid => grid(out, state, ui, ctx, scope, body, &mut placements)?,
    }
    status(out, state, w, h)?;

    ui.images.show(out, &ctx.thumbs, &placements)?;
    out.extend_from_slice(b"\x1b[?2026l");
    Ok(())
}

/// Clickable breadcrumbs: `~ › code › site.zip › src`.
fn header(
    out: &mut impl Write,
    state: &State,
    ui: &mut Ui,
    w: u16,
    bar: &(String, u16),
) -> io::Result<()> {
    let (bold, subtle, accent, reset) = (ansi::BOLD, ansi::subtle(), ansi::accent(), ansi::RESET);
    let filter = match &state.prompt {
        Some(Prompt::Filter(f)) => format!("  {accent}/{f}{reset}"),
        _ if !state.filter.is_empty() => format!("  {accent}/{}{reset}", state.filter),
        _ => String::new(),
    };
    let count = fmt::count(state.len(), "item");

    let mut crumbs = crumbs(state);
    let room = usize::from(w).saturating_sub(count.width() + 8 + usize::from(bar.1));
    let width = |c: &[(String, PathBuf)]| c.iter().map(|(l, _)| l.width() + 3).sum::<usize>();
    let clipped = width(&crumbs) > room;
    while crumbs.len() > 1 && width(&crumbs) + 2 > room {
        crumbs.remove(0);
    }

    ui.crumbs.clear();
    write!(out, "\x1b[1;2H")?;
    let mut col: u16 = 1;
    if clipped {
        write!(out, "{subtle}… {reset}")?;
        col += 2;
    }
    let last = crumbs.len().saturating_sub(1);
    for (i, (label, path)) in crumbs.into_iter().enumerate() {
        let label = fmt::ellipsize(&label, room);
        let style = if i == last { bold } else { "" };
        write!(out, "{style}{label}{reset}")?;
        let end = col + label.width() as u16;
        ui.crumbs.push((col, end, path));
        col = end;
        if i < last {
            write!(out, "{subtle} › {reset}")?;
            col += 3;
        }
    }
    write!(out, "  {subtle}{count}{reset}{filter}")?;
    if bar.1 > 0 {
        write!(out, "\x1b[1;{}H{}", w - bar.1 + 1, bar.0)?;
    }
    Ok(())
}

/// Clickable tabs at the right of the header, once there is more than one.
fn tab_bar(tabs: &Tabs, ui: &mut Ui, w: u16) -> (String, u16) {
    ui.tabs.clear();
    if tabs.len() < 2 {
        return (String::new(), 0);
    }
    let (bold, subtle, reset) = (ansi::BOLD, ansi::subtle(), ansi::RESET);
    let (mut bar, mut width) = (String::new(), 0u16);
    let room = usize::from(w / 2) / tabs.len();
    for (i, label) in tabs.labels().iter().enumerate() {
        let text =
            format!(" {} {} ", i + 1, fmt::ellipsize(label, room.saturating_sub(5).clamp(1, 16)));
        let tab_w = text.width() as u16;
        let style = if i == tabs.active() {
            format!("{}{bold}", ansi::selection())
        } else {
            subtle.clone()
        };
        bar.push_str(&format!("{style}{text}{reset}"));
        ui.tabs.push((width, width + tab_w));
        width += tab_w;
    }
    let start = w.saturating_sub(width + 1);
    for hit in &mut ui.tabs {
        *hit = (hit.0 + start, hit.1 + start);
    }
    (bar, width + 1)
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

fn list<'s>(
    out: &mut impl Write,
    state: &mut State,
    ui: &mut Ui,
    ctx: &'s Ctx,
    scope: &rayon::Scope<'s>,
    body: u16,
    placements: &mut Vec<Placement>,
) -> io::Result<()> {
    let w = ui.geo.cols;
    let left = ((u32::from(w) * 38 / 100) as u16).clamp(28, 64).min(w);
    ui.layout = Hit::List { width: left, top: 1, height: body };
    state.follow(state.cursor, body.into());
    let icon_px = ui.geo.px(2, 1);
    let selection = ansi::selection();

    for (i, entry) in state.entries().enumerate().skip(state.scroll).take(body.into()) {
        let row = 2 + (i - state.scroll) as u16;
        let bg = if i == state.cursor { selection.as_str() } else { "" };
        let mark = if state.marked.contains(&entry.path) {
            format!("{}▌", ansi::accent())
        } else {
            " ".into()
        };
        let summary = ui.summary(entry, state.hidden);
        let name_w = usize::from(left).saturating_sub(8 + summary.width());
        let name = fmt::ellipsize(&entry.name, name_w);
        let gap = usize::from(left).saturating_sub(5 + name.width() + summary.width() + 1);
        write!(
            out,
            "\x1b[{row};1H{bg}{mark}{bg}   {}{name}{}{bg}{:gap$}{}{summary} {}",
            fmt::name_style(entry),
            ansi::RESET,
            "",
            ansi::subtle(),
            ansi::RESET
        )?;
        if let Some(key) = ui.images.want(scope, &ctx.thumbs, entry, icon_px) {
            placements.push(Placement { key, row, col: 2, cols: 2, rows: 1 });
        }
    }

    for row in 2..2 + body {
        write!(out, "\x1b[{row};{}H{}│{}", left + 1, ansi::DIM, ansi::RESET)?;
    }
    let (x, width) = (left + 3, w.saturating_sub(left + 4));
    preview(out, state, ui, ctx, scope, (x, 2, width, body), placements)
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

fn grid<'s>(
    out: &mut impl Write,
    state: &mut State,
    ui: &mut Ui,
    ctx: &'s Ctx,
    scope: &rayon::Scope<'s>,
    body: u16,
    placements: &mut Vec<Placement>,
) -> io::Result<()> {
    let geo = ui.geo;
    let img_rows = geo.rows_for(TILE, 0.82).max(2);
    let tile_h = img_rows + 3;
    let per_row = usize::from(((geo.cols.saturating_sub(2) + GAP) / (TILE + GAP)).max(1));
    let visible_rows = usize::from((body / tile_h).max(1));
    ui.per_row = per_row;
    ui.layout = Hit::Grid {
        top: 1,
        left: 2,
        tile: TILE,
        pitch: TILE + GAP,
        tile_h,
        label_h: img_rows + 2,
        per_row,
    };
    state.follow(state.cursor / per_row, visible_rows);

    let px = geo.px(TILE, img_rows);
    let selection = ansi::selection();
    let first = state.scroll * per_row;
    for (i, entry) in state.entries().enumerate().skip(first).take(visible_rows * per_row) {
        let slot = i - first;
        let row = 2 + (slot / per_row) as u16 * tile_h;
        let col = 3 + (slot % per_row) as u16 * (TILE + GAP);
        if let Some(key) = ui.images.want(scope, &ctx.thumbs, entry, px) {
            placements.push(Placement { key, row, col, cols: TILE, rows: img_rows });
        }

        let marked = state.marked.contains(&entry.path);
        let label = format!("{}{}", if marked { "● " } else { "" }, entry.name);
        let label = fmt::ellipsize(&label, TILE.into());
        let pad = usize::from(TILE).saturating_sub(label.width());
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
        let summary = fmt::ellipsize(&ui.summary(entry, state.hidden), TILE.into());
        let indent = usize::from(TILE).saturating_sub(summary.width()) / 2;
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

fn status(out: &mut impl Write, state: &State, w: u16, h: u16) -> io::Result<()> {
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
            return write!(
                out,
                "{accent}Move {} to the Trash?{reset} {subtle}y/n{reset}",
                fmt::count(n, "item")
            );
        }
        None => {}
    }
    if let Some(message) = &state.message {
        return write!(out, "{accent}{message}{reset}");
    }

    let left = state.current().map(details).unwrap_or_default();
    let sort = match state.order.key {
        SortKey::Name => "name",
        SortKey::Time => "date",
        SortKey::Size => "size",
        SortKey::Ext => "kind",
    };
    let arrow = if state.order.reverse { "↑" } else { "↓" };
    let mut right = Vec::new();
    if !state.marked.is_empty() {
        right.push(format!("{} selected", state.marked.len()));
    }
    if let Some((clip, items)) = clipboard::peek() {
        let verb = if clip == Clip::Cut { "cut" } else { "copied" };
        right.push(format!("{} {verb}", fmt::count(items, "item")));
    }
    if state.hidden {
        right.push("hidden shown".into());
    }
    right.push(format!("{sort} {arrow}"));
    right.push(format!("{}/{}", (state.cursor + 1).min(state.len()), state.len()));
    let right = right.join(" · ");
    let x = usize::from(w).saturating_sub(right.width() + 1);
    write!(out, "{subtle}{left}{reset}\x1b[{h};{x}H{subtle}{right}{reset}")
}

fn details(entry: &Entry) -> String {
    use std::os::unix::fs::PermissionsExt;
    let perms =
        entry.meta.as_ref().map(|m| fmt::permissions(m.permissions().mode())).unwrap_or_default();
    format!(
        "{perms}  {}  {}  {}",
        entry.kind_name(),
        fmt::size(entry.len()),
        fmt::date(entry.modified())
    )
}
