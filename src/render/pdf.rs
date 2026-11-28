//! PDF pages drawn by eyo itself (hayro, pure Rust), for when poppler's
//! `pdftoppm` isn't installed: the release downloads, a plain Mac. Slower
//! than poppler and missing a few rare features, so poppler still goes first.

use std::path::Path;

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings};

fn open(path: &Path) -> Option<Pdf> {
    Pdf::new(std::fs::read(path).ok()?).ok()
}

/// Page `page` (1-based) as a PNG `width` pixels wide, on white.
pub fn page(path: &Path, page: usize, width: u32) -> Option<Vec<u8>> {
    let pdf = open(path)?;
    let pages = pdf.pages();
    let page = pages.get(page.checked_sub(1)?)?;
    let (w, _) = page.render_dimensions();
    let scale = width as f32 / w.max(1.0);
    let settings = PixmapSettings { x_scale: scale, y_scale: scale, bg_color: WHITE };
    let cache = RenderCache::new();
    let pixmap = hayro::render(
        page,
        &cache,
        &InterpreterSettings::default(),
        &RenderSettings::default(),
        &settings,
    );
    pixmap.into_png().ok()
}

/// Every page's size in points, as it is shown (rotation applied).
pub fn sizes(path: &Path) -> Option<Vec<(f32, f32)>> {
    let pdf = open(path)?;
    let sizes: Vec<(f32, f32)> = pdf.pages().iter().map(|p| p.render_dimensions()).collect();
    (!sizes.is_empty()).then_some(sizes)
}
