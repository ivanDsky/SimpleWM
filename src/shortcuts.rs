//! The configurable shortcuts. Stored in preferences as readable text: the
//! shortcut as the platform writes it, then the key code, e.g. "⌃⇧→ 124" on
//! macOS or "Win+Shift+→ 39" on Windows. Key codes, modifier names and
//! defaults come from the platform's `keys` module.

use std::cell::Cell;

use crate::layout::{Dir, FocusDir};
use crate::platform::keys;
use crate::prefs;

/// Every modifier bit a shortcut can hold.
pub const MODIFIERS: u64 = {
    let mut all = 0;
    let mut i = 0;
    while i < keys::MODS.len() {
        all |= keys::MODS[i].0;
        i += 1;
    }
    all
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    MoveLeft,
    MoveRight,
    FocusLeft,
    FocusRight,
    FocusUp,
    FocusDown,
    OpenSettings,
}

/// What a command does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Move the focused window a slot that way.
    Move(Dir),
    /// Focus the neighbouring column's front window, or the next window in
    /// the focused window's stack.
    Focus(FocusDir),
    OpenSettings,
}

impl Command {
    pub const ALL: [Command; 7] = [
        Command::MoveLeft,
        Command::MoveRight,
        Command::FocusLeft,
        Command::FocusRight,
        Command::FocusUp,
        Command::FocusDown,
        Command::OpenSettings,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Command::MoveLeft => "Move window left",
            Command::MoveRight => "Move window right",
            Command::FocusLeft => "Focus window on the left",
            Command::FocusRight => "Focus window on the right",
            Command::FocusUp => "Focus previous window in the slot",
            Command::FocusDown => "Focus next window in the slot",
            Command::OpenSettings => "Open Settings",
        }
    }

    pub fn action(self) -> Action {
        match self {
            Command::MoveLeft => Action::Move(Dir::Left),
            Command::MoveRight => Action::Move(Dir::Right),
            Command::FocusLeft => Action::Focus(FocusDir::Left),
            Command::FocusRight => Action::Focus(FocusDir::Right),
            Command::FocusUp => Action::Focus(FocusDir::Up),
            Command::FocusDown => Action::Focus(FocusDir::Down),
            Command::OpenSettings => Action::OpenSettings,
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
            Command::FocusUp => "shortcut.focus-up",
            Command::FocusDown => "shortcut.focus-down",
            Command::OpenSettings => "shortcut.open-settings",
        }
    }

    pub fn default_shortcut(self) -> Shortcut {
        let (code, mods, ch) = keys::default_shortcut(self.action());
        Shortcut { code, mods, ch }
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
        let ch = if keys::key_name(code).is_some() {
            '\0'
        } else {
            chars.chars().next().filter(|c| !c.is_control() && !c.is_whitespace())?.to_uppercase().next()?
        };
        Some(Shortcut { code, mods: mods & MODIFIERS, ch })
    }

    /// Needs one of `keys::CHORD` (never Shift alone) so it can't swallow
    /// ordinary typing; F-keys may stand alone.
    pub fn is_valid(&self) -> bool {
        self.mods & keys::CHORD != 0 || keys::is_function_key(self.code)
    }

    pub fn label(&self) -> String {
        let mut s = String::new();
        for name in self.modifier_names() {
            s.push_str(name);
            s.push_str(keys::SEP);
        }
        s.push_str(self.key_label(&mut [0; 4]));
        s
    }

    /// Names of the held modifiers, in label order.
    pub fn modifier_names(&self) -> impl Iterator<Item = &'static str> + '_ {
        keys::MODS.iter().filter(|&&(bit, _)| self.mods & bit != 0).map(|&(_, name)| name)
    }

    /// The key's name, or the character it types (written into `buf`).
    pub fn key_label<'a>(&self, buf: &'a mut [u8; 4]) -> &'a str {
        match keys::key_name(self.code) {
            Some(name) => name,
            None => self.ch.encode_utf8(buf),
        }
    }

    fn encode(&self) -> String {
        format!("{} {}", self.label(), self.code)
    }

    fn decode(text: &str) -> Option<Shortcut> {
        let (label, code) = text.rsplit_once(' ')?;
        let code: u16 = code.parse().ok()?;
        let mut mods = 0;
        let mut rest = label;
        'modifiers: loop {
            for &(bit, name) in keys::MODS {
                if let Some(after) = rest.strip_prefix(name).and_then(|r| r.strip_prefix(keys::SEP))
                    && !after.is_empty()
                {
                    mods |= bit;
                    rest = after;
                    continue 'modifiers;
                }
            }
            break;
        }
        Shortcut::new(code, mods, rest).filter(Shortcut::is_valid)
    }
}

thread_local! {
    static CURRENT: Cell<[Shortcut; Command::ALL.len()]> = Cell::new(Command::ALL.map(load));
    /// Settings is recording a new shortcut: no command fires meanwhile.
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
#[cfg(target_os = "macos")]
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

#[cfg(windows)]
pub fn is_recording() -> bool {
    RECORDING.get()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_text_round_trips() {
        let chord = keys::CHORD & keys::MODS[0].0;
        let letter = Shortcut::new(keys::TEST_LETTER, chord, "k").unwrap();
        let f_key = Shortcut::new(keys::TEST_F_KEY, 0, "").unwrap();
        let shortcuts = Command::ALL.map(Command::default_shortcut);
        for s in shortcuts.into_iter().chain([letter, f_key]) {
            assert_eq!(Shortcut::decode(&s.encode()), Some(s), "{}", s.encode());
        }
        assert!(letter.label().ends_with('K'), "{}", letter.label());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_labels() {
        let (cmd, opt) = (keys::MODS[3].0, keys::MODS[1].0);
        assert_eq!(Shortcut::new(40, cmd | opt, "k").unwrap().encode(), "⌥⌘K 40");
        assert_eq!(Command::FocusRight.default_shortcut().encode(), "⌃⇧→ 124");
        assert_eq!(Command::FocusDown.default_shortcut().encode(), "⌃⇧↓ 125");
        assert_eq!(Command::OpenSettings.default_shortcut().encode(), "⌃⌥S 1");
    }

    #[cfg(windows)]
    #[test]
    fn windows_labels() {
        assert_eq!(Command::FocusRight.default_shortcut().encode(), "Win+Shift+→ 39");
        assert_eq!(Command::FocusUp.default_shortcut().encode(), "Win+Shift+↑ 38");
        assert_eq!(Command::MoveLeft.default_shortcut().label(), "Win+←");
        assert_eq!(Command::OpenSettings.default_shortcut().encode(), "Win+Alt+S 83");
        let plus = Shortcut::new(0xBB, keys::MODS[1].0, "=").unwrap(); // Ctrl + the =/+ key
        assert_eq!(plus.label(), "Ctrl+=");
        assert_eq!(Shortcut::decode(&plus.encode()), Some(plus));
    }

    #[test]
    fn plain_typing_keys_and_garbage_are_rejected() {
        let shift = keys::MODS.iter().find(|m| keys::CHORD & m.0 == 0).unwrap().0;
        let typed = Shortcut::new(keys::TEST_LETTER, shift, "k").unwrap();
        assert!(!typed.is_valid());
        assert_eq!(Shortcut::decode(&typed.encode()), None);
        assert_eq!(Shortcut::decode(&format!("K {}", keys::TEST_LETTER)), None);
        assert_eq!(Shortcut::decode("→"), None);
        assert_eq!(Shortcut::decode(""), None);
        assert_eq!(Shortcut::new(keys::TEST_LETTER, 0, " "), None);
    }
}
