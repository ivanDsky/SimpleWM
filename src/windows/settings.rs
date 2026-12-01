//! Settings window: a plain Win32 window with three tabs (General, Shortcuts,
//! Animation).
//!
//! Every control is a direct child of the window; switching tabs only shows
//! and hides each page's controls. Lengths are written in 96-DPI units and
//! scaled to the window's DPI when it is laid out, so one table of bounds
//! serves every monitor. State lives in thread-locals: all of it runs on the
//! main thread.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr;

use windows_sys::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BitBlt, COLOR_HIGHLIGHT, COLOR_GRAYTEXT, COLOR_WINDOW, COLOR_WINDOWTEXT, CreateCompatibleBitmap, CreateCompatibleDC,
    CreateFontIndirectW, DC_BRUSH, DeleteDC, DeleteObject, FW_SEMIBOLD, FillRect, GetMonitorInfoW, GetStockObject,
    GetSysColor, GetSysColorBrush, HBRUSH, HDC, HFONT, InvalidateRect, LOGFONTW, MONITOR_DEFAULTTONEAREST, MONITORINFO,
    MonitorFromPoint, NULL_PEN, RoundRect, SRCCOPY, SelectObject, SetBkColor, SetDCBrushColor, SetTextColor,
};
use windows_sys::Win32::UI::Controls::{
    BST_CHECKED, BST_UNCHECKED, DRAWITEMSTRUCT, ICC_BAR_CLASSES, ICC_STANDARD_CLASSES, ICC_TAB_CLASSES,
    INITCOMMONCONTROLSEX, InitCommonControlsEx, NMHDR, TBM_SETLINESIZE, TBM_SETPAGESIZE, TBM_SETPOS, TBM_SETRANGE,
    TBM_SETTICFREQ, TBS_AUTOTICKS, TCIF_TEXT, TCITEMW, TCM_ADJUSTRECT, TCM_GETCURSEL, TCM_INSERTITEMW,
    TCM_SETCURSEL, TCN_SELCHANGE, TRACKBAR_CLASSW, WC_TABCONTROLW,
};
use windows_sys::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow, SystemParametersInfoForDpi};
use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
use windows_sys::Win32::System::SystemServices::{SS_NOPREFIX, SS_OWNERDRAW, SS_RIGHT};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetFocus, MAPVK_VK_TO_CHAR, MapVirtualKeyW, SetFocus};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::{PCWSTR, w};

use super::util::{self, wide};
use super::window::Window;
use super::{animate, keys, quit, snap, store, ticker, wm};
use crate::layout::{self, Rect, Slot};
use crate::motion::{Glide, ease_out_cubic, lerp_rect};
use crate::prefs::{self, PreviewStyle};
use crate::shortcuts::{self, Action, Command, Shortcut};

const TITLE: &str = "SimpleWM Settings";
const CLASS: &str = "SimpleWM.Settings";
const STYLE: u32 = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
const EX_STYLE: u32 = WS_EX_CONTROLPARENT;
const EFFECTS_URL: &str = "ms-settings:easeofaccess-visualeffects";
/// `TBM_GETPOS` is not in windows-sys: it is `WM_USER`.
const TBM_GETPOS: u32 = WM_USER;

/// Timer on the Settings window that re-reads the live status.
const REFRESH_TIMER: usize = 1;
const REFRESH_MS: u32 = 1000;

/// Client size, the tab control's margin, the page padding inside the tab's
/// display area and the width of a page's content; all in 96-DPI units.
const CLIENT_W: i32 = 480;
const CLIENT_H: i32 = 540;
const TAB_MARGIN: i32 = 8;
const PAD_X: i32 = 14;
const PAD_Y: i32 = 12;
const CW: i32 = 426;

const GENERAL: usize = 0;
const SHORTCUTS: usize = 1;
const ANIMATION: usize = 2;
const TABS: [&str; 3] = ["General", "Shortcuts", "Animation"];

/// Window spacing moves in steps of two points.
const GAP_STEP: f64 = 2.0;
const GAP_STEPS: isize = (prefs::MAX_GAP / GAP_STEP) as isize;

/// Demo screen size and the order the demo window visits slots.
const DEMO_W: i32 = 240;
const DEMO_H: i32 = 120;
const DEMO_PATH: [Slot; 4] = [Slot::Left, Slot::Middle, Slot::Right, Slot::Middle];

/// Radio labels and widths, in `Glide::ALL` and `PreviewStyle::ALL` order.
const GLIDE_LABELS: [&str; 5] = ["Off", "Brisk", "Snappy", "Smooth", "Ultra slow"];
const GLIDE_W: [i32; 5] = [52, 62, 70, 70, 100];
const PREVIEW_LABELS: [&str; 3] = ["Glass", "Outline", "Solid"];
const PREVIEW_W: [i32; 3] = [64, 76, 66];
const _: () = assert!(Glide::ALL.len() == GLIDE_LABELS.len() && PreviewStyle::ALL.len() == PREVIEW_LABELS.len());

/// Warning text: dark orange, readable on white.
const WARNING: COLORREF = 0x0000_50BE;

