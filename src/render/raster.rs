use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;

use anyhow::{Context, Result, bail};
use fast_image_resize::images::Image as FirImage;
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};
use image::{DynamicImage, ImageDecoder, ImageEncoder as _, ImageReader, Limits};
use tiny_skia::{IntSize, Pixmap, PixmapPaint, Rect, Transform};

use super::draw;

pub fn image(canvas: &mut Pixmap, area: Rect, path: &Path) -> Result<()> {
    let reader = ImageReader::open(path)?.with_guessed_format()?;
    paint(canvas, area, decode(reader)?, Frame::Auto)
}

pub fn pdf(canvas: &mut Pixmap, area: Rect, path: &Path) -> Result<()> {
    let size = area.width().max(area.height()).ceil() as u32 * 2;
    // Without poppler, eyo draws the page itself.
    let Some(tool) = PDFTOPPM.as_ref() else {
        let png = super::pdf::page(path, 1, size).context("unreadable PDF")?;
        let reader = ImageReader::new(Cursor::new(png)).with_guessed_format()?;
        return paint(canvas, area, decode(reader)?, Frame::Page);
    };
    // Some pdftoppm versions take `-` as a file name when given -singlefile,
    // and would drop a `-.png` wherever eyo runs, so render to a private file.
    static SEQ: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let stem = std::env::temp_dir().join(format!("eyo-pdf-{}-{n}", std::process::id()));
    let status = Command::new(tool)
        .args(["-f", "1", "-l", "1", "-singlefile", "-png", "-scale-to"])
        .arg(size.to_string())
        .arg(path)
        .arg(&stem)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    if !status.success() {
        bail!("pdftoppm failed");
    }
    let file = stem.with_extension("png");
    let png = std::fs::read(&file);
    let _ = std::fs::remove_file(&file);
    let png = png?;
    let reader = ImageReader::new(Cursor::new(png)).with_guessed_format()?;
    paint(canvas, area, decode(reader)?, Frame::Page)
}

pub fn video(canvas: &mut Pixmap, area: Rect, path: &Path) -> Result<()> {
    let size = (area.width().max(area.height()).ceil() as u32 * 2).to_string();
    let png = if let Some(tool) = FFMPEGTHUMBNAILER.as_ref() {
        run(Command::new(tool).args(["-c", "png", "-o", "-", "-s", &size, "-i"]).arg(path))?
    } else if let Some(tool) = FFMPEG.as_ref() {
        run(Command::new(tool)
            .args(["-nostdin", "-v", "quiet", "-ss", "3", "-i"])
            .arg(path)
            .args(["-frames:v", "1", "-vf"])
            .arg(format!("scale={size}:{size}:force_original_aspect_ratio=decrease"))
            .args(["-f", "image2pipe", "-c:v", "png", "-"]))?
    } else {
        bail!("no video thumbnailer installed");
    };
    let reader = ImageReader::new(Cursor::new(png)).with_guessed_format()?;
    paint(canvas, area, decode(reader)?, Frame::Video)
}

static PDFTOPPM: LazyLock<Option<PathBuf>> = LazyLock::new(|| which("pdftoppm"));
static FFMPEGTHUMBNAILER: LazyLock<Option<PathBuf>> = LazyLock::new(|| which("ffmpegthumbnailer"));
static FFMPEG: LazyLock<Option<PathBuf>> = LazyLock::new(|| which("ffmpeg"));

fn which(bin: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?).map(|dir| dir.join(bin)).find(|p| p.is_file())
}

fn run(cmd: &mut Command) -> Result<Vec<u8>> {
    let out = cmd.stdin(Stdio::null()).stderr(Stdio::null()).output()?;
    if !out.status.success() || out.stdout.is_empty() {
        bail!("thumbnailer failed");
    }
    Ok(out.stdout)
}

