use std::fmt::Write as _;
use std::io::{self, Write};

use unicode_width::UnicodeWidthStr;

use super::{Ctx, Item, MARGIN, thumb};
use crate::fs::Entry;
use crate::ui::{ansi, fmt};

const ICON: u16 = 2;
const SIZE_W: usize = 9;
const KIND_W: usize = 18;
const DATE_W: usize = 19;

struct Columns {
    name: usize,
    kind: bool,
    date: bool,
}

impl Columns {
    /// Finder drops Kind before Date Modified as the window narrows.
    fn fit(width: u16, entries: &[Entry]) -> Self {
        let fixed = usize::from(MARGIN + ICON) + 4 + SIZE_W + 2;
        let longest = entries.iter().map(|e| e.name.width() + 2).max().unwrap_or(0).max(4);
        let mut room = usize::from(width).saturating_sub(fixed);
        let mut take = |w: usize| {
            let fits = room >= 20 + w + 2;
            if fits {
                room -= w + 2;
            }
            fits
        };
        let date = take(DATE_W);
        let kind = take(KIND_W);
        Self { name: longest.min(room).max(8), kind, date }
    }
}

struct Row {
    item: Item,
    kind: String,
    date: String,
}

pub fn show(out: &mut impl Write, entries: &[Entry], ctx: &Ctx) -> io::Result<()> {
    let cols = Columns::fit(ctx.geo.cols, entries);
    let px = ctx.geo.px(ICON, 1);
    let stripe = ansi::stripe().unwrap_or_default();

    header(out, &cols)?;
    let mut index = 0;
    thumb::stream(
        entries,
        1,
        |e| Row { item: Item::new(e, ctx, px), kind: e.kind_name(), date: fmt::date(e.modified()) },
        |rows, idle| {
            for row in rows {
                let bg = if index % 2 == 1 { stripe.as_str() } else { "" };
                emit(out, row, &cols, ctx, bg)?;
                index += 1;
            }
            if idle { out.flush() } else { Ok(()) }
        },
    )?;
    writeln!(out)
}

fn header(out: &mut impl Write, cols: &Columns) -> io::Result<()> {
    let mut line = format!(
        "{:pad$}{}",
        "",
        fmt::fit("Name", cols.name, false),
        pad = usize::from(MARGIN + ICON) + 2
    );
    write!(line, "  {}", fmt::fit("Size", SIZE_W, true)).unwrap();
    if cols.kind {
        write!(line, "  {}", fmt::fit("Kind", KIND_W, false)).unwrap();
    }
    if cols.date {
        write!(line, "  {}", fmt::fit("Date Modified", DATE_W, false)).unwrap();
    }
    let margin = " ".repeat(MARGIN.into());
    let rule = "─".repeat(line.width() - margin.len());
    let (bold, subtle, dim, reset) = (ansi::BOLD, ansi::subtle(), ansi::DIM, ansi::RESET);
    writeln!(out, "{bold}{subtle}{line}{reset}\n{margin}{dim}{rule}{reset}")
}

fn emit(out: &mut impl Write, row: &Row, cols: &Columns, ctx: &Ctx, bg: &str) -> io::Result<()> {
    write!(out, "{bg}\x1b[2K\x1b[{}G", MARGIN + 1)?;
    ctx.thumbs.place(out, &row.item.pixels, ICON, 1)?;

    let reset = format!("{}{bg}", ansi::RESET);
    let (label, width) = row.item.label(cols.name, &reset);
    let pad = cols.name.saturating_sub(width);
    let subtle = ansi::subtle();
    let mut line = format!("\x1b[{}G{label}{:pad$}", MARGIN + ICON + 3, "");
    write!(line, "  {subtle}{}{reset}", fmt::fit(&row.item.summary, SIZE_W, true)).unwrap();
    if cols.kind {
        write!(line, "  {subtle}{}{reset}", fmt::fit(&row.kind, KIND_W, false)).unwrap();
    }
    if cols.date {
        write!(line, "  {subtle}{}{reset}", fmt::fit(&row.date, DATE_W, false)).unwrap();
    }
    writeln!(out, "{line}{}", ansi::RESET)
}
