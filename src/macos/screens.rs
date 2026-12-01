//! NSScreen geometry converted to top-left-origin global coordinates.

use objc2::MainThreadMarker;
use objc2_app_kit::NSScreen;
use objc2_foundation::{NSPoint, NSRect, NSSize};

use crate::layout::{Rect, Screen};

fn primary_height(mtm: MainThreadMarker) -> f64 {
    NSScreen::screens(mtm).firstObject().map_or(0.0, |s| s.frame().size.height)
}

fn flip(r: NSRect, primary_h: f64) -> Rect {
    Rect::new(r.origin.x, primary_h - (r.origin.y + r.size.height), r.size.width, r.size.height)
}

pub fn all(mtm: MainThreadMarker) -> Vec<Screen> {
    let screens = NSScreen::screens(mtm);
    let ph = primary_height(mtm);
    screens
        .iter()
        .map(|s| Screen { frame: flip(s.frame(), ph), visible: flip(s.visibleFrame(), ph) })
        .collect()
}

/// Top-left global rect back to AppKit's bottom-left coordinates.
pub fn to_appkit(r: Rect, mtm: MainThreadMarker) -> NSRect {
    let ph = primary_height(mtm);
    NSRect::new(NSPoint::new(r.x, ph - (r.y + r.h)), NSSize::new(r.w, r.h))
}
