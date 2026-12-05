//! Settings window in the Windows 11 (Fluent) style: a navigation pane on the
//! left (General, Shortcuts, Animation) and the selected page on the right,
//! one card per setting.
//!
//! The window has no child controls. Every paint lays out and draws the whole
//! window in one pass and records where each interactive part landed (`Hit`);
//! mouse and keyboard input are matched against those records. Shapes are
//! drawn with GDI+ for smooth edges and text with GDI for ClearType, into an
//! off-screen bitmap. Lengths are written in 96-DPI units and multiplied by
//! the window's scale. State lives in thread-locals: all of it runs on the
//! main thread.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr;

use windows_sys::Win32::Foundation::{COLORREF, ERROR_SUCCESS, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{
    DWMWA_CAPTION_COLOR, DWMWA_COLOR_DEFAULT, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute,
};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT, COLOR_WINDOW, COLOR_WINDOWTEXT, CreateCompatibleBitmap,
    CreateCompatibleDC, CreateFontIndirectW, DEFAULT_CHARSET, DRAW_TEXT_FORMAT, DT_CALCRECT, DT_CENTER, DT_END_ELLIPSIS,
    DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_VCENTER, DT_WORDBREAK, DeleteDC, DeleteObject, DrawTextW, EndPaint,
    GetDC, GetMonitorInfoW, GetStockObject, GetSysColor, GetTextFaceW, HDC, HFONT, IntersectClipRect, InvalidateRect,
    LOGFONTW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, PAINTSTRUCT, ReleaseDC, SRCCOPY, SYSTEM_FONT,
    SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows_sys::Win32::Graphics::GdiPlus::{
    CombineModeReplace, DashStyleDash, FillModeAlternate, GdipAddPathArc, GdipAddPathRectangle, GdipClosePathFigure,
    GdipCreateFromHDC, GdipCreatePath, GdipCreatePen1, GdipCreateSolidFill, GdipDeleteBrush, GdipDeleteGraphics,
    GdipDeletePath, GdipDeletePen, GdipDrawEllipse, GdipDrawLine, GdipDrawPath, GdipFillEllipse, GdipFillPath,
    GdipFillRectangle, GdipGetDC, GdipReleaseDC, GdipSetClipRectI, GdipSetPenDashStyle, GdipSetPenEndCap,
    GdipSetPenLineJoin, GdipSetPenStartCap, GdipSetPixelOffsetMode, GdipSetSmoothingMode, GdiplusStartup,
    GdiplusStartupInput, GpGraphics, GpPath, GpPen, GpSolidFill, LineCapRound, LineJoinRound, PixelOffsetModeHalf,
    SmoothingModeAntiAlias, UnitPixel,
};
use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_ROUTINE_FLAGS, RRF_RT_REG_BINARY, RRF_RT_REG_DWORD, RegGetValueW,
};
use windows_sys::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows_sys::Win32::UI::Controls::WM_MOUSELEAVE;
use windows_sys::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow, SystemParametersInfoForDpi};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, MAPVK_VK_TO_CHAR, MapVirtualKeyW, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT,
    TrackMouseEvent, VK_DOWN, VK_END, VK_ESCAPE, VK_F4, VK_HOME, VK_LEFT, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT,
    VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::{BOOL, PCWSTR};

use super::util::{self, to_rect, wide};
use super::window::Window;
use super::{animate, keys, quit, snap, store, ticker, wm};
use crate::layout::{self, FocusDir, Rect, Slot};
use crate::motion::{Glide, ease_out_cubic, lerp_rect};
use crate::prefs::{self, PreviewStyle};
use crate::shortcuts::{self, Action, Command, Shortcut};

const TITLE: &str = "SimpleWM Settings";
const CLASS: &str = "SimpleWM.Settings";
const STYLE: u32 = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
const EFFECTS_URL: &str = "ms-settings:easeofaccess-visualeffects";
const VERSION_LABEL: &str = concat!("Version ", env!("CARGO_PKG_VERSION"));

const PERSONALIZE_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
const ACCENT_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent";

/// Re-reads the live status (Snap, animation effects, launch at login).
const REFRESH_TIMER: usize = 1;
const REFRESH_MS: u32 = 1000;
/// One-shot: plays the demo shortly after the Animation page opens.
const DEMO_TIMER: usize = 2;
const DEMO_DELAY_MS: u32 = 250;

/// Client size, the navigation pane's width and the page column's left and
/// right edges; all in 96-DPI units.
const CLIENT_W: f64 = 800.0;
const CLIENT_H: f64 = 600.0;
const NAV_W: f64 = 260.0;
const PAGE_X: f64 = NAV_W + 16.0;
const PAGE_RIGHT: f64 = 28.0;
/// Wheel scroll per notch.
const WHEEL_STEP: f64 = 48.0;

/// Window spacing moves in steps of two points.
const GAP_STEP: f64 = 2.0;
/// Slider track and value label widths.
const SLIDER_W: f64 = 180.0;
const VALUE_W: f64 = 44.0;

/// Demo screen in demo units (16:9) and the spacing of its slots.
const DEMO_W: f64 = 320.0;
const DEMO_H: f64 = 180.0;
const DEMO_GAP: f64 = 6.0;
/// The preview shows this long before the window glides, and fades in and
/// out over these times.
const PREVIEW_LEAD: f64 = 0.65;
const PREVIEW_IN: f64 = 0.15;
const PREVIEW_OUT: f64 = 0.10;
/// A switch's knob slide.
const TOGGLE_SECS: f64 = 0.167;

/// Combo box labels, in `Glide::ALL` and `PreviewStyle::ALL` order.
const GLIDE_LABELS: [&str; 5] = ["Off", "Brisk", "Snappy", "Smooth", "Ultra slow"];
const PREVIEW_LABELS: [&str; 3] = ["Glass", "Outline", "Solid"];
const _: () = assert!(Glide::ALL.len() == GLIDE_LABELS.len() && PreviewStyle::ALL.len() == PREVIEW_LABELS.len());

const GLIDE_TEXT: &str = "How long a window takes to slide into a slot. Snappy is the default.";
const PREVIEW_TEXT: &str = "What shows under the window while you drag it. Glass is the default.";
const HIGHLIGHT_TEXT: &str = "Briefly outline the window that a Focus shortcut switches to.";
const HIDE_TITLES_TEXT: &str = "Snapped windows keep their title bar just above the screen, so the content fills the \
                                slot. A fixed-size window too tall for the screen, like a windowed game, covers the \
                                whole display.";
const HINT: &str = "Click a shortcut, then press the new keys. Use Win, Ctrl or Alt, or an F-key. Esc cancels.";
const NEEDS_MODIFIER: &str = "Use Win, Ctrl or Alt, or an F-key.";

/// One line, vertically centred, cut with "…" if too long.
const LINE: DRAW_TEXT_FORMAT = DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    General,
    Shortcuts,
    Animation,
}

impl Page {
    const ALL: [Page; 3] = [Page::General, Page::Shortcuts, Page::Animation];

    fn title(self) -> &'static str {
        match self {
            Page::General => "General",
            Page::Shortcuts => "Shortcuts",
            Page::Animation => "Animation",
        }
    }
}

/// A combo box's setting.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Choice {
    Glide,
    Preview,
}

impl Choice {
    fn labels(self) -> &'static [&'static str] {
        match self {
            Choice::Glide => &GLIDE_LABELS,
            Choice::Preview => &PREVIEW_LABELS,
        }
    }

    fn selected(self) -> usize {
        let st = STATUS.get();
        match self {
            Choice::Glide => Glide::ALL.iter().position(|&g| g == st.glide),
            Choice::Preview => PreviewStyle::ALL.iter().position(|&p| p == st.style),
        }
        .unwrap_or(0)
    }
}

/// Everything that reacts to the mouse or keyboard.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    Nav(Page),
    Fix,
    TurnOff,
    OpenSnap,
    Gap,
    Login,
    Highlight,
    HideTitles,
    Quit,
    /// Index in `Command::ALL`.
    Record(usize),
    Reset(usize),
    Replay,
    OpenEffects,
    Combo(Choice),
    /// An entry in an open combo box list.
    Item(Choice, usize),
    Scrollbar,
}

impl Target {
    fn focusable(self) -> bool {
        !matches!(self, Target::Item(..) | Target::Scrollbar)
    }

    /// Lives on the page, which scrolls; the navigation pane does not.
    fn scrolls(self) -> bool {
        !matches!(self, Target::Nav(_) | Target::Scrollbar)
    }
}

/// Where a target was drawn by the last paint, in client pixels.
#[derive(Clone, Copy)]
struct Hit {
    target: Target,
    r: Rect,
}

#[derive(Clone, Copy, PartialEq)]
enum Drag {
    None,
    Gap,
    /// Pointer offset from the scrollbar thumb's top.
    Scroll(f64),
}

/// Why the keys just pressed can't be the shortcut being recorded.
#[derive(Clone, Copy)]
enum Problem {
    NeedsModifier,
    Taken(Shortcut, Command),
}

/// What the window shows of the outside world, re-read once a second.
#[derive(Clone, Copy, PartialEq)]
struct Status {
    conflict: bool,
    reduce_motion: bool,
    login: bool,
    highlight: bool,
    hide_titles: bool,
    gap: f64,
    glide: Glide,
    style: PreviewStyle,
}

const START: Status = Status {
    conflict: false,
    reduce_motion: false,
    login: false,
    highlight: true,
    hide_titles: false,
    gap: layout::DEFAULT_GAP,
    glide: Glide::Snappy,
    style: PreviewStyle::Glass,
};

/// The demo window's trip: it rests in `at`, or is heading there from `from`.
#[derive(Clone, Copy)]
struct Demo {
    at: Slot,
    from: Slot,
    /// The side the next trip out of the middle goes to.
    side: Slot,
    start: f64,
    /// Glide length in seconds; 0 jumps.
    glide: f64,
    fade: bool,
    playing: bool,
}

const IDLE: Demo =
    Demo { at: Slot::Middle, from: Slot::Middle, side: Slot::Right, start: 0.0, glide: 0.0, fade: true, playing: false };

// ---------------------------------------------------------------- colours

/// An opaque colour, 0xRRGGBB.
#[derive(Clone, Copy, PartialEq)]
struct Rgb(u32);

const BLACK: Rgb = Rgb(0x000000);
const WHITE: Rgb = Rgb(0xFFFFFF);

impl Rgb {
    fn channels(self) -> [u8; 3] {
        let [_, r, g, b] = self.0.to_be_bytes();
        [r, g, b]
    }

    /// For GDI+, with `alpha` from 0 to 1.
    fn argb(self, alpha: f64) -> u32 {
        (((alpha.clamp(0.0, 1.0) * 255.0).round() as u32) << 24) | self.0
    }

    /// For GDI: 0x00BBGGRR.
    fn colorref(self) -> COLORREF {
        let [r, g, b] = self.channels();
        u32::from_le_bytes([r, g, b, 0])
    }