// Control ids. Only controls the code looks up or reacts to have one; the
// tab control stays clear of IDOK and IDCANCEL.
const ID_TAB: u16 = 0x0F;
const ID_STATUS: u16 = 0x100;
const ID_FIX: u16 = 0x101;
const ID_GAP: u16 = 0x102;
const ID_GAP_VALUE: u16 = 0x103;
const ID_LOGIN: u16 = 0x104;
const ID_QUIT: u16 = 0x105;
const ID_CONFLICT: u16 = 0x200;
const ID_CONFLICT_TEXT: u16 = 0x201;
const ID_OPEN_SNAP: u16 = 0x202;
const ID_TURN_OFF: u16 = 0x203;
/// Recorder and reset buttons: plus the command's index.
const ID_RECORD: u16 = 0x210;
const ID_RESET: u16 = 0x220;
const ID_DEMO: u16 = 0x300;
const ID_REPLAY: u16 = 0x301;
const ID_GLIDE_VALUE: u16 = 0x302;
const ID_OPEN_EFFECTS: u16 = 0x303;
/// Glide and preview radios: plus the index in `ALL`.
const ID_GLIDE: u16 = 0x310;
const ID_PREVIEW: u16 = 0x320;

#[derive(Clone, Copy)]
enum Kind {
    Label,
    /// Bold section title.
    Header,
    /// Small grey text.
    Caption,
    Warning,
    /// Right-aligned label.
    Value,
    Button,
    Check,
    Radio {
        first: bool,
    },
    Trackbar,
    /// Owner-drawn animation demo.
    Demo,
}

#[derive(Clone, Copy)]
enum Tone {
    Normal,
    Caption,
    Warning,
}

/// When a control shows, besides being on the selected page.
#[derive(Clone, Copy)]
enum Show {
    Always,
    OnConflict,
    OnReduceMotion,
    /// The command's shortcut differs from its default.
    Customized(Command),
}

impl Show {
    fn holds(self) -> bool {
        match self {
            Show::Always => true,
            Show::OnConflict => CONFLICT.get(),
            Show::OnReduceMotion => REDUCE_MOTION.get(),
            Show::Customized(cmd) => shortcuts::get(cmd) != cmd.default_shortcut(),
        }
    }
}

/// A page control and where it goes.
#[derive(Clone, Copy)]
struct Item {
    hwnd: HWND,
    page: usize,
    tone: Tone,
    show: Show,
    bold: bool,
    /// x, y, width, height in 96-DPI units, relative to the page's origin.
    at: [i32; 4],
}

/// The glide the demo window is making. All in demo units, not pixels.
#[derive(Clone, Copy)]
struct Demo {
    step: usize,
    cur: Rect,
    from: Rect,
    to: Rect,
    start: f64,
    secs: f64,
    playing: bool,
}

impl Demo {
    const fn at(r: Rect) -> Demo {
        Demo { step: 0, cur: r, from: r, to: r, start: 0.0, secs: 0.0, playing: false }
    }
}

thread_local! {
    /// The open window; null when closed.
    static WINDOW: Cell<HWND> = const { Cell::new(ptr::null_mut()) };
    static INIT: Cell<bool> = const { Cell::new(false) };
    static DPI: Cell<u32> = const { Cell::new(96) };
    /// Regular and bold.
    static FONTS: Cell<[HFONT; 2]> = const { Cell::new([ptr::null_mut(); 2]) };
    /// Only borrowed around calls that cannot re-enter the window procedure,
    /// except for shared borrows, which may nest.
    static ITEMS: RefCell<Vec<Item>> = const { RefCell::new(Vec::new()) };
    static CONFLICT: Cell<bool> = const { Cell::new(false) };
    static REDUCE_MOTION: Cell<bool> = const { Cell::new(false) };
    /// The command whose shortcut is being recorded.
    static RECORDING: Cell<Option<Command>> = const { Cell::new(None) };
    static DEMO: Cell<Demo> = const { Cell::new(Demo::at(Rect::new(0.0, 0.0, 0.0, 0.0))) };
}

/// Opens the window, or brings it forward if it is open, on the Shortcuts
/// tab when Windows Snap conflicts.
pub fn show() {
    let mut hwnd = WINDOW.get();
    if hwnd.is_null() {
        hwnd = create();
        if hwnd.is_null() {
            return;
        }
    }
    refresh();
    if CONFLICT.get() {
        select(SHORTCUTS);
    }
    // Opened by a shortcut, another app is in front and may refuse to hand
    // over the foreground; `focus` works around that.
    unsafe { ShowWindow(hwnd, SW_SHOW) };
    Window(hwnd).focus();
}

/// Lets the dialog manager handle Tab, arrow keys and Esc for the open window.
pub fn is_dialog_message(msg: &MSG) -> bool {
    let hwnd = WINDOW.get();
    !hwnd.is_null() && unsafe { IsDialogMessageW(hwnd, msg) } != 0
}

