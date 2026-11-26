mod draw;
mod glyph;
pub mod highlight;
mod minimap;
mod raster;
pub mod syntax;

use anyhow::{Result, bail};
use image::ImageEncoder as _;
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use tiny_skia::{Color, Pixmap, Rect};

use crate::fs::{Entry, Kind};

/// The preview for `entry` as a `w`×`h` PNG with a transparent background.
pub fn png(entry: &Entry, kind: Kind, w: u32, h: u32) -> Result<Vec<u8>> {
    encode(paint(entry, kind, w, h)?)
}

fn paint(entry: &Entry, kind: Kind, w: u32, h: u32) -> Result<Pixmap> {
    let Some(mut canvas) = Pixmap::new(w, h) else { bail!("empty tile") };
    let bounds = Rect::from_xywh(0.0, 0.0, w as f32, h as f32).expect("non-empty tile");
    let area = draw::inset(bounds, (w.min(h) as f32 * 0.06).max(2.0));

    let content = match kind {
        Kind::Image => raster::image(&mut canvas, area, &entry.path),
        Kind::Pdf => raster::pdf(&mut canvas, area, &entry.path),
        Kind::Video => raster::video(&mut canvas, area, &entry.path),
        Kind::Code | Kind::Prose => minimap::draw(&mut canvas, area, &entry.path, kind),
        _ => Err(anyhow::anyhow!("no content preview")),
    };
    if content.is_err() {
        canvas.fill(Color::TRANSPARENT);
        glyph::draw(&mut canvas, area, kind, entry.is_hidden());
    }
    Ok(canvas)
}

fn encode(pixmap: Pixmap) -> Result<Vec<u8>> {
    let (w, h) = (pixmap.width(), pixmap.height());
    let rgba = pixmap.take_demultiplied();
    let mut png = Vec::with_capacity(rgba.len() / 4);
    PngEncoder::new_with_quality(&mut png, CompressionType::Fast, FilterType::Adaptive)
        .write_image(&rgba, w, h, image::ExtendedColorType::Rgba8)?;
    Ok(png)
}