fn decode<R: std::io::BufRead + std::io::Seek>(mut reader: ImageReader<R>) -> Result<DynamicImage> {
    let mut limits = Limits::default();
    limits.max_alloc = Some(1 << 30);
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    let orientation = decoder.orientation()?;
    let mut img = DynamicImage::from_decoder(decoder)?;
    img.apply_orientation(orientation);
    Ok(img)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Frame {
    /// Rounded and shadowed if opaque; drawn bare if it has transparency.
    Auto,
    Page,
    Video,
}

fn paint(canvas: &mut Pixmap, area: Rect, img: DynamicImage, frame: Frame) -> Result<()> {
    let (sw, sh) = (img.width(), img.height());
    if sw == 0 || sh == 0 {
        bail!("empty image");
    }
    // Row-sized: fill a rounded square like the other small tiles.
    if area.height() <= super::tile::TINY {
        let side = sw.min(sh);
        let square = img.crop_imm((sw - side) / 2, (sh - side) / 2, side, side);
        return tile(canvas, area, square);
    }
    let target = draw::fit(area, sw as f32 / sh as f32);
    let (tw, th) =
        ((target.width().round() as u32).max(1), (target.height().round() as u32).max(1));
    let thumb = resize(img, tw, th)?;
    let opaque = thumb.pixels().iter().all(|p| p.alpha() >= 250);

    let (x, y) = (target.x().round(), target.y().round());
    let rect = Rect::from_xywh(x, y, tw as f32, th as f32).context("degenerate")?;
    let radius = (tw.min(th) as f32 * 0.06).clamp(2.0, 14.0);

    if frame == Frame::Auto && !opaque {
        canvas.draw_pixmap(
            x as i32,
            y as i32,
            thumb.as_ref(),
            &PixmapPaint::default(),
            Transform::identity(),
            None,
        );
        return Ok(());
    }

    let radius = if frame == Frame::Page { radius * 0.4 } else { radius };
    let outline = draw::rounded(rect, radius).context("degenerate")?;
    draw::shadow(canvas, rect, radius, crate::ui::theme::get().shadow);
    if frame == Frame::Page {
        // Paper behind transparent PDF pages.
        draw::fill(canvas, &outline, &draw::solid(0xffffff, 1.0));
    }
    let clip = draw::mask(canvas.width(), canvas.height(), &outline).context("mask")?;
    canvas.draw_pixmap(
        x as i32,
        y as i32,
        thumb.as_ref(),
        &PixmapPaint::default(),
        Transform::identity(),
        Some(&clip),
    );
    // Hairline edge so photos never melt into the terminal background.
    let (edge, edge_alpha) = crate::ui::theme::get().hairline;
    let stroke = tiny_skia::Stroke { width: 1.0, ..Default::default() };
    canvas.stroke_path(
        &outline,
        &draw::solid(edge, edge_alpha),
        &stroke,
        Transform::identity(),
        None,
    );
    if frame == Frame::Video {
        play_badge(canvas, rect);
    }
    Ok(())
}

fn tile(canvas: &mut Pixmap, area: Rect, img: DynamicImage) -> Result<()> {
    let rect = draw::inset(draw::fit(area, 1.0), 0.5);
    let side = (rect.width().round() as u32).max(1);
    let thumb = resize(img, side, side)?;
    let outline = draw::rounded(rect, rect.width() * 0.27).context("degenerate")?;
    let clip = draw::mask(canvas.width(), canvas.height(), &outline).context("mask")?;
    canvas.draw_pixmap(
        rect.x().round() as i32,
        rect.y().round() as i32,
        thumb.as_ref(),
        &PixmapPaint::default(),
        Transform::identity(),
        Some(&clip),
    );
    let (edge, edge_alpha) = crate::ui::theme::get().hairline;
    let stroke = tiny_skia::Stroke { width: 1.0, ..Default::default() };
    canvas.stroke_path(
        &outline,
        &draw::solid(edge, edge_alpha),
        &stroke,
        Transform::identity(),
        None,
    );
    Ok(())
}

fn play_badge(canvas: &mut Pixmap, rect: Rect) {
    let d = rect.width().min(rect.height()) * 0.34;
    let (cx, cy) = (rect.x() + rect.width() / 2.0, rect.y() + rect.height() / 2.0);
    if let Some(circle) = tiny_skia::PathBuilder::from_circle(cx, cy, d / 2.0) {
        draw::fill(canvas, &circle, &draw::solid(0x000000, 0.45));
    }
    let s = d * 0.22;
    let mut pb = tiny_skia::PathBuilder::new();
    pb.move_to(cx - s * 0.8, cy - s * 1.2);
    pb.line_to(cx + s * 1.3, cy);
    pb.line_to(cx - s * 0.8, cy + s * 1.2);
    pb.close();
    if let Some(tri) = pb.finish() {
        draw::fill(canvas, &tri, &draw::solid(0xffffff, 0.95));
    }
}

/// SIMD downscale straight to the tile size, returning a premultiplied pixmap.
fn resize(img: DynamicImage, w: u32, h: u32) -> Result<Pixmap> {
    // Feed the resizer the decoder's native layout when it's already 8-bit,
    // sparing a full-resolution conversion pass.
    let (src, pixel) = match img {
        DynamicImage::ImageRgb8(_) => (img, PixelType::U8x3),
        DynamicImage::ImageRgba8(_) => (img, PixelType::U8x4),
        other if other.color().has_alpha() => (other.into_rgba8().into(), PixelType::U8x4),
        other => (other.into_rgb8().into(), PixelType::U8x3),
    };
    let mut dst = FirImage::new(w, h, pixel);
    let options = ResizeOptions::new()
        .resize_alg(ResizeAlg::Convolution(FilterType::Bilinear))
        .use_alpha(true);
    Resizer::new().resize(&src, &mut dst, &options)?;

    let mut rgba = match pixel {
        PixelType::U8x3 => {
            dst.buffer().as_chunks::<3>().0.iter().flat_map(|&[r, g, b]| [r, g, b, 255]).collect()
        }
        _ => dst.into_vec(),
    };
    premultiply(&mut rgba);
    Pixmap::from_vec(rgba, IntSize::from_wh(w, h).context("size")?).context("pixmap")
}

fn premultiply(rgba: &mut [u8]) {
    for px in rgba.as_chunks_mut::<4>().0 {
        let a = u16::from(px[3]);
        if a < 255 {
            for c in &mut px[..3] {
                *c = ((u16::from(*c) * a + 127) / 255) as u8;
            }
        }
    }
}

/// A picture shrunk to fit `max_w`×`max_h` (never enlarged), straight to a
/// PNG with no frame or shadow: what a full-screen view needs, fast.
pub fn fitted(path: &Path, max_w: u32, max_h: u32) -> Result<(Vec<u8>, (u32, u32))> {
    let img = decode(ImageReader::open(path)?.with_guessed_format()?)?;
    let (sw, sh) = (img.width(), img.height());
    if sw == 0 || sh == 0 {
        bail!("empty image");
    }
    let scale = (max_w as f32 / sw as f32).min(max_h as f32 / sh as f32).min(1.0);
    let (w, h) =
        (((sw as f32 * scale).round() as u32).max(1), ((sh as f32 * scale).round() as u32).max(1));
    let (src, pixel, color) = match img {
        DynamicImage::ImageRgb8(_) => (img, PixelType::U8x3, image::ExtendedColorType::Rgb8),
        DynamicImage::ImageRgba8(_) => (img, PixelType::U8x4, image::ExtendedColorType::Rgba8),
        other if other.color().has_alpha() => {
            (other.into_rgba8().into(), PixelType::U8x4, image::ExtendedColorType::Rgba8)
        }
        other => (other.into_rgb8().into(), PixelType::U8x3, image::ExtendedColorType::Rgb8),
    };
    let pixels = if (w, h) == (sw, sh) {
        src.into_bytes()
    } else {
        let mut dst = FirImage::new(w, h, pixel);
        let options = ResizeOptions::new()
            .resize_alg(ResizeAlg::Convolution(FilterType::CatmullRom))
            .use_alpha(true);
        Resizer::new().resize(&src, &mut dst, &options)?;
        dst.into_vec()
    };
    let mut png = Vec::with_capacity(pixels.len() / 3);
    image::codecs::png::PngEncoder::new_with_quality(
        &mut png,
        image::codecs::png::CompressionType::Fast,
        image::codecs::png::FilterType::NoFilter,
    )
    .write_image(&pixels, w, h, color)?;
    Ok((png, (w, h)))
}

/// The small preview a camera or phone tucks into a JPEG's EXIF block,
/// turned the way the photo is, as a PNG with its size: shown blown up for
/// the moment the photo itself takes to decode.
pub fn exif_preview(path: &Path) -> Option<(Vec<u8>, (u32, u32))> {
    use std::io::Read as _;
    let mut head = Vec::with_capacity(128 << 10);
    std::fs::File::open(path).ok()?.take(128 << 10).read_to_end(&mut head).ok()?;
    let jpeg = exif_thumbnail(&head)?;
    let mut thumb = image::load_from_memory(&jpeg).ok()?;
    let orientation = ImageReader::open(path).ok()?.with_guessed_format().ok()?;
    if let Ok(mut decoder) = orientation.into_decoder()
        && let Ok(o) = decoder.orientation()
    {
        thumb.apply_orientation(o);
    }
    let (w, h) = (thumb.width(), thumb.height());
    let mut png = Vec::new();
    thumb.to_rgb8().write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png).ok()?;
    Some((png, (w, h)))
}