/// The keyboard hook caught a key press while recording a shortcut.
pub fn on_recorded(vk: u16, mods: u64) {
    let Some(cmd) = RECORDING.get() else { return };
    if vk == keys::ESCAPE && mods & shortcuts::MODIFIERS == 0 {
        stop_recording();
        refresh();
        return;
    }
    // High bit: dead key.
    let ch = unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_CHAR) } & 0x7FFF_FFFF;
    let mut buf = [0u8; 4];
    let chars: &str = match char::from_u32(ch) {
        Some(c) if c != '\0' => c.encode_utf8(&mut buf),
        _ => "",
    };
    match Shortcut::new(vk, mods, chars).filter(Shortcut::is_valid) {
        Some(s) if shortcuts::owner(s).is_none_or(|c| c == cmd) => {
            stop_recording();
            shortcuts::set(cmd, Some(s));
            refresh();
        }
        // Taken by another command, or plain typing: keep listening.
        _ => {
            unsafe { MessageBeep(MB_ICONWARNING) };
        }
    }
}

/// Ticker frame: advances the demo window. True while it moves.
pub fn tick(now: f64) -> bool {
    let mut d = DEMO.get();
    if !d.playing || WINDOW.get().is_null() {
        return false;
    }
    let p = ((now - d.start) / d.secs).clamp(0.0, 1.0);
    d.cur = if p < 1.0 { lerp_rect(d.from, d.to, ease_out_cubic(p)) } else { d.to };
    d.playing = p < 1.0;
    DEMO.set(d);
    invalidate_demo();
    d.playing
}

// ---------------------------------------------------------------- window

fn init() {
    if INIT.replace(true) {
        return;
    }
    let icc = INITCOMMONCONTROLSEX {
        dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_TAB_CLASSES | ICC_BAR_CLASSES | ICC_STANDARD_CLASSES,
    };
    let hinst = util::hinstance();
    let class = wide(CLASS);
    unsafe {
        InitCommonControlsEx(&icc);
        let mut icon = LoadIconW(hinst, 1 as PCWSTR);
        if icon.is_null() {
            icon = LoadIconW(ptr::null_mut(), IDI_APPLICATION);
        }
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(window_proc),
            hInstance: hinst,
            hIcon: icon,
            hIconSm: icon,
            hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
            hbrBackground: (COLOR_WINDOW + 1) as usize as HBRUSH,
            lpszClassName: class.as_ptr(),
            ..zeroed()
        };
        RegisterClassExW(&wc);
    }
}

/// Builds the window, hidden, on the monitor under the cursor.
fn create() -> HWND {
    init();
    let work = cursor_work_area();
    let (cx, cy) = ((work.left + work.right) / 2, (work.top + work.bottom) / 2);
    // Created small on the right monitor so it takes that monitor's DPI;
    // sized once the DPI is known.
    let hwnd = unsafe {
        CreateWindowExW(
            EX_STYLE,
            wide(CLASS).as_ptr(),
            wide(TITLE).as_ptr(),
            STYLE,
            cx - 50,
            cy - 50,
            100,
            100,
            ptr::null_mut(),
            ptr::null_mut(),
            util::hinstance(),
            ptr::null(),
        )
    };
    if hwnd.is_null() {
        return hwnd;
    }
    WINDOW.set(hwnd);
    DPI.set(unsafe { GetDpiForWindow(hwnd) }.max(96));
    DEMO.set(Demo::at(demo_slot(DEMO_PATH[0])));
    build(hwnd);
    set_fonts(create_fonts(DPI.get()));
    place(hwnd, work);
    layout();
    unsafe { SetTimer(hwnd, REFRESH_TIMER, REFRESH_MS, None) };
    hwnd
}

fn cursor_work_area() -> RECT {
    let mut pt = POINT { x: 0, y: 0 };
    let mut info: MONITORINFO = unsafe { zeroed() };
    info.cbSize = size_of::<MONITORINFO>() as u32;
    unsafe {
        GetCursorPos(&mut pt);
        GetMonitorInfoW(MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST), &mut info);
    }
    info.rcWork
}

/// Sizes the window around its client area at the current DPI and centers it
/// in `work`.
fn place(hwnd: HWND, work: RECT) {
    let dpi = DPI.get();
    let mut r = RECT { left: 0, top: 0, right: scale(CLIENT_W, dpi), bottom: scale(CLIENT_H, dpi) };
    unsafe { AdjustWindowRectExForDpi(&mut r, STYLE, 0, EX_STYLE, dpi) };
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    let x = (work.left + (work.right - work.left - w) / 2).max(work.left);
    let y = (work.top + (work.bottom - work.top - h) / 2).max(work.top);
    unsafe { SetWindowPos(hwnd, ptr::null_mut(), x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE) };
}

fn scale(v: i32, dpi: u32) -> i32 {
    (v * dpi as i32 + 48) / 96
}

/// The system message font at `dpi`, regular and bold.
fn create_fonts(dpi: u32) -> [HFONT; 2] {
    let mut ncm: NONCLIENTMETRICSW = unsafe { zeroed() };
    ncm.cbSize = size_of::<NONCLIENTMETRICSW>() as u32;
    unsafe { SystemParametersInfoForDpi(SPI_GETNONCLIENTMETRICS, ncm.cbSize, (&raw mut ncm).cast::<c_void>(), 0, dpi) };
    let mut lf: LOGFONTW = ncm.lfMessageFont;
    let regular = unsafe { CreateFontIndirectW(&lf) };
    lf.lfWeight = FW_SEMIBOLD as i32;
    let bold = unsafe { CreateFontIndirectW(&lf) };
    [regular, bold]
}

