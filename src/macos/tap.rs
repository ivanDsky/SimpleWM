//! Global event tap: the configurable shortcuts move the focused window or
//! focus, and window drags show a drop preview and snap.

use std::cell::{Cell, RefCell};
use std::ptr;

use objc2::MainThreadMarker;
use objc2_app_kit::{
    NSHapticFeedbackManager, NSHapticFeedbackPattern, NSHapticFeedbackPerformanceTime, NSHapticFeedbackPerformer,
    NSWorkspace,
};

use super::ax::Window;
use super::ffi::*;
use super::{animate, flash, overlay, screens, settings, timer};
use crate::layout::{self, Dir, Rect, Slot};
use crate::prefs;
use crate::shortcuts::{self, Action, Command};

/// Cursor travel after which a non-moving window is no longer a drag candidate.
const DRAG_GIVE_UP: f64 = 60.0;
/// Wait after mouse-up before snapping, so the window server's own final move lands first.
const DROP_DELAY: f64 = 0.05;
/// Smaller layer-0 windows are invisible helpers (tooltips, offscreen buffers), never focus targets.
const MIN_FOCUSABLE: f64 = 50.0;

struct WinInfo {
    id: CGWindowID,
    pid: Pid,
    bounds: Rect,
}

struct Drag {
    win: WinInfo,
    start: CGPoint,
    moving: bool,
    target: Option<(usize, Slot)>,
}

thread_local! {
    static TAP: Cell<CFMachPortRef> = const { Cell::new(ptr::null_mut()) };
    static DRAG: RefCell<Option<Drag>> = const { RefCell::new(None) };
}

/// Installs the tap on the main run loop. Fails without Accessibility permission.
pub fn install() -> bool {
    let mask = (1u64 << kCGEventLeftMouseDown)
        | (1 << kCGEventLeftMouseUp)
        | (1 << kCGEventLeftMouseDragged)
        | (1 << kCGEventKeyDown);
    unsafe {
        let tap = CGEventTapCreate(
            kCGSessionEventTap,
            kCGHeadInsertEventTap,
            kCGEventTapOptionDefault,
            mask,
            callback,
            ptr::null_mut(),
        );
        if tap.is_null() {
            return false;
        }
        let source = CFMachPortCreateRunLoopSource(ptr::null(), tap, 0);
        CFRunLoopAddSource(CFRunLoopGetMain(), source, kCFRunLoopCommonModes);
        CFRelease(source);
        CGEventTapEnable(tap, true);
        TAP.set(tap);
    }
    true
}

#[allow(non_upper_case_globals)] // Apple constant names used as match patterns
extern "C" fn callback(_proxy: CGEventTapProxy, ty: u32, event: CGEventRef, _info: *mut std::ffi::c_void) -> CGEventRef {
    let Some(mtm) = MainThreadMarker::new() else { return event };
    match ty {
        kCGEventTapDisabledByTimeout | kCGEventTapDisabledByUserInput => {
            unsafe { CGEventTapEnable(TAP.get(), true) };
        }
        kCGEventKeyDown => {
            if let Some(cmd) = hotkey(event) {
                match cmd.action() {
                    Action::Move(dir) => move_focused(dir, mtm),
                    Action::Focus(dir) => focus_neighbor(dir, mtm),
                    Action::OpenSettings => settings::show(mtm),
                }
                return ptr::null_mut(); // swallow
            }
        }
        kCGEventLeftMouseDown => {
            let start = unsafe { CGEventGetLocation(event) };
            let drag = window_at(start).map(|win| Drag { win, start, moving: false, target: None });
            if let Some(d) = &drag {
                animate::cancel(d.win.id); // the user grabbed a gliding window
            }
            DRAG.set(drag);
        }
        kCGEventLeftMouseDragged => on_drag(unsafe { CGEventGetLocation(event) }, mtm),
        kCGEventLeftMouseUp => on_drop(mtm),
        _ => {}
    }
    event
}

fn hotkey(event: CGEventRef) -> Option<Command> {
    let flags = unsafe { CGEventGetFlags(event) };
    shortcuts::command_for(unsafe { CGEventGetIntegerValueField(event, kCGKeyboardEventKeycode) }, flags)
}