    fn from_colorref(c: COLORREF) -> Rgb {
        let [r, g, b, _] = c.to_le_bytes();
        Rgb(u32::from_be_bytes([0, r, g, b]))
    }

    /// Blends toward `other` by `t`.
    fn mix(self, other: Rgb, t: f64) -> Rgb {
        let (a, b) = (self.channels(), other.channels());
        let c = |i: usize| (f64::from(a[i]) + (f64::from(b[i]) - f64::from(a[i])) * t).round() as u8;
        Rgb(u32::from_be_bytes([0, c(0), c(1), c(2)]))
    }

    /// WCAG relative luminance.
    fn luminance(self) -> f64 {
        let lin = |c: u8| {
            let c = f64::from(c) / 255.0;
            if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
        };
        let [r, g, b] = self.channels();
        0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
    }
}

/// WCAG contrast ratio.
fn contrast(a: Rgb, b: Rgb) -> f64 {
    let (x, y) = (a.luminance(), b.luminance());
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// Fluent colours for one theme.
#[derive(Clone, Copy)]
struct Palette {
    dark: bool,
    high_contrast: bool,
    mica: Rgb,
    card: Rgb,
    card_hover: Rgb,
    stroke: Rgb,
    text: Rgb,
    text2: Rgb,
    accent: Rgb,
    on_accent: Rgb,
    subtle: Rgb,
    ctrl: Rgb,
    ctrl_stroke: Rgb,
    flyout: Rgb,
    caution_bg: Rgb,
    caution: Rgb,
    success_bg: Rgb,
    success: Rgb,
    critical: Rgb,
    desk: Rgb,
    win: Rgb,
}

const LIGHT: Palette = Palette {
    dark: false,
    high_contrast: false,
    mica: Rgb(0xF3F3F3),
    card: Rgb(0xFBFBFB),
    card_hover: Rgb(0xF6F6F6),
    stroke: Rgb(0xE5E5E5),
    text: Rgb(0x1A1A1A),
    text2: Rgb(0x5C5C5C),
    accent: Rgb(0x005FB8),
    on_accent: WHITE,
    subtle: Rgb(0xEAEAEA),
    ctrl: Rgb(0xFFFFFF),
    ctrl_stroke: Rgb(0xD0D0D0),
    flyout: Rgb(0xF9F9F9),
    caution_bg: Rgb(0xFFF4CE),
    caution: Rgb(0x9D5D00),
    success_bg: Rgb(0xDFF6DD),
    success: Rgb(0x0F7B0F),
    critical: Rgb(0xC42B1C),
    desk: Rgb(0xC9D6E8),
    win: Rgb(0xFFFFFF),
};

const DARK: Palette = Palette {
    dark: true,
    high_contrast: false,
    mica: Rgb(0x202020),
    card: Rgb(0x2B2B2B),
    card_hover: Rgb(0x323232),
    stroke: Rgb(0x1D1D1D),
    text: Rgb(0xFFFFFF),
    text2: Rgb(0xC5C5C5),
    accent: Rgb(0x60CDFF),
    on_accent: BLACK,
    subtle: Rgb(0x2D2D2D),
    ctrl: Rgb(0x2D2D2D),
    ctrl_stroke: Rgb(0x3F3F3F),
    flyout: Rgb(0x2C2C2C),
    caution_bg: Rgb(0x433519),
    caution: Rgb(0xFCE100),
    success_bg: Rgb(0x393D1B),
    success: Rgb(0x6CCB5F),
    critical: Rgb(0xFF99A4),
    desk: Rgb(0x1B2A3C),
    win: Rgb(0x454545),
};

/// The palette for the current Windows theme: high contrast colours, or
/// light or dark Fluent colours with the system accent where it is readable.
fn palette() -> Palette {
    if let Some(p) = high_contrast() {
        return p;
    }
    let mut dword = [0u8; 4];
    let light = reg_value(PERSONALIZE_KEY, "AppsUseLightTheme", RRF_RT_REG_DWORD, &mut dword).is_none()
        || u32::from_le_bytes(dword) != 0;
    let mut pal = if light { LIGHT } else { DARK };
    // Lightest to darkest, RGBA each: Light3, Light2, Light1, the accent,
    // Dark1, Dark2, Dark3. Fluent fills with Dark1 on light and Light2 on dark.
    let mut colors = [0u8; 32];
    if reg_value(ACCENT_KEY, "AccentPalette", RRF_RT_REG_BINARY, &mut colors).is_some_and(|n| n >= 28) {
        let surfaces = [pal.mica, pal.card, pal.caution_bg, pal.success_bg];
        for i in if light { [4, 5] } else { [1, 0] } {
            let c = Rgb(u32::from_be_bytes([0, colors[4 * i], colors[4 * i + 1], colors[4 * i + 2]]));
            let on = if contrast(c, WHITE) >= contrast(c, BLACK) { WHITE } else { BLACK };
            if contrast(c, on) >= 4.5 && surfaces.iter().all(|&s| contrast(c, s) >= 4.5) {
                pal.accent = c;
                pal.on_accent = on;
                break;
            }
        }
    }
    pal
}

fn high_contrast() -> Option<Palette> {
    let mut hc: HIGHCONTRASTW = unsafe { zeroed() };
    hc.cbSize = size_of::<HIGHCONTRASTW>() as u32;
    let ok = unsafe { SystemParametersInfoW(SPI_GETHIGHCONTRAST, hc.cbSize, (&raw mut hc).cast::<c_void>(), 0) };
    if ok == 0 || hc.dwFlags & HCF_HIGHCONTRASTON == 0 {
        return None;
    }
    let sys = |i| Rgb::from_colorref(unsafe { GetSysColor(i) });
    let (bg, fg) = (sys(COLOR_WINDOW), sys(COLOR_WINDOWTEXT));
    Some(Palette {
        dark: bg.luminance() < 0.5,
        high_contrast: true,
        mica: bg,
        card: bg,
        card_hover: bg,
        stroke: fg,
        text: fg,
        text2: fg,
        accent: sys(COLOR_HIGHLIGHT),
        on_accent: sys(COLOR_HIGHLIGHTTEXT),
        subtle: bg,
        ctrl: bg,
        ctrl_stroke: fg,
        flyout: bg,
        caution_bg: bg,
        caution: fg,
        success_bg: bg,
        success: fg,
        critical: fg,
        desk: bg,
        win: fg,
    })
}

/// Reads a value under HKEY_CURRENT_USER into `buf`; its size in bytes.
fn reg_value(key: &str, name: &str, kind: REG_ROUTINE_FLAGS, buf: &mut [u8]) -> Option<usize> {
    let (key, name) = (wide(key), wide(name));
    let mut size = buf.len() as u32;
    let e = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), kind, ptr::null_mut(), buf.as_mut_ptr().cast(), &mut size)
    };
    (e == ERROR_SUCCESS).then_some(size as usize)
}

// ---------------------------------------------------------------- fonts

#[derive(Clone, Copy)]
struct Fonts {
    body: HFONT,
    strong: HFONT,
    caption: HFONT,
    caption_strong: HFONT,
    kbd: HFONT,
    subtitle: HFONT,
    title: HFONT,
}

const NO_FONTS: Fonts = Fonts {
    body: ptr::null_mut(),
    strong: ptr::null_mut(),
    caption: ptr::null_mut(),
    caption_strong: ptr::null_mut(),
    kbd: ptr::null_mut(),
    subtitle: ptr::null_mut(),
    title: ptr::null_mut(),
};

impl Fonts {
    fn new(dpi: u32) -> Fonts {
        let (text, display) = faces(dpi);
        let f = |face: &[u16; 32], size: i32, weight: i32| font(face, scale_i(size, dpi), weight);
        Fonts {
            body: f(&text, 14, 400),
            strong: f(&text, 14, 600),
            caption: f(&text, 12, 400),
            caption_strong: f(&text, 12, 600),
            kbd: f(&text, 13, 600),
            subtitle: f(&text, 16, 600),
            title: f(&display, 28, 600),
        }
    }

    fn delete(self) {
        for f in [self.body, self.strong, self.caption, self.caption_strong, self.kbd, self.subtitle, self.title] {
            if !f.is_null() {
                unsafe { DeleteObject(f) };
            }
        }
    }
}

/// Text and display faces: Segoe UI Variable where Windows has it (11),
/// else the system message font for both.
fn faces(dpi: u32) -> ([u16; 32], [u16; 32]) {
    let text = face_name("Segoe UI Variable Text");
    if has_face(&text) {
        return (text, face_name("Segoe UI Variable Display"));
    }
    let mut ncm: NONCLIENTMETRICSW = unsafe { zeroed() };
    ncm.cbSize = size_of::<NONCLIENTMETRICSW>() as u32;
    unsafe { SystemParametersInfoForDpi(SPI_GETNONCLIENTMETRICS, ncm.cbSize, (&raw mut ncm).cast::<c_void>(), 0, dpi) };
    let face = ncm.lfMessageFont.lfFaceName;
    (face, face)
}

fn face_name(name: &str) -> [u16; 32] {
    let mut face = [0u16; 32];
    for (d, c) in face.iter_mut().zip(name.encode_utf16().take(31)) {
        *d = c;
    }
    face
}

/// True if GDI picks `face` itself rather than a substitute.
fn has_face(face: &[u16; 32]) -> bool {
    let f = font(face, 14, 400);
    let mut got = [0u16; 32];
    unsafe {
        let dc = GetDC(ptr::null_mut());
        let old = SelectObject(dc, f);
        GetTextFaceW(dc, got.len() as i32, got.as_mut_ptr());
        SelectObject(dc, old);
        ReleaseDC(ptr::null_mut(), dc);
        DeleteObject(f);
    }
    let name = |s: &[u16; 32]| s.iter().copied().take_while(|&c| c != 0).collect::<Vec<_>>();
    name(&got) == name(face)
}

fn font(face: &[u16; 32], px: i32, weight: i32) -> HFONT {
    let mut lf: LOGFONTW = unsafe { zeroed() };
    lf.lfHeight = -px;
    lf.lfWeight = weight;
    lf.lfCharSet = DEFAULT_CHARSET;
    lf.lfFaceName = *face;
    unsafe { CreateFontIndirectW(&lf) }
}

// ---------------------------------------------------------------- state

