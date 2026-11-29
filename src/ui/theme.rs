use std::sync::atomic::AtomicPtr;
use std::sync::atomic::Ordering::{AcqRel, Acquire, Release};

/// What the terminal said about its theme; anything missing keeps eyo's own.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Colors {
    pub background: Option<[u8; 3]>,
    pub foreground: Option<[u8; 3]>,
    pub palette: [Option<[u8; 3]>; 16],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mode {
    Dark,
    Light,
}

/// 0xRRGGBB colours for drawing, plus a few tuning knobs.
#[derive(Debug, Clone)]
pub struct Theme {
    pub mode: Mode,
    pub card: u32,
    pub card_edge: u32,
    pub fold: u32,
    pub sheet: u32,
    pub folder_back: u32,
    pub folder_top: u32,
    pub folder_bottom: u32,
    pub fg: u32,
    pub muted: u32,
    pub punct: u32,
    /// Secondary text: counts, dates, hints.
    pub subtle: u32,
    pub blue: u32,
    pub purple: u32,
    pub green: u32,
    pub orange: u32,
    pub yellow: u32,
    pub red: u32,
    pub cyan: u32,
    /// Drop shadow opacity.
    pub shadow: f32,
    /// Hairline drawn around photos: colour and opacity.
    pub hairline: (u32, f32),
}

pub static DARK: Theme = Theme {
    mode: Mode::Dark,
    card: 0x1d1f27,
    card_edge: 0x343845,
    fold: 0x2c2f3a,
    sheet: 0xe8ecf3,
    folder_back: 0x3a74d6,
    folder_top: 0x74b0ff,
    folder_bottom: 0x4b8cf0,
    fg: 0xabb2bf,
    muted: 0x5c6370,
    punct: 0x7f848e,
    subtle: 0x7c818c,
    blue: 0x61afef,
    purple: 0xc678dd,
    green: 0x98c379,
    orange: 0xd19a66,
    yellow: 0xe5c07b,
    red: 0xe06c75,
    cyan: 0x56b6c2,
    shadow: 0.55,
    hairline: (0xffffff, 0.10),
};

pub static LIGHT: Theme = Theme {
    mode: Mode::Light,
    card: 0xffffff,
    card_edge: 0xd5d9e0,
    fold: 0xeef0f4,
    sheet: 0xffffff,
    folder_back: 0x5d9cf5,
    folder_top: 0x9ccbff,
    folder_bottom: 0x6eaafa,
    fg: 0x4b4f58,
    muted: 0xa0a4ab,
    punct: 0x8a8f98,
    subtle: 0x8b9099,
    blue: 0x3d74e8,
    purple: 0xa626a4,
    green: 0x3f9f4a,
    orange: 0xc06b12,
    yellow: 0xc18401,
    red: 0xe0464f,
    cyan: 0x0b8fb3,
    shadow: 0.22,
    hairline: (0x000000, 0.10),
};

/// The theme in use and the background it was blended for. Swapped whole
/// when the terminal changes theme mid-run; the old one is leaked, a few
/// hundred bytes per switch, so `get` can keep handing out `&'static`.
struct Current {
    theme: Theme,
    background: Option<[u8; 3]>,
}

static CURRENT: AtomicPtr<Current> = AtomicPtr::new(std::ptr::null_mut());

fn build(mode: Mode, colors: Colors) -> *mut Current {
    let base = match mode {
        Mode::Dark => &DARK,
        Mode::Light => &LIGHT,
    };
    let current = Current { theme: blend_in(base, &colors), background: colors.background };
    Box::into_raw(Box::new(current))
}

/// Fix the theme for this run, in the terminal's own colours where it
/// told us them. Later calls are ignored; `switch` replaces it.
pub fn init(mode: Mode, colors: Colors) {
    let fresh = build(mode, colors);
    if CURRENT.compare_exchange(std::ptr::null_mut(), fresh, AcqRel, Acquire).is_err() {
        // SAFETY: never published, so nothing else holds it.
        drop(unsafe { Box::from_raw(fresh) });
    }
}

