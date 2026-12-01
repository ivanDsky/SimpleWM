//! WinEvent hooks: new windows open in the middle slot, and dragging a
//! window shows the drop preview and snaps it on release.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::ptr;

use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CHILDID_SELF, EVENT_OBJECT_DESTROY, EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_SHOW, EVENT_OBJECT_UNCLOAKED,
    EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZESTART, GetCursorPos, GetWindowThreadProcessId, OBJID_WINDOW,
    WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
};

use super::window::Window;
use super::{animate, overlay, screens, timer};
use crate::layout::{self, Rect, Slot};

/// Second snap after a window opens: many apps restore their saved frame
/// (or finish sizing) just after showing the window.
const RESNAP_DELAY: f64 = 0.25;
/// Wait after the drop before snapping, so the move loop's own final
/// position lands first.
const DROP_DELAY: f64 = 0.05;

struct Drag {
    win: Window,
    /// Frame when the move/size loop began.
    start: Rect,
    /// The window has moved without resizing: a real drag, not a resize.
    moving: bool,
    /// Screen index and slot under the cursor, as last previewed.
    target: Option<(usize, Slot)>,
    /// Location-change hook for the dragged window's process, while dragging.
    hook: HWINEVENTHOOK,
}

thread_local! {
    /// Windows already placed (or present at startup): never re-centred.
    static SEEN: RefCell<HashSet<Window>> = RefCell::new(HashSet::new());
    static DRAG: RefCell<Option<Drag>> = const { RefCell::new(None) };
    static STARTED: Cell<bool> = const { Cell::new(false) };
}

fn hook(min: u32, max: u32, pid: u32) -> HWINEVENTHOOK {
    let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
    unsafe { SetWinEventHook(min, max, ptr::null_mut(), Some(on_event), pid, 0, flags) }
}

/// Starts watching for new windows and drags. Windows already open stay put.
pub fn start() {
    if STARTED.replace(true) {
        return;
    }
    SEEN.with_borrow_mut(|s| s.extend(Window::all()));
    hook(EVENT_SYSTEM_MOVESIZESTART, EVENT_SYSTEM_MOVESIZEEND, 0);
    hook(EVENT_OBJECT_DESTROY, EVENT_OBJECT_SHOW, 0);
    hook(EVENT_OBJECT_UNCLOAKED, EVENT_OBJECT_UNCLOAKED, 0);
}

unsafe extern "system" fn on_event(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    object: i32,
    child: i32,
    _thread: u32,
    _time: u32,
) {
    if hwnd.is_null() || object != OBJID_WINDOW || child != CHILDID_SELF as i32 {
        return;
    }
    let win = Window(hwnd);
    match event {
        EVENT_OBJECT_SHOW | EVENT_OBJECT_UNCLOAKED => on_shown(win, true),
        EVENT_OBJECT_DESTROY => {
            SEEN.with_borrow_mut(|s| s.remove(&win));
        }
        EVENT_SYSTEM_MOVESIZESTART => on_drag_start(win),
        EVENT_OBJECT_LOCATIONCHANGE => on_drag_move(win),
        EVENT_SYSTEM_MOVESIZEEND => on_drop(win),
        _ => {}
    }
}

/// A window appeared. Apps often show a window before giving it a title or
/// uncloaking it, so one not yet standard gets one more look later.
fn on_shown(win: Window, retry: bool) {
    if SEEN.with_borrow(|s| s.contains(&win)) {
        return;
    }
    if !win.is_standard() {
        if retry {
            timer::run_later(RESNAP_DELAY, move || on_shown(win, false));
        }
        return;
    }
    SEEN.with_borrow_mut(|s| s.insert(win));
    // Maximized or minimized on open: the user (or app) chose that.
    if win.is_maximized() || win.is_minimized() {
        return;
    }
    center(win);
    timer::run_later(RESNAP_DELAY, move || {
        if win.exists() && !win.is_maximized() && !win.is_minimized() {
            center(win);
        }
    });
}

/// Pops the window into the middle slot of the monitor it opened on.
fn center(win: Window) {
    let Some(frame) = win.frame() else { return };
    let all = screens::all();
    if all.is_empty() {
        return;
    }
    let screen = all[layout::screen_at(&all, frame.center())];
    animate::snap(win, screen.visible, Slot::Middle, false);
}

fn on_drag_start(win: Window) {
    end_drag();
    if !win.is_standard() || win.is_maximized() {
        return;
    }
    let Some(start) = win.frame() else { return };
    animate::cancel(win);
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(win.0, &mut pid) };
    // Location changes only for this process, and only while dragging: the
    // system-wide stream (cursor, carets) is far too busy to watch always.
    let hook = hook(EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE, pid);
    DRAG.set(Some(Drag { win, start, moving: false, target: None, hook }));
}

fn cursor() -> Option<(f64, f64)> {
    let mut p = POINT { x: 0, y: 0 };
    (unsafe { GetCursorPos(&mut p) } != 0).then(|| (f64::from(p.x), f64::from(p.y)))
}

/// Same size, new position: the window is being dragged, not resized.
fn is_move(start: Rect, now: Rect) -> bool {
    now.w == start.w && now.h == start.h && (now.x != start.x || now.y != start.y)
}

fn on_drag_move(win: Window) {
    let preview = DRAG.with_borrow_mut(|slot| {
        let drag = slot.as_mut().filter(|d| d.win == win)?;
        let now = win.frame()?;
        if !drag.moving {
            if !is_move(drag.start, now) {
                return None;
            }
            drag.moving = true;
        } else if now.w != drag.start.w || now.h != drag.start.h {
            // Resized mid-move (e.g. Aero Snap or a DPI change): give up.
            drag.moving = false;
            drag.target = None;
            return Some(None);
        }
        let target = target_at(cursor()?)?;
        if drag.target.replace(target) == Some(target) {
            return None;
        }
        Some(Some(target))
    });
    match preview {
        Some(Some((i, slot))) => {
            let all = screens::all();
            if let Some(s) = all.get(i) {
                overlay::show(layout::slot_rect(s.visible, slot, screens::gap(s.visible)));
            }
        }
        Some(None) => overlay::hide(),
        None => {}
    }
}

/// Screen index and slot under the cursor.
fn target_at(p: (f64, f64)) -> Option<(usize, Slot)> {
    let all = screens::all();
    if all.is_empty() {
        return None;
    }
    let i = layout::screen_at(&all, p);
    Some((i, layout::slot_at_x(all[i].visible, p.0)))
}

/// Stops watching the current drag; returns it.
fn end_drag() -> Option<Drag> {
    let drag = DRAG.take()?;
    if !drag.hook.is_null() {
        unsafe { UnhookWinEvent(drag.hook) };
    }
    Some(drag)
}

fn on_drop(win: Window) {
    let Some(drag) = end_drag().filter(|d| d.win == win) else { return };
    overlay::hide();
    // With "Show window contents while dragging" off there are no location
    // changes until the drop; the final frame tells whether it was a move.
    let moved = drag.moving || win.frame().is_some_and(|now| is_move(drag.start, now));
    let target = if moved { drag.target.or_else(|| cursor().and_then(target_at)) } else { None };
    let Some((i, slot)) = target else { return };
    timer::run_later(DROP_DELAY, move || {
        let all = screens::all();
        if let Some(s) = all.get(i)
            && win.exists()
            && !win.is_maximized()
        {
            animate::snap(win, s.visible, slot, true);
        }
    });
}
