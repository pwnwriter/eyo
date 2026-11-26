use tiny_skia::{PathBuilder, Pixmap, Rect};

use super::draw;
use super::minimap::page_with_alpha;
use crate::fs::Kind;
use crate::ui::theme;

pub fn draw(canvas: &mut Pixmap, area: Rect, kind: Kind, hidden: bool) {
    match kind {
        Kind::Folder => folder(canvas, area, hidden),
        _ => document(canvas, area, kind),
    }
}

fn folder(canvas: &mut Pixmap, area: Rect, hidden: bool) {
    let body = draw::fit(area, 1.3);
    let alpha = if hidden { 0.45 } else { 1.0 };
    let (x, y, w, h) =
        (body.x(), body.y() + body.height() * 0.06, body.width(), body.height() * 0.88);
    let r = w * 0.055;
    let tab_h = h * 0.13;

    // Back plate with its tab.
    let back = Rect::from_xywh(x, y + tab_h * 0.7, w, h - tab_h * 0.7);
    let tab = Rect::from_xywh(x, y, w * 0.4, tab_h * 2.0);
    if let Some(shadow) = back {
        draw::shadow(canvas, shadow, r, theme::get().shadow * 0.8 * alpha);
    }
    for rect in [back, tab].into_iter().flatten() {
        if let Some(path) = draw::rounded(rect, r) {
            draw::fill(canvas, &path, &draw::solid(theme::get().folder_back, alpha));
        }
    }

    // A sheet of paper peeking out.
    if let Some(sheet) = Rect::from_xywh(x + w * 0.06, y + tab_h * 1.2, w * 0.88, h * 0.5)
        .and_then(|rect| draw::rounded(rect, r * 0.6))
    {
        draw::fill(canvas, &sheet, &draw::solid(theme::get().sheet, 0.92 * alpha));
    }

    // Front flap with a soft vertical gradient and a top highlight.
    let Some(front) = Rect::from_xywh(x, y + tab_h * 1.9, w, h - tab_h * 1.9) else {
        return;
    };
    if let Some(path) = draw::rounded(front, r) {
        let mut paint = draw::vertical(front, theme::get().folder_top, theme::get().folder_bottom);
        if hidden {
            paint = draw::solid(theme::get().folder_bottom, alpha);
        }
        draw::fill(canvas, &path, &paint);
    }
    draw::fill_rect(
        canvas,
        front.x() + r,
        front.y(),
        front.width() - 2.0 * r,
        1.0_f32.max(h * 0.012),
        &draw::solid(0xffffff, 0.35 * alpha),
    );
}

fn document(canvas: &mut Pixmap, area: Rect, kind: Kind) {
    let alpha = if kind == Kind::Missing { 0.4 } else { 1.0 };
    let Some(card) = page_with_alpha(canvas, area, alpha) else {
        return;
    };

    let (cx, cy) = (card.x() + card.width() / 2.0, card.y() + card.height() * 0.54);
    let u = card.width() / 10.0; // glyph unit
    match kind {
        Kind::Archive => zipper(canvas, card, cx, u),
        Kind::Audio => waveform(canvas, cx, cy, u),
        Kind::Video => play(canvas, cx, cy, u, theme::get().red),
        Kind::Executable => prompt(canvas, cx, cy, u),
        Kind::Image | Kind::Vector => landscape(canvas, cx, cy, u),
        Kind::Pdf => {
            lines(canvas, cx, cy, u, theme::get().muted);
            badge(canvas, card, theme::get().red);
        }
        Kind::Binary => hex_grid(canvas, cx, cy, u),
        Kind::Code | Kind::Prose => lines(canvas, cx, cy, u, theme::get().muted),
        Kind::Missing => cross(canvas, cx, cy, u),
        Kind::Empty | Kind::Folder => {}
    }
}

fn zipper(canvas: &mut Pixmap, card: Rect, cx: f32, u: f32) {
    let paint = draw::solid(theme::get().yellow, 0.9);
    let mut y = card.y() + u * 0.8;
    let mut left = true;
    while y < card.y() + card.height() * 0.62 {
        let x = if left { cx - u * 0.9 } else { cx };
        draw::fill_rect(canvas, x, y, u * 0.9, u * 0.45, &paint);
        y += u * 0.45;
        left = !left;
    }
    if let Some(pull) = Rect::from_xywh(cx - u * 0.75, y + u * 0.2, u * 1.5, u * 2.0)
        .and_then(|r| draw::rounded(r, u * 0.35))
    {
        draw::fill(canvas, &pull, &paint);
        if let Some(slot) = Rect::from_xywh(cx - u * 0.25, y + u * 1.2, u * 0.5, u * 0.6)
            .and_then(|r| draw::rounded(r, u * 0.2))
        {
            draw::fill(canvas, &slot, &draw::solid(theme::get().card, 1.0));
        }
    }
}

fn waveform(canvas: &mut Pixmap, cx: f32, cy: f32, u: f32) {
    const HEIGHTS: [f32; 7] = [0.35, 0.7, 1.0, 0.55, 0.85, 0.45, 0.25];
    let paint = draw::solid(theme::get().purple, 0.95);
    let bar = u * 0.55;
    let step = u * 0.95;
    let x0 = cx - step * 3.0 - bar / 2.0;
    for (i, h) in HEIGHTS.iter().enumerate() {
        let len = h * u * 4.2;
        if let Some(path) = Rect::from_xywh(x0 + i as f32 * step, cy - len / 2.0, bar, len)
            .and_then(|r| draw::rounded(r, bar / 2.0))
        {
            draw::fill(canvas, &path, &paint);
        }
    }
}

