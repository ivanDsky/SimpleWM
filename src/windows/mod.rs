//! Windows backend: a low-level keyboard hook for the shortcuts, WinEvent
//! hooks for new windows and drags, SetWindowPos to place windows, and plain
//! Win32 windows for the tray icon, Settings and the drop preview.
//!
//! Everything runs on the main thread's message loop. The hooks only decide
//! and post messages to the hidden main window; the work happens when the
//! loop delivers them, so a slow app never stalls keyboard input.

mod animate;
mod events;
mod hook;
pub mod keys;
mod overlay;
mod screens;
mod settings;
mod snap;
pub mod store;
mod ticker;
mod timer;
mod tray;
mod util;
mod window;
mod wm;

use std::cell::Cell;
use std::ptr;

use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::shortcuts::Command;
use util::wide;

/// Ticker frame: drive glides, the drop preview and the Settings demo.
pub const WM_APP_TICK: u32 = WM_APP + 1;
/// From the keyboard hook: run `Command::ALL[wparam]`.
pub const WM_APP_COMMAND: u32 = WM_APP + 2;
/// From the keyboard hook while Settings records: wparam = virtual key,
/// lparam = `keys` modifier bits.
pub const WM_APP_RECORDED: u32 = WM_APP + 3;
/// Tray icon callback (`NOTIFYICONDATAW::uCallbackMessage`).
pub const WM_APP_TRAY: u32 = WM_APP + 4;
/// From a second launch: open Settings in this instance.
pub const WM_APP_SHOW_SETTINGS: u32 = WM_APP + 5;

const MAIN_CLASS: &str = "SimpleWM.Main";
/// Command-line flag: open Settings on start (the installer passes it on a
/// first install).
const SETTINGS_FLAG: &str = "--settings";

thread_local! {
    static MAIN: Cell<HWND> = const { Cell::new(ptr::null_mut()) };
    /// "TaskbarCreated": Explorer restarted and the tray icon is gone.
    static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
}

/// The hidden main window: owner of timers, the tray icon and app messages.
pub fn main_hwnd() -> HWND {
    MAIN.get()
}

pub fn run() {
    // The manifest asks for per-monitor DPI awareness too; this covers a
    // binary run without it (e.g. `cargo run`). Fails harmlessly if set.
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let open_settings = std::env::args().any(|a| a == SETTINGS_FLAG);

    // One instance per user session; a second launch opens Settings in the
    // running one instead.
    unsafe { CreateMutexW(ptr::null(), 0, wide("Local\\SimpleWM.Instance").as_ptr()) };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        let other = unsafe { FindWindowW(wide(MAIN_CLASS).as_ptr(), ptr::null()) };
        if !other.is_null() {
            unsafe { PostMessageW(other, WM_APP_SHOW_SETTINGS, 0, 0) };
        }
        return;
    }

    let hwnd = create_main_window();
    MAIN.set(hwnd);
    TASKBAR_CREATED.set(unsafe { RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()) });
    tray::add(hwnd);
    if !hook::install() {
        eprintln!("SimpleWM: could not install the keyboard hook; shortcuts are off.");
    }
    events::start();
    if open_settings {
        settings::show();
    }

    let mut msg: MSG = unsafe { std::mem::zeroed() };
    while unsafe { GetMessageW(&mut msg, ptr::null_mut(), 0, 0) } > 0 {
        if settings::is_dialog_message(&msg) {
            continue;
        }
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    tray::remove(hwnd);
}

/// Ends the message loop; windows stay where they are.
pub fn quit() {
    unsafe { PostQuitMessage(0) };
}

fn create_main_window() -> HWND {
    let class = wide(MAIN_CLASS);
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(main_proc),
        hInstance: util::hinstance(),
        lpszClassName: class.as_ptr(),
        ..unsafe { std::mem::zeroed() }
    };
    unsafe {
        RegisterClassExW(&wc);
        // A real (hidden) top-level window, not message-only: those miss
        // broadcasts such as TaskbarCreated.
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class.as_ptr(),
            wide("SimpleWM").as_ptr(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            ptr::null_mut(),
            ptr::null_mut(),
            util::hinstance(),
            ptr::null(),
        )
    }
}

unsafe extern "system" fn main_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_APP_TICK => ticker::on_tick(),
        WM_TIMER => timer::fire(wparam),
        WM_APP_COMMAND => {
            if let Some(&cmd) = Command::ALL.get(wparam) {
                wm::run(cmd);
            }
        }
        WM_APP_RECORDED => settings::on_recorded(wparam as u16, lparam as u64),
        WM_APP_TRAY => tray::on_message(hwnd, lparam),
        WM_APP_SHOW_SETTINGS => settings::show(),
        _ if msg == TASKBAR_CREATED.get() && msg != 0 => tray::add(hwnd),
        _ => return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
    0
}
