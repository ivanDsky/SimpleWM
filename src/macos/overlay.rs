//! Drop-target preview while dragging a window, Loop-style: a blurred,
//! blue-tinted rounded panel that grows in from 90% scale, morphs between
//! slots, and fades out on drop.
//!
//! One transparent click-through window covers the cursor's screen; only the
//! panel inside it moves, so every animation is a Core Animation layer change
//! (GPU, display refresh rate) rather than a window-server frame change.

use std::cell::{Cell, OnceCell};
use std::ptr::NonNull;

use block2::{DynBlock, RcBlock, StackBlock};
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2::runtime::Bool;
use objc2_app_kit::{
    NSAnimatablePropertyContainer, NSAnimationContext, NSAutoresizingMaskOptions, NSBackingStoreType, NSBezierPath,
    NSColor, NSImage, NSImageResizingMode, NSStatusWindowLevel, NSView, NSVisualEffectBlendingMode,
    NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView, NSWindow, NSWindowCollectionBehavior,
    NSWindowStyleMask,
};
use objc2_foundation::{NSEdgeInsets, NSPoint, NSRect, NSSize};
use objc2_quartz_core::CAMediaTimingFunction;

use super::{animate, screens};
use crate::layout::Rect;
use crate::prefs::{self, PreviewStyle};

/// Gap between the preview and the slot edges, in points.
const INSET: f64 = 6.0;
const RADIUS: f64 = 12.0;
const BORDER: f64 = 2.0;
const TINT_ALPHA: f64 = 0.18;
/// Solid style: no blur behind, so a stronger fill carries the shape.
const SOLID_ALPHA: f64 = 0.35;
const BORDER_ALPHA: f64 = 0.9;
/// Entrance and slot-to-slot morph. Exit is faster: the drop already happened.
const SHOW_SECS: f64 = 0.25;
const HIDE_SECS: f64 = 0.15;
/// The panel grows in from this scale instead of from nothing, so it reads as
/// appearing in place rather than flying in.
const ENTER_SCALE: f64 = 0.9;

struct Overlay {
    window: Retained<NSWindow>,
    /// Animated container: blur underneath, blue tint and border on top.
    panel: Retained<NSView>,
    blur: Retained<NSVisualEffectView>,
    tint: Retained<NSView>,
}

thread_local! {
    static OVERLAY: OnceCell<Overlay> = const { OnceCell::new() };
    static SCREEN: Cell<Option<Rect>> = const { Cell::new(None) };
    static VISIBLE: Cell<bool> = const { Cell::new(false) };
    /// Bumped by every show/hide, so a fade-out finishing after a new show
    /// does not order the window out.
    static GENERATION: Cell<u64> = const { Cell::new(0) };
}

fn create(mtm: MainThreadMarker) -> Overlay {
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

    let fill = NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable;
    let panel = NSView::initWithFrame(mtm.alloc(), NSRect::ZERO);
    panel.setWantsLayer(true);
    root.addSubview(&panel);

    let blur = NSVisualEffectView::initWithFrame(mtm.alloc(), NSRect::ZERO);
    blur.setMaterial(NSVisualEffectMaterial::HUDWindow);
    blur.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
    blur.setState(NSVisualEffectState::Active);
    blur.setMaskImage(Some(&rounded_mask()));
    blur.setAutoresizingMask(fill);
    panel.addSubview(&blur);

    let tint = NSView::initWithFrame(mtm.alloc(), NSRect::ZERO);
    tint.setWantsLayer(true);
    tint.setAutoresizingMask(fill);
    if let Some(layer) = tint.layer() {
        layer.setCornerRadius(RADIUS);
        layer.setBorderWidth(BORDER);
    }
    panel.addSubview(&tint);

    Overlay { window, panel, blur, tint }
}

/// Stretchable rounded-rect mask: the supported way to round a behind-window blur.
fn rounded_mask() -> Retained<NSImage> {
    let side = 2.0 * RADIUS + 1.0;
    let draw = RcBlock::new(|r: NSRect| -> Bool {
        NSColor::blackColor().set();
        NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(r, RADIUS, RADIUS).fill();
        Bool::YES
    });
    let image = NSImage::imageWithSize_flipped_drawingHandler(NSSize::new(side, side), false, &draw);
    image.setCapInsets(NSEdgeInsets { top: RADIUS, left: RADIUS, bottom: RADIUS, right: RADIUS });
    image.setResizingMode(NSImageResizingMode::Stretch);
    image
}