thread_local! {
    /// The open window; null when closed.
    static WINDOW: Cell<HWND> = const { Cell::new(ptr::null_mut()) };
    static INIT: Cell<bool> = const { Cell::new(false) };
    static DPI: Cell<u32> = const { Cell::new(96) };
    static FONTS: Cell<Fonts> = const { Cell::new(NO_FONTS) };
    static PALETTE: Cell<Palette> = const { Cell::new(LIGHT) };
    static STATUS: Cell<Status> = const { Cell::new(START) };
    static PAGE: Cell<Page> = const { Cell::new(Page::General) };
    /// How far the page is scrolled, and its full height, in pixels.
    static SCROLL: Cell<f64> = const { Cell::new(0.0) };
    static CONTENT_H: Cell<f64> = const { Cell::new(0.0) };
    /// Targets in drawing order, from the last paint.
    static HITS: RefCell<Vec<Hit>> = const { RefCell::new(Vec::new()) };
    static HOT: Cell<Option<Target>> = const { Cell::new(None) };
    static PRESSED: Cell<Option<Target>> = const { Cell::new(None) };
    static FOCUS: Cell<Option<Target>> = const { Cell::new(None) };
    /// Show the focus ring: the keyboard was used last.
    static CUES: Cell<bool> = const { Cell::new(false) };
    static TRACKING: Cell<bool> = const { Cell::new(false) };
    static DRAG: Cell<Drag> = const { Cell::new(Drag::None) };
    /// The open combo box list and its highlighted entry.
    static FLYOUT: Cell<Option<(Choice, usize)>> = const { Cell::new(None) };
    /// The slider track's ends, in pixels.
    static SLIDER: Cell<(f64, f64)> = const { Cell::new((0.0, 0.0)) };
    /// The command whose shortcut is being recorded.
    static RECORDING: Cell<Option<Command>> = const { Cell::new(None) };
    static PROBLEM: Cell<Option<Problem>> = const { Cell::new(None) };
    /// "Turn off for me" switched Snap off while the window was open.
    static TURNED_OFF: Cell<bool> = const { Cell::new(false) };
    static DEMO: Cell<Demo> = const { Cell::new(IDLE) };
    static DEMO_RECT: Cell<RECT> = const { Cell::new(RECT { left: 0, top: 0, right: 0, bottom: 0 }) };
    /// The switch whose knob is sliding, and when it started.
    static TOGGLE: Cell<Option<(Target, f64)>> = const { Cell::new(None) };
}

/// Opens the window, or brings it forward if it is open, on the Shortcuts
/// page when Windows Snap conflicts.
pub fn show() {
    let mut hwnd = WINDOW.get();
    if hwnd.is_null() {
        hwnd = create();
        if hwnd.is_null() {
            return;
        }
    }
    refresh();
    if STATUS.get().conflict {
        select(Page::Shortcuts);
    }
    // Opened by a shortcut, another app is in front and may refuse to hand
    // over the foreground; `focus` works around that.
    unsafe { ShowWindow(hwnd, SW_SHOW) };
    Window(hwnd).focus();
}

/// The keyboard hook caught a key press while recording a shortcut.
pub fn on_recorded(vk: u16, mods: u64) {
    let Some(cmd) = RECORDING.get() else { return };
    if vk == keys::ESCAPE && mods & shortcuts::MODIFIERS == 0 {
        stop_recording();
        invalidate();
        return;
    }
    // High bit: dead key.
    let ch = unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_CHAR) } & 0x7FFF_FFFF;
    let mut buf = [0u8; 4];
    let chars: &str = match char::from_u32(ch) {
        Some(c) if c != '\0' => c.encode_utf8(&mut buf),
        _ => "",
    };
    let problem = match Shortcut::new(vk, mods, chars) {
        Some(s) if !s.is_valid() => Some(Problem::NeedsModifier),
        Some(s) => match shortcuts::owner(s) {
            Some(other) if other != cmd => Some(Problem::Taken(s, other)),
            _ => {
                stop_recording();
                shortcuts::set(cmd, Some(s));
                None
            }
        },
        // A key that types nothing SimpleWM can name: keep listening.
        None => None,
    };
    if problem.is_some() || RECORDING.get().is_some() {
        PROBLEM.set(problem);
        unsafe { MessageBeep(MB_ICONWARNING) };
    }
    invalidate();
}

/// Ticker frame: advances the demo and the switch. True while either moves.
pub fn tick(now: f64) -> bool {
    let hwnd = WINDOW.get();
    if hwnd.is_null() {
        return false;
    }
    let mut more = false;
    let mut d = DEMO.get();
    if d.playing {
        d.playing = demo_frame(d, now).2;
        DEMO.set(d);
        let r = DEMO_RECT.get();
        unsafe { InvalidateRect(hwnd, &r, 0) };
        more = d.playing;
    }
    if let Some((_, start)) = TOGGLE.get() {
        if now - start >= TOGGLE_SECS {
            TOGGLE.set(None);
        } else {
            more = true;
        }
        invalidate();
    }
    more
}

// ---------------------------------------------------------------- window

fn init() {
    if INIT.replace(true) {
        return;
    }
    let hinst = util::hinstance();
    let class = wide(CLASS);
    unsafe {
        // Lives as long as the process; never shut down.
        let input = GdiplusStartupInput { GdiplusVersion: 1, ..Default::default() };
        let mut token = 0usize;
        GdiplusStartup(&mut token, &input, ptr::null_mut());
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
            0,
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
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
    DPI.set(dpi);
    FONTS.replace(Fonts::new(dpi)).delete();
    PAGE.set(Page::General);
    SCROLL.set(0.0);
    FOCUS.set(None);
    CUES.set(false);
    FLYOUT.set(None);
    TURNED_OFF.set(false);
    DEMO.set(IDLE);
    TOGGLE.set(None);
    apply_theme(hwnd);
    place(hwnd, work);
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

/// Sizes the window around its client area at the current DPI, no taller
/// than `work`, and centres it there.
fn place(hwnd: HWND, work: RECT) {
    let dpi = DPI.get();
    let frame = |client_h: i32| {
        let mut r = RECT { left: 0, top: 0, right: scale_i(CLIENT_W as i32, dpi), bottom: client_h };
        unsafe { AdjustWindowRectExForDpi(&mut r, STYLE, 0, 0, dpi) };
        (r.right - r.left, r.bottom - r.top)
    };
    let client_h = scale_i(CLIENT_H as i32, dpi);
    let (w, mut h) = frame(client_h);
    let room = work.bottom - work.top;
    if h > room {
        h = frame(client_h - (h - room)).1;
    }
    let x = (work.left + (work.right - work.left - w) / 2).max(work.left);
    let y = (work.top + (room - h) / 2).max(work.top);
    unsafe { SetWindowPos(hwnd, ptr::null_mut(), x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE) };
}

/// Loads the theme's colours and matches the title bar to them.
fn apply_theme(hwnd: HWND) {
    let pal = palette();
    PALETTE.set(pal);
    let dark = BOOL::from(pal.dark);
    // The caption takes the page's background, so the window reads as one
    // surface; high contrast keeps the system's caption colours.
    let caption: COLORREF = if pal.high_contrast { DWMWA_COLOR_DEFAULT } else { pal.mica.colorref() };
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            (&raw const dark).cast::<c_void>(),
            size_of::<BOOL>() as u32,
        );
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_CAPTION_COLOR as u32,
            (&raw const caption).cast::<c_void>(),
            size_of::<COLORREF>() as u32,
        );
    }
}

fn scale_i(v: i32, dpi: u32) -> i32 {
    (v * dpi as i32 + 48) / 96
}

/// Pixels per 96-DPI unit.
fn scale() -> f64 {
    f64::from(DPI.get()) / 96.0
}

fn client_h() -> f64 {
    let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    unsafe { GetClientRect(WINDOW.get(), &mut r) };
    f64::from(r.bottom - r.top)
}

