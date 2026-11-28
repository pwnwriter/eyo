//! One look for everything clickable: a soft pill that lights up under the
//! pointer, so the mouse always shows what a click would do.

use super::theme::{ansi, get};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Look {
    /// A filled pill: the usual button.
    Plain,
    /// No fill until the pointer is over it: toolbar icons, column headers.
    Quiet,
    /// Selected, or the current choice.
    On,
    /// Can't be used right now.
    Off,
    /// Destroys something: Trash, Kill.
    Danger,
}

/// The SGR for a button; `hot` when the pointer is over it.
pub fn style(look: Look, hot: bool) -> String {
    let t = get();
    let (bold, accent) = (ansi::BOLD, ansi::accent());
    match (look, hot) {
        (Look::Off, _) => ansi::subtle(),
        (Look::Plain, false) => format!("{}{}", ansi::tint(t.fg, 0.13), ansi::fg(t.fg)),
        (Look::Plain | Look::Quiet, true) => {
            format!("{}{bold}{}", ansi::tint(t.blue, 0.34), ansi::fg(brighten(t.fg)))
        }
        (Look::Quiet, false) => ansi::fg(t.fg),
        (Look::On, false) => format!("{}{bold}{accent}", ansi::tint(t.blue, 0.24)),
        (Look::On, true) => format!("{}{bold}{accent}", ansi::tint(t.blue, 0.42)),
        (Look::Danger, false) => format!("{}{}", ansi::tint(t.red, 0.14), ansi::fg(t.red)),
        (Look::Danger, true) => format!("{}{bold}{}", ansi::tint(t.red, 0.36), ansi::fg(t.red)),
    }
}

/// Is the pointer at `hover` (row, col) inside `row`, `from..to`?
pub fn over(hover: Option<(u16, u16)>, row: u16, from: u16, to: u16) -> bool {
    hover.is_some_and(|(r, c)| r == row && (from..to).contains(&c))
}

/// Text a little brighter (dark themes) or darker (light) than `fg`.
fn brighten(fg: u32) -> u32 {
    let toward: u32 = match get().mode {
        super::theme::Mode::Dark => 0xffffff,
        super::theme::Mode::Light => 0x000000,
    };
    let mix = |shift: u32| {
        let (a, b) = ((fg >> shift) & 0xff, (toward >> shift) & 0xff);
        ((a * 2 + b) / 3) << shift
    };
    mix(16) | mix(8) | mix(0)
}