fn move_focused(dir: Dir, mtm: MainThreadMarker) {
    let Some(app) = NSWorkspace::sharedWorkspace().frontmostApplication() else { return };
    let Some(win) = Window::focused_of(app.processIdentifier()) else { return };
    if win.is_fullscreen() {
        return;
    }
    // Mid-glide the live frame matches no slot; step from where it is headed.
    let Some(frame) = win.id().and_then(animate::target_of).or_else(|| win.frame()) else { return };
    let all = screens::all(mtm);
    if all.is_empty() {
        return;
    }
    let (i, slot) = layout::step(&all, frame, dir, prefs::gap());
    animate::snap(&win, all[i].visible, slot, true, mtm);
}

/// Moves every window sitting in a slot laid out with `old_gap` into the same
/// slot with the current spacing. Others (floating, mid-drag) stay put.
pub fn retile(old_gap: f64, mtm: MainThreadMarker) {
    let all = screens::all(mtm);
    if all.is_empty() {
        return;
    }
    for w in on_screen_windows() {
        if w.bounds.w < MIN_FOCUSABLE || w.bounds.h < MIN_FOCUSABLE {
            continue;
        }
        let frame = animate::target_of(w.id).unwrap_or(w.bounds);
        let area = all[layout::screen_at(&all, frame.center())].visible;
        let Some(slot) = layout::snapped_slot(area, frame, old_gap) else { continue };
        if let Some(win) = Window::by_id(w.pid, w.id).filter(|x| x.is_standard() && !x.is_minimized() && !x.is_fullscreen())
        {
            animate::snap(&win, area, slot, true, mtm);
        }
    }
}

/// Focuses the nearest window left/right of the focused one, across displays,
/// and flashes a ring around it. Windows are ordered by center x, then by id,
/// so presses walk through windows stacked in one slot before moving on to
/// the next slot.
fn focus_neighbor(dir: Dir, mtm: MainThreadMarker) {
    let key = |w: &WinInfo| (animate::target_of(w.id).unwrap_or(w.bounds).center().0, w.id);
    let cmp = |a: &(f64, CGWindowID), b: &(f64, CGWindowID)| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1));

    let wins: Vec<WinInfo> = on_screen_windows()
        .into_iter()
        .filter(|w| w.bounds.w >= MIN_FOCUSABLE && w.bounds.h >= MIN_FOCUSABLE)
        .collect();
    let focused = NSWorkspace::sharedWorkspace()
        .frontmostApplication()
        .and_then(|app| Window::focused_of(app.processIdentifier()))
        .and_then(|w| w.id());
    // Nothing focused (e.g. the desktop): start from the far edge.
    let origin = match (wins.iter().find(|w| Some(w.id) == focused), dir) {
        (Some(w), _) => key(w),
        (None, Dir::Right) => (f64::NEG_INFINITY, 0),
        (None, Dir::Left) => (f64::INFINITY, CGWindowID::MAX),
    };
    let mut candidates: Vec<((f64, CGWindowID), &WinInfo)> = wins
        .iter()
        .map(|w| (key(w), w))
        .filter(|(k, _)| match dir {
            Dir::Right => cmp(k, &origin).is_gt(),
            Dir::Left => cmp(k, &origin).is_lt(),
        })
        .collect();
    candidates.sort_by(|a, b| match dir {
        Dir::Right => cmp(&a.0, &b.0),
        Dir::Left => cmp(&b.0, &a.0),
    });
    // Some window-server windows have no usable AX window (helpers, panels): skip them.
    let next = candidates.iter().find_map(|&(_, info)| {
        Window::by_id(info.pid, info.id).filter(|w| w.is_standard() && !w.is_minimized()).map(|w| (w, info))
    });
    if let Some((win, info)) = next
        && win.focus()
        && prefs::highlight_focus()
    {
        flash::show(animate::target_of(info.id).unwrap_or(info.bounds), mtm);
    }
}