/// Applies the preview style from Settings. Runs on every entrance, which
/// also refreshes layer colors (resolved once per appearance) after
/// light/dark switches.
fn paint(blur: &NSView, tint: &NSView) {
    let style = prefs::preview_style();
    blur.setHidden(style != PreviewStyle::Glass);
    if let Some(layer) = tint.layer() {
        let blue = NSColor::systemBlueColor();
        let fill = match style {
            PreviewStyle::Glass => TINT_ALPHA,
            PreviewStyle::Outline => 0.0,
            PreviewStyle::Solid => SOLID_ALPHA,
        };
        layer.setBackgroundColor(Some(&blue.colorWithAlphaComponent(fill).CGColor()));
        layer.setBorderColor(Some(&blue.colorWithAlphaComponent(BORDER_ALPHA).CGColor()));
    }
}

/// Top-left global `r` into the overlay window's bottom-left local space.
fn local(r: Rect, screen: Rect) -> NSRect {
    NSRect::new(NSPoint::new(r.x - screen.x, screen.h - (r.y - screen.y) - r.h), NSSize::new(r.w, r.h))
}

fn scaled(r: NSRect, k: f64) -> NSRect {
    let size = NSSize::new(r.size.width * k, r.size.height * k);
    let origin = NSPoint::new(
        r.origin.x + (r.size.width - size.width) / 2.0,
        r.origin.y + (r.size.height - size.height) / 2.0,
    );
    NSRect::new(origin, size)
}

/// Runs `changes` (made through `animator()` proxies) as one animation with
/// Loop's "snappy" curve: fast start, long soft settle. Implicit animation is
/// on so the blur and tint subviews resize in step with the panel.
fn animated(secs: f64, changes: impl Fn(), completion: Option<&DynBlock<dyn Fn()>>) {
    let timing = CAMediaTimingFunction::functionWithControlPoints(0.22, 1.0, 0.47, 1.0);
    let group = StackBlock::new(|ctx: NonNull<NSAnimationContext>| {
        let ctx = unsafe { ctx.as_ref() };
        ctx.setDuration(secs);
        ctx.setTimingFunction(Some(&timing));
        ctx.setAllowsImplicitAnimation(true);
        changes();
    });
    NSAnimationContext::runAnimationGroup_completionHandler(&group, completion);
}

/// Shows the preview over `slot` on `screen` (both top-left global
/// coordinates), or morphs it there if it is already showing.
pub fn show(slot: Rect, screen: Rect, mtm: MainThreadMarker) {
    OVERLAY.with(|cell| {
        let o = cell.get_or_init(|| create(mtm));
        GENERATION.set(GENERATION.get() + 1);
        let target = local(slot.inset(INSET), screen);
        let reduce = animate::reduce_motion();

        let new_screen = SCREEN.replace(Some(screen)) != Some(screen);
        let was_visible = VISIBLE.replace(true);
        if new_screen {
            o.window.setFrame_display(screens::to_appkit(screen, mtm), false);
        }
        if new_screen || !was_visible {
            paint(&o.blur, &o.tint);
            o.panel.setFrame(if reduce { target } else { scaled(target, ENTER_SCALE) });
            o.panel.setAlphaValue(0.0);
            o.window.orderFrontRegardless();
        }
        // Reduce Motion: no movement or scaling, only the opacity fade.
        if reduce {
            o.panel.setFrame(target);
        }
        animated(
            SHOW_SECS,
            || {
                let panel = o.panel.animator();
                if !reduce {
                    panel.setFrame(target);
                }
                panel.setAlphaValue(1.0);
            },
            None,
        );
    });
}

pub fn hide() {
    if !VISIBLE.replace(false) {
        return;
    }
    OVERLAY.with(|cell| {
        let Some(o) = cell.get() else { return };
        let generation = GENERATION.get() + 1;
        GENERATION.set(generation);
        let window = o.window.clone();
        let done = RcBlock::new(move || {
            if GENERATION.get() == generation {
                window.orderOut(None);
            }
        });
        animated(HIDE_SECS, || o.panel.animator().setAlphaValue(0.0), Some(&done));
    });
}
