//! New-window detection: one AXObserver per regular app, watching
//! AXWindowCreated, plus NSWorkspace launch/terminate notifications.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::ptr::{self, NonNull};

use block2::RcBlock;
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSApplicationActivationPolicy, NSRunningApplication, NSWorkspace, NSWorkspaceApplicationKey,
    NSWorkspaceDidLaunchApplicationNotification, NSWorkspaceDidTerminateApplicationNotification,
};
use objc2_foundation::{NSNotification, NSNotificationName};

use super::ax::Window;
use super::ffi::*;
use super::{animate, screens, timer};
use crate::layout::{self, Slot};

/// Apps often finish restoring their own frame right after creating a window;
/// snapping again after this delay wins that race.
const RESNAP_DELAY: f64 = 0.25;
/// A freshly launched app may refuse AX for a moment; retry this often...
const ATTACH_RETRY_DELAY: f64 = 0.25;
/// ...this many times.
const ATTACH_RETRIES: u32 = 20;

thread_local! {
    /// pid -> observer (kept alive while the app runs).
    static OBSERVERS: RefCell<HashMap<Pid, Cf>> = RefCell::new(HashMap::new());
    /// Windows already handled, so each window is centered once.
    static SEEN: RefCell<HashSet<CGWindowID>> = RefCell::new(HashSet::new());
}

pub fn start() {
    let workspace = NSWorkspace::sharedWorkspace();
    for app in workspace.runningApplications().iter() {
        if let Some(pid) = regular_pid(&app) {
            attach(pid, false, 0);
        }
    }

    let center = workspace.notificationCenter();
    let launched = RcBlock::new(|n: NonNull<NSNotification>| {
        if let Some(pid) = notification_app(unsafe { n.as_ref() }).as_deref().and_then(regular_pid) {
            attach(pid, true, 0);
        }
    });
    let terminated = RcBlock::new(|n: NonNull<NSNotification>| {
        if let Some(app) = notification_app(unsafe { n.as_ref() }) {
            detach(app.processIdentifier());
        }
    });
    let observe = |name: &NSNotificationName, block: &RcBlock<dyn Fn(NonNull<NSNotification>)>| {
        // Workspace notifications are posted on the main thread; queue None runs the block inline.
        let token = unsafe { center.addObserverForName_object_queue_usingBlock(Some(name), None, None, block) };
        std::mem::forget(token); // observe for the life of the process
    };
    unsafe {
        observe(NSWorkspaceDidLaunchApplicationNotification, &launched);
        observe(NSWorkspaceDidTerminateApplicationNotification, &terminated);
    }
}

fn regular_pid(app: &NSRunningApplication) -> Option<Pid> {
    let pid = app.processIdentifier();
    (app.activationPolicy() == NSApplicationActivationPolicy::Regular && pid != std::process::id() as Pid)
        .then_some(pid)
}

fn notification_app(n: &NSNotification) -> Option<Retained<NSRunningApplication>> {
    let info = n.userInfo()?;
    let app = info.objectForKey(unsafe { NSWorkspaceApplicationKey })?;
    app.downcast::<NSRunningApplication>().ok()
}

/// Starts watching `pid` for new windows. For a just-launched app, windows that
/// appeared before the observer attached are centered too; at startup, existing
/// windows are only recorded.
fn attach(pid: Pid, launched: bool, attempt: u32) {
    let attached = OBSERVERS.with_borrow(|m| m.contains_key(&pid));
    if !attached {
        match create_observer(pid) {
            Some(obs) => OBSERVERS.with_borrow_mut(|m| m.insert(pid, obs)),
            None => {
                if launched && attempt < ATTACH_RETRIES {
                    timer::run_later(ATTACH_RETRY_DELAY, move || attach(pid, launched, attempt + 1));
                }
                return;
            }
        };
    }
    for win in Window::all_of(pid) {
        if launched {
            on_new_window(win);
        } else if let Some(id) = win.id() {
            SEEN.with_borrow_mut(|s| s.insert(id));
        }
    }
}

fn create_observer(pid: Pid) -> Option<Cf> {
    unsafe {
        let mut raw: AXObserverRef = ptr::null_mut();
        if AXObserverCreate(pid, window_created, &mut raw) != kAXErrorSuccess {
            return None;
        }
        let obs = Cf::owned(raw)?;
        let app = Cf::owned(AXUIElementCreateApplication(pid))?;
        let name = cfstr("AXWindowCreated");
        if AXObserverAddNotification(raw, app.as_ptr(), name.as_ptr(), ptr::null_mut()) != kAXErrorSuccess {
            return None;
        }
        CFRunLoopAddSource(CFRunLoopGetMain(), AXObserverGetRunLoopSource(raw), kCFRunLoopCommonModes);
        Some(obs)
    }
}

fn detach(pid: Pid) {
    if let Some(obs) = OBSERVERS.with_borrow_mut(|m| m.remove(&pid)) {
        unsafe {
            let source = AXObserverGetRunLoopSource(obs.as_ptr() as AXObserverRef);
            CFRunLoopRemoveSource(CFRunLoopGetMain(), source, kCFRunLoopCommonModes);
        }
    }
}

extern "C" fn window_created(_obs: AXObserverRef, element: AXUIElementRef, _name: CFStringRef, _refcon: *mut c_void) {
    if let Some(win) = Window::from_borrowed(element) {
        on_new_window(win);
    }
}

fn on_new_window(win: Window) {
    let Some(id) = win.id() else { return };
    if !SEEN.with_borrow_mut(|s| s.insert(id)) {
        return;
    }
    if !win.is_standard() || win.is_fullscreen() || win.is_minimized() {
        return;
    }
    center(&win);
    timer::run_later(RESNAP_DELAY, move || center(&win));
}

/// Pops the window into the middle slot of the screen it opened on.
fn center(win: &Window) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let Some(frame) = win.frame() else { return };
    let all = screens::all(mtm);
    if all.is_empty() {
        return;
    }
    let screen = all[layout::screen_at(&all, frame.center())];
    animate::snap(win, screen.visible, Slot::Middle, false, mtm);
}