fn invalidate() {
    let hwnd = WINDOW.get();
    if !hwnd.is_null() {
        unsafe { InvalidateRect(hwnd, ptr::null(), 0) };
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => paint(hwnd),
        WM_ERASEBKGND => return 1,
        WM_MOUSEMOVE => on_mouse_move(hwnd, point(lparam)),
        WM_MOUSELEAVE => {
            TRACKING.set(false);
            if HOT.take().is_some() {
                invalidate();
            }
        }
        WM_LBUTTONDOWN => on_mouse_down(hwnd, point(lparam)),
        WM_LBUTTONUP => on_mouse_up(point(lparam)),
        WM_CAPTURECHANGED => {
            PRESSED.set(None);
            DRAG.set(Drag::None);
            invalidate();
        }
        WM_MOUSEWHEEL => {
            let notches = f64::from(((wparam >> 16) & 0xFFFF) as u16 as i16) / f64::from(WHEEL_DELTA);
            FLYOUT.set(None);
            set_scroll(SCROLL.get() - notches * WHEEL_STEP * scale());
        }
        WM_SETCURSOR if (lparam & 0xFFFF) as u32 == HTCLIENT && HOT.get() == Some(Target::OpenSnap) => {
            unsafe { SetCursor(LoadCursorW(ptr::null_mut(), IDC_HAND)) };
            return 1;
        }
        WM_KEYDOWN => on_key(wparam as u16),
        // Alt+Down and Alt+Up open and close a combo box's list.
        WM_SYSKEYDOWN if matches!(wparam as u16, VK_DOWN | VK_UP) && matches!(FOCUS.get(), Some(Target::Combo(_))) => {
            match (FLYOUT.get(), FOCUS.get()) {
                (Some(_), _) => FLYOUT.set(None),
                (None, Some(Target::Combo(c))) => open_flyout(c),
                _ => {}
            }
            invalidate();
        }
        WM_TIMER if wparam == REFRESH_TIMER => refresh(),
        WM_TIMER if wparam == DEMO_TIMER => {
            unsafe { KillTimer(hwnd, DEMO_TIMER) };
            if PAGE.get() == Page::Animation {
                play_demo();
            }
        }
        WM_ACTIVATE => {
            if (wparam & 0xFFFF) as u32 == WA_INACTIVE {
                // Recording and open lists last only while the window has
                // the keyboard.
                stop_recording();
                FLYOUT.set(None);
                invalidate();
            }
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        }
        WM_SETTINGCHANGE | WM_THEMECHANGED | WM_SYSCOLORCHANGE | WM_DWMCOLORIZATIONCOLORCHANGED => {
            apply_theme(hwnd);
            refresh();
            invalidate();
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        }
        WM_DPICHANGED => {
            let dpi = (wparam & 0xFFFF) as u32;
            let old = DPI.replace(dpi);
            SCROLL.set(SCROLL.get() * f64::from(dpi) / f64::from(old));
            FONTS.replace(Fonts::new(dpi)).delete();
            // SAFETY: lparam points to the suggested window rectangle.
            let r = unsafe { &*(lparam as *const RECT) };
            unsafe {
                SetWindowPos(hwnd, ptr::null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE)
            };
            invalidate();
        }
        WM_CLOSE => {
            unsafe { DestroyWindow(hwnd) };
        }
        WM_DESTROY => {
            stop_recording();
            unsafe {
                KillTimer(hwnd, REFRESH_TIMER);
                KillTimer(hwnd, DEMO_TIMER);
            }
            WINDOW.set(ptr::null_mut());
        }
        WM_NCDESTROY => {
            HITS.with_borrow_mut(Vec::clear);
            HOT.set(None);
            PRESSED.set(None);
            TRACKING.set(false);
            FONTS.replace(NO_FONTS).delete();
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        }
        _ => return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
    0
}

// ---------------------------------------------------------------- input

fn point(lparam: LPARAM) -> (f64, f64) {
    let x = (lparam & 0xFFFF) as u16 as i16;
    let y = ((lparam >> 16) & 0xFFFF) as u16 as i16;
    (f64::from(x), f64::from(y))
}

/// The topmost target under `pt`; only the open list's entries while it is open.
fn hit_at(pt: (f64, f64)) -> Option<Target> {
    let t = HITS.with_borrow(|hits| hits.iter().rev().find(|h| h.r.contains(pt)).map(|h| h.target));
    if FLYOUT.get().is_some() { t.filter(|t| matches!(t, Target::Item(..))) } else { t }
}

fn rect_of(t: Target) -> Option<Rect> {
    HITS.with_borrow(|hits| hits.iter().find(|h| h.target == t).map(|h| h.r))
}

fn on_mouse_move(hwnd: HWND, pt: (f64, f64)) {
    match DRAG.get() {
        Drag::Gap => set_gap_at(pt.0),
        Drag::Scroll(grab) => scroll_thumb_to(pt.1 - grab),
        Drag::None => {}
    }
    if !TRACKING.replace(true) {
        let mut tme = TRACKMOUSEEVENT {
            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: hwnd,
            dwHoverTime: 0,
        };
        unsafe { TrackMouseEvent(&mut tme) };
    }
    let hot = hit_at(pt);
    if HOT.replace(hot) != hot {
        invalidate();
    }
}

fn on_mouse_down(hwnd: HWND, pt: (f64, f64)) {
    CUES.set(false);
    let hit = hit_at(pt);
    if FLYOUT.get().is_some() && hit.is_none() {
        // A click outside the open list only closes it.
        FLYOUT.set(None);
        invalidate();
        return;
    }
    if RECORDING.get().is_some_and(|cmd| hit != Some(Target::Record(cmd.index()))) {
        stop_recording();
    }
    if let Some(t) = hit {
        PRESSED.set(Some(t));
        unsafe { SetCapture(hwnd) };
        if t.focusable() {
            FOCUS.set(Some(t));
        }
        match t {
            Target::Gap => {
                DRAG.set(Drag::Gap);
                set_gap_at(pt.0);
            }
            Target::Scrollbar => {
                if let Some((top, len)) = thumb() {
                    // Off the thumb: jump so the thumb centres on the pointer.
                    let grab = if (top..top + len).contains(&pt.1) { pt.1 - top } else { len / 2.0 };
                    DRAG.set(Drag::Scroll(grab));
                    scroll_thumb_to(pt.1 - grab);
                }
            }
            _ => {}
        }
    }
    invalidate();
}

fn on_mouse_up(pt: (f64, f64)) {
    let pressed = PRESSED.take();
    DRAG.set(Drag::None);
    unsafe { ReleaseCapture() };
    if let Some(t) = pressed.filter(|&t| hit_at(pt) == Some(t) && !matches!(t, Target::Gap | Target::Scrollbar)) {
        activate(t);
    }
    invalidate();
}

fn on_key(vk: u16) {
    if let Some((c, hl)) = FLYOUT.get() {
        let last = c.labels().len() - 1;
        match vk {
            VK_UP => FLYOUT.set(Some((c, hl.saturating_sub(1)))),
            VK_DOWN => FLYOUT.set(Some((c, (hl + 1).min(last)))),
            VK_HOME => FLYOUT.set(Some((c, 0))),
            VK_END => FLYOUT.set(Some((c, last))),
            VK_RETURN | VK_SPACE => choose(c, hl),
            VK_ESCAPE | VK_TAB | VK_F4 => FLYOUT.set(None),
            _ => return,
        }
        CUES.set(true);
        invalidate();
        return;
    }
    let shift = unsafe { GetKeyState(i32::from(VK_SHIFT)) } < 0;
    let page_step = client_h() - WHEEL_STEP * scale();
    match (vk, FOCUS.get()) {
        (VK_TAB, _) => move_focus(if shift { -1 } else { 1 }),
        (VK_RETURN | VK_SPACE, Some(t)) => activate(t),
        (VK_LEFT | VK_DOWN, Some(Target::Gap)) => set_gap(STATUS.get().gap - GAP_STEP),
        (VK_RIGHT | VK_UP, Some(Target::Gap)) => set_gap(STATUS.get().gap + GAP_STEP),
        (VK_HOME, Some(Target::Gap)) => set_gap(0.0),
        (VK_END, Some(Target::Gap)) => set_gap(prefs::MAX_GAP),
        (VK_UP | VK_DOWN, Some(Target::Combo(c))) => {
            let i = c.selected();
            let next = if vk == VK_UP { i.checked_sub(1) } else { Some(i + 1).filter(|&j| j < c.labels().len()) };
            if let Some(j) = next {
                choose(c, j);
            }
        }
        (VK_F4, Some(Target::Combo(c))) => open_flyout(c),
        (VK_UP | VK_DOWN, Some(Target::Nav(page))) => {
            let i = Page::ALL.iter().position(|&p| p == page).unwrap_or(0);
            let j = if vk == VK_UP { i.saturating_sub(1) } else { (i + 1).min(Page::ALL.len() - 1) };
            FOCUS.set(Some(Target::Nav(Page::ALL[j])));
        }
        (VK_PRIOR, _) => set_scroll(SCROLL.get() - page_step),
        (VK_NEXT, _) => set_scroll(SCROLL.get() + page_step),
        (VK_HOME, _) => set_scroll(0.0),
        (VK_END, _) => set_scroll(f64::MAX),
        (VK_ESCAPE, _) => stop_recording(),
        _ => return,
    }
    CUES.set(true);
    invalidate();
}

/// Moves the keyboard focus `dir` steps through the targets, in drawing
/// order, and scrolls it into view.
fn move_focus(dir: isize) {
    let next = HITS.with_borrow(|hits| {
        let list = || hits.iter().map(|h| h.target).filter(|t| t.focusable());
        let n = list().count();
        if n == 0 {
            return None;
        }
        let i = match FOCUS.get().and_then(|f| list().position(|t| t == f)) {
            Some(i) => (i as isize + dir).rem_euclid(n as isize) as usize,
            None if dir > 0 => 0,
            None => n - 1,
        };
        list().nth(i)
    });
    FOCUS.set(next);
    if let Some(r) = next.filter(|t| t.scrolls()).and_then(rect_of) {
        let (h, margin) = (client_h(), 12.0 * scale());
        if r.y < margin {
            set_scroll(SCROLL.get() + r.y - margin);
        } else if r.y + r.h > h - margin {
            set_scroll(SCROLL.get() + r.y + r.h - (h - margin));
        }
    }
}

fn activate(t: Target) {
    match t {
        Target::Nav(page) => select(page),
        Target::Fix => select(Page::Shortcuts),
        Target::TurnOff => {
            snap::disable();
            TURNED_OFF.set(true);
            refresh();
        }
        Target::OpenSnap => util::open_url(snap::SETTINGS_URL),
        Target::Login => toggle_login(),
        Target::Highlight => toggle_highlight(),
        Target::HideTitles => toggle_hide_titles(),
        Target::Quit => quit(),
        Target::Record(i) => record(Command::ALL[i]),
        Target::Reset(i) => {
            stop_recording();
            shortcuts::set(Command::ALL[i], None);
            // The reset button goes away with the custom shortcut.
            if FOCUS.get() == Some(t) {
                FOCUS.set(Some(Target::Record(i)));
            }
        }
        Target::Replay => play_demo(),
        Target::OpenEffects => util::open_url(EFFECTS_URL),
        Target::Combo(c) => open_flyout(c),
        Target::Item(c, i) => choose(c, i),
        Target::Gap | Target::Scrollbar => {}
    }
    invalidate();
}

fn select(page: Page) {
    stop_recording();
    PAGE.set(page);
    SCROLL.set(0.0);
    FLYOUT.set(None);
    FOCUS.set(Some(Target::Nav(page)));
    if page == Page::Animation {
        unsafe { SetTimer(WINDOW.get(), DEMO_TIMER, DEMO_DELAY_MS, None) };
    }
    invalidate();
}

fn set_scroll(v: f64) {
    let max = (CONTENT_H.get() - client_h()).max(0.0);
    let v = v.clamp(0.0, max).round();
    if SCROLL.replace(v) != v {
        invalidate();
    }
}

/// The scrollbar thumb's top and length, when the page overflows.
fn thumb() -> Option<(f64, f64)> {
    let (h, content) = (client_h(), CONTENT_H.get());
    if content <= h {
        return None;
    }
    let len = (h * h / content).max(32.0 * scale());
    Some((SCROLL.get() / (content - h) * (h - len), len))
}

fn scroll_thumb_to(top: f64) {
    if let Some((_, len)) = thumb() {
        let h = client_h();
        set_scroll(top / (h - len) * (CONTENT_H.get() - h));
    }
}

fn open_flyout(c: Choice) {
    FLYOUT.set(Some((c, c.selected())));
}

fn choose(c: Choice, i: usize) {
    FLYOUT.set(None);
    match c {
        Choice::Glide => prefs::set_glide(Glide::ALL[i]),
        Choice::Preview => prefs::set_preview_style(PreviewStyle::ALL[i]),
    }
    refresh();
    play_demo();
}

/// Sets the window spacing to `v`, rounded to a step.
fn set_gap(v: f64) {
    let new = ((v / GAP_STEP).round() * GAP_STEP).clamp(0.0, prefs::MAX_GAP);
    let old = prefs::gap();
    if new == old {
        return;
    }
    prefs::set_gap(new);
    refresh();
    wm::retile(old);
}

fn set_gap_at(x: f64) {
    let (x0, x1) = SLIDER.get();
    if x1 > x0 {
        set_gap((x - x0) / (x1 - x0) * prefs::MAX_GAP);
    }
}

fn toggle_login() {
    if let Err(e) = store::set_launch_at_login(!STATUS.get().login) {
        eprintln!("SimpleWM: could not change launch at login: {e}");
    }
    let was = STATUS.get().login;
    // Shows what actually took effect.
    refresh();
    if STATUS.get().login != was && !STATUS.get().reduce_motion {
        TOGGLE.set(Some((Target::Login, ticker::now())));
        ticker::start();
    }
}

fn toggle_highlight() {
    prefs::set_highlight_focus(!STATUS.get().highlight);
    refresh();
    if !STATUS.get().reduce_motion {
        TOGGLE.set(Some((Target::Highlight, ticker::now())));
        ticker::start();
    }
}

fn toggle_hide_titles() {
    wm::set_hide_title_bars(!STATUS.get().hide_titles);
    refresh();
    if !STATUS.get().reduce_motion {
        TOGGLE.set(Some((Target::HideTitles, ticker::now())));
        ticker::start();
    }
}

/// Re-reads what the window shows; repaints if any of it changed.
fn refresh() {
    if WINDOW.get().is_null() {
        return;
    }
    let st = Status {
        conflict: snap::conflict(),
        reduce_motion: animate::reduce_motion(),
        login: store::launch_at_login(),
        highlight: prefs::highlight_focus(),
        hide_titles: prefs::hide_title_bars(),
        gap: prefs::gap(),
        glide: prefs::glide(),
        style: prefs::preview_style(),
    };
    if STATUS.replace(st) != st {
        invalidate();
    }
}

/// Starts recording a new shortcut for `cmd`; clicking it again cancels.
fn record(cmd: Command) {
    let again = RECORDING.get() == Some(cmd);
    stop_recording();
    if !again {
        RECORDING.set(Some(cmd));
        shortcuts::set_recording(true);
    }
}

fn stop_recording() {
    PROBLEM.set(None);
    if RECORDING.take().is_some() {
        shortcuts::set_recording(false);
    }
}

// ---------------------------------------------------------------- demo

/// Sends the demo window on its next trip: middle → side → middle, the side
/// alternating. The preview shows first, then the window glides.
fn play_demo() {
    let st = STATUS.get();
    let mut d = DEMO.get();
    let to = if d.at == Slot::Middle {
        let side = d.side;
        d.side = if side == Slot::Right { Slot::Left } else { Slot::Right };
        side
    } else {
        Slot::Middle
    };
    // Restarts from where the window rests, as a new trip.
    d.from = d.at;
    d.at = to;
    d.start = ticker::now();
    d.glide = st.glide.secs().filter(|_| !st.reduce_motion).unwrap_or(0.0);
    d.fade = !st.reduce_motion;
    d.playing = true;
    DEMO.set(d);
    ticker::start();
}

/// The demo window's frame in demo units, the preview's opacity, and
/// whether the trip is still running at `now`.
fn demo_frame(d: Demo, now: f64) -> (Rect, f64, bool) {
    if !d.playing {
        return (demo_slot(d.at), 0.0, false);
    }
    let t = (now - d.start).max(0.0);
    let after = t - PREVIEW_LEAD;
    let alpha = match (after < 0.0, d.fade) {
        (true, true) => (t / PREVIEW_IN).min(1.0),
        (true, false) => 1.0,
        (false, true) => 1.0 - (after / PREVIEW_OUT).min(1.0),
        (false, false) => 0.0,
    };
    let p = if after < 0.0 {
        0.0
    } else if d.glide > 0.0 {
        (after / d.glide).min(1.0)
    } else {
        1.0
    };
    let frame = lerp_rect(demo_slot(d.from), demo_slot(d.at), ease_out_cubic(p));
    (frame, alpha, after < d.glide.max(PREVIEW_OUT))
}

fn demo_slot(slot: Slot) -> Rect {
    layout::slot_rect(Rect::new(0.0, 0.0, DEMO_W, DEMO_H), slot, DEMO_GAP)
}

// ---------------------------------------------------------------- GDI+

/// A GDI+ solid brush, freed on drop.
struct Brush(*mut GpSolidFill);

impl Brush {
    fn new(argb: u32) -> Brush {
        let mut b = ptr::null_mut();
        unsafe { GdipCreateSolidFill(argb, &mut b) };
        Brush(b)
    }
}

impl Drop for Brush {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { GdipDeleteBrush(self.0.cast()) };
        }
    }
}