/// Applies `fonts` to every control and frees the previous ones.
fn set_fonts(fonts: [HFONT; 2]) {
    let old = FONTS.replace(fonts);
    send(child(ID_TAB), WM_SETFONT, fonts[0] as WPARAM, 1);
    ITEMS.with_borrow(|items| {
        for it in items {
            send(it.hwnd, WM_SETFONT, fonts[usize::from(it.bold)] as WPARAM, 1);
        }
    });
    for f in old {
        unsafe { DeleteObject(f) };
    }
}

/// Moves every control to its bounds, scaled to the current DPI.
fn layout() {
    let hwnd = WINDOW.get();
    let dpi = DPI.get();
    let s = |v: i32| scale(v, dpi);
    let tab = child(ID_TAB);
    let (tx, ty) = (s(TAB_MARGIN), s(TAB_MARGIN));
    let (tw, th) = (s(CLIENT_W - 2 * TAB_MARGIN), s(CLIENT_H - 2 * TAB_MARGIN));
    unsafe { SetWindowPos(tab, ptr::null_mut(), tx, ty, tw, th, SWP_NOZORDER | SWP_NOACTIVATE) };
    // The tab's display area is where a page's controls start.
    let mut area = RECT { left: 0, top: 0, right: tw, bottom: th };
    send(tab, TCM_ADJUSTRECT, 0, (&raw mut area) as LPARAM);
    let (ox, oy) = (tx + area.left + s(PAD_X), ty + area.top + s(PAD_Y));
    ITEMS.with_borrow(|items| {
        for it in items {
            let [x, y, w, h] = it.at;
            unsafe {
                SetWindowPos(it.hwnd, ptr::null_mut(), ox + s(x), oy + s(y), s(w), s(h), SWP_NOZORDER | SWP_NOACTIVATE)
            };
        }
    });
    unsafe { InvalidateRect(hwnd, ptr::null(), 1) };
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_COMMAND => on_command(wparam),
        WM_NOTIFY => on_notify(lparam),
        WM_HSCROLL => on_gap_changed(),
        WM_DRAWITEM => return on_draw_item(lparam),
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => return on_color(wparam as HDC, lparam as HWND),
        WM_TIMER if wparam == REFRESH_TIMER => refresh(),
        WM_ACTIVATE => {
            let result = unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
            if (wparam & 0xFFFF) as u32 == WA_INACTIVE {
                // Recording only while the window has the keyboard.
                stop_recording();
                refresh();
            } else {
                // A plain window gets the focus itself, not a control.
                let focus = unsafe { GetFocus() };
                if focus.is_null() || focus == hwnd {
                    unsafe { SetFocus(child(ID_TAB)) };
                }
            }
            return result;
        }
        WM_DPICHANGED => {
            let dpi = (wparam & 0xFFFF) as u32;
            // SAFETY: lparam points to the suggested window rectangle.
            let r = unsafe { &*(lparam as *const RECT) };
            DPI.set(dpi);
            unsafe {
                SetWindowPos(hwnd, ptr::null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE)
            };
            set_fonts(create_fonts(dpi));
            layout();
        }
        WM_CLOSE => {
            unsafe { DestroyWindow(hwnd) };
        }
        WM_DESTROY => {
            stop_recording();
            unsafe { KillTimer(hwnd, REFRESH_TIMER) };
            WINDOW.set(ptr::null_mut());
        }
        WM_NCDESTROY => {
            // The children are gone; nothing uses the fonts any more.
            ITEMS.with_borrow_mut(Vec::clear);
            for f in FONTS.replace([ptr::null_mut(); 2]) {
                unsafe { DeleteObject(f) };
            }
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        }
        _ => return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
    0
}

fn on_command(wparam: WPARAM) {
    let id = (wparam & 0xFFFF) as u16;
    let code = ((wparam >> 16) & 0xFFFF) as u32;
    // Esc, from the dialog manager: cancels a recording, never closes.
    if i32::from(id) == IDCANCEL {
        stop_recording();
        refresh();
        return;
    }
    if code != BN_CLICKED {
        return;
    }
    match id {
        ID_FIX => select(SHORTCUTS),
        ID_LOGIN => login_changed(),
        ID_QUIT => quit(),
        ID_OPEN_SNAP => util::open_url(snap::SETTINGS_URL),
        ID_TURN_OFF => {
            snap::disable();
            refresh();
        }
        ID_REPLAY => play_demo(),
        ID_OPEN_EFFECTS => util::open_url(EFFECTS_URL),
        _ => {
            if let Some(i) = index_of(id, ID_RECORD, Command::ALL.len()) {
                record(Command::ALL[i]);
            } else if let Some(i) = index_of(id, ID_RESET, Command::ALL.len()) {
                stop_recording();
                shortcuts::set(Command::ALL[i], None);
                refresh();
            } else if let Some(i) = index_of(id, ID_GLIDE, Glide::ALL.len()) {
                prefs::set_glide(Glide::ALL[i]);
                refresh();
                play_demo();
            } else if let Some(i) = index_of(id, ID_PREVIEW, PreviewStyle::ALL.len()) {
                prefs::set_preview_style(PreviewStyle::ALL[i]);
            }
        }
    }
}

