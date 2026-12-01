//! Low-level keyboard hook: swallows the configured shortcuts (before
//! Windows' own Win+Arrow handling sees them) and hands them to the main
//! window as messages. While Settings records a shortcut, the next key
//! press goes to the recorder instead.

use std::cell::Cell;
use std::ptr;

use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput, VK_CONTROL, VK_LWIN,
    VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, HC_ACTION, KBDLLHOOKSTRUCT, PostMessageW, SetWindowsHookExW, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP,
    WM_SYSKEYDOWN, WM_SYSKEYUP,
};

use super::keys::{self, ALT, CTRL, SHIFT, WIN};
use super::{WM_APP_COMMAND, WM_APP_RECORDED, main_hwnd, util};
use crate::shortcuts;

/// Unassigned virtual key, typed in between so Windows doesn't treat a
/// released Win or Alt as pressed alone (which opens Start or the menu bar).
const MASK_KEY: u16 = 0xE8;

thread_local! {
    /// Key whose press was swallowed: its release is swallowed too.
    static SWALLOWED: Cell<Option<u32>> = const { Cell::new(None) };
}

/// Installs the hook on this (the main) thread. Its callbacks arrive through
/// the message loop, so that loop must never block for long.
pub fn install() -> bool {
    !unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(proc), util::hinstance(), 0) }.is_null()
}

fn down(vk: u16) -> bool {
    (unsafe { GetAsyncKeyState(i32::from(vk)) }) < 0
}

/// Modifiers held right now, as `keys` bits.
fn modifiers() -> u64 {
    let mut m = 0;
    if down(VK_LWIN) || down(VK_RWIN) {
        m |= WIN;
    }
    if down(VK_CONTROL) {
        m |= CTRL;
    }
    if down(VK_MENU) {
        m |= ALT;
    }
    if down(VK_SHIFT) {
        m |= SHIFT;
    }
    m
}

fn mask_modifier_release(mods: u64) {
    if mods & (WIN | ALT) == 0 {
        return;
    }
    let key = |flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: MASK_KEY, wScan: 0, dwFlags: flags, time: 0, dwExtraInfo: 0 } },
    };
    let inputs = [key(0), key(KEYEVENTF_KEYUP)];
    unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), size_of::<INPUT>() as i32) };
}

/// True if the key event is consumed.
fn handle(msg: u32, vk: u32) -> bool {
    let vk16 = vk as u16;
    if vk16 == MASK_KEY || keys::is_modifier(vk16) {
        return false;
    }
    match msg {
        WM_KEYUP | WM_SYSKEYUP => {
            if SWALLOWED.get() == Some(vk) {
                SWALLOWED.set(None);
                return true;
            }
            false
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let mods = modifiers();
            let post = if shortcuts::is_recording() {
                // Settings ends recording when it handles the message.
                (WM_APP_RECORDED, vk as WPARAM, mods as LPARAM)
            } else if let Some(cmd) = shortcuts::command_for(i64::from(vk), mods) {
                (WM_APP_COMMAND, cmd.index(), 0)
            } else {
                return false;
            };
            unsafe { PostMessageW(main_hwnd(), post.0, post.1, post.2) };
            SWALLOWED.set(Some(vk));
            mask_modifier_release(mods);
            true
        }
        _ => false,
    }
}

unsafe extern "system" fn proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let info = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
        if handle(wparam as u32, info.vkCode) {
            return 1;
        }
    }
    unsafe { CallNextHookEx(ptr::null_mut(), code, wparam, lparam) }
}