/// A GDI+ pen with round ends and joins, freed on drop.
struct Pen(*mut GpPen);

impl Pen {
    fn new(argb: u32, width: f64, dashed: bool) -> Pen {
        let mut p = ptr::null_mut();
        unsafe {
            GdipCreatePen1(argb, width as f32, UnitPixel, &mut p);
            if !p.is_null() {
                GdipSetPenStartCap(p, LineCapRound);
                GdipSetPenEndCap(p, LineCapRound);
                GdipSetPenLineJoin(p, LineJoinRound);
                if dashed {
                    GdipSetPenDashStyle(p, DashStyleDash);
                }
            }
        }
        Pen(p)
    }
}

impl Drop for Pen {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { GdipDeletePen(self.0) };
        }
    }
}

/// A GDI+ path, freed on drop.
struct Path(*mut GpPath);

impl Path {
    fn round_rect(r: Rect, radius: f64) -> Path {
        let mut path = ptr::null_mut();
        unsafe { GdipCreatePath(FillModeAlternate, &mut path) };
        let (x, y, w, h) = (r.x as f32, r.y as f32, r.w as f32, r.h as f32);
        let d = (2.0 * radius as f32).min(w).min(h);
        unsafe {
            if d <= 0.0 {
                GdipAddPathRectangle(path, x, y, w, h);
            } else {
                GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
                GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
                GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
                GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
                GdipClosePathFigure(path);
            }
        }
        Path(path)
    }
}

impl Drop for Path {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { GdipDeletePath(self.0) };
        }
    }
}

// ---------------------------------------------------------------- painting

/// One paint: draws into the off-screen bitmap and collects the targets.
struct Painter {
    /// The bitmap's DC; GDI+ owns it except inside `text`.
    dc: HDC,
    g: *mut GpGraphics,
    /// A separate DC for text metrics.
    measure: HDC,
    s: f64,
    pal: Palette,
    fonts: Fonts,
    now: f64,
    buf: Vec<u16>,
    hits: Vec<Hit>,
}

impl Painter {
    fn d(&self, v: f64) -> f64 {
        v * self.s
    }

    /// One Fluent stroke: a whole number of pixels, at least one.
    fn line(&self) -> f64 {
        self.s.round().max(1.0)
    }

    fn fill(&self, r: Rect, radius: f64, argb: u32) {
        let brush = Brush::new(argb);
        unsafe {
            if radius <= 0.0 {
                GdipFillRectangle(self.g, brush.0.cast(), r.x as f32, r.y as f32, r.w as f32, r.h as f32);
            } else {
                GdipFillPath(self.g, brush.0.cast(), Path::round_rect(r, radius).0);
            }
        }
    }

    /// A filled shape with a one-stroke border.
    fn outlined(&self, r: Rect, radius: f64, border: Rgb, inner: Rgb) {
        let b = self.line();
        self.fill(r, radius, border.argb(1.0));
        self.fill(r.inset(b), (radius - b).max(0.0), inner.argb(1.0));
    }

    /// A border drawn inside `r`.
    fn stroke(&self, r: Rect, radius: f64, width: f64, argb: u32, dashed: bool) {
        self.stroke_path(r.inset(width / 2.0), (radius - width / 2.0).max(0.0), width, argb, dashed);
    }

    /// A border centred on `r`'s edges, as SVG strokes are.
    fn stroke_path(&self, r: Rect, radius: f64, width: f64, argb: u32, dashed: bool) {
        let pen = Pen::new(argb, width, dashed);
        unsafe { GdipDrawPath(self.g, pen.0, Path::round_rect(r, radius).0) };
    }

    fn circle(&self, (cx, cy): (f64, f64), radius: f64, argb: u32) {
        let brush = Brush::new(argb);
        let (x, y, d) = ((cx - radius) as f32, (cy - radius) as f32, (2.0 * radius) as f32);
        unsafe { GdipFillEllipse(self.g, brush.0.cast(), x, y, d, d) };
    }

    fn ring(&self, (cx, cy): (f64, f64), radius: f64, width: f64, argb: u32) {
        let pen = Pen::new(argb, width, false);
        let (x, y, d) = ((cx - radius) as f32, (cy - radius) as f32, (2.0 * radius) as f32);
        unsafe { GdipDrawEllipse(self.g, pen.0, x, y, d, d) };
    }

    fn polyline(&self, pts: &[(f64, f64)], width: f64, argb: u32) {
        let pen = Pen::new(argb, width, false);
        for w in pts.windows(2) {
            let ((x1, y1), (x2, y2)) = (w[0], w[1]);
            unsafe { GdipDrawLine(self.g, pen.0, x1 as f32, y1 as f32, x2 as f32, y2 as f32) };
        }
    }

    fn text(&mut self, font: HFONT, text: &str, r: Rect, color: Rgb, flags: DRAW_TEXT_FORMAT) {
        self.buf.clear();
        self.buf.extend(text.encode_utf16());
        let mut rc = to_rect(r);
        unsafe {
            // GDI draws only while GDI+ hands the DC over.
            let mut dc = self.dc;
            if !self.g.is_null() && GdipGetDC(self.g, &mut dc) != 0 {
                return;
            }
            SelectObject(dc, font);
            SetTextColor(dc, color.colorref());
            SetBkMode(dc, TRANSPARENT as i32);
            DrawTextW(dc, self.buf.as_ptr(), self.buf.len() as i32, &mut rc, flags | DT_NOPREFIX);
            if !self.g.is_null() {
                GdipReleaseDC(self.g, dc);
            }
        }
    }

    /// Size of `text` on one line, or wrapped to `width`.
    fn measure(&mut self, font: HFONT, text: &str, width: Option<f64>) -> (f64, f64) {
        self.buf.clear();
        self.buf.extend(text.encode_utf16());
        let mut rc = RECT { left: 0, top: 0, right: width.map_or(0, |w| w.round() as i32), bottom: 0 };
        let flags = DT_CALCRECT | DT_NOPREFIX | if width.is_some() { DT_WORDBREAK } else { DT_SINGLELINE };
        unsafe {
            SelectObject(self.measure, font);
            DrawTextW(self.measure, self.buf.as_ptr(), self.buf.len() as i32, &mut rc, flags);
        }
        (f64::from(rc.right), f64::from(rc.bottom))
    }

    fn text_w(&mut self, font: HFONT, text: &str) -> f64 {
        self.measure(font, text, None).0
    }

    fn hit(&mut self, target: Target, r: Rect) {
        self.hits.push(Hit { target, r });
    }

    /// Whether the pointer is over `t`, and whether it is pressed there.
    fn state(&self, t: Target) -> (bool, bool) {
        let hot = HOT.get() == Some(t);
        (hot, hot && PRESSED.get() == Some(t))
    }
}

