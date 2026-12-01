//! Window snapping with a short eased glide, Loop-style: the window's AX
//! position and size are written once per display frame, on the display link.
//!
//! Smoothness rules learned from Loop and Rectangle:
//! - only write attributes that changed (every write makes the app redraw);
//! - position and size are separate AX writes the app may show in different
//!   frames, so pre-move only when growing in place would push the window
//!   past the screen edge and get it clamped (that clamp is a visible "jump");
//! - frames are paced by the display and progress comes from the frame's
//!   display time, so a slow app drops frames instead of stretching the glide;
//! - edges, not origin and size, are rounded to whole points, so no edge
//!   ever steps backwards.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ptr;

use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{NSScreen, NSWorkspace};
use objc2_foundation::{NSObject, NSObjectProtocol, NSProcessInfo, NSRunLoop, NSRunLoopCommonModes};
use objc2_quartz_core::{CACurrentMediaTime, CADisplayLink};

use super::ax::{self, Window};
use super::ffi::*;
use super::timer;
use crate::layout::{self, Rect, Slot};
use crate::{motion, prefs};

/// Cross-display moves: macOS may rescale the window once it lands on the new
/// display, so the final frame is written again after this delay.
const CROSS_SCREEN_RESETTLE: f64 = 0.025;

struct Anim {
    win: Window,
    from: Rect,
    to: Rect,
    area: Rect,
    slot: Slot,
    /// Window spacing from Settings at the time the glide began.
    gap: f64,
    /// Set on the first frame, one frame before it is shown, so the glide
    /// opens with a regular step instead of the time spent waiting for vsync.
    start: Option<f64>,
    /// Glide length in seconds, from Settings at the time the glide began.
    duration: f64,
    /// False for fixed-size windows: only their position glides.
    resizable: bool,
    /// The app did not take the last requested size (minimum size, cell grid).
    refused: bool,
    /// Frame as last written/observed, so unchanged attributes are skipped.
    last: Rect,
    cross_screen: bool,
}

thread_local! {
    static ANIMS: RefCell<HashMap<CGWindowID, Anim>> = RefCell::new(HashMap::new());
    static LINK: RefCell<Option<Retained<CADisplayLink>>> = const { RefCell::new(None) };
    /// Fallback before macOS 14, which has no NSScreen display link.
    static TICKER: Cell<CFRunLoopTimerRef> = const { Cell::new(ptr::null_mut()) };
}

/// Frame interval assumed by the timer fallback for the glide's first step.
const FALLBACK_FRAME: f64 = 1.0 / 60.0;

define_class!(
    // SAFETY: NSObject has no subclassing requirements and Pacer has no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "SimpleWMGlidePacer"]
    struct Pacer;

    impl Pacer {
        #[unsafe(method(frame:))]
        fn frame(&self, link: &CADisplayLink) {
            let shown = link.targetTimestamp();
            tick_at(shown, shown - link.timestamp());
        }
    }
);

impl Pacer {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(());
        unsafe { msg_send![super(this), init] }
    }
}

/// Moves and resizes `win` into `slot` of `area` (top-left coordinates).
/// `animated` glides there for the length chosen in Settings, unless glide is
/// off, Reduce Motion or Low Power Mode is on, or the app has
/// AXEnhancedUserInterface (its frame changes are slow and animated already).
/// Replaces any glide already running for this window, starting from wherever it is now.
pub fn snap(win: &Window, area: Rect, slot: Slot, animated: bool, mtm: MainThreadMarker) {
    let Some(pid) = win.pid() else { return };
    let id = win.id();
    if let Some(id) = id {
        cancel(id);
    }
    let gap = prefs::gap();
    let to = layout::slot_rect(area, slot, gap);
    let duration = prefs::glide().secs().filter(|_| animated && !reduce_motion() && !ax::enhanced_ui(pid));
    if let (Some(duration), Some(id), Some(from)) = (duration, id, win.frame()) {
        if !differs(from, to) {
            return;
        }
        let anim = Anim {
            win: win.clone(),
            from,
            to,
            area,
            slot,
            gap,
            start: None,
            duration,
            resizable: win.can_resize(),
            refused: false,
            last: from,
            cross_screen: !area.contains(from.center()),
        };
        ANIMS.with_borrow_mut(|m| m.insert(id, anim));
        start_ticker(mtm);
        return;
    }
    ax::with_enhanced_ui_off(pid, || settle(win, area, slot, gap));
}

