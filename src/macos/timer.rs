//! One-shot main-run-loop callbacks.

use std::ffi::c_void;
use std::ptr;

use super::ffi::*;

type Job = Box<dyn FnOnce()>;

/// Runs `f` on the main run loop after `delay` seconds.
pub fn run_later(delay: f64, f: impl FnOnce() + 'static) {
    let job: Box<Job> = Box::new(Box::new(f));
    let mut ctx = CFRunLoopTimerContext {
        version: 0,
        info: Box::into_raw(job) as *mut c_void,
        retain: None,
        release: None,
        copyDescription: None,
    };
    unsafe {
        let timer = CFRunLoopTimerCreate(ptr::null(), CFAbsoluteTimeGetCurrent() + delay, 0.0, 0, 0, fire, &mut ctx);
        CFRunLoopAddTimer(CFRunLoopGetMain(), timer, kCFRunLoopCommonModes);
        // The run loop keeps the timer alive until it fires (one-shot timers then invalidate).
        CFRelease(timer);
    }
}

extern "C" fn fire(_timer: CFRunLoopTimerRef, info: *mut c_void) {
    let job = unsafe { Box::from_raw(info as *mut Job) };
    job();
}