fn paint(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = unsafe { zeroed() };
    let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
    let mut client = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    unsafe { GetClientRect(hwnd, &mut client) };
    let (w, h) = (client.right, client.bottom);
    let clip = ps.rcPaint;
    if w > 0 && h > 0 && !hdc.is_null() {
        unsafe {
            let mem = CreateCompatibleDC(hdc);
            let measure = CreateCompatibleDC(hdc);
            let bitmap = CreateCompatibleBitmap(hdc, w, h);
            if !mem.is_null() && !measure.is_null() && !bitmap.is_null() {
                let old = SelectObject(mem, bitmap);
                // Everything is laid out, but only the dirty part is drawn.
                IntersectClipRect(mem, clip.left, clip.top, clip.right, clip.bottom);
                let mut g = ptr::null_mut();
                if GdipCreateFromHDC(mem, &mut g) == 0 {
                    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
                    GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
                    GdipSetClipRectI(g, clip.left, clip.top, clip.right - clip.left, clip.bottom - clip.top, CombineModeReplace);
                } else {
                    g = ptr::null_mut();
                }
                let mut p = Painter {
                    dc: mem,
                    g,
                    measure,
                    s: scale(),
                    pal: PALETTE.get(),
                    fonts: FONTS.get(),
                    now: ticker::now(),
                    buf: Vec::new(),
                    hits: HITS.take(),
                };
                p.hits.clear();
                draw(&mut p, f64::from(w), f64::from(h));
                HITS.set(p.hits);
                if !g.is_null() {
                    GdipDeleteGraphics(g);
                }
                BitBlt(hdc, clip.left, clip.top, clip.right - clip.left, clip.bottom - clip.top, mem, clip.left, clip.top, SRCCOPY);
                // Leave no font of ours selected in a DC that is deleted.
                SelectObject(mem, GetStockObject(SYSTEM_FONT));
                SelectObject(measure, GetStockObject(SYSTEM_FONT));
                SelectObject(mem, old);
            }
            DeleteObject(bitmap);
            DeleteDC(measure);
            DeleteDC(mem);
        }
    }
    unsafe { EndPaint(hwnd, &ps) };
    // The page got shorter than the scroll position (another page, a
    // closed InfoBar): pull it back.
    let max = (CONTENT_H.get() - f64::from(h)).max(0.0);
    if SCROLL.get() > max {
        SCROLL.set(max);
        invalidate();
    }
}

fn draw(p: &mut Painter, w: f64, h: f64) {
    let pal = p.pal;
    p.fill(Rect::new(0.0, 0.0, w, h), 0.0, pal.mica.argb(1.0));
    nav(p);
    let x = p.d(PAGE_X);
    let cw = w - x - p.d(PAGE_RIGHT);
    let top = p.d(16.0) - SCROLL.get();
    let page = PAGE.get();
    let title = Rect::new(x, top, cw, p.d(36.0));
    p.text(p.fonts.title, page.title(), title, pal.text, LINE);
    let y = top + p.d(56.0);
    let bottom = match page {
        Page::General => general(p, x, y, cw),
        Page::Shortcuts => shortcuts_page(p, x, y, cw),
        Page::Animation => animation(p, x, y, cw),
    };
    CONTENT_H.set(bottom + SCROLL.get() + p.d(24.0));
    scrollbar(p, w, h);
    if let Some((c, hl)) = FLYOUT.get() {
        flyout(p, c, hl, h);
    }
    if CUES.get()
        && let Some(r) = FOCUS.get().and_then(|t| p.hits.iter().find(|h| h.target == t)).map(|h| h.r)
    {
        let (out, width) = (p.d(3.0), p.d(2.0));
        let r = Rect::new(r.x - out, r.y - out, r.w + 2.0 * out, r.h + 2.0 * out);
        p.stroke(r, p.d(7.0), width, pal.text.argb(1.0), false);
    }
}

// ---------------------------------------------------------------- navigation

fn nav(p: &mut Painter) {
    let pal = p.pal;
    let (x, w) = (p.d(8.0), p.d(NAV_W - 16.0));
    app_icon(p, p.d(20.0), p.d(16.0), p.d(36.0));
    let tx = p.d(68.0);
    let tw = w - p.d(60.0);
    p.text(p.fonts.subtitle, "SimpleWM", Rect::new(tx, p.d(15.0), tw, p.d(22.0)), pal.text, LINE);
    p.text(p.fonts.caption, VERSION_LABEL, Rect::new(tx, p.d(37.0), tw, p.d(16.0)), pal.text2, LINE);
    let mut y = p.d(72.0);
    for page in Page::ALL {
        let r = Rect::new(x, y, w, p.d(40.0));
        let t = Target::Nav(page);
        let (hot, down) = p.state(t);
        let selected = PAGE.get() == page;
        if selected || hot {
            let bg = if down { pal.subtle.mix(pal.text, 0.04) } else { pal.subtle };
            p.fill(r, p.d(4.0), bg.argb(1.0));
        }
        if selected {
            p.fill(Rect::new(x, y + p.d(12.0), p.d(3.0), p.d(16.0)), p.d(1.5), pal.accent.argb(1.0));
        }
        nav_icon(p, page, x + p.d(12.0), y + p.d(10.0));
        let lx = x + p.d(46.0);
        p.text(p.fonts.body, page.title(), Rect::new(lx, y, w - p.d(58.0), r.h), pal.text, LINE);
        if page == Page::Shortcuts && STATUS.get().conflict {
            let tw = p.text_w(p.fonts.body, page.title());
            p.circle((lx + tw + p.d(12.0), y + p.d(20.0)), p.d(4.0), pal.caution.argb(1.0));
        }
        p.hit(t, r);
        y += p.d(42.0);
    }
}

/// Three slots, left quarter, middle half and right quarter, in the accent.
fn app_icon(p: &Painter, x: f64, y: f64, size: f64) {
    let u = size / 16.0;
    for (sx, sw) in [(1.0, 3.5), (5.5, 5.0), (11.5, 3.5)] {
        p.fill(Rect::new(x + sx * u, y + 2.0 * u, sw * u, 12.0 * u), u, p.pal.accent.argb(1.0));
    }
}

/// Line icons on a 20-unit grid.
fn nav_icon(p: &Painter, page: Page, x: f64, y: f64) {
    let s = p.s;
    let at = |u: f64, v: f64| (x + u * s, y + v * s);
    let box_at = |u: f64, v: f64, w: f64, h: f64| Rect::new(x + u * s, y + v * s, w * s, h * s);
    let (width, c) = (1.4 * s, p.pal.text.argb(1.0));
    let line = |a: (f64, f64), b: (f64, f64)| p.polyline(&[at(a.0, a.1), at(b.0, b.1)], width, c);
    match page {
        Page::General => {
            line((3.0, 6.0), (12.0, 6.0));
            line((16.0, 6.0), (17.0, 6.0));
            line((3.0, 14.0), (4.0, 14.0));
            line((8.0, 14.0), (17.0, 14.0));
            p.ring(at(14.0, 6.0), 2.0 * s, width, c);
            p.ring(at(6.0, 14.0), 2.0 * s, width, c);
        }
        Page::Shortcuts => {
            p.stroke_path(box_at(2.0, 5.0, 16.0, 10.0), 2.0 * s, width, c, false);
            for u in [5.0, 8.0, 11.0, 14.0] {
                line((u, 8.5), (u + 1.0, 8.5));
            }
            line((6.0, 12.0), (14.0, 12.0));
        }
        Page::Animation => {
            p.stroke_path(box_at(7.0, 4.0, 11.0, 12.0), 1.5 * s, width, c, false);
            line((2.0, 8.0), (5.0, 8.0));
            line((3.0, 12.0), (5.0, 12.0));
        }
    }
}

// ---------------------------------------------------------------- pages

fn general(p: &mut Painter, x: f64, y: f64, w: f64) -> f64 {
    let st = STATUS.get();
    let open = shortcuts::get(Command::OpenSettings).label();
    let mut y = if st.conflict {
        let fix = [Act::Button("Fix…", Target::Fix, false)];
        info_bar(p, x, y, w, false, "Windows Snap is on", "Dragging a window to a screen edge also opens Snap layouts.", &fix, None)
    } else {
        info_bar(p, x, y, w, true, "Shortcuts are active", &format!("{open} opens this window."), &[], None)
    };

    y = section(p, x, y, "Layout");
    let (r, bottom) = card(
        p,
        x,
        y,
        w,
        "Window spacing",
        "Space between windows and around the screen edges.",
        p.d(SLIDER_W + 12.0 + VALUE_W),
        p.d(32.0),
    );
    slider(p, r, st.gap);
    let tw = toggle_w(p);
    let (r, bottom) = card(p, x, bottom + p.d(4.0), w, "Hide title bars", HIDE_TITLES_TEXT, tw, p.d(32.0));
    toggle(p, r, st.hide_titles, Target::HideTitles);

    y = section(p, x, bottom, "Startup");
    let tw = toggle_w(p);
    let (r, bottom) = card(p, x, y, w, "Launch at login", "Start SimpleWM when you sign in.", tw, p.d(32.0));
    toggle(p, r, st.login, Target::Login);
    let bw = button_w(p, "Quit", false);
    let (r, bottom) = card(p, x, bottom + p.d(4.0), w, "Quit SimpleWM", "Windows stay where they are.", bw, p.d(32.0));
    button(p, r, "Quit", Target::Quit, false);

    let text2 = p.pal.text2;
    let caption = p.fonts.caption;
    let about = format!("SimpleWM {} · {open} opens this window", env!("CARGO_PKG_VERSION"));
    footer(
        p,
        x,
        bottom,
        w,
        &[
            ("Windows run as administrator can’t be moved unless SimpleWM runs as administrator too.", text2, caption),
            (&about, text2, caption),
        ],
    )
}

fn shortcuts_page(p: &mut Painter, x: f64, y: f64, w: f64) -> f64 {
    let snap_link = Act::Link("Open Snap settings", Target::OpenSnap);
    let mut y = if STATUS.get().conflict {
        info_bar(
            p,
            x,
            y,
            w,
            false,
            "Windows Snap is on",
            "Dragging a window to a screen edge also triggers Snap and its layouts, on top of SimpleWM’s drop preview.",
            &[Act::Button("Turn off for me", Target::TurnOff, true), snap_link],
            Some("“Turn off for me” switches off Snap windows in Settings › System › Multitasking. Switch it back on there."),
        )
    } else if TURNED_OFF.get() {
        info_bar(p, x, y, w, true, "Windows Snap is off now", "Turn it back on in Settings › System › Multitasking.", &[snap_link], None)
    } else {
        info_bar(p, x, y, w, true, "No conflict with Windows Snap", "Snap windows is off.", &[snap_link], None)
    };

    y = section(p, x, y, "Your shortcuts");
    for (i, cmd) in Command::ALL.into_iter().enumerate() {
        if i > 0 {
            y += p.d(4.0);
        }
        let detail = match cmd.action() {
            Action::Move(_) => "To the next slot, then the next display.",
            Action::Focus(FocusDir::Left | FocusDir::Right) => "To the next slot on that side.",
            Action::Focus(_) => "Through the windows stacked in this slot.",
            Action::OpenSettings => "Opens this window from any app.",
        };
        let shortcut = shortcuts::get(cmd);
        let recording = RECORDING.get() == Some(cmd);
        let kw = keys_w(p, shortcut, recording);
        let (r, bottom) = card(p, x, y, w, cmd.title(), detail, p.d(40.0) + kw, p.d(40.0));
        if shortcut != cmd.default_shortcut() {
            reset_button(p, Rect::new(r.x, r.y + p.d(4.0), p.d(32.0), p.d(32.0)), i);
        }
        keys(p, Rect::new(r.x + p.d(40.0), r.y, kw, r.h), i, shortcut, recording);
        y = bottom;
    }

    let pal = p.pal;
    let (caption, strong) = (p.fonts.caption, p.fonts.caption_strong);
    let problem = PROBLEM.get().map(|pr| match pr {
        Problem::NeedsModifier => NEEDS_MODIFIER.to_string(),
        Problem::Taken(s, other) => format!("{} is already used by “{}”.", s.label(), other.title()),
    });
    let mut lines: Vec<(&str, Rgb, HFONT)> = Vec::with_capacity(3);
    if let Some(text) = &problem {
        lines.push((text, pal.critical, strong));
    }
    lines.push((HINT, pal.text2, caption));
    lines.push(("New windows open in the middle slot.", pal.text2, caption));
    footer(p, x, y, w, &lines)
}

