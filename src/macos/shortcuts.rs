//! The four configurable shortcuts. Stored in preferences as readable text:
//! the shortcut as macOS shows it, then the key code, e.g. "⌃⇧→ 124".

use std::cell::Cell;

use super::ffi::{kCGEventFlagMaskAlternate, kCGEventFlagMaskCommand, kCGEventFlagMaskControl, kCGEventFlagMaskShift};
use super::prefs;
use crate::layout::Dir;

const CTRL: u64 = kCGEventFlagMaskControl;
const OPT: u64 = kCGEventFlagMaskAlternate;
const SHIFT: u64 = kCGEventFlagMaskShift;
const CMD: u64 = kCGEventFlagMaskCommand;
/// The modifier bits a shortcut is made of. CGEventFlags and
/// NSEventModifierFlags use the same values for them.
pub const MODIFIERS: u64 = CTRL | OPT | SHIFT | CMD;
/// In the order macOS writes them.
const GLYPHS: [(u64, char); 4] = [(CTRL, '⌃'), (OPT, '⌥'), (SHIFT, '⇧'), (CMD, '⌘')];

const LEFT_ARROW: u16 = 123;
const RIGHT_ARROW: u16 = 124;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    MoveLeft,
    MoveRight,
    FocusLeft,
    FocusRight,
}

impl Command {
    pub const ALL: [Command; 4] = [Command::MoveLeft, Command::MoveRight, Command::FocusLeft, Command::FocusRight];

    pub fn title(self) -> &'static str {
        match self {
            Command::MoveLeft => "Move window left",
            Command::MoveRight => "Move window right",
            Command::FocusLeft => "Focus window on the left",
            Command::FocusRight => "Focus window on the right",
        }
    }

    /// True for the window moves, false for the focus moves.
    pub fn moves_window(self) -> bool {
        matches!(self, Command::MoveLeft | Command::MoveRight)
    }

    pub fn dir(self) -> Dir {
        match self {
            Command::MoveLeft | Command::FocusLeft => Dir::Left,
            Command::MoveRight | Command::FocusRight => Dir::Right,
        }
    }

    pub fn index(self) -> usize {
        self as usize
    }

    fn pref_key(self) -> &'static str {
        match self {
            Command::MoveLeft => "shortcut.move-left",
            Command::MoveRight => "shortcut.move-right",
            Command::FocusLeft => "shortcut.focus-left",
            Command::FocusRight => "shortcut.focus-right",
        }
    }

    pub fn default_shortcut(self) -> Shortcut {
        let code = if self.dir() == Dir::Left { LEFT_ARROW } else { RIGHT_ARROW };
        let mods = if self.moves_window() { CTRL } else { CTRL | SHIFT };
        Shortcut { code, mods, ch: '\0' }
    }
}

/// A key plus modifiers. `ch` is the key's character, uppercased, for keys
/// without a name of their own (letters, digits, punctuation), as the
/// keyboard layout typed it when the shortcut was recorded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shortcut {
    code: u16,
    mods: u64,
    ch: char,
}

impl Shortcut {
    /// `mods` may carry any flags; only `MODIFIERS` are kept. `chars` is what
    /// the key types without modifiers, used for keys without a name.
    pub fn new(code: u16, mods: u64, chars: &str) -> Option<Shortcut> {
        let ch = if key_name(code).is_some() {
            '\0'
        } else {
            chars.chars().next().filter(|c| !c.is_control())?.to_uppercase().next()?
        };
        Some(Shortcut { code, mods: mods & MODIFIERS, ch })
    }

    /// Needs ⌃, ⌥ or ⌘ so it can't swallow ordinary typing; F-keys may
    /// stand alone.
    pub fn is_valid(&self) -> bool {
        self.mods & (CTRL | OPT | CMD) != 0 || is_function_key(self.code)
    }

