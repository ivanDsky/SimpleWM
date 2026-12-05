//! Monitors in virtual-screen pixels (top-left origin, like `layout`).

use windows_sys::Win32::Foundation::{LPARAM, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect,
};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::core::BOOL;

use super::util::{rect, to_rect};
use crate::layout::{Rect, Screen};
use crate::prefs;

/// Every monitor: `frame` the whole monitor, `visible` without the taskbar.
pub fn all() -> Vec<Screen> {
    let mut out: Vec<Screen> = Vec::new();
    unsafe extern "system" fn each(mon: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
        let out = unsafe { &mut *(data as *mut Vec<Screen>) };
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..unsafe { std::mem::zeroed() } };
        if unsafe { GetMonitorInfoW(mon, &mut info) } != 0 {
            out.push(Screen { frame: rect(info.rcMonitor), visible: rect(info.rcWork) });
        }
        1
    }
    unsafe { EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(each), &mut out as *mut _ as LPARAM) };
    out
}

/// The whole monitor whose work area is `area`.
pub fn frame_of(area: Rect) -> Option<Rect> {
    all().into_iter().find(|s| s.visible == area).map(|s| s.frame)
}

/// Display scale of the monitor showing most of `r` (1.0 at 96 DPI).
pub fn scale(r: Rect) -> f64 {
    let rc = to_rect(r);
    let (mut x, mut y) = (96u32, 96u32);
    unsafe {
        let mon = MonitorFromRect(&rc, MONITOR_DEFAULTTONEAREST);
        if GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut x, &mut y) < 0 {
            return 1.0;
        }
    }
    f64::from(x.max(1)) / 96.0
}

/// `points` of spacing (as Settings shows it) in pixels on the monitor of `area`.
pub fn px(points: f64, area: Rect) -> f64 {
    (points * scale(area)).round()
}

/// Current window spacing in pixels for windows in `area`.
pub fn gap(area: Rect) -> f64 {
    px(prefs::gap(), area)
}
