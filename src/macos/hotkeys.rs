//! macOS's own Mission Control shortcuts on Ctrl+Arrow and Ctrl+Shift+Arrow,
//! which take the keys before any event tap sees them.

use std::process::Command;

use super::ffi::*;
use crate::shortcuts;

const DOMAIN: &str = "com.apple.symbolichotkeys";
const KEY: &str = "AppleSymbolicHotKeys";
/// Applies symbolic-hotkey changes without logging out.
const ACTIVATE_SETTINGS: &str = "/System/Library/PrivateFrameworks/SystemAdministration.framework/Resources/activateSettings";

/// Symbolic hotkey id, key code, modifier flags: "Move left/right a space"
/// on Ctrl+Left/Right (79, 81) and their Ctrl+Shift twins (80, 82); the
/// Ctrl+Shift twins of Mission Control on Ctrl+Up (34) and Application
/// windows on Ctrl+Down (35). Plain Ctrl+Up/Down are left alone: no default
/// SimpleWM shortcut uses them.
const SYSTEM_KEYS: [(&str, i64, i64); 6] = [
    ("79", 123, 0x840000),
    ("80", 123, 0x860000),
    ("81", 124, 0x840000),
    ("82", 124, 0x860000),
    ("34", 126, 0x860000),
    ("35", 125, 0x860000),
];

/// The entries above whose default keys are one of SimpleWM's shortcuts.
fn in_use() -> impl Iterator<Item = &'static (&'static str, i64, i64)> {
    SYSTEM_KEYS.iter().filter(|&&(_, key, mods)| shortcuts::uses(key as u16, mods as u64))
}

/// True if any entry SimpleWM's shortcuts use is on and still bound to its
/// default keys.
/// A missing entry means macOS's default, which is on.
pub fn conflict() -> bool {
    let domain = cfstr(DOMAIN);
    unsafe { CFPreferencesAppSynchronize(domain.as_ptr()) };
    let Some(all) = Cf::owned(unsafe { CFPreferencesCopyAppValue(cfstr(KEY).as_ptr(), domain.as_ptr()) }) else {
        return true;
    };
    in_use().any(|&(id, key, mods)| {
        let entry = unsafe { CFDictionaryGetValue(all.as_ptr(), cfstr(id).as_ptr()) };
        entry.is_null() || takes(entry, key, mods)
    })
}

fn takes(entry: CFDictionaryRef, key: i64, mods: i64) -> bool {
    unsafe {
        let enabled = CFDictionaryGetValue(entry, cfstr("enabled").as_ptr());
        if !enabled.is_null() && CFBooleanGetValue(enabled) == 0 {
            return false;
        }
        let value = CFDictionaryGetValue(entry, cfstr("value").as_ptr());
        let params = if value.is_null() { value } else { CFDictionaryGetValue(value, cfstr("parameters").as_ptr()) };
        if params.is_null() || CFArrayGetCount(params) < 3 {
            return true; // unreadable binding: assume the default
        }
        let number = |i| {
            let mut out: i64 = 0;
            let n = CFArrayGetValueAtIndex(params, i);
            (CFNumberGetValue(n, kCFNumberSInt64Type, &mut out as *mut i64 as *mut std::ffi::c_void) != 0).then_some(out)
        };
        number(1) == Some(key) && number(2) == Some(mods)
    }
}

/// Turns off the ones SimpleWM's shortcuts use, the same as unticking them in
/// System Settings, and applies the change immediately.
pub fn disable() -> bool {
    let written = in_use().all(|&(id, key, mods)| {
        let entry = format!(
            "<dict><key>enabled</key><false/><key>value</key><dict><key>parameters</key><array>\
             <integer>65535</integer><integer>{key}</integer><integer>{mods}</integer></array>\
             <key>type</key><string>standard</string></dict></dict>"
        );
        Command::new("/usr/bin/defaults")
            .args(["write", DOMAIN, KEY, "-dict-add", id, &entry])
            .status()
            .is_ok_and(|s| s.success())
    });
    let _ = Command::new(ACTIVATE_SETTINGS).arg("-u").status();
    written
}
