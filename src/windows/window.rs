//! Other apps' top-level windows, by HWND. Frames are the visible frame
//! (DWM extended frame bounds) in virtual-screen pixels, without the
//! invisible resize borders Windows 10/11 add around most windows. With
//! "Hide title bars" on, the title bar counts as outside the frame too, so
//! a frame placed in a slot puts it just above the slot.

use std::ptr;

use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentProcessId, GetCurrentThreadId};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::BOOL;

use super::util::{from_wide, rect};
use crate::layout::Rect;
use crate::prefs;

/// Smaller windows are invisible helpers, never placed or focused.
pub const MIN_SIZE: f64 = 50.0;

/// Every move is asynchronous: the owning app applies it from its own message
/// queue, so a busy app never stalls SimpleWM or the keyboard hook.
const PLACE: SET_WINDOW_POS_FLAGS = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS;

/// Desktop and shell windows that look like app windows but must stay put.
const SHELL_CLASSES: &[&str] = &[
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "Progman",
    "WorkerW",
    "Windows.UI.Core.CoreWindow",
    "XamlExplorerHostIslandWindow",
    "ForegroundStaging",
    "MultitaskingViewFrame",
    "TaskListThumbnailWnd",
    "NotifyIconOverflowWindow",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Window(pub HWND);

impl Window {
    pub fn foreground() -> Option<Window> {
        let h = unsafe { GetForegroundWindow() };
        (!h.is_null()).then_some(Window(h))
    }

    /// Top-level windows, front to back.
    pub fn all() -> Vec<Window> {
        let mut out: Vec<Window> = Vec::new();
        unsafe extern "system" fn each(h: HWND, data: LPARAM) -> BOOL {
            unsafe { &mut *(data as *mut Vec<Window>) }.push(Window(h));
            1
        }
        unsafe { EnumWindows(Some(each), &mut out as *mut _ as LPARAM) };
        out
    }

    /// Integer id for ordering and maps (HWNDs are stable for a window's life).
    pub fn id(self) -> usize {
        self.0 as usize
    }

    pub fn exists(self) -> bool {
        unsafe { IsWindow(self.0) != 0 }
    }

    fn style(self) -> u32 {
        unsafe { GetWindowLongW(self.0, GWL_STYLE) as u32 }
    }

    fn ex_style(self) -> u32 {
        unsafe { GetWindowLongW(self.0, GWL_EXSTYLE) as u32 }
    }

    pub fn class_name(self) -> String {
        let mut buf = [0u16; 128];
        let n = unsafe { GetClassNameW(self.0, buf.as_mut_ptr(), buf.len() as i32) };
        from_wide(&buf[..n.max(0) as usize])
    }

    fn pid(self) -> u32 {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(self.0, &mut pid) };
        pid
    }

    /// Hidden by DWM: another virtual desktop, a suspended UWP app, or a
    /// window still being set up.
    pub fn is_cloaked(self) -> bool {
        let mut cloaked = 0u32;
        let hr = unsafe {
            DwmGetWindowAttribute(self.0, DWMWA_CLOAKED as u32, (&mut cloaked as *mut u32).cast(), size_of::<u32>() as u32)
        };
        hr >= 0 && cloaked != 0
    }

    pub fn is_minimized(self) -> bool {
        unsafe { IsIconic(self.0) != 0 }
    }

    pub fn is_maximized(self) -> bool {
        unsafe { IsZoomed(self.0) != 0 }
    }

    /// Not responding: moving it would only queue up behind the hang.
    pub fn is_hung(self) -> bool {
        unsafe { IsHungAppWindow(self.0) != 0 }
    }

    /// A normal app window the user would arrange: visible, on this desktop,
    /// top-level, unowned, with a title bar or sizing border and a title,
    /// not a tool window or shell surface, not ours, and not tiny.
    pub fn is_standard(self) -> bool {
        let (style, ex) = (self.style(), self.ex_style());
        let visible = unsafe { IsWindowVisible(self.0) != 0 };
        let top = unsafe { GetAncestor(self.0, GA_ROOT) } == self.0;
        let owned = !unsafe { GetWindow(self.0, GW_OWNER) }.is_null();
        let framed = style & (WS_CAPTION | WS_THICKFRAME) != 0 && style & WS_CHILD == 0;
        let tool = ex & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) != 0;
        let titled = unsafe { GetWindowTextLengthW(self.0) } > 0;
        visible
            && top
            && !owned
            && framed
            && !tool
            && titled
            && !self.is_cloaked()
            && self.pid() != unsafe { GetCurrentProcessId() }
            && !SHELL_CLASSES.contains(&self.class_name().as_str())
            && self.frame().is_some_and(|f| f.w >= MIN_SIZE && f.h >= MIN_SIZE)
    }

    pub fn can_resize(self) -> bool {
        self.style() & WS_THICKFRAME != 0
    }

    fn window_rect(self) -> Option<RECT> {
        let mut r: RECT = unsafe { std::mem::zeroed() };
        (unsafe { GetWindowRect(self.0, &mut r) } != 0).then_some(r)
    }

    fn bounds(self) -> Option<RECT> {
        let mut r: RECT = unsafe { std::mem::zeroed() };
        let hr = unsafe {
            DwmGetWindowAttribute(
                self.0,
                DWMWA_EXTENDED_FRAME_BOUNDS as u32,
                (&mut r as *mut RECT).cast(),
                size_of::<RECT>() as u32,
            )
        };
        if hr >= 0 { Some(r) } else { self.window_rect() }
    }

    /// Client area in screen pixels.
    fn client_rect(self) -> Option<RECT> {
        let mut r: RECT = unsafe { std::mem::zeroed() };
        let mut origin = POINT { x: 0, y: 0 };
        let ok = unsafe { GetClientRect(self.0, &mut r) != 0 && ClientToScreen(self.0, &mut origin) != 0 };
        ok.then(|| RECT { left: origin.x, top: origin.y, right: origin.x + r.right, bottom: origin.y + r.bottom })
    }

    /// With "Hide title bars" on: height of the title bar at the top of
    /// `bounds`, down to the menu bar or client area. Zero when off, for
    /// maximized windows, and for apps that draw their own title bar in the
    /// client area (browsers, Terminal), whose tabs must stay visible.
    fn hidden_title(self, bounds: RECT) -> i32 {
        if !prefs::hide_title_bars() || self.is_maximized() {
            return 0;
        }
        let Some(client) = self.client_rect() else { return 0 };
        let mut menu = MENUBARINFO { cbSize: size_of::<MENUBARINFO>() as u32, ..unsafe { std::mem::zeroed() } };
        let has_menu = unsafe { !GetMenu(self.0).is_null() && GetMenuBarInfo(self.0, OBJID_MENU, 0, &mut menu) != 0 };
        let below = if has_menu { menu.rcBar.top } else { client.top };
        (below - bounds.top).clamp(0, (bounds.bottom - bounds.top) / 2)
    }

    /// Visible frame, without a hidden title bar.
    pub fn frame(self) -> Option<Rect> {
        self.bounds().map(|b| rect(RECT { top: b.top + self.hidden_title(b), ..b }))
    }

    /// What lies outside `frame` on each side: invisible borders, plus a
    /// hidden title bar on top. (left, top, right, bottom).
    fn insets(self) -> (i32, i32, i32, i32) {
        match (self.window_rect(), self.bounds()) {
            (Some(w), Some(b)) => {
                (b.left - w.left, b.top - w.top + self.hidden_title(b), w.right - b.right, w.bottom - b.bottom)
            }
            _ => (0, 0, 0, 0),
        }
    }

    /// Moves (and with `size`, resizes) the frame to `r`, whole pixels.
    pub fn set_frame(self, r: Rect, size: bool) {
        let (l, t, rr, b) = self.insets();
        let (x, y) = (r.x.round() as i32, r.y.round() as i32);
        let (w, h) = (r.w.round() as i32 + l + rr, r.h.round() as i32 + t + b);
        let flags = if size { PLACE } else { PLACE | SWP_NOSIZE };
        unsafe { SetWindowPos(self.0, ptr::null_mut(), x - l, y - t, w, h, flags) };
    }

    /// Moves the window so its client area is centred on `screen` (top
    /// aligned if taller), with the title bar and borders outside it: how
    /// "borderless windowed" games fill a display.
    pub fn cover(self, screen: Rect) {
        let (Some(win), Some(client)) = (self.window_rect(), self.client_rect()) else { return };
        let (cw, ch) = (client.right - client.left, client.bottom - client.top);
        let x = screen.x.round() as i32 + (screen.w.round() as i32 - cw) / 2;
        let y = screen.y.round() as i32 + ((screen.h.round() as i32 - ch) / 2).max(0);
        let (dx, dy) = (x - client.left, y - client.top);
        if dx != 0 || dy != 0 {
            unsafe { SetWindowPos(self.0, ptr::null_mut(), win.left + dx, win.top + dy, 0, 0, PLACE | SWP_NOSIZE) };
        }
    }

    pub fn move_to(self, (x, y): (f64, f64)) {
        self.set_frame(Rect::new(x, y, 0.0, 0.0), false);
    }

    /// Takes a maximized window out of maximized state (asynchronously).
    pub fn restore(self) {
        unsafe { ShowWindowAsync(self.0, SW_RESTORE) };
    }

    /// Brings the window to the front with keyboard focus; true if it is now
    /// the foreground window. Windows only lets the foreground app hand focus
    /// away, so when that is refused, SimpleWM briefly joins the foreground
    /// thread's input queue (the usual Win32 workaround).
    pub fn focus(self) -> bool {
        unsafe {
            if self.is_minimized() {
                ShowWindowAsync(self.0, SW_RESTORE);
            }
            if SetForegroundWindow(self.0) != 0 && GetForegroundWindow() == self.0 {
                return true;
            }
            let fg = GetForegroundWindow();
            let fg_thread = GetWindowThreadProcessId(fg, ptr::null_mut());
            let me = GetCurrentThreadId();
            let attached = fg_thread != 0 && fg_thread != me && AttachThreadInput(me, fg_thread, 1) != 0;
            BringWindowToTop(self.0);
            SetForegroundWindow(self.0);
            if attached {
                AttachThreadInput(me, fg_thread, 0);
            }
            GetForegroundWindow() == self.0
        }
    }
}
