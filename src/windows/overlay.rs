//! Drop preview while dragging: a translucent rounded panel over the slot
//! the window will land in, in the Windows accent colour.
//!
//! Two click-through layered windows: a fill and a border ring (the ring is
//! a window region with the inside cut out), since a layered window has one
//! alpha. Windows has no public backdrop blur for this, so Glass is a tinted
//! fill with a border.

use std::cell::{Cell, RefCell};
use std::ptr;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::DwmGetColorizationColor;
use windows_sys::Win32::Graphics::Gdi::{
    COLOR_HIGHLIGHT, CombineRgn, CreateRoundRectRgn, CreateSolidBrush, DeleteObject, FillRect, GetSysColor, HDC,
    InvalidateRect, RGN_DIFF, SetWindowRgn,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::util::{hinstance, wide};
use super::{animate, screens, ticker};
use crate::layout::Rect;
use crate::motion;
use crate::prefs::{self, PreviewStyle};

/// Gap between the preview and the slot edges, in points.
const INSET: f64 = 6.0;
const RADIUS: f64 = 12.0;
const BORDER: f64 = 2.0;
/// Fill opacity for Glass (a little stronger than macOS, which adds blur).
const TINT: f64 = 0.22;
const SOLID: f64 = 0.35;
const BORDER_ALPHA: f64 = 0.9;
/// Grow-in and move between slots, and fade-out, in seconds.
const SHOW: f64 = 0.25;
const HIDE: f64 = 0.15;
/// The preview grows in from this fraction of its size.
const ENTER_SCALE: f64 = 0.9;

const CLASS: &str = "SimpleWM.Overlay";

#[derive(Clone, Copy)]
struct Motion {
    from: Rect,
    to: Rect,
    from_alpha: f64,
    to_alpha: f64,
    start: f64,
    duration: f64,
}

#[derive(Clone, Copy, Default)]
struct Shown {
    rect: Option<Rect>,
    alpha: f64,
    /// Pixel size the regions were cut for.
    size: (i32, i32),
}

thread_local! {
    static WINDOWS: Cell<Option<(HWND, HWND)>> = const { Cell::new(None) };
    static MOTION: Cell<Option<Motion>> = const { Cell::new(None) };
    static SHOWN: Cell<Shown> = Cell::new(Shown::default());
    static COLOR: Cell<u32> = const { Cell::new(0) };
    /// Read when a preview appears, so a Settings change never restyles one mid-drag.
    static STYLE: Cell<PreviewStyle> = const { Cell::new(PreviewStyle::Glass) };
    /// Accent brush (an HBRUSH as an integer) both windows paint with.
    static BRUSH: RefCell<Option<isize>> = const { RefCell::new(None) };
}

/// Shows the preview over `slot` (a slot rectangle in screen pixels), or
/// glides an already visible preview there.
pub fn show(slot: Rect) {
    let Some((fill, ring)) = windows() else { return };
    let scale = screens::scale(slot);
    let to = slot.inset(INSET * scale);
    let shown = SHOWN.get();
    let fresh = shown.rect.is_none() || shown.alpha <= 0.0;
    if fresh {
        STYLE.set(prefs::preview_style());
        set_color(accent());
        for h in [fill, ring] {
            unsafe { InvalidateRect(h, ptr::null(), 1) };
        }
    }
    let from = match shown.rect {
        Some(r) if !fresh => r,
        _ => scaled(to, ENTER_SCALE),
    };
    begin(from, to, shown.alpha, 1.0, SHOW);
}

pub fn hide() {
    let shown = SHOWN.get();
    let Some(r) = shown.rect else { return };
    begin(r, r, shown.alpha, 0.0, HIDE);
}

fn begin(from: Rect, to: Rect, from_alpha: f64, to_alpha: f64, duration: f64) {
    if animate::reduce_motion() {
        MOTION.set(None);
        apply(to, to_alpha);
        return;
    }
    MOTION.set(Some(Motion { from, to, from_alpha, to_alpha, start: ticker::now(), duration }));
    ticker::start();
}

/// Ticker frame; true while the preview is still moving or fading.
pub fn tick(now: f64) -> bool {
    let Some(m) = MOTION.get() else { return false };
    let t = ((now - m.start) / m.duration).clamp(0.0, 1.0);
    let e = motion::ease_out_cubic(t);
    apply(motion::lerp_rect(m.from, m.to, e), m.from_alpha + (m.to_alpha - m.from_alpha) * e);
    if t >= 1.0 {
        MOTION.set(None);
        return false;
    }
    true
}

fn scaled(r: Rect, k: f64) -> Rect {
    let (cx, cy) = r.center();
    Rect::new(cx - r.w * k / 2.0, cy - r.h * k / 2.0, r.w * k, r.h * k)
}

/// Opacities of (fill, ring) for the current style.
fn opacities() -> (f64, f64) {
    match STYLE.get() {
        PreviewStyle::Glass => (TINT, BORDER_ALPHA),
        PreviewStyle::Outline => (0.0, BORDER_ALPHA),
        PreviewStyle::Solid => (SOLID, 0.0),
    }
}

fn apply(r: Rect, alpha: f64) {
    let Some((fill, ring)) = windows() else { return };
    let mut shown = SHOWN.get();
    if alpha <= 0.0 {
        for h in [fill, ring] {
            unsafe { ShowWindow(h, SW_HIDE) };
        }
        SHOWN.set(Shown { rect: None, alpha: 0.0, size: (0, 0) });
        return;
    }
    let (x, y) = (r.x.round() as i32, r.y.round() as i32);
    let (w, h) = ((r.w.round() as i32).max(1), (r.h.round() as i32).max(1));
    let reshape = shown.size != (w, h);
    let scale = screens::scale(r);
    let radius = (RADIUS * scale).round() as i32;
    let border = (BORDER * scale).round().max(1.0) as i32;
    let (fill_alpha, ring_alpha) = opacities();
    for (hwnd, opacity, is_ring) in [(fill, fill_alpha, false), (ring, ring_alpha, true)] {
        if opacity <= 0.0 {
            unsafe { ShowWindow(hwnd, SW_HIDE) };
            continue;
        }
        unsafe {
            SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            if reshape {
                let rgn = CreateRoundRectRgn(0, 0, w + 1, h + 1, radius * 2, radius * 2);
                if is_ring {
                    let inner = CreateRoundRectRgn(border, border, w - border + 1, h - border + 1, (radius - border) * 2, (radius - border) * 2);
                    CombineRgn(rgn, rgn, inner, RGN_DIFF);
                    DeleteObject(inner);
                }
                SetWindowRgn(hwnd, rgn, 1); // the system owns `rgn` now
            }
            SetLayeredWindowAttributes(hwnd, 0, (opacity * alpha * 255.0).round() as u8, LWA_ALPHA);
        }
    }
    shown.rect = Some(r);
    shown.alpha = alpha;
    shown.size = (w, h);
    SHOWN.set(shown);
}

/// The Windows accent colour as a COLORREF (0x00BBGGRR).
pub(super) fn accent() -> u32 {
    let (mut argb, mut opaque) = (0u32, 0);
    if unsafe { DwmGetColorizationColor(&mut argb, &mut opaque) } >= 0 {
        let (r, g, b) = ((argb >> 16) & 0xFF, (argb >> 8) & 0xFF, argb & 0xFF);
        return r | (g << 8) | (b << 16);
    }
    unsafe { GetSysColor(COLOR_HIGHLIGHT) }
}

fn set_color(color: u32) {
    if COLOR.replace(color) == color && BRUSH.with_borrow(Option::is_some) {
        return;
    }
    let brush = unsafe { CreateSolidBrush(color) } as isize;
    if let Some(old) = BRUSH.replace(Some(brush)) {
        unsafe { DeleteObject(old as _) };
    }
}

/// The fill and ring windows, created on first use.
fn windows() -> Option<(HWND, HWND)> {
    if let Some(w) = WINDOWS.get() {
        return Some(w);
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
    let make = || unsafe {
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
    let (fill, ring) = (make(), make());
    if fill.is_null() || ring.is_null() {
        return None;
    }
    WINDOWS.set(Some((fill, ring)));
    Some((fill, ring))
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => {
            if let Some(brush) = BRUSH.with_borrow(|b| *b) {
                let mut rc: RECT = unsafe { std::mem::zeroed() };
                unsafe {
                    GetClientRect(hwnd, &mut rc);
                    FillRect(wparam as HDC, &rc, brush as _);
                }
            }
            1
        }
        WM_NCHITTEST => HTTRANSPARENT as LRESULT,
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
