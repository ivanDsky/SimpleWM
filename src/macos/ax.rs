//! Accessibility-API window handle: read and write frames, identify windows.

use std::ffi::c_void;
use std::ptr;

use super::ffi::*;
use crate::layout::Rect;

fn attr(el: &Cf, name: &str) -> Option<Cf> {
    let mut v: CFTypeRef = ptr::null();
    let err = unsafe { AXUIElementCopyAttributeValue(el.as_ptr(), cfstr(name).as_ptr(), &mut v) };
    if err == kAXErrorSuccess { Cf::owned(v) } else { None }
}

fn set_attr(el: &Cf, name: &str, value: CFTypeRef) -> bool {
    unsafe { AXUIElementSetAttributeValue(el.as_ptr(), cfstr(name).as_ptr(), value) == kAXErrorSuccess }
}

fn bool_attr(el: &Cf, name: &str) -> Option<bool> {
    let v = attr(el, name)?;
    unsafe { (CFGetTypeID(v.as_ptr()) == CFBooleanGetTypeID()).then(|| CFBooleanGetValue(v.as_ptr()) != 0) }
}

fn app_element(pid: Pid) -> Option<Cf> {
    Cf::owned(unsafe { AXUIElementCreateApplication(pid) })
}

/// Returns whether this process may use the Accessibility API; `prompt` shows
/// the system dialog pointing the user at System Settings.
pub fn is_trusted(prompt: bool) -> bool {
    unsafe {
        if !prompt {
            return AXIsProcessTrustedWithOptions(ptr::null()) != 0;
        }
        let keys = [kAXTrustedCheckOptionPrompt];
        let values = [kCFBooleanTrue];
        let opts = Cf::owned(CFDictionaryCreate(
            ptr::null(),
            keys.as_ptr(),
            values.as_ptr(),
            1,
            &kCFTypeDictionaryKeyCallBacks as *const c_void,
            &kCFTypeDictionaryValueCallBacks as *const c_void,
        ));
        AXIsProcessTrustedWithOptions(opts.as_ref().map_or(ptr::null(), Cf::as_ptr)) != 0
    }
}

/// Caps how long any AX call may block on an unresponsive app (default is ~6s).
pub fn set_global_timeout(seconds: f32) {
    if let Some(sys) = Cf::owned(unsafe { AXUIElementCreateSystemWide() }) {
        unsafe { AXUIElementSetMessagingTimeout(sys.as_ptr(), seconds) };
    }
}

const ENHANCED_UI: &str = "AXEnhancedUserInterface";

/// Whether the app has AXEnhancedUserInterface on (set by VoiceOver-adjacent
/// tools, some Electron apps). While on, frame changes get animated and slow.
pub fn enhanced_ui(pid: Pid) -> bool {
    app_element(pid).and_then(|a| bool_attr(&a, ENHANCED_UI)).unwrap_or(false)
}

/// Runs `f` with the app's AXEnhancedUserInterface turned off, restoring it after.
pub fn with_enhanced_ui_off<R>(pid: Pid, f: impl FnOnce() -> R) -> R {
    const ATTR: &str = ENHANCED_UI;
    let app = app_element(pid);
    let was_on = app.as_ref().and_then(|a| bool_attr(a, ATTR)).unwrap_or(false);
    if let (true, Some(a)) = (was_on, &app) {
        set_attr(a, ATTR, unsafe { kCFBooleanFalse });
    }
    let result = f();
    if let (true, Some(a)) = (was_on, &app) {
        set_attr(a, ATTR, unsafe { kCFBooleanTrue });
    }
    result
}

#[derive(Clone)]
pub struct Window(Cf);

impl Window {
    /// Wraps a borrowed AXUIElementRef (e.g. from an observer callback).
    pub fn from_borrowed(el: AXUIElementRef) -> Option<Window> {
        Cf::retained(el).map(Window)
    }

    pub fn focused_of(pid: Pid) -> Option<Window> {
        attr(&app_element(pid)?, "AXFocusedWindow").map(Window)
    }

    pub fn all_of(pid: Pid) -> Vec<Window> {
        let Some(list) = app_element(pid).and_then(|app| attr(&app, "AXWindows")) else {
            return Vec::new();
        };
        let n = unsafe { CFArrayGetCount(list.as_ptr()) };
        (0..n)
            .filter_map(|i| Window::from_borrowed(unsafe { CFArrayGetValueAtIndex(list.as_ptr(), i) }))
            .collect()
    }