/// Where a gliding window is headed. Mid-glide its live frame matches no slot.
pub fn target_of(id: CGWindowID) -> Option<Rect> {
    ANIMS.with_borrow(|m| m.get(&id).map(|a| a.to))
}

/// Stops a glide in place (e.g. the user grabbed the window).
pub fn cancel(id: CGWindowID) {
    let empty = ANIMS.with_borrow_mut(|m| {
        m.remove(&id);
        m.is_empty()
    });
    if empty {
        stop_ticker();
    }
}

/// Reduce Motion or Low Power Mode: snap and show the preview without motion.
pub fn reduce_motion() -> bool {
    NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
        || NSProcessInfo::processInfo().isLowPowerModeEnabled()
}

/// True if the frames differ by a point or more on any edge.
fn differs(a: Rect, b: Rect) -> bool {
    moved(a, (b.x, b.y)) || resized(a, (b.w, b.h))
}

fn moved(a: Rect, (x, y): (f64, f64)) -> bool {
    (a.x - x).abs() >= 1.0 || (a.y - y).abs() >= 1.0
}

fn resized(a: Rect, (w, h): (f64, f64)) -> bool {
    (a.w - w).abs() >= 1.0 || (a.h - h).abs() >= 1.0
}

/// Writes the final frame for `slot`, touching only what differs. The app may
/// refuse the size (fixed size, minimum width, cell grid); the window is then
/// aligned inside the slot with `layout::place`.
fn settle(win: &Window, area: Rect, slot: Slot, gap: f64) {
    let target = layout::slot_rect(area, slot, gap);
    let Some(mut cur) = win.frame() else { return };
    if !win.can_resize() {
        let origin = layout::place(area, slot, (cur.w, cur.h), gap);
        if moved(cur, origin) {
            win.set_position(origin.0, origin.1);
        }
        return;
    }
    let mut origin = (target.x, target.y);
    if layout::size_first(cur, target, area, !area.contains(cur.center())) && resized(cur, (target.w, target.h)) {
        win.set_size(target.w, target.h);
        if let Some((w, h)) = win.size() {
            (cur.w, cur.h) = (w, h);
        }
        origin = layout::place(area, slot, (cur.w, cur.h), gap);
    }
    if moved(cur, origin) {
        win.set_position(origin.0, origin.1);
        (cur.x, cur.y) = origin;
    }
    if resized(cur, (target.w, target.h)) {
        win.set_size(target.w, target.h);
        if let Some(size) = win.size() {
            let fixed = layout::place(area, slot, size, gap);
            if moved(cur, fixed) {
                win.set_position(fixed.0, fixed.1);
            }
        }
    }
}

/// One intermediate frame of a glide; `r` is unrounded.
fn write_frame(a: &mut Anim, r: Rect) {
    let want = motion::round_edges(r);
    let mut cur = a.last;
    if a.resizable && resized(cur, (want.w, want.h)) {
        // Growing in place past the screen edge gets clamped by macOS: move
        // first then. Otherwise resize first, so a frame drawn between the
        // two writes shows no position jump. Skipped once the app refuses
        // sizes, or the window would flick to the corner of `r`.
        let growing = want.w > cur.w || want.h > cur.h;
        let overflows = a.cross_screen || cur.x + want.w > a.area.right() || cur.y + want.h > a.area.y + a.area.h;
        if growing && overflows && !a.refused && moved(cur, (want.x, want.y)) {
            a.win.set_position(want.x, want.y);
            (cur.x, cur.y) = (want.x, want.y);
        }
        a.win.set_size(want.w, want.h);
        (cur.w, cur.h) = a.win.size().unwrap_or((want.w, want.h));
        a.refused = resized(cur, (want.w, want.h));
    }
    let (x, y) = if resized(cur, (want.w, want.h)) {
        // A window that keeps its own size glides along the line `settle`
        // aligns it to, so the glide ends exactly where the window lands. It
        // also stays inside the screen instead of overhanging the edge.
        let (x, y) = layout::align(r, (cur.w, cur.h));
        (if a.cross_screen { x } else { layout::clamp_x(a.area, x, cur.w, a.gap) }, y)
    } else {
        (want.x, want.y)
    };
    if moved(cur, (x, y)) {
        a.win.set_position(x, y);
        (cur.x, cur.y) = (x, y);
    }
    a.last = cur;
}