fn on_drag(cursor: CGPoint, mtm: MainThreadMarker) {
    let preview = DRAG.with_borrow_mut(|slot| {
        let drag = slot.as_mut()?;
        if !drag.moving {
            let moved = window_info(drag.win.id).is_some_and(|now| {
                now.bounds.w == drag.win.bounds.w
                    && now.bounds.h == drag.win.bounds.h
                    && (now.bounds.x != drag.win.bounds.x || now.bounds.y != drag.win.bounds.y)
            });
            if moved {
                drag.moving = true;
            } else {
                if (cursor.x - drag.start.x).hypot(cursor.y - drag.start.y) > DRAG_GIVE_UP {
                    *slot = None; // click-drag inside content (text selection, resize, ...)
                }
                return None;
            }
        }
        let all = screens::all(mtm);
        if all.is_empty() {
            return None;
        }
        let i = layout::screen_at(&all, (cursor.x, cursor.y));
        let target = (i, layout::slot_at_x(all[i].visible, cursor.x));
        if drag.target == Some(target) {
            return None;
        }
        let changed = drag.target.replace(target).is_some();
        Some((layout::slot_rect(all[i].visible, target.1, prefs::gap()), all[i].frame, changed))
    });
    if let Some((rect, screen, changed)) = preview {
        overlay::show(rect, screen, mtm);
        if changed && prefs::haptics() {
            // Trackpad tick when the target slot changes, like Loop.
            NSHapticFeedbackManager::defaultPerformer()
                .performFeedbackPattern_performanceTime(NSHapticFeedbackPattern::Alignment, NSHapticFeedbackPerformanceTime::Now);
        }
    }
}

fn on_drop(mtm: MainThreadMarker) {
    let Some(drag) = DRAG.take() else { return };
    if !drag.moving {
        return;
    }
    overlay::hide();
    let Some((i, slot)) = drag.target else { return };
    timer::run_later(DROP_DELAY, move || {
        let all = screens::all(mtm);
        if let (Some(screen), Some(win)) = (all.get(i), Window::by_id(drag.win.pid, drag.win.id)) {
            animate::snap(&win, screen.visible, slot, true, mtm);
        }
    });
}

fn parse_info(d: CFDictionaryRef) -> Option<WinInfo> {
    unsafe {
        let mut r = CGRect::default();
        let bounds = CFDictionaryGetValue(d, kCGWindowBounds);
        if bounds.is_null() || !CGRectMakeWithDictionaryRepresentation(bounds, &mut r) {
            return None;
        }
        Some(WinInfo {
            id: dict_i64(d, kCGWindowNumber)? as CGWindowID,
            pid: dict_i64(d, kCGWindowOwnerPID)? as Pid,
            bounds: Rect::new(r.origin.x, r.origin.y, r.size.width, r.size.height),
        })
    }
}

/// Normal-layer windows of other apps on the current space, front to back.
/// Window-server query, so it never blocks on an app.
fn on_screen_windows() -> Vec<WinInfo> {
    let own = std::process::id() as Pid;
    let Some(list) = Cf::owned(unsafe {
        CGWindowListCopyWindowInfo(kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements, 0)
    }) else {
        return Vec::new();
    };
    let n = unsafe { CFArrayGetCount(list.as_ptr()) };
    (0..n)
        .map(|i| unsafe { CFArrayGetValueAtIndex(list.as_ptr(), i) })
        .filter(|&d| unsafe { dict_i64(d, kCGWindowLayer) } == Some(0))
        .filter_map(parse_info)
        .filter(|w| w.pid != own)
        .collect()
}

/// Topmost window of another app under `p`.
fn window_at(p: CGPoint) -> Option<WinInfo> {
    on_screen_windows().into_iter().find(|w| w.bounds.contains((p.x, p.y)))
}

fn window_info(id: CGWindowID) -> Option<WinInfo> {
    let list = Cf::owned(unsafe { CGWindowListCopyWindowInfo(kCGWindowListOptionIncludingWindow, id) })?;
    if unsafe { CFArrayGetCount(list.as_ptr()) } == 0 {
        return None;
    }
    parse_info(unsafe { CFArrayGetValueAtIndex(list.as_ptr(), 0) })
}
