//! Frame clock for everything that animates (window glides, the drop
//! preview, the focus flash, the Settings demo): one tick per desktop
//! composition, alive only while something moves.
//!
//! A helper thread waits for each composition with DwmFlush and posts
//! WM_APP_TICK to the main window; a SetTimer clock would drift against
//! vsync and show as a skipped then doubled step every so often. At most one
//! tick is queued at a time, so a busy main thread drops frames instead of
//! falling behind.

use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::{self, Thread};
use std::time::Duration;

use windows_sys::Win32::Graphics::Dwm::DwmFlush;
use windows_sys::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;

use super::{WM_APP_TICK, animate, flash, main_hwnd, overlay, settings};

/// Frame length when DwmFlush fails (composition unavailable).
const FALLBACK_FRAME: Duration = Duration::from_millis(16);

static RUNNING: AtomicBool = AtomicBool::new(false);
static QUEUED: AtomicBool = AtomicBool::new(false);
/// The main window, as an integer: HWND is not Send.
static TARGET: AtomicUsize = AtomicUsize::new(0);
/// The helper thread, spawned on first `start`; parks while nothing moves.
static THREAD: LazyLock<Thread> =
    LazyLock::new(|| thread::Builder::new().name("ticker".into()).spawn(run).expect("spawn ticker").thread().clone());

/// Seconds on a monotonic clock, for animation progress.
pub fn now() -> f64 {
    let (mut count, mut freq) = (0i64, 0i64);
    unsafe {
        QueryPerformanceCounter(&mut count);
        QueryPerformanceFrequency(&mut freq);
    }
    count as f64 / freq.max(1) as f64
}

/// Starts ticking, if not already. Call when an animation begins; ticking
/// stops by itself once every `tick` reports it is done.
pub fn start() {
    TARGET.store(main_hwnd() as usize, Ordering::Relaxed);
    if RUNNING.swap(true, Ordering::AcqRel) {
        return;
    }
    THREAD.unpark();
}

fn run() {
    loop {
        while !RUNNING.load(Ordering::Acquire) {
            thread::park();
        }
        if unsafe { DwmFlush() } < 0 {
            thread::sleep(FALLBACK_FRAME);
        }
        if RUNNING.load(Ordering::Acquire) && !QUEUED.swap(true, Ordering::AcqRel) {
            let hwnd = TARGET.load(Ordering::Relaxed) as *mut std::ffi::c_void;
            unsafe { PostMessageW(hwnd, WM_APP_TICK, 0, 0) };
        }
    }
}

/// WM_APP_TICK: advances every animation to the frame being composed now.
pub fn on_tick() {
    QUEUED.store(false, Ordering::Release);
    let t = now();
    // No short-circuit: every animation gets its frame.
    let more = animate::tick(t) | overlay::tick(t) | flash::tick(t) | settings::tick(t);
    if !more {
        RUNNING.store(false, Ordering::Release);
    }
}
