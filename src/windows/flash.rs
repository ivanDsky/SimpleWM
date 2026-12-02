//! Focus highlight: after a Focus shortcut, an accent ring briefly outlines
//! the window that received focus, just inside its visible edge (an outside
//! ring would cover the neighbour across a narrow gap).
//!
//! One click-through layered window shaped to a ring by its window region,
//! like the drop preview's border. It is a window of its own, so a flash
//! never disturbs a preview mid-drag.

use std::cell::Cell;
use std::ptr;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    CombineRgn, CreateRoundRectRgn, CreateSolidBrush, DeleteObject, FillRect, HDC, InvalidateRect, RGN_DIFF,
    SetWindowRgn,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::util::{hinstance, wide};
use super::{animate, overlay, screens, ticker};
use crate::layout::Rect;
use crate::motion;

/// Seconds: fade in (ease-out), hold, fade out (ease-in).
const FADE_IN: f64 = 0.12;
const HOLD: f64 = 0.35;
const FADE_OUT: f64 = 0.25;
const TOTAL: f64 = FADE_IN + HOLD + FADE_OUT;
/// Ring width and corner radius in points; the radius matches Windows 11
/// window corners.
const WIDTH: f64 = 3.0;
const RADIUS: f64 = 8.0;

const CLASS: &str = "SimpleWM.Flash";

#[derive(Clone, Copy)]
struct Flash {
    start: f64,
    /// Reduced motion: full opacity throughout, no fades.
    instant: bool,
}

thread_local! {
    static WINDOW: Cell<HWND> = const { Cell::new(ptr::null_mut()) };
    static FLASH: Cell<Option<Flash>> = const { Cell::new(None) };
    static COLOR: Cell<u32> = const { Cell::new(0) };
}

/// Flashes the ring over `frame` (a visible window frame in screen pixels),
/// with square corners unless `rounded`. Replaces a flash still running.
pub fn show(frame: Rect, rounded: bool) {
    let Some(hwnd) = window() else { return };
    let scale = screens::scale(frame);
    let (x, y) = (frame.x.round() as i32, frame.y.round() as i32);
    let (w, h) = ((frame.w.round() as i32).max(1), (frame.h.round() as i32).max(1));
    let width = (WIDTH * scale).round().max(1.0) as i32;
    let radius = if rounded { (RADIUS * scale).round() as i32 } else { 0 };
    let inner = (radius - width).max(0);
    let instant = animate::reduce_motion();
    COLOR.set(overlay::accent());
    unsafe {
        SetLayeredWindowAttributes(hwnd, 0, if instant { 255 } else { 0 }, LWA_ALPHA);
        let rgn = CreateRoundRectRgn(0, 0, w + 1, h + 1, radius * 2, radius * 2);
        let hole = CreateRoundRectRgn(width, width, w - width + 1, h - width + 1, inner * 2, inner * 2);
        CombineRgn(rgn, rgn, hole, RGN_DIFF);
        DeleteObject(hole);
        SetWindowRgn(hwnd, rgn, 1); // the system owns `rgn` now
        SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        InvalidateRect(hwnd, ptr::null(), 1);
    }
    FLASH.set(Some(Flash { start: ticker::now(), instant }));
    ticker::start();
}

/// Ticker frame; true while the ring is still showing.
pub fn tick(now: f64) -> bool {
    let Some(f) = FLASH.get() else { return false };
    let hwnd = WINDOW.get();
    match alpha(now - f.start, f.instant) {
        Some(a) => {
            unsafe { SetLayeredWindowAttributes(hwnd, 0, (a * 255.0).round() as u8, LWA_ALPHA) };
            true
        }
        None => {
            FLASH.set(None);
            unsafe { ShowWindow(hwnd, SW_HIDE) };
            false
        }
    }
}

/// Ring opacity `t` seconds into a flash; None once it is over.
fn alpha(t: f64, instant: bool) -> Option<f64> {
    if t >= TOTAL {
        return None;
    }
    if instant || (FADE_IN..FADE_IN + HOLD).contains(&t) {
        return Some(1.0);
    }
    if t < FADE_IN {
        return Some(motion::ease_out_cubic(t.max(0.0) / FADE_IN));
    }
    let k = (t - FADE_IN - HOLD) / FADE_OUT;
    Some(1.0 - k * k * k) // ease-in cubic
}

/// The ring window, created on first use.
fn window() -> Option<HWND> {
    let hwnd = WINDOW.get();
    if !hwnd.is_null() {
        return Some(hwnd);
    }
    let class = wide(CLASS);
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(proc),
        hInstance: hinstance(),
        lpszClassName: class.as_ptr(),
        ..unsafe { std::mem::zeroed() }
    };
    unsafe { RegisterClassExW(&wc) };
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
            class.as_ptr(),
            ptr::null(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            ptr::null_mut(),
            ptr::null_mut(),
            hinstance(),
            ptr::null(),
        )
    };
    if hwnd.is_null() {
        return None;
    }
    WINDOW.set(hwnd);
    Some(hwnd)
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => {
            let mut rc: RECT = unsafe { std::mem::zeroed() };
            unsafe {
                GetClientRect(hwnd, &mut rc);
                let brush = CreateSolidBrush(COLOR.get());
                FillRect(wparam as HDC, &rc, brush);
                DeleteObject(brush);
            }
            1
        }
        WM_NCHITTEST => HTTRANSPARENT as LRESULT,
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
