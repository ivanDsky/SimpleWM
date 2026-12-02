//! macOS key codes and modifier glyphs for `crate::shortcuts`.

use super::ffi::{kCGEventFlagMaskAlternate, kCGEventFlagMaskCommand, kCGEventFlagMaskControl, kCGEventFlagMaskShift};
use crate::layout::{Dir, FocusDir};
use crate::shortcuts::Action;

const CTRL: u64 = kCGEventFlagMaskControl;
const OPT: u64 = kCGEventFlagMaskAlternate;
const SHIFT: u64 = kCGEventFlagMaskShift;
const CMD: u64 = kCGEventFlagMaskCommand;

/// Modifier bits and glyphs, in the order macOS writes them. CGEventFlags and
/// NSEventModifierFlags use the same bits.
pub const MODS: &[(u64, &str)] = &[(CTRL, "⌃"), (OPT, "⌥"), (SHIFT, "⇧"), (CMD, "⌘")];
/// Between modifier glyphs and the key: nothing, as in "⌃⇧→".
pub const SEP: &str = "";
/// Modifiers that make a key a shortcut on their own.
pub const CHORD: u64 = CTRL | OPT | CMD;

const LEFT_ARROW: u16 = 123;
const RIGHT_ARROW: u16 = 124;
const DOWN_ARROW: u16 = 125;
const UP_ARROW: u16 = 126;
#[cfg(test)]
pub const TEST_LETTER: u16 = 40; // K
#[cfg(test)]
pub const TEST_F_KEY: u16 = 111; // F12

const S_KEY: u16 = 1;

/// ⌃←/⌃→ move the window, ⌃⇧arrows move focus, ⌃⌥S opens Settings.
pub fn default_shortcut(action: Action) -> (u16, u64, char) {
    match action {
        Action::Move(Dir::Left) => (LEFT_ARROW, CTRL, '\0'),
        Action::Move(Dir::Right) => (RIGHT_ARROW, CTRL, '\0'),
        Action::Focus(dir) => (focus_arrow(dir), CTRL | SHIFT, '\0'),
        Action::OpenSettings => (S_KEY, CTRL | OPT, 'S'),
    }
}

fn focus_arrow(dir: FocusDir) -> u16 {
    match dir {
        FocusDir::Left => LEFT_ARROW,
        FocusDir::Right => RIGHT_ARROW,
        FocusDir::Up => UP_ARROW,
        FocusDir::Down => DOWN_ARROW,
    }
}

/// Names for keys that type nothing printable (macOS virtual key codes).
pub fn key_name(code: u16) -> Option<&'static str> {
    Some(match code {
        123 => "←",
        124 => "→",
        125 => "↓",
        126 => "↑",
        36 => "↩",
        76 => "⌤",
        48 => "⇥",
        49 => "Space",
        51 => "⌫",
        117 => "⌦",
        53 => "⎋",
        115 => "↖",
        119 => "↘",
        116 => "⇞",
        121 => "⇟",
        122 => "F1",
        120 => "F2",
        99 => "F3",
        118 => "F4",
        96 => "F5",
        97 => "F6",
        98 => "F7",
        100 => "F8",
        101 => "F9",
        109 => "F10",
        103 => "F11",
        111 => "F12",
        105 => "F13",
        107 => "F14",
        113 => "F15",
        106 => "F16",
        64 => "F17",
        79 => "F18",
        80 => "F19",
        90 => "F20",
        _ => return None,
    })
}

pub fn is_function_key(code: u16) -> bool {
    key_name(code).is_some_and(|n| n.starts_with('F'))
}
