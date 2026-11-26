use std::fs::File;
use std::io::Read;
use std::path::Path;

use anyhow::{Context, Result};
use tiny_skia::{Pixmap, Rect, Stroke, Transform};

use super::draw;
use super::syntax::{self, Class};
use crate::fs::Kind;
use crate::ui::theme;

/// Columns of text mapped onto the card's width.
const COLUMNS: f32 = 56.0;

pub fn draw(canvas: &mut Pixmap, area: Rect, path: &Path, kind: Kind) -> Result<()> {
    let mut head = Vec::with_capacity(8192);
    File::open(path)?.take(8192).read_to_end(&mut head)?;
    let text = String::from_utf8_lossy(&head);

    let card = blank_page(canvas, area).context("degenerate card")?;
    let fold = card.width() * 0.16;
    let pad = card.width() * 0.11;
    let inner = Rect::from_ltrb(
        card.left() + pad,
        card.top() + pad + fold * 0.35,
        card.right() - pad,
        card.bottom() - pad,
    )
    .context("degenerate card")?;

    let t = theme::get();
    let char_w = inner.width() / COLUMNS;
    let pitch = (card.height() / 34.0).max(3.0);
    let bar = (pitch * 0.55).max(1.5);

    let mut y = inner.top();
    for line in text.lines() {
        if y + bar > inner.bottom() {
            break;
        }
        let whole_line = match kind {
            Kind::Prose => Some(syntax::prose(line)),
            _ if syntax::is_comment(line) => Some(Class::Comment),
            _ => None,
        };
        for (col, token) in syntax::tokens(line) {
            let class = whole_line.unwrap_or_else(|| syntax::classify(token));
            let alpha = if matches!(class, Class::Comment | Class::Plain) { 0.8 } else { 0.95 };
            let x = inner.left() + col as f32 * char_w;
            if x >= inner.right() {
                break;
            }
            let w = (token.chars().count() as f32 * char_w).min(inner.right() - x);
            draw::pill(canvas, x, y, w, bar, &draw::solid(class.color(t), alpha));
        }
        y += pitch;
    }
    Ok(())
}

/// A shadowed, dog-eared page centred in `area`; returns the card's bounds.
pub fn blank_page(canvas: &mut Pixmap, area: Rect) -> Option<Rect> {
    page_with_alpha(canvas, area, 1.0)
}

pub fn page_with_alpha(canvas: &mut Pixmap, area: Rect, alpha: f32) -> Option<Rect> {
    let t = theme::get();
    let card = draw::fit(area, 0.78);
    let radius = (card.width() * 0.06).max(2.0);
    let fold = card.width() * 0.16;
    let path = draw::page(card, radius, fold)?;

    draw::shadow(canvas, card, radius, t.shadow * alpha);
    draw::fill(canvas, &path, &draw::solid(t.card, alpha));
    outline(canvas, &path, t.card_edge);

    let mut pb = tiny_skia::PathBuilder::new();
    pb.move_to(card.right() - fold, card.top());
    pb.line_to(card.right() - fold, card.top() + fold * 0.8);
    pb.quad_to(
        card.right() - fold,
        card.top() + fold,
        card.right() - fold * 0.8,
        card.top() + fold,
    );
    pb.line_to(card.right(), card.top() + fold);
    pb.close();
    if let Some(ear) = pb.finish() {
        draw::fill(canvas, &ear, &draw::solid(t.fold, alpha));
        outline(canvas, &ear, t.card_edge);
    }
    Some(card)
}

fn outline(canvas: &mut Pixmap, path: &tiny_skia::Path, color: u32) {
    let stroke = Stroke { width: 1.0, ..Stroke::default() };
    canvas.stroke_path(path, &draw::solid(color, 1.0), &stroke, Transform::identity(), None);
}
