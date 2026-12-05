//! Glides windows into slots, one SetWindowPos per composed frame.
//!
//! Every write is asynchronous (the owning app applies it), so the final
//! frame is checked a moment later: apps may refuse a size (minimum width,
//! fixed size) or rescale the window after it lands on a monitor with a
//! different DPI. A refused size is then centred in the slot with
//! `layout::place`, as on macOS. With "Hide title bars" on, a fixed-size
//! window too tall for the slot (a windowed game) covers its display instead.

use std::cell::RefCell;
use std::collections::HashMap;

use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW};

use super::window::Window;
use super::{screens, ticker, timer};
use crate::layout::{self, Rect, Slot};
use crate::{motion, prefs};

/// Places a window that keeps its own size: centred in the slot, or, with
/// title bars hidden and too tall for the slot, covering the whole display.
fn place_fixed(win: Window, area: Rect, slot: Slot, cur: Rect, gap: f64) {
    if prefs::hide_title_bars()
        && cur.h > area.inset(gap).h
        && let Some(screen) = screens::frame_of(area)
    {
        win.cover(screen);
        return;
    }
    let origin = layout::place(area, slot, (cur.w, cur.h), gap);
    if moved(cur, origin) {
        win.move_to(origin);
    }
}

/// Wait before checking the size an app actually took.
const SETTLE_CHECK: f64 = 0.05;
/// Extra settle rounds: one for the DPI rescale after a cross-monitor move.
const SETTLE_RETRIES: u8 = 1;

struct Anim {
    win: Window,
    from: Rect,
    to: Rect,
    area: Rect,
    slot: Slot,
    /// Window spacing in pixels at the time the glide began.
    gap: f64,
    /// Set on the first frame, one frame before it is shown, so the glide
    /// opens with a regular step.
    start: Option<f64>,
    /// Glide length in seconds, from Settings at the time the glide began.
    duration: f64,
    /// False for fixed-size windows: only their position glides.
    resizable: bool,
    /// Size last requested, to notice an app refusing it on the next frame.
    asked: Option<(f64, f64)>,
    /// The app did not take a requested size: only the position glides now.
    refused: bool,
    cross_screen: bool,
}

thread_local! {
    static ANIMS: RefCell<HashMap<Window, Anim>> = RefCell::new(HashMap::new());
}

/// Moves and resizes `win` into `slot` of `area`. `animated` glides there for
/// the length chosen in Settings, unless glide is off or Windows animation
/// effects are off. Replaces any glide already running for this window,
/// starting from wherever it is now.
pub fn snap(win: Window, area: Rect, slot: Slot, animated: bool) {
    cancel(win);
    if win.is_minimized() || win.is_hung() {
        return;
    }
    if win.is_maximized() {
        // The restore runs asynchronously; place the window once it is done.
        win.restore();
        timer::run_later(SETTLE_CHECK, move || {
            if !win.is_maximized() {
                snap(win, area, slot, animated);
            }
        });
        return;
    }
    let gap = screens::gap(area);
    let to = layout::slot_rect(area, slot, gap);
    let duration = prefs::glide().secs().filter(|_| animated && !reduce_motion());
    if let (Some(duration), Some(from)) = (duration, win.frame()) {
        if !differs(from, to) {
            return;
        }
        let anim = Anim {
            win,
            from,
            to,
            area,
            slot,
            gap,
            start: None,
            duration,
            resizable: win.can_resize(),
            asked: None,
            refused: false,
            cross_screen: !area.contains(from.center()),
        };
        ANIMS.with_borrow_mut(|m| m.insert(win, anim));
        ticker::start();
        return;
    }
    settle(win, area, slot, gap, SETTLE_RETRIES);
}

/// Where a gliding window is headed. Mid-glide its live frame matches no slot.
pub fn target_of(win: Window) -> Option<Rect> {
    ANIMS.with_borrow(|m| m.get(&win).map(|a| a.to))
}