fn index_of(id: u16, base: u16, count: usize) -> Option<usize> {
    id.checked_sub(base).map(usize::from).filter(|&i| i < count)
}

fn on_notify(lparam: LPARAM) {
    // SAFETY: WM_NOTIFY's lparam points to the control's NMHDR.
    let hdr = unsafe { &*(lparam as *const NMHDR) };
    if hdr.idFrom == usize::from(ID_TAB) && hdr.code == TCN_SELCHANGE {
        apply_visibility();
    }
}

fn on_draw_item(lparam: LPARAM) -> LRESULT {
    // SAFETY: WM_DRAWITEM's lparam points to a DRAWITEMSTRUCT for this call.
    let dis = unsafe { &*(lparam as *const DRAWITEMSTRUCT) };
    if dis.CtlID == u32::from(ID_DEMO) {
        paint_demo(dis);
        1
    } else {
        0
    }
}

/// Statics, checkboxes and radios sit on the window color; captions are grey,
/// the warning orange.
fn on_color(hdc: HDC, ctl: HWND) -> LRESULT {
    let tone = ITEMS.with_borrow(|items| items.iter().find(|i| i.hwnd == ctl).map_or(Tone::Normal, |i| i.tone));
    unsafe {
        SetTextColor(
            hdc,
            match tone {
                Tone::Normal => GetSysColor(COLOR_WINDOWTEXT),
                Tone::Caption => GetSysColor(COLOR_GRAYTEXT),
                Tone::Warning => WARNING,
            },
        );
        SetBkColor(hdc, GetSysColor(COLOR_WINDOW));
        GetSysColorBrush(COLOR_WINDOW) as LRESULT
    }
}

// ---------------------------------------------------------------- state

fn send(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe { SendMessageW(hwnd, msg, wparam, lparam) }
}

fn child(id: u16) -> HWND {
    unsafe { GetDlgItem(WINDOW.get(), i32::from(id)) }
}

/// Sets a control's text unless it already reads `text`, so the once-a-second
/// refresh does not repaint.
fn set_text(id: u16, text: &str) {
    let hwnd = child(id);
    let mut cur = [0u16; 80];
    let n = unsafe { GetWindowTextW(hwnd, cur.as_mut_ptr(), cur.len() as i32) }.max(0) as usize;
    if cur[..n].iter().copied().eq(text.encode_utf16()) {
        return;
    }
    unsafe { SetWindowTextW(hwnd, wide(text).as_ptr()) };
}

fn is_checked(id: u16) -> bool {
    send(child(id), BM_GETCHECK, 0, 0) == BST_CHECKED as LRESULT
}

fn set_checked(id: u16, on: bool) {
    if is_checked(id) != on {
        send(child(id), BM_SETCHECK, (if on { BST_CHECKED } else { BST_UNCHECKED }) as WPARAM, 0);
    }
}

/// Re-reads everything the window shows and applies it.
fn refresh() {
    if WINDOW.get().is_null() {
        return;
    }
    let conflict = snap::conflict();
    let gap = prefs::gap();
    let glide = prefs::glide();
    let style = prefs::preview_style();
    let recording = RECORDING.get();
    CONFLICT.set(conflict);
    REDUCE_MOTION.set(animate::reduce_motion());

    set_text(ID_STATUS, if conflict { "Windows Snap is on" } else { "No conflicts" });
    set_text(ID_GAP_VALUE, &format!("{gap:.0} pt"));
    let pos = (gap / GAP_STEP).round() as isize;
    if send(child(ID_GAP), TBM_GETPOS, 0, 0) != pos {
        send(child(ID_GAP), TBM_SETPOS, 1, pos);
    }
    set_checked(ID_LOGIN, store::launch_at_login());

    set_text(ID_CONFLICT, if conflict { "Conflict" } else { "No conflict" });
    set_text(
        ID_CONFLICT_TEXT,
        if conflict {
            "Windows Snap is on. It fights SimpleWM's drag snapping and takes Win+arrow keys before SimpleWM sees them."
        } else {
            "Windows Snap is off, so it doesn't compete with SimpleWM's drag snapping or keys."
        },
    );
    for cmd in Command::ALL {
        let title = if recording == Some(cmd) { "Press keys…".to_string() } else { shortcuts::get(cmd).label() };
        set_text(ID_RECORD + cmd.index() as u16, &title);
    }

    set_text(
        ID_GLIDE_VALUE,
        &match glide.secs() {
            Some(s) => format!("{s:.2} s"),
            None => "Instant".to_string(),
        },
    );
    for (i, g) in Glide::ALL.into_iter().enumerate() {
        set_checked(ID_GLIDE + i as u16, g == glide);
    }
    for (i, p) in PreviewStyle::ALL.into_iter().enumerate() {
        set_checked(ID_PREVIEW + i as u16, p == style);
    }
    apply_visibility();
}