    pub fn label(&self) -> String {
        let mut s: String = GLYPHS.iter().filter(|(bit, _)| self.mods & bit != 0).map(|&(_, g)| g).collect();
        match key_name(self.code) {
            Some(name) => s.push_str(name),
            None => s.push(self.ch),
        }
        s
    }

    fn encode(&self) -> String {
        format!("{} {}", self.label(), self.code)
    }

    fn decode(text: &str) -> Option<Shortcut> {
        let (label, code) = text.rsplit_once(' ')?;
        let code: u16 = code.parse().ok()?;
        let mut mods = 0;
        let mut rest = label;
        while let Some(&(bit, glyph)) = rest.chars().next().and_then(|c| GLYPHS.iter().find(|g| g.1 == c)) {
            mods |= bit;
            rest = &rest[glyph.len_utf8()..];
        }
        Shortcut::new(code, mods, rest).filter(Shortcut::is_valid)
    }
}

/// Names for keys that type nothing printable (macOS virtual key codes).
fn key_name(code: u16) -> Option<&'static str> {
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

fn is_function_key(code: u16) -> bool {
    key_name(code).is_some_and(|n| n.starts_with('F'))
}

thread_local! {
    static CURRENT: Cell<[Shortcut; 4]> = Cell::new(Command::ALL.map(load));
    /// Settings is recording a new shortcut: let every key through to it.
    static RECORDING: Cell<bool> = const { Cell::new(false) };
}

fn load(cmd: Command) -> Shortcut {
    prefs::shortcut(cmd.pref_key()).as_deref().and_then(Shortcut::decode).unwrap_or(cmd.default_shortcut())
}

pub fn get(cmd: Command) -> Shortcut {
    CURRENT.get()[cmd.index()]
}

/// The command already using `s`, if any.
pub fn owner(s: Shortcut) -> Option<Command> {
    Command::ALL.into_iter().find(|&c| get(c) == s)
}

/// Binds `cmd` to `s`; `None` restores the default.
pub fn set(cmd: Command, s: Option<Shortcut>) {
    let s = s.unwrap_or(cmd.default_shortcut());
    let mut all = CURRENT.get();
    all[cmd.index()] = s;
    CURRENT.set(all);
    let stored = (s != cmd.default_shortcut()).then(|| s.encode());
    prefs::set_shortcut(cmd.pref_key(), stored.as_deref());
}

/// True if `code`/`mods` is one of the shortcuts (any flags in `mods`).
pub fn uses(code: u16, mods: u64) -> bool {
    CURRENT.get().iter().any(|s| s.code == code && s.mods == mods & MODIFIERS)
}

/// The command a key press triggers. None while Settings records a shortcut.
pub fn command_for(code: i64, flags: u64) -> Option<Command> {
    if RECORDING.get() {
        return None;
    }
    let code = u16::try_from(code).ok()?;
    let mods = flags & MODIFIERS;
    Command::ALL.into_iter().find(|&c| {
        let s = get(c);
        s.code == code && s.mods == mods
    })
}

pub fn set_recording(on: bool) {
    RECORDING.set(on);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_text_round_trips() {
        let letter = Shortcut::new(40, CMD | OPT, "k").unwrap();
        let shortcuts = Command::ALL.map(Command::default_shortcut);
        for s in shortcuts.into_iter().chain([letter, Shortcut::new(111, 0, "").unwrap()]) {
            assert_eq!(Shortcut::decode(&s.encode()), Some(s), "{}", s.encode());
        }
        assert_eq!(letter.encode(), "⌥⌘K 40");
        assert_eq!(Command::FocusRight.default_shortcut().encode(), "⌃⇧→ 124");
    }

    #[test]
    fn plain_typing_keys_and_garbage_are_rejected() {
        assert_eq!(Shortcut::decode("⇧K 40"), None);
        assert_eq!(Shortcut::decode("K 40"), None);
        assert_eq!(Shortcut::decode("⌃→"), None);
        assert_eq!(Shortcut::decode(""), None);
        assert!(!Shortcut::new(49, SHIFT, " ").unwrap().is_valid());
    }
}
