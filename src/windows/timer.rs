//! One-shot delayed calls on the main thread (SetTimer on the main window).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use windows_sys::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer, USER_TIMER_MINIMUM};

use super::main_hwnd;

/// Timer ids handed out here start above any fixed id another module might use.
const FIRST_ID: usize = 0x1000;

thread_local! {
    static NEXT: Cell<usize> = const { Cell::new(FIRST_ID) };
    static PENDING: RefCell<HashMap<usize, Box<dyn FnOnce()>>> = RefCell::new(HashMap::new());
}

/// Runs `f` on the main thread after `secs` (rounded up to the timer floor).
pub fn run_later(secs: f64, f: impl FnOnce() + 'static) {
    let id = NEXT.get();
    NEXT.set(id.wrapping_add(1).max(FIRST_ID));
    let ms = ((secs * 1000.0).ceil() as u32).max(USER_TIMER_MINIMUM);
    if unsafe { SetTimer(main_hwnd(), id, ms, None) } != 0 {
        PENDING.with_borrow_mut(|p| p.insert(id, Box::new(f)));
    }
}

/// WM_TIMER on the main window.
pub fn fire(id: usize) {
    unsafe { KillTimer(main_hwnd(), id) };
    // Taken out first: `f` may schedule more timers.
    if let Some(f) = PENDING.with_borrow_mut(|p| p.remove(&id)) {
        f();
    }
}
