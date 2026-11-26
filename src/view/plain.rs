use std::fmt::Write as _;
use std::io::{self, Write};

use unicode_width::UnicodeWidthStr;

use super::Ctx;
use crate::fs::Group;
use crate::ui::{ansi, fmt};

/// No graphics: coloured columns on a tty, bare names in a pipe.
pub fn groups(out: &mut impl Write, groups: &[Group], ctx: &Ctx) -> io::Result<()> {
    for group in groups {
        if !ctx.tty {
            group.entries.iter().try_for_each(|e| writeln!(out, "{}", e.name))?;
            continue;
        }
        if groups.len() > 1 {
            writeln!(out, "{}{}{}", ansi::BOLD, group.title(), ansi::RESET)?;
        }
        let width = group.entries.iter().map(|e| e.name.width()).max().unwrap_or(0) + 2;
        let per_row = (usize::from(ctx.geo.cols) / width).max(1);
        for row in group.entries.chunks(per_row) {
            let line = row.iter().fold(String::new(), |mut line, e| {
                let pad = width - e.name.width();
                let _ = write!(line, "{}{}{}{:pad$}", fmt::name_style(e), e.name, ansi::RESET, "");
                line
            });
            writeln!(out, "{}", line.trim_end())?;
        }
    }
    Ok(())
}