fn animation(p: &mut Painter, x: f64, y: f64, w: f64) -> f64 {
    let mut y = y;
    if STATUS.get().reduce_motion {
        let open = [Act::Button("Open settings", Target::OpenEffects, false)];
        let text = "Windows animation effects are off, so windows jump instead of gliding.";
        y = info_bar(p, x, y, w, false, "Animation effects are off", text, &open, None) + p.d(8.0);
    }

    let pad = p.d(16.0);
    let sw = w - 2.0 * pad;
    let sh = (sw * 9.0 / 16.0).round();
    let card_h = pad + sh + pad + p.d(32.0) + pad;
    p.outlined(Rect::new(x, y, w, card_h), p.d(6.0), p.pal.stroke, p.pal.card);
    let screen = Rect::new(x + pad, y + pad, sw, sh);
    demo(p, screen);
    let bw = button_w(p, "Replay", false);
    button(p, Rect::new(x + w - pad - bw, screen.y + sh + pad, bw, p.d(32.0)), "Replay", Target::Replay, false);
    y += card_h + p.d(4.0);

    let cw = combo_w(p, Choice::Glide);
    let (r, bottom) = card(p, x, y, w, "Window glide", GLIDE_TEXT, cw, p.d(32.0));
    combo(p, r, Choice::Glide);
    let cw = combo_w(p, Choice::Preview);
    let (r, bottom) = card(p, x, bottom + p.d(4.0), w, "Drop preview", PREVIEW_TEXT, cw, p.d(32.0));
    combo(p, r, Choice::Preview);
    let tw = toggle_w(p);
    let (r, bottom) = card(p, x, bottom + p.d(4.0), w, "Highlight focused window", HIGHLIGHT_TEXT, tw, p.d(32.0));
    toggle(p, r, STATUS.get().highlight, Target::Highlight);
    bottom
}

/// Mini screen with three slot guides, the drop preview and the demo window.
fn demo(p: &mut Painter, screen: Rect) {
    let pal = p.pal;
    p.outlined(screen, p.d(6.0), pal.stroke, pal.desk);
    let (fx, fy) = (screen.w / DEMO_W, screen.h / DEMO_H);
    let map = |r: Rect| Rect::new(screen.x + r.x * fx, screen.y + r.y * fy, r.w * fx, r.h * fy);
    let (line, radius) = (p.line(), p.d(4.0));
    for slot in [Slot::Left, Slot::Middle, Slot::Right] {
        p.stroke(map(demo_slot(slot)), radius, line, pal.text2.argb(0.45), true);
    }
    let d = DEMO.get();
    let (frame, alpha, _) = demo_frame(d, p.now);
    if alpha > 0.0 {
        let r = map(demo_slot(d.at));
        match STATUS.get().style {
            PreviewStyle::Glass => {
                p.fill(r, radius, pal.accent.argb(0.28 * alpha));
                p.stroke(r, radius, line, pal.accent.argb(alpha), false);
            }
            PreviewStyle::Outline => p.stroke(r, radius, p.d(2.0), pal.accent.argb(alpha), false),
            PreviewStyle::Solid => p.fill(r, radius, pal.accent.mix(pal.desk, 0.45).argb(alpha)),
        }
    }
    let win = map(frame);
    let spread = p.d(1.0);
    p.fill(Rect::new(win.x - spread, win.y, win.w + 2.0 * spread, win.h + 2.0 * spread), radius + spread, BLACK.argb(0.18));
    p.fill(win, radius, pal.win.argb(1.0));
    // Title strip: rounded on top, square where it meets the window.
    let strip = (win.h * 0.12).max(1.0);
    p.fill(Rect::new(win.x, win.y, win.w, strip + radius), radius, pal.subtle.argb(1.0));
    p.fill(Rect::new(win.x, win.y + strip, win.w, radius.min(win.h - strip)), 0.0, pal.win.argb(1.0));
    let mut r = to_rect(screen);
    r.left -= 2;
    r.top -= 2;
    r.right += 2;
    r.bottom += 2;
    DEMO_RECT.set(r);
}

// ---------------------------------------------------------------- building blocks

