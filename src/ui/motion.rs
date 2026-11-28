//! Small, quick motion shared by every screen: easing, a fading trail
//! behind a moved cursor, rows arriving one after another, text typed out.
//! `EYO_MOTION=off` turns it all off; everything then lands at once.

use std::sync::LazyLock;
use std::time::{Duration, Instant};

/// How often to draw while something moves.
pub const FRAME: Duration = Duration::from_millis(16);
pub const TRAIL: Duration = Duration::from_millis(220);
/// The gap between one row of a cascade and the next.
pub const STAGGER: Duration = Duration::from_millis(14);
pub const TYPE: Duration = Duration::from_millis(220);

static ENABLED: LazyLock<bool> = LazyLock::new(|| {
    let value = std::env::var("EYO_MOTION").unwrap_or_default().to_ascii_lowercase();
    !matches!(value.as_str(), "off" | "0" | "no" | "none" | "reduce" | "false")
});

pub fn enabled() -> bool {
    *ENABLED
}

/// Fast at first, gentle at the end.
pub fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// How far through `length` we are since `at`, from 0 to 1 (0 before it
/// starts); always 1 with motion off.
pub fn progress(at: Instant, length: Duration) -> f32 {
    if !enabled() {
        return 1.0;
    }
    match Instant::now().checked_duration_since(at) {
        Some(d) => (d.as_secs_f32() / length.as_secs_f32()).min(1.0),
        None => 0.0,
    }
}

/// The share of the way to a target to move this frame, the same whatever
/// the frame rate: `speed` is how many e-foldings per second.
pub fn glide(dt: Duration, speed: f32) -> f32 {
    if !enabled() {
        return 1.0;
    }
    1.0 - (-dt.as_secs_f32().min(0.25) * speed).exp()
}

/// Where a cursor was a moment ago, fading behind it.
#[derive(Debug, Default)]
pub struct Trail {
    last: Option<usize>,
    from: Option<(usize, Instant)>,
}

impl Trail {
    /// Note where the cursor is now; a move leaves a trail.
    pub fn follow(&mut self, cursor: usize) {
        if self.last.is_some_and(|l| l != cursor) && enabled() {
            self.from = self.last.map(|l| (l, Instant::now()));
        }
        self.last = Some(cursor);
    }

    pub fn reset(&mut self, cursor: usize) {
        self.last = Some(cursor);
        self.from = None;
    }

    /// How strongly row `i` glows, from 1 just after the move to 0.
    pub fn glow(&self, i: usize) -> f32 {
        match self.from {
            Some((row, at)) if row == i => 1.0 - ease(progress(at, TRAIL)),
            _ => 0.0,
        }
    }

    pub fn busy(&self) -> bool {
        self.from.is_some_and(|(_, at)| progress(at, TRAIL) < 1.0)
    }
}

/// Rows that arrive one after another, top to bottom.
#[derive(Debug, Default)]
pub struct Cascade {
    at: Option<Instant>,
}

impl Cascade {
    pub fn start(&mut self) {
        self.at = enabled().then(Instant::now);
    }

    /// Whether row `n` (counted from the top of the screen) has arrived.
    pub fn shows(&self, n: usize) -> bool {
        self.at.is_none_or(|at| at.elapsed() >= STAGGER * n.min(40) as u32)
    }

    pub fn busy(&self) -> bool {
        self.at.is_some_and(|at| at.elapsed() < STAGGER * 41)
    }
}

/// `text` typed out over a moment from `at`.
pub fn typed(text: &str, at: Instant) -> String {
    let n = text.chars().count();
    let shown = (n as f32 * ease(progress(at, TYPE))).ceil() as usize;
    text.chars().take(shown).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easing_lands_exactly() {
        assert_eq!(ease(0.0), 0.0);
        assert_eq!(ease(1.0), 1.0);
        assert!(ease(0.5) > 0.8);
        let later = Instant::now() + Duration::from_secs(5);
        assert!(progress(later, TRAIL) == 0.0 || !enabled());
    }

    #[test]
    fn a_moved_cursor_leaves_a_trail() {
        let mut trail = Trail::default();
        trail.follow(3);
        assert_eq!(trail.glow(3), 0.0, "the first position is not a move");
        trail.follow(4);
        assert!(trail.glow(3) > 0.9 || !enabled());
        assert_eq!(trail.glow(4), 0.0);
    }

    #[test]
    fn typing_ends_with_the_whole_text() {
        let long_ago = Instant::now() - Duration::from_secs(1);
        assert_eq!(typed("copied 3 lines", long_ago), "copied 3 lines");
    }
}
