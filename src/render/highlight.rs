use std::path::Path;
use std::sync::LazyLock;

use syntect::easy::HighlightLines;
use syntect::highlighting::{FontStyle, Style, Theme};
use syntect::parsing::{SyntaxReference, SyntaxSet};
use two_face::theme::{EmbeddedLazyThemeSet, EmbeddedThemeName};
use unicode_width::UnicodeWidthChar;

use crate::ui::theme::{self, Mode};

static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);
static THEMES: LazyLock<EmbeddedLazyThemeSet> = LazyLock::new(two_face::theme::extra);

/// Load grammars off the main thread so the first highlight is instant.
pub fn warm_up() {
    rayon::spawn(|| {
        LazyLock::force(&SYNTAXES);
        LazyLock::force(&THEMES);
    });
}

fn syntax_for(path: &Path, first_line: &str) -> &'static SyntaxReference {
    let set = &*SYNTAXES;
    let by = |s: Option<&std::ffi::OsStr>| {
        s.and_then(|s| set.find_syntax_by_extension(&s.to_string_lossy()))
    };
    by(path.file_name())
        .or_else(|| by(path.extension()))
        .or_else(|| set.find_syntax_by_first_line(first_line))
        .unwrap_or_else(|| set.find_syntax_plain_text())
}

/// The language a file is written in, from its name: "Rust", "Nix", …
pub fn language(path: &Path) -> Option<&'static str> {
    let name = syntax_for(path, "").name.as_str();
    (name != "Plain Text").then_some(name)
}

fn syntect_theme() -> &'static Theme {
    THEMES.get(match theme::get().mode {
        Mode::Dark => EmbeddedThemeName::OneHalfDark,
        Mode::Light => EmbeddedThemeName::OneHalfLight,
    })
}

/// Stateful line-by-line highlighter: feed lines in order.
pub struct Highlighter {
    lines: HighlightLines<'static>,
}

impl Highlighter {
    pub fn new(path: &Path, text: &str) -> Self {
        let first = text.lines().next().unwrap_or_default();
        Self { lines: HighlightLines::new(syntax_for(path, first), syntect_theme()) }
    }

    /// One line as ANSI, wrapped into rows of at most `width` columns.
    pub fn wrapped(&mut self, line: &str, width: usize) -> Vec<String> {
        let mut rows = vec![String::new()];
        let (mut col, mut current) = (0, String::new());
        self.paint(line, |cell| match cell {
            Cell::Style(style) => {
                current = sgr(style);
                rows.last_mut().expect("never empty").push_str(&current);
            }
            Cell::Char(c, w) => {
                if col + w > width && col > 0 {
                    rows.push(current.clone());
                    col = 0;
                }
                rows.last_mut().expect("never empty").push(c);
                col += w;
            }
        });
        rows
    }

    /// One line as ANSI cut to `width` columns, with its visible width.
    pub fn cut(&mut self, line: &str, width: usize) -> (String, usize) {
        let (mut out, mut col) = (String::new(), 0);
        self.paint(line, |cell| match cell {
            Cell::Style(style) if col < width => out.push_str(&sgr(style)),
            Cell::Char(c, w) if col + w <= width => {
                out.push(c);
                col += w;
            }
            _ => {}
        });
        (out, col)
    }

    fn paint(&mut self, line: &str, mut put: impl FnMut(Cell)) {
        let line = format!("{line}\n");
        let regions = self.lines.highlight_line(&line, &SYNTAXES).unwrap_or_default();
        let mut col = 0;
        for (style, text) in regions {
            put(Cell::Style(style));
            for c in text.chars().filter(|c| !matches!(c, '\n' | '\r')) {
                let (c, repeat) = if c == '\t' { (' ', 4 - col % 4) } else { (c, 1) };
                let w = c.width().unwrap_or(0);
                for _ in 0..repeat {
                    put(Cell::Char(c, w));
                    col += w;
                }
            }
        }
    }
}

enum Cell {
    Style(Style),
    Char(char, usize),
}

fn sgr(style: Style) -> String {
    let c = style.foreground;
    let mut s = format!("\x1b[0;38;2;{};{};{}m", c.r, c.g, c.b);
    if style.font_style.contains(FontStyle::BOLD) {
        s.push_str("\x1b[1m");
    }
    if style.font_style.contains(FontStyle::ITALIC) {
        s.push_str("\x1b[3m");
    }
    s
}