/// Shows the selected page's controls whose condition holds; hides the rest.
fn apply_visibility() {
    let page = send(child(ID_TAB), TCM_GETCURSEL, 0, 0) as usize;
    let focus = unsafe { GetFocus() };
    ITEMS.with_borrow(|items| {
        for it in items {
            let want = it.page == page && it.show.holds();
            let shown = (unsafe { GetWindowLongPtrW(it.hwnd, GWL_STYLE) } as u32 & WS_VISIBLE) != 0;
            if shown == want {
                continue;
            }
            // A hidden control can't keep the keyboard.
            if !want && it.hwnd == focus {
                unsafe { SetFocus(child(ID_TAB)) };
            }
            unsafe { ShowWindow(it.hwnd, if want { SW_SHOW } else { SW_HIDE }) };
        }
    });
}

fn select(page: usize) {
    send(child(ID_TAB), TCM_SETCURSEL, page, 0);
    apply_visibility();
}

fn login_changed() {
    if let Err(e) = store::set_launch_at_login(is_checked(ID_LOGIN)) {
        eprintln!("SimpleWM: could not change launch at login: {e}");
    }
    // Shows what actually took effect.
    refresh();
}

fn on_gap_changed() {
    let new = send(child(ID_GAP), TBM_GETPOS, 0, 0) as f64 * GAP_STEP;
    let old = prefs::gap();
    if new == old {
        return;
    }
    prefs::set_gap(new);
    refresh();
    wm::retile(old);
}

/// Starts recording a new shortcut for `cmd`; clicking the same button again
/// cancels.
fn record(cmd: Command) {
    let again = RECORDING.get() == Some(cmd);
    stop_recording();
    if !again {
        RECORDING.set(Some(cmd));
        shortcuts::set_recording(true);
    }
    refresh();
}

fn stop_recording() {
    if RECORDING.take().is_some() {
        shortcuts::set_recording(false);
    }
}

// ---------------------------------------------------------------- demo

/// Moves the demo window to the next slot with the chosen glide.
fn play_demo() {
    let secs = prefs::glide().secs().filter(|_| !animate::reduce_motion());
    let mut d = DEMO.get();
    d.step = (d.step + 1) % DEMO_PATH.len();
    let target = demo_slot(DEMO_PATH[d.step]);
    match secs {
        Some(secs) => {
            d.from = d.cur;
            d.start = ticker::now();
            d.secs = secs;
            d.playing = true;
        }
        None => {
            d.cur = target;
            d.playing = false;
        }
    }
    d.to = target;
    DEMO.set(d);
    invalidate_demo();
    if d.playing {
        ticker::start();
    }
}

fn demo_slot(slot: Slot) -> Rect {
    const INSET: f64 = 4.0;
    layout::slot_rect(Rect::new(0.0, 0.0, f64::from(DEMO_W), f64::from(DEMO_H)), slot, layout::DEFAULT_GAP).inset(INSET)
}

fn invalidate_demo() {
    unsafe { InvalidateRect(child(ID_DEMO), ptr::null(), 0) };
}

/// Blends `a` toward `b` by `t`.
fn mix(a: COLORREF, b: COLORREF, t: f32) -> COLORREF {
    let channel = |shift: u32| {
        let (x, y) = (((a >> shift) & 0xFF) as f32, ((b >> shift) & 0xFF) as f32);
        ((x + (y - x) * t).round() as u32) << shift
    };
    channel(0) | channel(8) | channel(16)
}

/// Paints the demo off screen and copies it over, so frames never flicker.
fn paint_demo(dis: &DRAWITEMSTRUCT) {
    let item = dis.rcItem;
    let (w, h) = (item.right - item.left, item.bottom - item.top);
    unsafe {
        let dc = CreateCompatibleDC(dis.hDC);
        let bitmap = CreateCompatibleBitmap(dis.hDC, w, h);
        if !dc.is_null() && !bitmap.is_null() {
            let old = SelectObject(dc, bitmap);
            draw_demo(dc, w, h);
            BitBlt(dis.hDC, item.left, item.top, w, h, dc, 0, 0, SRCCOPY);
            SelectObject(dc, old);
        }
        DeleteObject(bitmap);
        DeleteDC(dc);
    }
}

/// Mini screen, three slot guides and the gliding window.
fn draw_demo(dc: HDC, w: i32, h: i32) {
    let f = f64::from(DPI.get()) / 96.0;
    let px = |r: Rect| util::to_rect(Rect::new(r.x * f, r.y * f, r.w * f, r.h * f));
    let radius = |r: f64| (r * f).round() as i32;
    let line = f.round().max(1.0) as i32;
    let (window, text, accent) = unsafe { (GetSysColor(COLOR_WINDOW), GetSysColor(COLOR_WINDOWTEXT), GetSysColor(COLOR_HIGHLIGHT)) };
    let screen = mix(window, text, 0.06);
    let full = RECT { left: 0, top: 0, right: w, bottom: h };
    unsafe {
        FillRect(dc, &full, GetSysColorBrush(COLOR_WINDOW));
        // Shapes are filled with the DC brush and have no outline.
        SelectObject(dc, GetStockObject(DC_BRUSH));
        SelectObject(dc, GetStockObject(NULL_PEN));
    }
    fill(dc, full, radius(8.0), screen);
    for slot in [Slot::Left, Slot::Middle, Slot::Right] {
        outlined(dc, px(demo_slot(slot)), radius(4.0), line, mix(window, text, 0.3), screen);
    }
    let win = px(DEMO.get().cur);
    outlined(dc, win, radius(4.0), (1.5 * f).round().max(1.0) as i32, accent, mix(screen, accent, 0.45));
}

