//! Notification-area icon: click opens Settings, right-click shows a menu.

use std::cell::Cell;
use std::ptr;

use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT};
use windows_sys::Win32::UI::Controls::{LIM_SMALL, LoadIconMetric};
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_SETVERSION, NIN_SELECT, NOTIFYICON_VERSION_4,
    NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, HICON, IDI_APPLICATION, LoadIconW, MF_SEPARATOR,
    MF_STRING, PostMessageW, SetForegroundWindow, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu,
    WM_CONTEXTMENU, WM_NULL,
};

use super::util::{hinstance, wide};
use super::{WM_APP_TRAY, quit, settings};

const ID: u32 = 1;
const MENU_SETTINGS: usize = 1;
const MENU_QUIT: usize = 2;
/// Keyboard activation (Enter on the focused icon): NIN_SELECT | NINF_KEY.
const NIN_KEYSELECT: u32 = NIN_SELECT | 1;

thread_local! {
    static ICON: Cell<HICON> = const { Cell::new(ptr::null_mut()) };
}

fn icon() -> HICON {
    if ICON.get().is_null() {
        let mut h: HICON = ptr::null_mut();
        // Resource 1 is the app icon (packaging/windows/simplewm.rc).
        if unsafe { LoadIconMetric(hinstance(), 1 as _, LIM_SMALL, &mut h) } < 0 || h.is_null() {
            h = unsafe { LoadIconW(ptr::null_mut(), IDI_APPLICATION) };
        }
        ICON.set(h);
    }
    ICON.get()
}

fn data(hwnd: HWND) -> NOTIFYICONDATAW {
    let mut d: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    d.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    d.hWnd = hwnd;
    d.uID = ID;
    d
}

/// Adds the icon (again, after Explorer restarts).
pub fn add(hwnd: HWND) {
    let mut d = data(hwnd);
    d.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
    d.uCallbackMessage = WM_APP_TRAY;
    d.hIcon = icon();
    let tip = wide("SimpleWM");
    d.szTip[..tip.len()].copy_from_slice(&tip);
    unsafe {
        Shell_NotifyIconW(NIM_ADD, &d);
        d.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        Shell_NotifyIconW(NIM_SETVERSION, &d);
    }
}

pub fn remove(hwnd: HWND) {
    unsafe { Shell_NotifyIconW(NIM_DELETE, &data(hwnd)) };
}

/// WM_APP_TRAY: with NOTIFYICON_VERSION_4 the event is the low word of lparam.
pub fn on_message(hwnd: HWND, lparam: LPARAM) {
    match (lparam & 0xFFFF) as u32 {
        NIN_SELECT | NIN_KEYSELECT => settings::show(),
        WM_CONTEXTMENU => menu(hwnd),
        _ => {}
    }
}

fn menu(hwnd: HWND) {
    let mut p = POINT { x: 0, y: 0 };
    unsafe {
        GetCursorPos(&mut p);
        let m = CreatePopupMenu();
        AppendMenuW(m, MF_STRING, MENU_SETTINGS, wide("Settings…").as_ptr());
        AppendMenuW(m, MF_SEPARATOR, 0, ptr::null());
        AppendMenuW(m, MF_STRING, MENU_QUIT, wide("Quit SimpleWM").as_ptr());
        // Without this the menu stays open when the user clicks elsewhere.
        SetForegroundWindow(hwnd);
        let flags = TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON;
        let cmd = TrackPopupMenu(m, flags, p.x, p.y, 0, hwnd, ptr::null()) as usize;
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(m);
        match cmd {
            MENU_SETTINGS => settings::show(),
            MENU_QUIT => quit(),
            _ => {}
        }
    }
}