/// Advances `a` to the frame shown at `now`, `frame` seconds after the
/// previous one; returns false once it has finished.
fn advance(a: &mut Anim, now: f64, frame: f64) -> bool {
    let start = *a.start.get_or_insert(now - frame);
    let t = (now - start) / a.duration;
    if t < 1.0 {
        let r = motion::lerp_rect(a.from, a.to, motion::ease_out_cubic(t));
        write_frame(a, r);
        return true;
    }
    settle(&a.win, a.area, a.slot, a.gap);
    if a.cross_screen {
        let (win, area, slot, gap) = (a.win.clone(), a.area, a.slot, a.gap);
        timer::run_later(CROSS_SCREEN_RESETTLE, move || settle(&win, area, slot, gap));
    }
    false
}

fn tick_at(now: f64, frame: f64) {
    // Taken out of the cell so no borrow is held across AX calls.
    let mut running = ANIMS.take();
    running.retain(|_, a| advance(a, now, frame));
    let empty = ANIMS.with_borrow_mut(|m| {
        for (id, a) in running {
            m.entry(id).or_insert(a);
        }
        m.is_empty()
    });
    if empty {
        stop_ticker();
    }
}

extern "C" fn tick(_timer: CFRunLoopTimerRef, _info: *mut std::ffi::c_void) {
    tick_at(CACurrentMediaTime(), FALLBACK_FRAME);
}

/// Calls `tick_at` once per frame of the main display, in step with its
/// refresh, alive only while something glides. A free-running timer drifts
/// against vsync and shows as a skipped then doubled step every so often.
fn start_ticker(mtm: MainThreadMarker) {
    if LINK.with_borrow(Option::is_some) || !TICKER.get().is_null() {
        return;
    }
    let screen = NSScreen::mainScreen(mtm);
    if let Some(screen) = screen.as_ref().filter(|s| s.respondsToSelector(sel!(displayLinkWithTarget:selector:))) {
        // The link retains its target until invalidated.
        let link = unsafe { screen.displayLinkWithTarget_selector(&Pacer::new(mtm), sel!(frame:)) };
        unsafe { link.addToRunLoop_forMode(&NSRunLoop::mainRunLoop(), NSRunLoopCommonModes) };
        LINK.set(Some(link));
        return;
    }
    let fps = screen.map_or(60, |s| s.maximumFramesPerSecond()).clamp(30, 120);
    let interval = 1.0 / fps as f64;
    let mut ctx = CFRunLoopTimerContext { version: 0, info: ptr::null_mut(), retain: None, release: None, copyDescription: None };
    unsafe {
        let t = CFRunLoopTimerCreate(ptr::null(), CFAbsoluteTimeGetCurrent() + interval, interval, 0, 0, tick, &mut ctx);
        CFRunLoopAddTimer(CFRunLoopGetMain(), t, kCFRunLoopCommonModes);
        TICKER.set(t); // our +1 reference, dropped in stop_ticker
    }
}

fn stop_ticker() {
    if let Some(link) = LINK.take() {
        link.invalidate();
    }
    let t = TICKER.replace(ptr::null_mut());
    if !t.is_null() {
        unsafe {
            CFRunLoopTimerInvalidate(t);
            CFRelease(t);
        }
    }
}
