use tiny_skia::{
    Color, FillRule, GradientStop, LinearGradient, Mask, Paint, Path, PathBuilder, Pixmap, Point,
    Rect, Shader, SpreadMode, Transform,
};

pub fn color(hex: u32, alpha: f32) -> Color {
    let [_, r, g, b] = hex.to_be_bytes();
    Color::from_rgba8(r, g, b, (alpha.clamp(0.0, 1.0) * 255.0).round() as u8)
}

pub fn solid(hex: u32, alpha: f32) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color(color(hex, alpha));
    paint.anti_alias = true;
    paint
}

/// A vertical gradient running from `top` to `bottom` across `rect`.
pub fn vertical(rect: Rect, top: u32, bottom: u32) -> Paint<'static> {
    let shader = LinearGradient::new(
        Point::from_xy(rect.left(), rect.top()),
        Point::from_xy(rect.left(), rect.bottom()),
        vec![GradientStop::new(0.0, color(top, 1.0)), GradientStop::new(1.0, color(bottom, 1.0))],
        SpreadMode::Pad,
        Transform::identity(),
    )
    .unwrap_or(Shader::SolidColor(color(top, 1.0)));
    Paint { shader, anti_alias: true, ..Paint::default() }
}

pub fn rounded(rect: Rect, radius: f32) -> Option<Path> {
    let (x, y, w, h) = (rect.x(), rect.y(), rect.width(), rect.height());
    let r = radius.min(w / 2.0).min(h / 2.0).max(0.0);
    // Cubic approximation of a quarter circle.
    let k = r * (1.0 - 0.552_284_8);
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - k, y, x + w, y + k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - k, x + w - k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + k, y + h, x, y + h - k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + k, x + k, y, x + r, y);
    pb.close();
    pb.finish()
}

/// A page outline with rounded corners and a dog-eared top-right corner.
pub fn page(rect: Rect, radius: f32, fold: f32) -> Option<Path> {
    let (x, y, w, h) = (rect.x(), rect.y(), rect.width(), rect.height());
    let r = radius;
    let k = r * (1.0 - 0.552_284_8);
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - fold, y);
    pb.line_to(x + w, y + fold);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - k, x + w - k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + k, y + h, x, y + h - k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + k, x + k, y, x + r, y);
    pb.close();
    pb.finish()
}

pub fn fill(pixmap: &mut Pixmap, path: &Path, paint: &Paint) {
    pixmap.fill_path(path, paint, FillRule::Winding, Transform::identity(), None);
}

pub fn fill_rect(pixmap: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, paint: &Paint) {
    if let Some(rect) = Rect::from_xywh(x, y, w, h) {
        pixmap.fill_rect(rect, paint, Transform::identity(), None);
    }
}

/// A pill: a bar with fully rounded ends.
pub fn pill(pixmap: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, paint: &Paint) {
    if let Some(path) = Rect::from_xywh(x, y, w.max(h), h).and_then(|r| rounded(r, h / 2.0)) {
        fill(pixmap, &path, paint);
    }
}

/// A cheap soft drop shadow: a stack of growing, fading rounded rects.
pub fn shadow(pixmap: &mut Pixmap, rect: Rect, radius: f32, strength: f32) {
    const LAYERS: u8 = 6;
    let spread = (rect.width().min(rect.height()) * 0.035).max(2.0);
    for i in (1..=LAYERS).rev() {
        let t = f32::from(i) / f32::from(LAYERS);
        let grow = spread * t;
        let alpha = strength * (1.0 - t).powi(2) * 0.5 + 0.015;
        let Some(r) = Rect::from_xywh(
            rect.x() - grow,
            rect.y() - grow + spread * 0.6,
            rect.width() + grow * 2.0,
            rect.height() + grow * 2.0,
        ) else {
            continue;
        };
        if let Some(path) = rounded(r, radius + grow) {
            fill(pixmap, &path, &solid(0x000000, alpha));
        }
    }
}

pub fn mask(width: u32, height: u32, path: &Path) -> Option<Mask> {
    let mut mask = Mask::new(width, height)?;
    mask.fill_path(path, FillRule::Winding, true, Transform::identity());
    Some(mask)
}

/// Largest `aspect`-shaped rectangle (w / h) centred inside `bounds`.
pub fn fit(bounds: Rect, aspect: f32) -> Rect {
    let (bw, bh) = (bounds.width(), bounds.height());
    let (w, h) = if bw / bh > aspect { (bh * aspect, bh) } else { (bw, bw / aspect) };
    Rect::from_xywh(bounds.x() + (bw - w) / 2.0, bounds.y() + (bh - h) / 2.0, w, h)
        .unwrap_or(bounds)
}

pub fn inset(rect: Rect, by: f32) -> Rect {
    Rect::from_ltrb(rect.left() + by, rect.top() + by, rect.right() - by, rect.bottom() - by)
        .unwrap_or(rect)
}