/// An InfoBar action.
#[derive(Clone, Copy)]
enum Act<'a> {
    /// Label, target, accent style.
    Button(&'a str, Target, bool),
    Link(&'a str, Target),
}

/// Section header; returns where the cards below it start.
fn section(p: &mut Painter, x: f64, y: f64, label: &str) -> f64 {
    let y = y + p.d(20.0);
    p.text(p.fonts.strong, label, Rect::new(x, y, p.d(400.0), p.d(20.0)), p.pal.text, LINE);
    y + p.d(28.0)
}

/// A card with a title and wrapped description on the left and room for a
/// `cw`×`ch` control on the right. Returns the control's box and the card's
/// bottom edge.
#[allow(clippy::too_many_arguments)]
fn card(p: &mut Painter, x: f64, y: f64, w: f64, title: &str, desc: &str, cw: f64, ch: f64) -> (Rect, f64) {
    let pal = p.pal;
    let pad = p.d(16.0);
    let tw = w - 3.0 * pad - cw;
    let dh = p.measure(p.fonts.caption, desc, Some(tw)).1;
    let th = p.d(20.0) + dh;
    let h = p.d(68.0).max(p.d(24.0) + th).max(p.d(24.0) + ch);
    p.outlined(Rect::new(x, y, w, h), p.d(6.0), pal.stroke, pal.card);
    let ty = y + (h - th) / 2.0;
    p.text(p.fonts.body, title, Rect::new(x + pad, ty, tw, p.d(20.0)), pal.text, LINE);
    p.text(p.fonts.caption, desc, Rect::new(x + pad, ty + p.d(20.0), tw, dh), pal.text2, DT_WORDBREAK);
    (Rect::new(x + w - pad - cw, y + (h - ch) / 2.0, cw, ch), y + h)
}

/// A Fluent InfoBar, success (`ok`) or caution; returns its bottom edge.
#[allow(clippy::too_many_arguments)]
fn info_bar(p: &mut Painter, x: f64, y: f64, w: f64, ok: bool, title: &str, msg: &str, acts: &[Act], note: Option<&str>) -> f64 {
    let pal = p.pal;
    let tx = x + p.d(44.0);
    let tw = w - p.d(60.0);
    let mh = p.measure(p.fonts.body, msg, Some(tw)).1;
    let nh = note.map_or(0.0, |n| p.measure(p.fonts.caption, n, Some(tw)).1);
    let mut h = p.d(12.0 + 20.0 + 12.0) + mh;
    if !acts.is_empty() {
        h += p.d(8.0 + 32.0);
    }
    if note.is_some() {
        h += p.d(6.0) + nh;
    }
    let (fg, bg) = if ok { (pal.success, pal.success_bg) } else { (pal.caution, pal.caution_bg) };
    p.outlined(Rect::new(x, y, w, h), p.d(6.0), pal.stroke, bg);

    let (cx, cy) = (x + p.d(24.0), y + p.d(22.0));
    p.circle((cx, cy), p.d(8.0), fg.argb(1.0));
    let mark = p.d(1.5);
    if ok {
        let pts = [(cx - p.d(3.5), cy), (cx - p.d(1.0), cy + p.d(2.5)), (cx + p.d(3.5), cy - p.d(2.5))];
        p.polyline(&pts, mark, bg.argb(1.0));
    } else {
        p.polyline(&[(cx, cy - p.d(4.0)), (cx, cy + p.d(0.5))], mark, bg.argb(1.0));
        p.circle((cx, cy + p.d(3.5)), p.d(1.0), bg.argb(1.0));
    }

    let mut ty = y + p.d(12.0);
    p.text(p.fonts.strong, title, Rect::new(tx, ty, tw, p.d(20.0)), pal.text, LINE);
    ty += p.d(20.0);
    p.text(p.fonts.body, msg, Rect::new(tx, ty, tw, mh), pal.text, DT_WORDBREAK);
    ty += mh;
    if !acts.is_empty() {
        ty += p.d(8.0);
        let mut ax = tx;
        for &act in acts {
            ax += match act {
                Act::Button(label, t, accent) => {
                    let bw = button_w(p, label, accent);
                    button(p, Rect::new(ax, ty, bw, p.d(32.0)), label, t, accent);
                    bw
                }
                Act::Link(label, t) => link(p, ax, ty, label, t),
            } + p.d(8.0);
        }
        ty += p.d(32.0);
    }
    if let Some(n) = note {
        ty += p.d(6.0);
        p.text(p.fonts.caption, n, Rect::new(tx, ty, tw, nh), pal.text, DT_WORDBREAK);
    }
    y + h
}

/// Small print under a page; returns its bottom edge.
fn footer(p: &mut Painter, x: f64, y: f64, w: f64, lines: &[(&str, Rgb, HFONT)]) -> f64 {
    let mut y = y + p.d(16.0);
    for &(text, color, font) in lines {
        let h = p.measure(font, text, Some(w)).1;
        p.text(font, text, Rect::new(x, y, w, h), color, DT_WORDBREAK);
        y += h + p.d(2.0);
    }
    y
}

fn button_w(p: &mut Painter, label: &str, accent: bool) -> f64 {
    let font = if accent { p.fonts.strong } else { p.fonts.body };
    (p.text_w(font, label) + p.d(28.0)).max(p.d(96.0))
}

fn button(p: &mut Painter, r: Rect, label: &str, t: Target, accent: bool) {
    let pal = p.pal;
    let (hot, down) = p.state(t);
    let radius = p.d(4.0);
    if accent {
        let fade = if down { 0.2 } else if hot { 0.1 } else { 0.0 };
        p.fill(r, radius, pal.accent.mix(pal.mica, fade).argb(1.0));
        p.text(p.fonts.strong, label, r, pal.on_accent, LINE | DT_CENTER);
    } else {
        let fill = if down { pal.subtle } else if hot { pal.card_hover } else { pal.ctrl };
        p.outlined(r, radius, pal.ctrl_stroke, fill);
        p.text(p.fonts.body, label, r, if down { pal.text2 } else { pal.text }, LINE | DT_CENTER);
    }
    p.hit(t, r);
}

/// A hyperlink button; returns its width.
fn link(p: &mut Painter, x: f64, y: f64, label: &str, t: Target) -> f64 {
    let pal = p.pal;
    let pad = p.d(4.0);
    let w = p.text_w(p.fonts.body, label) + 2.0 * pad;
    let r = Rect::new(x, y, w, p.d(32.0));
    let (hot, down) = p.state(t);
    let fade = if down { 0.4 } else if hot { 0.2 } else { 0.0 };
    p.text(p.fonts.body, label, Rect::new(x + pad, y, w - 2.0 * pad, r.h), pal.accent.mix(pal.mica, fade), LINE);
    p.hit(t, r);
    w
}

/// Window spacing: track, thumb and the value in points.
fn slider(p: &mut Painter, r: Rect, gap: f64) {
    let pal = p.pal;
    let t = Target::Gap;
    let (hot, down) = p.state(t);
    let dragging = DRAG.get() == Drag::Gap;
    let thumb_r = p.d(10.0);
    let (x0, x1) = (r.x + thumb_r, r.x + p.d(SLIDER_W) - thumb_r);
    let cy = r.y + r.h / 2.0;
    let frac = (gap / prefs::MAX_GAP).clamp(0.0, 1.0);
    let cx = x0 + frac * (x1 - x0);
    let (track_h, track_r) = (p.d(4.0), p.d(2.0));
    p.fill(Rect::new(x0, cy - track_r, x1 - x0, track_h), track_r, pal.text2.argb(1.0));
    p.fill(Rect::new(x0, cy - track_r, cx - x0, track_h), track_r, pal.accent.argb(1.0));
    p.circle((cx, cy), thumb_r, pal.ctrl_stroke.argb(1.0));
    p.circle((cx, cy), thumb_r - p.line(), pal.ctrl.argb(1.0));
    let inner = if down || dragging { 4.0 } else if hot { 6.0 } else { 5.0 };
    p.circle((cx, cy), p.d(inner), pal.accent.argb(1.0));
    let value = Rect::new(r.right() - p.d(VALUE_W), r.y, p.d(VALUE_W), r.h);
    p.text(p.fonts.body, &format!("{gap:.0} pt"), value, pal.text, LINE | DT_RIGHT);
    SLIDER.set((x0, x1));
    p.hit(t, Rect::new(r.x, r.y, p.d(SLIDER_W), r.h));
}

fn toggle_w(p: &mut Painter) -> f64 {
    let label = p.text_w(p.fonts.body, "Off").max(p.text_w(p.fonts.body, "On"));
    label + p.d(12.0 + 40.0)
}

/// "On"/"Off" and a switch whose knob slides.
fn toggle(p: &mut Painter, r: Rect, on: bool, t: Target) {
    let pal = p.pal;
    let hot = HOT.get() == Some(t);
    p.text(p.fonts.body, if on { "On" } else { "Off" }, Rect::new(r.x, r.y, r.w - p.d(52.0), r.h), pal.text, LINE);
    let sw = Rect::new(r.right() - p.d(40.0), r.y + (r.h - p.d(20.0)) / 2.0, p.d(40.0), p.d(20.0));
    let k = match TOGGLE.get() {
        Some((sliding, start)) if sliding == t => ease_out_cubic(((p.now - start) / TOGGLE_SECS).clamp(0.0, 1.0)),
        _ => 1.0,
    };
    // 0: off, knob left; 1: on, knob right.
    let pos = if on { k } else { 1.0 - k };
    let radius = sw.h / 2.0;
    let line = p.line();
    p.fill(sw, radius, pal.text2.argb(1.0 - pos));
    p.fill(sw.inset(line), radius - line, pal.card.argb(1.0 - pos));
    p.fill(sw, radius, pal.accent.argb(pos));
    let knob = if hot { 7.0 } else { 6.0 };
    let cx = sw.x + radius + pos * (sw.w - 2.0 * radius);
    p.circle((cx, sw.y + radius), p.d(knob), pal.text2.mix(pal.on_accent, pos).argb(1.0));
    p.hit(t, r);
}

fn chip_w(p: &mut Painter, name: &str) -> f64 {
    (p.text_w(p.fonts.kbd, name) + p.d(18.0)).max(p.d(32.0))
}

/// Width of a shortcut's key chips, or of the recording prompt.
fn keys_w(p: &mut Painter, s: Shortcut, recording: bool) -> f64 {
    if recording {
        return (p.text_w(p.fonts.strong, "Press new keys…") + p.d(28.0)).max(p.d(150.0));
    }
    let mut buf = [0u8; 4];
    let mut w = p.d(8.0) - p.d(4.0);
    for name in key_names(&s, &mut buf) {
        w += chip_w(p, name) + p.d(4.0);
    }
    w
}

/// A shortcut as accent key chips; click to record new keys.
fn keys(p: &mut Painter, r: Rect, i: usize, s: Shortcut, recording: bool) {
    let pal = p.pal;
    let t = Target::Record(i);
    let (hot, down) = p.state(t);
    let radius = p.d(6.0);
    if recording {
        p.stroke(r, radius, p.line(), pal.accent.argb(1.0), true);
        p.text(p.fonts.strong, "Press new keys…", r, pal.text, LINE | DT_CENTER);
    } else {
        if hot {
            p.stroke(r, radius, p.line(), pal.ctrl_stroke.argb(1.0), false);
        }
        let chip = if down { pal.accent.mix(pal.mica, 0.2) } else { pal.accent };
        let mut buf = [0u8; 4];
        let mut x = r.x + p.d(4.0);
        for name in key_names(&s, &mut buf) {
            let w = chip_w(p, name);
            let c = Rect::new(x, r.y + (r.h - p.d(30.0)) / 2.0, w, p.d(30.0));
            p.fill(c, p.d(4.0), chip.argb(1.0));
            p.text(p.fonts.kbd, name, c, pal.on_accent, LINE | DT_CENTER);
            x += w + p.d(4.0);
        }
    }
    p.hit(t, r);
}

/// A shortcut's modifier names, then its key's.
fn key_names<'a>(s: &'a Shortcut, buf: &'a mut [u8; 4]) -> impl Iterator<Item = &'a str> {
    s.modifier_names().map(|n| -> &'a str { n }).chain(std::iter::once(s.key_label(buf)))
}

fn reset_button(p: &mut Painter, r: Rect, i: usize) {
    let pal = p.pal;
    let t = Target::Reset(i);
    let (hot, down) = p.state(t);
    if hot {
        let bg = if down { pal.subtle.mix(pal.text, 0.05) } else { pal.subtle };
        p.fill(r, p.d(4.0), bg.argb(1.0));
    }
    p.text(p.fonts.body, "↺", r, pal.text, LINE | DT_CENTER);
    p.hit(t, r);
}

fn combo_w(p: &mut Painter, c: Choice) -> f64 {
    let mut w: f64 = 0.0;
    for label in c.labels() {
        w = w.max(p.text_w(p.fonts.body, label));
    }
    (w + p.d(45.0)).max(p.d(150.0))
}

fn combo(p: &mut Painter, r: Rect, c: Choice) {
    let pal = p.pal;
    let t = Target::Combo(c);
    let (hot, down) = p.state(t);
    let open = FLYOUT.get().is_some_and(|(f, _)| f == c);
    let fill = if down || open { pal.subtle } else if hot { pal.card_hover } else { pal.ctrl };
    p.outlined(r, p.d(4.0), pal.ctrl_stroke, fill);
    let label = Rect::new(r.x + p.d(11.0), r.y, r.w - p.d(45.0), r.h);
    p.text(p.fonts.body, c.labels()[c.selected()], label, pal.text, LINE);
    chevron(p, (r.right() - p.d(18.0), r.y + r.h / 2.0));
    p.hit(t, r);
}

fn chevron(p: &Painter, (cx, cy): (f64, f64)) {
    let (dx, dy) = (p.d(4.0), p.d(2.0));
    p.polyline(&[(cx - dx, cy - dy), (cx, cy + dy), (cx + dx, cy - dy)], p.d(1.2), p.pal.text2.argb(1.0));
}

/// The open combo box list, with the selected entry over the box, inside
/// the window.
fn flyout(p: &mut Painter, c: Choice, highlight: usize, h: f64) {
    let pal = p.pal;
    let Some(anchor) = p.hits.iter().find(|hit| hit.target == Target::Combo(c)).map(|hit| hit.r) else { return };
    let labels = c.labels();
    let selected = c.selected();
    let (pad, item_h) = (p.d(4.0), p.d(36.0));
    let fh = 2.0 * pad + item_h * labels.len() as f64;
    let wanted = anchor.y + anchor.h / 2.0 - (pad + item_h * selected as f64 + item_h / 2.0);
    let fy = wanted.min(h - p.d(8.0) - fh).max(p.d(8.0));
    let fr = Rect::new(anchor.x, fy, anchor.w, fh);
    for (spread, alpha) in [(6.0, 0.04), (3.0, 0.07), (1.0, 0.12)] {
        let s = p.d(spread);
        p.fill(Rect::new(fr.x - s, fr.y - s + p.d(2.0), fr.w + 2.0 * s, fr.h + 2.0 * s), p.d(8.0) + s, BLACK.argb(alpha));
    }
    p.outlined(fr, p.d(8.0), pal.ctrl_stroke, pal.flyout);
    for (i, label) in labels.iter().enumerate() {
        let r = Rect::new(fr.x + pad, fr.y + pad + item_h * i as f64 + p.d(2.0), fr.w - 2.0 * pad, item_h - p.d(4.0));
        let t = Target::Item(c, i);
        let (hot, down) = p.state(t);
        let lit = hot || (CUES.get() && highlight == i);
        if lit || i == selected {
            let bg = if down { pal.subtle.mix(pal.text, 0.05) } else { pal.subtle };
            p.fill(r, p.d(4.0), bg.argb(1.0));
        }
        if i == selected {
            p.fill(Rect::new(r.x, r.y + (r.h - p.d(16.0)) / 2.0, p.d(3.0), p.d(16.0)), p.d(1.5), pal.accent.argb(1.0));
        }
        p.text(p.fonts.body, label, Rect::new(r.x + p.d(12.0), r.y, r.w - p.d(16.0), r.h), pal.text, LINE);
        p.hit(t, r);
    }
}

/// A thin thumb at the right edge that widens under the pointer.
fn scrollbar(p: &mut Painter, w: f64, h: f64) {
    let Some((top, len)) = thumb() else { return };
    let wide = HOT.get() == Some(Target::Scrollbar) || matches!(DRAG.get(), Drag::Scroll(_));
    let bw = p.d(if wide { 6.0 } else { 2.0 });
    let alpha = if wide { 0.8 } else { 0.5 };
    let r = Rect::new(w - p.d(4.0) - bw, top + p.d(2.0), bw, len - p.d(4.0));
    p.fill(r, bw / 2.0, p.pal.text2.argb(alpha));
    p.hit(Target::Scrollbar, Rect::new(w - p.d(12.0), 0.0, p.d(12.0), h));
}
