use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;

use anyhow::{Context, Result, bail};
use fast_image_resize::images::Image as FirImage;
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};
use image::{DynamicImage, ImageDecoder, ImageReader, Limits};
use tiny_skia::{IntSize, Pixmap, PixmapPaint, Rect, Transform};

use super::draw;

pub fn image(canvas: &mut Pixmap, area: Rect, path: &Path) -> Result<()> {
    let reader = ImageReader::open(path)?.with_guessed_format()?;
    paint(canvas, area, decode(reader)?, Frame::Auto)
}

pub fn pdf(canvas: &mut Pixmap, area: Rect, path: &Path) -> Result<()> {
    let tool = PDFTOPPM.as_ref().context("pdftoppm not installed")?;
    let size = area.width().max(area.height()).ceil() as u32 * 2;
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