/// A rounded rectangle with a `border`-wide edge in `edge` around `inner`.
fn outlined(dc: HDC, r: RECT, radius: i32, border: i32, edge: COLORREF, inner: COLORREF) {
    fill(dc, r, radius, edge);
    let r = RECT { left: r.left + border, top: r.top + border, right: r.right - border, bottom: r.bottom - border };
    fill(dc, r, (radius - border).max(0), inner);
}

fn fill(dc: HDC, r: RECT, radius: i32, color: COLORREF) {
    // Without an outline GDI stops one pixel short on the right and bottom.
    unsafe {
        SetDCBrushColor(dc, color);
        RoundRect(dc, r.left, r.top, r.right + 1, r.bottom + 1, 2 * radius, 2 * radius);
    }
}

// ---------------------------------------------------------------- building

/// Creates a page's controls; they get their bounds in `layout`.
struct Builder {
    parent: HWND,
    page: usize,
}

impl Builder {
    fn add(&self, kind: Kind, id: u16, show: Show, text: &str, at: [i32; 4]) -> HWND {
        let (class, style): (PCWSTR, u32) = match kind {
            Kind::Label | Kind::Header | Kind::Caption | Kind::Warning => (w!("STATIC"), SS_NOPREFIX),
            Kind::Value => (w!("STATIC"), SS_RIGHT | SS_NOPREFIX),
            Kind::Button => (w!("BUTTON"), WS_TABSTOP | BS_PUSHBUTTON as u32),
            Kind::Check => (w!("BUTTON"), WS_TABSTOP | BS_AUTOCHECKBOX as u32),
            Kind::Radio { first } => (w!("BUTTON"), BS_AUTORADIOBUTTON as u32 | if first { WS_TABSTOP } else { 0 }),
            Kind::Trackbar => (TRACKBAR_CLASSW, WS_TABSTOP | TBS_AUTOTICKS),
            Kind::Demo => (w!("STATIC"), SS_OWNERDRAW),
        };
        // Radios after the first stay in the first one's group; everything
        // else starts its own, so groups end where the next control begins.
        let group = if matches!(kind, Kind::Radio { first: false }) { 0 } else { WS_GROUP };
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class,
                wide(text).as_ptr(),
                WS_CHILD | WS_CLIPSIBLINGS | group | style,
                0,
                0,
                0,
                0,
                self.parent,
                usize::from(id) as _,
                util::hinstance(),
                ptr::null(),
            )
        };
        let tone = match kind {
            Kind::Caption => Tone::Caption,
            Kind::Warning => Tone::Warning,
            _ => Tone::Normal,
        };
        let bold = matches!(kind, Kind::Header);
        ITEMS.with_borrow_mut(|items| items.push(Item { hwnd, page: self.page, tone, show, bold, at }));
        hwnd
    }
}