/// IFD1's JPEGInterchangeFormat in the APP1 Exif segment.
fn exif_thumbnail(b: &[u8]) -> Option<Vec<u8>> {
    if !b.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let mut i = 2;
    while i + 4 <= b.len() && b[i] == 0xFF {
        let marker = b[i + 1];
        let len = usize::from(u16::from_be_bytes([b[i + 2], b[i + 3]]));
        if marker == 0xE1 && b.get(i + 4..i + 10) == Some(b"Exif\0\0") {
            return tiff_thumbnail(b.get(i + 10..i + 2 + len)?);
        }
        if marker == 0xDA {
            break;
        }
        i += 2 + len;
    }
    None
}

fn tiff_thumbnail(t: &[u8]) -> Option<Vec<u8>> {
    let le = match t.get(..2)? {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let u16_at = |o: usize| {
        let s: [u8; 2] = t.get(o..o + 2)?.try_into().ok()?;
        Some(usize::from(if le { u16::from_le_bytes(s) } else { u16::from_be_bytes(s) }))
    };
    let u32_at = |o: usize| {
        let s: [u8; 4] = t.get(o..o + 4)?.try_into().ok()?;
        Some((if le { u32::from_le_bytes(s) } else { u32::from_be_bytes(s) }) as usize)
    };
    let ifd0 = u32_at(4)?;
    let ifd1 = u32_at(ifd0 + 2 + 12 * u16_at(ifd0)?)?;
    if ifd1 == 0 {
        return None;
    }
    let (mut at, mut len) = (None, None);
    for k in 0..u16_at(ifd1)?.min(64) {
        let e = ifd1 + 2 + 12 * k;
        match u16_at(e)? {
            0x0201 => at = u32_at(e + 8),
            0x0202 => len = u32_at(e + 8),
            _ => {}
        }
    }
    let jpeg = t.get(at?..at? + len?)?;
    jpeg.starts_with(&[0xFF, 0xD8]).then(|| jpeg.to_vec())
}

#[cfg(test)]
mod tests {
    #[test]
    fn finds_the_exif_thumbnail() {
        // SOI, then APP1 holding a little-endian TIFF: IFD0 with no entries,
        // IFD1 pointing at a fake 4-byte JPEG.
        let mut tiff = b"II*\0".to_vec();
        tiff.extend(8u32.to_le_bytes()); // IFD0 at 8
        tiff.extend(0u16.to_le_bytes()); // no entries
        tiff.extend(14u32.to_le_bytes()); // IFD1 at 14
        tiff.extend(2u16.to_le_bytes());
        tiff.extend([0x01, 0x02, 4, 0, 1, 0, 0, 0]);
        tiff.extend(44u32.to_le_bytes()); // thumbnail at 44
        tiff.extend([0x02, 0x02, 4, 0, 1, 0, 0, 0]);
        tiff.extend(4u32.to_le_bytes());
        tiff.extend(0u32.to_le_bytes()); // no IFD2
        tiff.resize(44, 0);
        tiff.extend([0xFF, 0xD8, 0xFF, 0xD9]);
        let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE1];
        jpeg.extend(u16::try_from(tiff.len() + 8).unwrap().to_be_bytes());
        jpeg.extend(b"Exif\0\0");
        jpeg.extend(&tiff);
        assert_eq!(super::exif_thumbnail(&jpeg), Some(vec![0xFF, 0xD8, 0xFF, 0xD9]));
        assert_eq!(super::exif_thumbnail(b"\x89PNG"), None);
    }
}