fn play(canvas: &mut Pixmap, cx: f32, cy: f32, u: f32, color: u32) {
    if let Some(circle) = PathBuilder::from_circle(cx, cy, u * 2.4) {
        draw::fill(canvas, &circle, &draw::solid(color, 0.18));
    }
    let s = u * 0.95;
    let mut pb = PathBuilder::new();
    pb.move_to(cx - s * 0.7, cy - s);
    pb.line_to(cx + s, cy);
    pb.line_to(cx - s * 0.7, cy + s);
    pb.close();
    if let Some(tri) = pb.finish() {
        draw::fill(canvas, &tri, &draw::solid(color, 1.0));
    }
}

fn prompt(canvas: &mut Pixmap, cx: f32, cy: f32, u: f32) {
    let stroke = tiny_skia::Stroke {
        width: u * 0.6,
        line_cap: tiny_skia::LineCap::Round,
        line_join: tiny_skia::LineJoin::Round,
        ..Default::default()
    };
    let mut pb = PathBuilder::new();
    pb.move_to(cx - u * 2.0, cy - u * 1.2);
    pb.line_to(cx - u * 0.8, cy);
    pb.line_to(cx - u * 2.0, cy + u * 1.2);
    pb.move_to(cx + u * 0.1, cy + u * 1.2);
    pb.line_to(cx + u * 2.0, cy + u * 1.2);
    if let Some(path) = pb.finish() {
        canvas.stroke_path(
            &path,
            &draw::solid(theme::get().green, 1.0),
            &stroke,
            tiny_skia::Transform::identity(),
            None,
        );
    }
}

fn landscape(canvas: &mut Pixmap, cx: f32, cy: f32, u: f32) {
    if let Some(sun) = PathBuilder::from_circle(cx + u * 1.2, cy - u * 1.3, u * 0.7) {
        draw::fill(canvas, &sun, &draw::solid(theme::get().yellow, 0.95));
    }
    let mut pb = PathBuilder::new();
    pb.move_to(cx - u * 2.8, cy + u * 1.8);
    pb.line_to(cx - u * 0.8, cy - u * 0.8);
    pb.line_to(cx + u * 0.4, cy + u * 0.6);
    pb.line_to(cx + u * 1.2, cy - u * 0.2);
    pb.line_to(cx + u * 2.8, cy + u * 1.8);
    pb.close();
    if let Some(hills) = pb.finish() {
        draw::fill(canvas, &hills, &draw::solid(theme::get().blue, 0.95));
    }
}

fn lines(canvas: &mut Pixmap, cx: f32, cy: f32, u: f32, color: u32) {
    let paint = draw::solid(color, 0.9);
    for (i, w) in [4.6_f32, 3.6, 4.2, 2.6].iter().enumerate() {
        draw::pill(
            canvas,
            cx - u * 2.3,
            cy - u * 1.6 + i as f32 * u * 1.1,
            w * u,
            u * 0.45,
            &paint,
        );
    }
}

fn hex_grid(canvas: &mut Pixmap, cx: f32, cy: f32, u: f32) {
    const BITS: [u8; 4] = [0b1011, 0b0110, 0b1101, 0b0011];
    for (row, bits) in BITS.iter().enumerate() {
        for col in 0..4 {
            let on = bits >> (3 - col) & 1 == 1;
            let paint = draw::solid(
                if on { theme::get().cyan } else { theme::get().muted },
                if on { 0.95 } else { 0.5 },
            );
            if let Some(dot) = PathBuilder::from_circle(
                cx - u * 1.65 + col as f32 * u * 1.1,
                cy - u * 1.65 + row as f32 * u * 1.1,
                u * 0.32,
            ) {
                draw::fill(canvas, &dot, &paint);
            }
        }
    }
}

fn cross(canvas: &mut Pixmap, cx: f32, cy: f32, u: f32) {
    let stroke = tiny_skia::Stroke {
        width: u * 0.5,
        line_cap: tiny_skia::LineCap::Round,
        ..Default::default()
    };
    let mut pb = PathBuilder::new();
    pb.move_to(cx - u, cy - u);
    pb.line_to(cx + u, cy + u);
    pb.move_to(cx + u, cy - u);
    pb.line_to(cx - u, cy + u);
    if let Some(path) = pb.finish() {
        canvas.stroke_path(
            &path,
            &draw::solid(theme::get().red, 0.8),
            &stroke,
            tiny_skia::Transform::identity(),
            None,
        );
    }
}

fn badge(canvas: &mut Pixmap, card: Rect, color: u32) {
    let h = card.height() * 0.14;
    if let Some(path) = Rect::from_xywh(
        card.x() + card.width() * 0.12,
        card.bottom() - h * 1.6,
        card.width() * 0.4,
        h,
    )
    .and_then(|r| draw::rounded(r, h * 0.3))
    {
        draw::fill(canvas, &path, &draw::solid(color, 0.95));
    }
}
