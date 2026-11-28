//! Small icons as rounded tiles with one line-drawn symbol, the way Rex's
//! sidebar shows programs: at a row's height a page with a preview on it is
//! mush, while a tile and a clear symbol read at a glance.

use tiny_skia::{LineCap, LineJoin, Paint, PathBuilder, Pixmap, Rect, Stroke, Transform};

use super::draw;
use crate::fs::Kind;
use crate::ui::theme;

/// Tiles below this many pixels tall get a symbol instead of a preview.
pub const TINY: f32 = 72.0;

pub fn draw(canvas: &mut Pixmap, area: Rect, kind: Kind, hidden: bool) {
    let t = theme::get();
    let alpha = if hidden || kind == Kind::Missing { 0.5 } else { 1.0 };
    let tile = draw::inset(draw::fit(area, 1.0), 0.5);
    let side = tile.width();
    let radius = side * 0.27;
    let Some(outline) = draw::rounded(tile, radius) else { return };

    // Folders and PDFs are coloured tiles, like an app's; the rest are paper.
    let (top, bottom, ink) = match kind {
        Kind::Folder => (t.folder_top, t.folder_bottom, 0xffffff),
        Kind::Pdf => (t.red, darken(t.red), 0xffffff),
        _ => (t.card, t.card_edge, t.fg),
    };
    let mut fill = draw::vertical(tile, top, bottom);
    fill.shader.apply_opacity(alpha);
    draw::fill(canvas, &outline, &fill);
    let (edge, edge_alpha) = t.hairline;
    let hairline = Stroke { width: 1.0, ..Stroke::default() };
    canvas.stroke_path(
        &outline,
        &draw::solid(edge, edge_alpha * alpha * 1.6),
        &hairline,
        Transform::identity(),
        None,
    );

    let (cx, cy, u) = (tile.x() + side / 2.0, tile.y() + side / 2.0, side / 10.0);
    let pen = Pen { width: (side * 0.08).max(1.3), paint: draw::solid(ink, 0.9 * alpha) };
    let mut pb = PathBuilder::new();
    match kind {
        Kind::Executable => {
            pb.move_to(cx - u * 2.6, cy - u * 1.8);
            pb.line_to(cx - u * 0.8, cy);
            pb.line_to(cx - u * 2.6, cy + u * 1.8);
            pb.move_to(cx + u * 0.2, cy + u * 1.9);
            pb.line_to(cx + u * 2.6, cy + u * 1.9);
        }
        Kind::Code => {
            pb.move_to(cx - u * 1.3, cy - u * 1.9);
            pb.line_to(cx - u * 3.0, cy);
            pb.line_to(cx - u * 1.3, cy + u * 1.9);
            pb.move_to(cx + u * 1.3, cy - u * 1.9);
            pb.line_to(cx + u * 3.0, cy);
            pb.line_to(cx + u * 1.3, cy + u * 1.9);
            pb.move_to(cx + u * 0.6, cy - u * 2.3);
            pb.line_to(cx - u * 0.6, cy + u * 2.3);
        }
        Kind::Prose | Kind::Pdf => {
            for (i, w) in [5.0_f32, 5.0, 3.2].iter().enumerate() {
                let y = cy - u * 1.8 + i as f32 * u * 1.8;
                pb.move_to(cx - u * 2.5, y);
                pb.line_to(cx - u * 2.5 + w * u, y);
            }
        }
        Kind::Folder => {
            pb.move_to(cx - u * 3.0, cy + u * 2.2);
            pb.line_to(cx - u * 3.0, cy - u * 2.0);
            pb.line_to(cx - u * 0.9, cy - u * 2.0);
            pb.line_to(cx + u * 0.1, cy - u * 1.0);
            pb.line_to(cx + u * 3.0, cy - u * 1.0);
            pb.line_to(cx + u * 3.0, cy + u * 2.2);
            pb.close();
        }
        Kind::Archive => {
            // A box with its lid and a handle.
            if let Some(r) = Rect::from_xywh(cx - u * 2.6, cy - u * 1.2, u * 5.2, u * 3.4) {
                pb.push_rect(r);
            }
            pb.move_to(cx - u * 3.0, cy - u * 2.2);
            pb.line_to(cx + u * 3.0, cy - u * 2.2);
            pb.move_to(cx - u * 0.9, cy + u * 0.1);
            pb.line_to(cx + u * 0.9, cy + u * 0.1);
        }
        Kind::Audio => {
            for (i, h) in [1.2_f32, 2.8, 4.4, 2.2, 3.4].iter().enumerate() {
                let x = cx - u * 2.4 + i as f32 * u * 1.2;
                pb.move_to(x, cy - h * u / 2.0);
                pb.line_to(x, cy + h * u / 2.0);
            }
        }
        Kind::Video => {
            pb.move_to(cx - u * 1.4, cy - u * 2.2);
            pb.line_to(cx + u * 2.2, cy);
            pb.line_to(cx - u * 1.4, cy + u * 2.2);
            pb.close();
        }
        Kind::Image | Kind::Vector => {
            pb.move_to(cx - u * 3.0, cy + u * 2.0);
            pb.line_to(cx - u * 1.0, cy - u * 0.4);
            pb.line_to(cx + u * 0.4, cy + u * 1.0);
            pb.line_to(cx + u * 1.4, cy);
            pb.line_to(cx + u * 3.0, cy + u * 2.0);
            pb.push_circle(cx + u * 1.3, cy - u * 2.0, u * 0.8);
        }
        Kind::Binary => {
            for (dx, dy) in [(-1.3, -1.3), (1.3, -1.3), (-1.3, 1.3), (1.3, 1.3)] {
                pb.push_circle(cx + dx * u, cy + dy * u, u * 0.8);
            }
        }
        Kind::Missing => {
            pb.move_to(cx - u * 1.8, cy - u * 1.8);
            pb.line_to(cx + u * 1.8, cy + u * 1.8);
            pb.move_to(cx + u * 1.8, cy - u * 1.8);
            pb.line_to(cx - u * 1.8, cy + u * 1.8);
        }
        Kind::Empty => {
            pb.move_to(cx - u * 1.6, cy);
            pb.line_to(cx + u * 1.6, cy);
        }
    }
    if let Some(path) = pb.finish() {
        pen.stroke(canvas, &path);
    }
}

struct Pen {
    width: f32,
    paint: Paint<'static>,
}

impl Pen {
    fn stroke(&self, canvas: &mut Pixmap, path: &tiny_skia::Path) {
        let stroke = Stroke {
            width: self.width,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        canvas.stroke_path(path, &self.paint, &stroke, Transform::identity(), None);
    }
}

fn darken(hex: u32) -> u32 {
    let [_, r, g, b] = hex.to_be_bytes();
    let d = |c: u8| (f32::from(c) * 0.82) as u32;
    (d(r) << 16) | (d(g) << 8) | d(b)
}
