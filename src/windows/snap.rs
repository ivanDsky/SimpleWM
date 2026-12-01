//! Windows Snap ("Snap windows" in Settings > System > Multitasking) fights
//! SimpleWM: dragging a window to a screen edge snaps it there, and its
//! layouts flyout appears over the drop preview.

use std::ptr;

use windows_sys::Win32::UI::WindowsAndMessaging::{
    SPIF_SENDCHANGE, SPIF_UPDATEINIFILE, SYSTEM_PARAMETERS_INFO_ACTION, SystemParametersInfoW,
};

/// Not exported by windows-sys.
const SPI_GETWINARRANGEMENT: SYSTEM_PARAMETERS_INFO_ACTION = 0x0082;
const SPI_SETWINARRANGEMENT: SYSTEM_PARAMETERS_INFO_ACTION = 0x0083;

pub const SETTINGS_URL: &str = "ms-settings:multitasking";

/// True while Windows Snap is on.
pub fn conflict() -> bool {
    let mut on: i32 = 0;
    let ok = unsafe { SystemParametersInfoW(SPI_GETWINARRANGEMENT, 0, (&mut on as *mut i32).cast(), 0) };
    ok != 0 && on != 0
}

/// Turns Windows Snap off for this user, as its Settings switch does.
pub fn disable() {
    unsafe { SystemParametersInfoW(SPI_SETWINARRANGEMENT, 0, ptr::null_mut(), SPIF_UPDATEINIFILE | SPIF_SENDCHANGE) };
}