/// The terminal changed theme while a screen was up.
pub fn switch(colors: Colors, hint: Option<Mode>) {
    let mode = colors.background.map(mode_for).or(hint).unwrap_or(get().mode);
    CURRENT.store(build(mode, colors), Release);
}

fn current() -> Option<&'static Current> {
    // SAFETY: only ever set to leaked boxes, never freed once published.
    unsafe { CURRENT.load(Acquire).as_ref() }
}

pub fn get() -> &'static Theme {
    current().map_or(&DARK, |c| &c.theme)
}

/// eyo's theme in the terminal's colours: text and accents from its palette
/// (normal, else bright, else ours when either would be hard to read),
/// greys and cards mixed from its text and background.
fn blend_in(base: &Theme, colors: &Colors) -> Theme {
    let mut t = base.clone();
    let hex = |[r, g, b]: [u8; 3]| u32::from_be_bytes([0, r, g, b]);
    let rgb = |c: u32| -> [u8; 3] {
        let [_, r, g, b] = c.to_be_bytes();
        [r, g, b]
    };
    let bg = colors.background.unwrap_or(rgb(base.card));
    let readable = |c: [u8; 3]| contrast(c, bg) >= 2.6;
    let pick = |normal: usize, fallback: u32| {
        [colors.palette[normal], colors.palette[normal + 8]]
            .into_iter()
            .flatten()
            .find(|&c| readable(c))
            .map_or(fallback, hex)
    };
    t.red = pick(1, t.red);
    t.green = pick(2, t.green);
    t.yellow = pick(3, t.yellow);
    t.blue = pick(4, t.blue);
    t.purple = pick(5, t.purple);
    t.cyan = pick(6, t.cyan);
    t.orange = hex(mix(rgb(t.red), rgb(t.yellow), 0.5));
    if let Some(fg) = colors.foreground.filter(|&c| contrast(c, bg) >= 4.0) {
        t.fg = hex(fg);
        t.subtle = hex(mix(fg, bg, 0.42));
        t.punct = hex(mix(fg, bg, 0.35));
        t.muted = hex(mix(fg, bg, 0.55));
    }
    if let Some(bg) = colors.background {
        let ink = rgb(t.fg);
        t.card = hex(mix(bg, ink, 0.05));
        t.fold = hex(mix(bg, ink, 0.10));
        t.card_edge = hex(mix(bg, ink, 0.16));
    }
    let blue = rgb(t.blue);
    t.folder_bottom = t.blue;
    t.folder_top = hex(mix(blue, [255; 3], 0.30));
    t.folder_back = hex(mix(blue, [0; 3], 0.18));
    t
}

/// `t` of the way from `a` to `b`.
fn mix(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    std::array::from_fn(|i| {
        let (a, b) = (f32::from(a[i]), f32::from(b[i]));
        (a + (b - a) * t).round() as u8
    })
}

