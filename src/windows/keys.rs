//! Windows virtual-key codes and modifier names for `crate::shortcuts`.

use crate::layout::{Dir, FocusDir};
use crate::shortcuts::Action;

/// Modifier bits as SimpleWM stores them (not Win32 MOD_* values).
pub const CTRL: u64 = 1;
pub const ALT: u64 = 2;
pub const SHIFT: u64 = 4;
pub const WIN: u64 = 8;

/// Modifier bits and names, in the order Windows writes them ("Win+Shift+→").
pub const MODS: &[(u64, &str)] = &[(WIN, "Win"), (CTRL, "Ctrl"), (ALT, "Alt"), (SHIFT, "Shift")];
pub const SEP: &str = "+";
/// Modifiers that make a key a shortcut on their own.
pub const CHORD: u64 = WIN | CTRL | ALT;

pub const ESCAPE: u16 = 0x1B;
const LEFT_ARROW: u16 = 0x25;
const UP_ARROW: u16 = 0x26;
const RIGHT_ARROW: u16 = 0x27;
const DOWN_ARROW: u16 = 0x28;
const F1: u16 = 0x70;
const F24: u16 = 0x87;
#[cfg(test)]
pub const TEST_LETTER: u16 = 0x4B; // K
#[cfg(test)]
pub const TEST_F_KEY: u16 = 0x7B; // F12

const S_KEY: u16 = 0x53;

/// Win+←/Win+→ move the window, Win+Shift+arrows move focus. These replace
/// Windows' own snap, stretch and move-to-monitor keys while SimpleWM runs.
/// Win+Alt+S opens Settings, for when the tray icon is hidden.
pub fn default_shortcut(action: Action) -> (u16, u64, char) {
    match action {
        Action::Move(Dir::Left) => (LEFT_ARROW, WIN, '\0'),
        Action::Move(Dir::Right) => (RIGHT_ARROW, WIN, '\0'),
        Action::Focus(dir) => (focus_arrow(dir), WIN | SHIFT, '\0'),
        Action::OpenSettings => (S_KEY, WIN | ALT, 'S'),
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

const F_NAMES: [&str; 24] = [
    "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12", "F13", "F14", "F15", "F16", "F17",
    "F18", "F19", "F20", "F21", "F22", "F23", "F24",
];

/// Names for keys that type nothing printable.
pub fn key_name(code: u16) -> Option<&'static str> {
    Some(match code {
        0x25 => "←",
        0x26 => "↑",
        0x27 => "→",
        0x28 => "↓",
        0x08 => "Backspace",
        0x09 => "Tab",
        0x0D => "Enter",
        0x1B => "Esc",
        0x20 => "Space",
        0x21 => "PgUp",
        0x22 => "PgDn",
        0x23 => "End",
        0x24 => "Home",
        0x2D => "Insert",
        0x2E => "Delete",
        F1..=F24 => F_NAMES[usize::from(code - F1)],
        _ => return None,
    })
}

pub fn is_function_key(code: u16) -> bool {
    (F1..=F24).contains(&code)
}

/// Modifier keys themselves: never recorded or matched as the key part.
pub fn is_modifier(vk: u16) -> bool {
    matches!(vk, 0x10..=0x12 | 0x5B | 0x5C | 0xA0..=0xA5)
}