/// Stops a glide in place (e.g. the user grabbed the window).
pub fn cancel(win: Window) {
    ANIMS.with_borrow_mut(|m| m.remove(&win));
}

/// "Animation effects" off in Windows settings: snap without gliding.
pub fn reduce_motion() -> bool {
    let mut on: i32 = 1;
    let ok = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&mut on as *mut i32).cast(), 0) };
    ok != 0 && on == 0
}

/// True if the frames differ by a pixel or more on any edge.
fn differs(a: Rect, b: Rect) -> bool {
    moved(a, (b.x, b.y)) || resized(a, (b.w, b.h))
}

fn moved(a: Rect, (x, y): (f64, f64)) -> bool {
    (a.x - x).abs() >= 1.0 || (a.y - y).abs() >= 1.0
}

fn resized(a: Rect, (w, h): (f64, f64)) -> bool {
    (a.w - w).abs() >= 1.0 || (a.h - h).abs() >= 1.0
}

/// Writes the final frame for `slot`, then checks what the app made of it.
fn settle(win: Window, area: Rect, slot: Slot, gap: f64, retries: u8) {
    let Some(cur) = win.frame() else { return };
    if !win.can_resize() {
        place_fixed(win, area, slot, cur, gap);
        return;
    }
    let target = layout::slot_rect(area, slot, gap);
    if !differs(cur, target) {
        return;
    }
    win.set_frame(target, true);
    timer::run_later(SETTLE_CHECK, move || {
        if !win.exists() || ANIMS.with_borrow(|m| m.contains_key(&win)) {
            return; // closed, or a new glide took over
        }
        let Some(now) = win.frame() else { return };
        if !resized(now, (target.w, target.h)) {
            if moved(now, (target.x, target.y)) {
                win.move_to((target.x, target.y));
            }
        } else if retries > 0 {
            settle(win, area, slot, gap, retries - 1);
        } else {
            // The app keeps its own size: centre it in the slot.
            place_fixed(win, area, slot, now, gap);
        }
    });
}

/// One intermediate frame of a glide; `r` is unrounded.
fn write_frame(a: &mut Anim, r: Rect) {
    let want = motion::round_edges(r);
    let Some(cur) = a.win.frame() else { return };
    if let Some(asked) = a.asked.take()
        && resized(cur, asked)
    {
        a.refused = true;
    }
    if a.resizable && !a.refused {
        if differs(cur, want) {
            a.win.set_frame(want, true);
            a.asked = Some((want.w, want.h));
        }
        return;
    }
    // A window that keeps its own size glides along the line `settle`
    // aligns it to, so the glide ends exactly where the window lands.
    let (x, y) = layout::align(r, (cur.w, cur.h));
    let x = if a.cross_screen { x } else { layout::clamp_x(a.area, x, cur.w, a.gap) };
    if moved(cur, (x, y)) {
        a.win.move_to((x, y));
    }
}

/// Advances `a` to the frame shown at `now`; false once it has finished.
fn advance(a: &mut Anim, now: f64) -> bool {
    if !a.win.exists() {
        return false;
    }
    let start = *a.start.get_or_insert(now);
    let t = (now - start) / a.duration;
    if t < 1.0 {
        write_frame(a, motion::lerp_rect(a.from, a.to, motion::ease_out_cubic(t)));
        return true;
    }
    settle(a.win, a.area, a.slot, a.gap, SETTLE_RETRIES);
    false
}

/// Ticker frame: advances every glide; true while any is still running.
pub fn tick(now: f64) -> bool {
    // Taken out of the cell so no borrow is held across window calls.
    let mut running = ANIMS.take();
    running.retain(|_, a| advance(a, now));
    ANIMS.with_borrow_mut(|m| {
        for (w, a) in running {
            m.entry(w).or_insert(a);
        }
        !m.is_empty()
    })
}