    pub fn by_id(pid: Pid, id: CGWindowID) -> Option<Window> {
        Window::all_of(pid).into_iter().find(|w| w.id() == Some(id))
    }

    pub fn id(&self) -> Option<CGWindowID> {
        let mut id: CGWindowID = 0;
        let err = unsafe { _AXUIElementGetWindow(self.0.as_ptr(), &mut id) };
        (err == kAXErrorSuccess && id != 0).then_some(id)
    }

    pub fn pid(&self) -> Option<Pid> {
        let mut pid: Pid = 0;
        let err = unsafe { AXUIElementGetPid(self.0.as_ptr(), &mut pid) };
        (err == kAXErrorSuccess).then_some(pid)
    }

    /// Regular document/app window: excludes dialogs, sheets, panels, popovers.
    pub fn is_standard(&self) -> bool {
        attr(&self.0, "AXSubrole")
            .is_some_and(|s| unsafe { CFEqual(s.as_ptr(), cfstr("AXStandardWindow").as_ptr()) != 0 })
    }

    pub fn is_fullscreen(&self) -> bool {
        bool_attr(&self.0, "AXFullScreen").unwrap_or(false)
    }

    pub fn is_minimized(&self) -> bool {
        bool_attr(&self.0, "AXMinimized").unwrap_or(false)
    }

    /// Raises the window, makes it main, and brings its app to the front, so it
    /// becomes the key window; true if the raise and the app activation were
    /// accepted. AX only: works from a background Accessory app, where
    /// NSRunningApplication activation can be refused.
    pub fn focus(&self) -> bool {
        let raised = unsafe { AXUIElementPerformAction(self.0.as_ptr(), cfstr("AXRaise").as_ptr()) } == kAXErrorSuccess;
        set_attr(&self.0, "AXMain", unsafe { kCFBooleanTrue });
        let front = self.pid().and_then(app_element).is_some_and(|app| set_attr(&app, "AXFrontmost", unsafe { kCFBooleanTrue }));
        raised && front
    }

    pub fn frame(&self) -> Option<Rect> {
        let mut p = CGPoint::default();
        let mut s = CGSize::default();
        let pos = attr(&self.0, "AXPosition")?;
        let size = attr(&self.0, "AXSize")?;
        unsafe {
            if AXValueGetValue(pos.as_ptr(), kAXValueCGPointType, &mut p as *mut _ as *mut c_void) == 0
                || AXValueGetValue(size.as_ptr(), kAXValueCGSizeType, &mut s as *mut _ as *mut c_void) == 0
            {
                return None;
            }
        }
        Some(Rect::new(p.x, p.y, s.width, s.height))
    }

    pub fn set_position(&self, x: f64, y: f64) {
        let p = CGPoint { x, y };
        if let Some(v) = Cf::owned(unsafe { AXValueCreate(kAXValueCGPointType, &p as *const _ as *const c_void) }) {
            set_attr(&self.0, "AXPosition", v.as_ptr());
        }
    }

    pub fn set_size(&self, width: f64, height: f64) {
        let s = CGSize { width, height };
        if let Some(v) = Cf::owned(unsafe { AXValueCreate(kAXValueCGSizeType, &s as *const _ as *const c_void) }) {
            set_attr(&self.0, "AXSize", v.as_ptr());
        }
    }

    /// Size only: one AX round-trip instead of two.
    pub fn size(&self) -> Option<(f64, f64)> {
        let mut s = CGSize::default();
        let size = attr(&self.0, "AXSize")?;
        let ok = unsafe { AXValueGetValue(size.as_ptr(), kAXValueCGSizeType, &mut s as *mut _ as *mut c_void) };
        (ok != 0).then_some((s.width, s.height))
    }

    /// False when the app pins the window's size (fixed-size panels, our own
    /// Settings). Assumes resizable if the app does not answer.
    pub fn can_resize(&self) -> bool {
        let mut settable: Boolean = 0;
        let err = unsafe { AXUIElementIsAttributeSettable(self.0.as_ptr(), cfstr("AXSize").as_ptr(), &mut settable) };
        err != kAXErrorSuccess || settable != 0
    }
}
