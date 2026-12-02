//! Focus highlight: after a Focus shortcut, an accent ring briefly outlines
//! the window that received focus, just inside its edge (an outside ring
//! would cover the neighbour across a narrow gap).
//!
//! One transparent click-through window over the focused window; the fade is
//! a single Core Animation keyframe animation on the ring's layer, so a new
//! flash cancels the running one by replacing it.

use std::cell::{Cell, OnceCell};

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSBackingStoreType, NSColor, NSStatusWindowLevel, NSView, NSWindow,
    NSWindowCollectionBehavior, NSWindowStyleMask,
};
use objc2_foundation::{NSArray, NSNumber, NSRect, NSString};
use objc2_quartz_core::{CAKeyframeAnimation, CAMediaTiming, CAMediaTimingFunction};

use super::{animate, screens, timer};
use crate::layout::Rect;

/// Seconds: fade in (ease-out), hold, fade out (ease-in).
const FADE_IN: f64 = 0.12;
const HOLD: f64 = 0.35;
const FADE_OUT: f64 = 0.25;
const TOTAL: f64 = FADE_IN + HOLD + FADE_OUT;
/// Ring width and corner radius in points; the radius matches window corners.
const WIDTH: f64 = 3.0;
const RADIUS: f64 = 12.0;

struct Flash {
    window: Retained<NSWindow>,
    ring: Retained<NSView>,
}

thread_local! {
    static FLASH: OnceCell<Flash> = const { OnceCell::new() };
    /// Bumped by every flash, so an earlier flash's end does not hide a newer one.
    static GENERATION: Cell<u64> = const { Cell::new(0) };
}

fn create(mtm: MainThreadMarker) -> Flash {
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            mtm.alloc(),
            NSRect::ZERO,
            NSWindowStyleMask::Borderless,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    unsafe { window.setReleasedWhenClosed(false) };
    window.setOpaque(false);
    window.setHasShadow(false);
    window.setIgnoresMouseEvents(true);
    window.setBackgroundColor(Some(&NSColor::clearColor()));
    window.setLevel(NSStatusWindowLevel);
    window.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::Transient
            | NSWindowCollectionBehavior::IgnoresCycle,
    );

    let root = NSView::initWithFrame(mtm.alloc(), NSRect::ZERO);
    root.setWantsLayer(true);
    window.setContentView(Some(&root));
    let ring = NSView::initWithFrame(mtm.alloc(), NSRect::ZERO);
    ring.setWantsLayer(true);
    ring.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
    if let Some(layer) = ring.layer() {
        layer.setCornerRadius(RADIUS);
        layer.setBorderWidth(WIDTH);
    }
    root.addSubview(&ring);
    Flash { window, ring }
}

/// Flashes the ring over `frame` (a window frame in top-left global
/// coordinates). Replaces a flash still running.
pub fn show(frame: Rect, mtm: MainThreadMarker) {
    FLASH.with(|cell| {
        let f = cell.get_or_init(|| create(mtm));
        let Some(layer) = f.ring.layer() else { return };
        let generation = GENERATION.get() + 1;
        GENERATION.set(generation);
        f.window.setFrame_display(screens::to_appkit(frame, mtm), false);
        layer.removeAllAnimations();
        // Resolved on every flash, so accent and appearance changes apply.
        layer.setBorderColor(Some(&NSColor::controlAccentColor().CGColor()));
        if animate::reduce_motion() {
            // No fades: the ring shows at full strength for the whole flash.
            f.ring.setAlphaValue(1.0);
        } else {
            f.ring.setAlphaValue(0.0); // where the fade ends
            layer.addAnimation_forKey(&fade(), Some(&NSString::from_str("flash")));
        }
        f.window.orderFrontRegardless();
        let window = f.window.clone();
        timer::run_later(TOTAL, move || {
            if GENERATION.get() == generation {
                window.orderOut(None);
            }
        });
    });
}

/// Opacity 0 → 1 (ease-out) → hold → 0 (ease-in), over `TOTAL` seconds.
fn fade() -> Retained<CAKeyframeAnimation> {
    let anim = CAKeyframeAnimation::animationWithKeyPath(Some(&NSString::from_str("opacity")));
    let n = NSNumber::new_f64;
    let values = NSArray::from_retained_slice(&[n(0.0), n(1.0), n(1.0), n(0.0)]);
    // SAFETY: an array of NSNumber is an array of objects; `values` only
    // needs to hold NSNumbers for a keyframe animation on opacity.
    unsafe { anim.setValues(Some(&Retained::cast_unchecked::<NSArray>(values))) };
    anim.setKeyTimes(Some(&NSArray::from_retained_slice(&[n(0.0), n(FADE_IN / TOTAL), n((FADE_IN + HOLD) / TOTAL), n(1.0)])));
    let curve = CAMediaTimingFunction::functionWithControlPoints;
    anim.setTimingFunctions(Some(&NSArray::from_retained_slice(&[
        curve(0.215, 0.61, 0.355, 1.0),
        curve(0.0, 0.0, 1.0, 1.0),
        curve(0.55, 0.055, 0.675, 0.19),
    ])));
    anim.setDuration(TOTAL);
    anim
}
