use std::fmt::Write as _;
use std::io::{self, Write};

use unicode_width::UnicodeWidthStr;

use super::{Ctx, Item, MARGIN, thumb};
use crate::fs::Entry;
use crate::term::Geometry;
use crate::ui::{ansi, fmt};

const GAP: u16 = 2;

struct Grid {
    cols: u16,
    rows: u16,
    px: (u32, u32),
    per_row: usize,
}

impl Grid {
    fn new(geo: Geometry, tile: u16) -> Self {
        let cols = tile.min(geo.cols.saturating_sub(MARGIN * 2)).max(4);
        let rows = geo.rows_for(cols, 0.62).max(2);
        let per_row = (geo.cols.saturating_sub(MARGIN) + GAP) / (cols + GAP);
        Self { cols, rows, px: geo.px(cols, rows), per_row: usize::from(per_row.max(1)) }
    }

    fn column(&self, slot: usize) -> usize {
        usize::from(MARGIN) + slot * usize::from(self.cols + GAP) + 1
    }

    fn centered(&self, slot: usize, width: usize) -> usize {
        self.column(slot) + usize::from(self.cols).saturating_sub(width) / 2
    }
}

pub fn show(out: &mut impl Write, entries: &[Entry], tile: u16, ctx: &Ctx) -> io::Result<()> {
    let grid = Grid::new(ctx.geo, tile);
    thumb::stream(
        entries,
        grid.per_row,
        |e| Item::new(e, ctx, grid.px),
        |row, idle| {
            emit(out, row, &grid, ctx)?;
            if idle { out.flush() } else { Ok(()) }
        },
    )
}

fn emit(out: &mut impl Write, row: &[Item], grid: &Grid, ctx: &Ctx) -> io::Result<()> {
    let Grid { cols, rows, .. } = *grid;
    let height = rows + 2;

    write!(out, "{}\x1b[{height}A", "\n".repeat(height.into()))?;
    for (slot, item) in row.iter().enumerate() {
        write!(out, "\x1b[{}G", grid.column(slot))?;
        ctx.thumbs.place(out, &item.pixels, cols, rows)?;
    }

    let mut buf = format!("\x1b[{rows}B\r");
    for (slot, item) in row.iter().enumerate() {
        let (label, width) = item.label(cols.into(), ansi::RESET);
        write!(buf, "\x1b[{}G{label}", grid.centered(slot, width)).unwrap();
    }
    buf.push_str("\r\n");
    let subtle = ansi::subtle();
    for (slot, item) in row.iter().enumerate() {
        let summary = fmt::ellipsize(&item.summary, cols.into());
        let col = grid.centered(slot, summary.width());
        write!(buf, "\x1b[{col}G{subtle}{summary}{}", ansi::RESET).unwrap();
    }
    buf.push_str("\r\n");
    out.write_all(buf.as_bytes())
}