/// WCAG contrast ratio, 1 (none) to 21 (black on white).
fn contrast(a: [u8; 3], b: [u8; 3]) -> f32 {
    let lum = |c: [u8; 3]| {
        let [r, g, b] = c.map(|v| {
            let v = f32::from(v) / 255.0;
            if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b
    };
    let (x, y) = (lum(a), lum(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// Pick a mode from a background colour by perceived luminance.
pub fn mode_for(bg: [u8; 3]) -> Mode {
    let [r, g, b] = bg.map(|c| f32::from(c) / 255.0);
    if 0.2126 * r + 0.7152 * g + 0.0722 * b > 0.5 { Mode::Light } else { Mode::Dark }
}

/// The `COLORFGBG` convention (`fg;bg`) some terminals export.
pub fn mode_from_env() -> Option<Mode> {
    let value = std::env::var("COLORFGBG").ok()?;
    let bg: u8 = value.rsplit(';').next()?.parse().ok()?;
    Some(if matches!(bg, 7 | 15) { Mode::Light } else { Mode::Dark })
}

/// ANSI SGR sequences for text, matched to the theme.
pub mod ansi {
    use super::{Mode, get};

    pub const RESET: &str = "\x1b[0m";
    pub const BOLD: &str = "\x1b[1m";
    pub const DIM: &str = "\x1b[2m";

    pub fn fg(hex: u32) -> String {
        let [_, r, g, b] = hex.to_be_bytes();
        format!("\x1b[38;2;{r};{g};{b}m")
    }

    pub fn folder() -> String {
        format!("{BOLD}{}", fg(get().blue))
    }

    pub fn accent() -> String {
        fg(get().blue)
    }

    pub fn subtle() -> String {
        fg(get().subtle)
    }

    /// A faint row stripe: the terminal background nudged towards the text.
    pub fn stripe() -> Option<String> {
        let toward = match get().mode {
            Mode::Dark => [255; 3],
            Mode::Light => [0; 3],
        };
        Some(bg(blend(background()?, toward, 0.045)))
    }

    /// The cursor row: the background tinted with the accent.
    pub fn selection() -> String {
        let fallback = match get().mode {
            Mode::Dark => [0x1d, 0x1f, 0x27],
            Mode::Light => [0xff; 3],
        };
        let [_, r, g, b] = get().blue.to_be_bytes();
        bg(blend(background().unwrap_or(fallback), [r, g, b], 0.22))
    }

    /// The background tinted `amount` of the way towards `color`.
    pub fn tint(color: u32, amount: f32) -> String {
        bg(blend(base(), rgb(color), amount.clamp(0.0, 1.0)))
    }

    /// Text colour `t` of the way from `from` to `to`.
    pub fn fade(from: u32, to: u32, t: f32) -> String {
        let [r, g, b] = blend(rgb(from), rgb(to), t.clamp(0.0, 1.0));
        format!("\x1b[38;2;{r};{g};{b}m")
    }

    fn rgb(hex: u32) -> [u8; 3] {
        let [_, r, g, b] = hex.to_be_bytes();
        [r, g, b]
    }

    fn base() -> [u8; 3] {
        background().unwrap_or(match get().mode {
            Mode::Dark => [0x1d, 0x1f, 0x27],
            Mode::Light => [0xff; 3],
        })
    }

    fn background() -> Option<[u8; 3]> {
        super::current()?.background
    }

    fn blend(from: [u8; 3], to: [u8; 3], t: f32) -> [u8; 3] {
        std::array::from_fn(|i| {
            let (a, b) = (f32::from(from[i]), f32::from(to[i]));
            (a + (b - a) * t).round() as u8
        })
    }

    fn bg([r, g, b]: [u8; 3]) -> String {
        format!("\x1b[48;2;{r};{g};{b}m")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_the_terminals_colours_when_readable() {
        let mut palette = [None; 16];
        palette[4] = Some([0x26, 0x8b, 0xd2]); // solarized blue: readable on its light bg
        palette[1] = Some([0xfd, 0xf6, 0xe3]); // red as pale as the background
        palette[9] = Some([0xdc, 0x32, 0x2f]); // bright red is fine
        palette[2] = Some([0xfd, 0xf6, 0xe3]); // green unreadable, no bright: keep ours
        let colors = Colors {
            background: Some([0xfd, 0xf6, 0xe3]),
            foreground: Some([0x65, 0x7b, 0x83]),
            palette,
        };
        let t = blend_in(&LIGHT, &colors);
        assert_eq!(t.blue, 0x268bd2);
        assert_eq!(t.red, 0xdc322f);
        assert_eq!(t.green, LIGHT.green);
        assert_eq!(t.fg, 0x657b83);
        assert!(contrast([0xfd, 0xf6, 0xe3], [0x65, 0x7b, 0x83]) > 4.0);
    }
}