fn build(hwnd: HWND) {
    let tab = unsafe {
        CreateWindowExW(
            0,
            WC_TABCONTROLW,
            ptr::null(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_CLIPSIBLINGS,
            0,
            0,
            0,
            0,
            hwnd,
            usize::from(ID_TAB) as _,
            util::hinstance(),
            ptr::null(),
        )
    };
    for (i, title) in TABS.into_iter().enumerate() {
        let mut text = wide(title);
        let item = TCITEMW { mask: TCIF_TEXT, pszText: text.as_mut_ptr(), ..Default::default() };
        send(tab, TCM_INSERTITEMW, i, (&raw const item) as LPARAM);
    }

    let mut b = Builder { parent: hwnd, page: GENERAL };
    let any = Show::Always;

    // General
    b.add(Kind::Header, 0, any, "Status", [0, 0, CW, 18]);
    b.add(Kind::Label, 0, any, "Shortcuts", [0, 29, 120, 16]);
    b.add(Kind::Label, ID_STATUS, any, "", [130, 29, 190, 16]);
    b.add(Kind::Button, ID_FIX, Show::OnConflict, "Fix…", [CW - 96, 24, 96, 26]);
    b.add(Kind::Header, 0, any, "Layout", [0, 66, CW, 18]);
    b.add(Kind::Label, 0, any, "Window spacing", [0, 96, 120, 16]);
    let slider = b.add(Kind::Trackbar, ID_GAP, any, "", [126, 88, 234, 32]);
    send(slider, TBM_SETRANGE, 1, GAP_STEPS << 16);
    send(slider, TBM_SETTICFREQ, 1, 0);
    send(slider, TBM_SETPAGESIZE, 0, 1);
    send(slider, TBM_SETLINESIZE, 0, 1);
    b.add(Kind::Value, ID_GAP_VALUE, any, "", [CW - 60, 96, 60, 16]);
    b.add(Kind::Caption, 0, any, "Space between windows and around the screen edges.", [0, 124, CW, 16]);
    b.add(Kind::Header, 0, any, "Startup", [0, 156, CW, 18]);
    b.add(Kind::Check, ID_LOGIN, any, "Launch at login", [0, 180, CW, 20]);
    b.add(Kind::Caption, 0, any, "Start SimpleWM when you sign in.", [18, 202, CW - 18, 16]);
    b.add(Kind::Button, ID_QUIT, any, "Quit SimpleWM", [0, 234, 120, 26]);
    b.add(Kind::Caption, 0, any, "Windows stay where they are.", [132, 239, CW - 132, 16]);
    b.add(
        Kind::Caption,
        0,
        any,
        "Windows run as administrator can't be moved unless SimpleWM runs as administrator too.",
        [0, 276, CW, 32],
    );
    b.add(
        Kind::Caption,
        0,
        any,
        concat!("SimpleWM ", env!("CARGO_PKG_VERSION"), " · lives in the notification area"),
        [0, 316, CW, 16],
    );

    // Shortcuts
    b.page = SHORTCUTS;
    b.add(Kind::Header, 0, any, "Conflict check", [0, 0, CW, 18]);
    b.add(Kind::Label, 0, any, "Windows Snap", [0, 24, 200, 16]);
    b.add(Kind::Value, ID_CONFLICT, any, "", [CW - 160, 24, 160, 16]);
    b.add(Kind::Caption, ID_CONFLICT_TEXT, any, "", [0, 46, CW, 32]);
    b.add(Kind::Button, ID_OPEN_SNAP, any, "Open Snap settings", [0, 86, 150, 26]);
    b.add(Kind::Button, ID_TURN_OFF, Show::OnConflict, "Turn off for me", [158, 86, 130, 26]);
    b.add(
        Kind::Caption,
        0,
        Show::OnConflict,
        "“Turn off for me” switches off Snap windows in Settings › System › Multitasking. \
         Switch it back on there.",
        [0, 118, CW, 32],
    );
    b.add(Kind::Header, 0, any, "Your shortcuts", [0, 158, CW, 18]);
    for cmd in Command::ALL {
        let i = cmd.index() as u16;
        let y = 182 + 44 * i32::from(i);
        let detail = match cmd.action() {
            Action::Move(_) => "To the next slot, then the next display.",
            Action::Focus(_) => "To the next window on that side.",
            Action::OpenSettings => "Opens this window from any app.",
        };
        b.add(Kind::Label, 0, any, cmd.title(), [0, y + 4, 270, 16]);
        b.add(Kind::Caption, 0, any, detail, [0, y + 22, 270, 16]);
        b.add(Kind::Button, ID_RESET + i, Show::Customized(cmd), "↺", [CW - 150, y + 8, 28, 26]);
        b.add(Kind::Button, ID_RECORD + i, any, "", [CW - 116, y + 8, 116, 26]);
    }
    b.add(
        Kind::Caption,
        0,
        any,
        "Click a shortcut, then press the new keys. Use Win, Ctrl or Alt, or an F-key. Esc cancels.",
        [0, 402, CW, 32],
    );
    b.add(Kind::Caption, 0, any, "New windows open in the middle slot.", [0, 438, CW, 16]);

    // Animation
    b.page = ANIMATION;
    b.add(Kind::Demo, ID_DEMO, any, "", [0, 0, DEMO_W, DEMO_H]);
    b.add(Kind::Button, ID_REPLAY, any, "Replay", [DEMO_W + 16, 0, 90, 26]);
    b.add(Kind::Header, 0, any, "Window glide", [0, 136, 200, 18]);
    b.add(Kind::Value, ID_GLIDE_VALUE, any, "", [CW - 100, 136, 100, 16]);
    b.add(Kind::Caption, 0, any, "How long a window takes to slide into a slot. Snappy is the default.", [0, 158, CW, 16]);
    let mut x = 0;
    for (i, (label, width)) in GLIDE_LABELS.into_iter().zip(GLIDE_W).enumerate() {
        b.add(Kind::Radio { first: i == 0 }, ID_GLIDE + i as u16, any, label, [x, 182, width, 22]);
        x += width + 6;
    }
    b.add(Kind::Header, 0, any, "Drop preview", [0, 218, CW, 18]);
    b.add(Kind::Caption, 0, any, "What shows under the window while you drag it. Glass is the default.", [0, 240, CW, 16]);
    let mut x = 0;
    for (i, (label, width)) in PREVIEW_LABELS.into_iter().zip(PREVIEW_W).enumerate() {
        b.add(Kind::Radio { first: i == 0 }, ID_PREVIEW + i as u16, any, label, [x, 264, width, 22]);
        x += width + 6;
    }
    b.add(
        Kind::Warning,
        0,
        Show::OnReduceMotion,
        "Windows animation effects are off, so windows jump instead of gliding.",
        [0, 300, CW, 32],
    );
    b.add(Kind::Button, ID_OPEN_EFFECTS, Show::OnReduceMotion, "Open settings", [0, 336, 120, 26]);
}
