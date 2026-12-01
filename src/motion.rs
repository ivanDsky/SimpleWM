//! Platform-independent animation math for window and preview motion.

use crate::layout::Rect;

/// Window snap glide length, chosen in Settings. Snappy is short enough that a
/// keyboard move never feels laggy and long enough for the eye to follow.
/// Ultra slow is for inspecting the motion frame by frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Glide {
    Off,
    Brisk,
    Snappy,
    Smooth,
    UltraSlow,
}

impl Glide {
    pub const ALL: [Glide; 5] = [Glide::Off, Glide::Brisk, Glide::Snappy, Glide::Smooth, Glide::UltraSlow];

    /// Glide length in seconds; `None` means windows jump.
    pub fn secs(self) -> Option<f64> {
        match self {
            Glide::Off => None,
            Glide::Brisk => Some(0.15),
            Glide::Snappy => Some(0.2),
            Glide::Smooth => Some(0.3),
            Glide::UltraSlow => Some(2.0),
        }
    }

    /// Stable name for persisted preferences.
    pub fn key(self) -> &'static str {
        match self {
            Glide::Off => "off",
            Glide::Brisk => "brisk",
            Glide::Snappy => "snappy",
            Glide::Smooth => "smooth",
            Glide::UltraSlow => "ultra-slow",
        }
    }

    /// Unknown or missing names fall back to the default, Snappy.
    pub fn from_key(key: Option<&str>) -> Glide {
        Glide::ALL.into_iter().find(|g| Some(g.key()) == key).unwrap_or(Glide::Snappy)
    }
}

/// Strong ease-out: most of the travel happens immediately (responsive), then
/// settles softly. Retargeting mid-flight restarts at full speed, so rapid
/// repeated moves stay snappy.
pub fn ease_out_cubic(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// Interpolates `from` -> `to` at progress `p`, unrounded: callers round with
/// `round_edges` or `layout::align` so rounding never makes an edge jitter.
pub fn lerp_rect(from: Rect, to: Rect, p: f64) -> Rect {
    let mix = |a: f64, b: f64| a + (b - a) * p;
    Rect::new(mix(from.x, to.x), mix(from.y, to.y), mix(from.w, to.w), mix(from.h, to.h))
}

/// Whole-point frame whose four edges are `r`'s edges rounded, so the window
/// server never gets sub-point frames (blurry redraws) and, unlike rounding
/// origin and size separately, the far edges move monotonically too.
pub fn round_edges(r: Rect) -> Rect {
    let (x, y) = (r.x.round(), r.y.round());
    Rect::new(x, y, (r.x + r.w).round() - x, (r.y + r.h).round() - y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easing_is_pinned_at_both_ends_and_front_loaded() {
        assert_eq!(ease_out_cubic(0.0), 0.0);
        assert_eq!(ease_out_cubic(1.0), 1.0);
        assert_eq!(ease_out_cubic(2.0), 1.0);
        assert!(ease_out_cubic(0.5) > 0.8);
    }

    #[test]
    fn lerp_hits_endpoints_exactly() {
        let a = Rect::new(0.0, 25.0, 360.0, 875.0);
        let b = Rect::new(1080.0, 25.0, 360.0, 875.0);
        assert_eq!(lerp_rect(a, b, 0.0), a);
        assert_eq!(lerp_rect(a, b, 1.0), b);
        assert_eq!(lerp_rect(a, b, 0.5), Rect::new(540.0, 25.0, 360.0, 875.0));
    }

    /// True if `v` never changes direction.
    fn monotonic(v: &[f64]) -> bool {
        v.windows(2).all(|w| w[1] >= w[0]) || v.windows(2).all(|w| w[1] <= w[0])
    }

    #[test]
    fn fixed_size_window_glide_never_jitters_vertically() {
        // Settings (520×400, can't resize) gliding from the middle to the left slot.
        let from = Rect::new(460.0, 263.0, 520.0, 400.0);
        let to = crate::layout::slot_rect(Rect::new(0.0, 25.0, 1440.0, 875.0), crate::layout::Slot::Left, 2.0);
        let ys: Vec<f64> =
            (0..=500).map(|k| crate::layout::align(lerp_rect(from, to, k as f64 / 500.0), (520.0, 400.0)).1).collect();
        assert!(monotonic(&ys));
    }

    #[test]
    fn resizing_glide_never_steps_an_edge_backwards() {
        let from = Rect::new(361.0, 27.0, 718.0, 871.0);
        let to = Rect::new(1081.0, 27.0, 357.0, 871.0);
        let frames: Vec<Rect> = (0..=500).map(|k| round_edges(lerp_rect(from, to, k as f64 / 500.0))).collect();
        assert!(monotonic(&frames.iter().map(|r| r.x).collect::<Vec<_>>()));
        assert!(monotonic(&frames.iter().map(|r| r.right()).collect::<Vec<_>>()));
        assert_eq!(frames[500], to);
    }

    #[test]
    fn glide_round_trips_and_defaults_to_snappy() {
        for g in Glide::ALL {
            assert_eq!(Glide::from_key(Some(g.key())), g);
        }
        assert_eq!(Glide::from_key(None), Glide::Snappy);
        assert_eq!(Glide::from_key(Some("warp")), Glide::Snappy);
    }
}
