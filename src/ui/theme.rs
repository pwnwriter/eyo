use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mode {
    Dark,
    Light,
}

/// 0xRRGGBB colours for drawing, plus a few tuning knobs.
#[derive(Debug)]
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

static CURRENT: OnceLock<&'static Theme> = OnceLock::new();
static BACKGROUND: OnceLock<Option<[u8; 3]>> = OnceLock::new();

/// Fix the theme for this run. Later calls are ignored.
pub fn init(mode: Mode, background: Option<[u8; 3]>) {
    let _ = CURRENT.set(match mode {
        Mode::Dark => &DARK,
        Mode::Light => &LIGHT,
    });
    let _ = BACKGROUND.set(background);
}

pub fn get() -> &'static Theme {
    CURRENT.get().copied().unwrap_or(&DARK)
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
        fg(match get().mode {
            Mode::Dark => 0x7c818c,
            Mode::Light => 0x8b9099,
        })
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

    /// The background tinted `amount` of the way towards `color`: a row
    /// that glows when it appears and fades back.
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
        *super::BACKGROUND.get()?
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
