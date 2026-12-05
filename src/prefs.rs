//! User preferences, stored as readable strings in the platform's store
//! (NSUserDefaults on macOS, the registry on Windows).

use crate::layout;
use crate::motion::Glide;
use crate::platform::store;

const GLIDE: &str = "glide";
const PREVIEW: &str = "preview";
#[cfg(target_os = "macos")]
const HAPTICS: &str = "haptics";
const HIGHLIGHT: &str = "highlight-focus";
#[cfg(windows)]
const HIDE_TITLES: &str = "hide-title-bars";
const GAP: &str = "gap";
/// Widest window spacing Settings offers, in points.
pub const MAX_GAP: f64 = 24.0;

/// Look of the drop preview while dragging.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewStyle {
    /// Tinted panel with a border; blurred behind on macOS (default).
    Glass,
    /// Border only.
    Outline,
    /// Flat fill.
    Solid,
}

impl PreviewStyle {
    pub const ALL: [PreviewStyle; 3] = [PreviewStyle::Glass, PreviewStyle::Outline, PreviewStyle::Solid];

    fn key(self) -> &'static str {
        match self {
            PreviewStyle::Glass => "glass",
            PreviewStyle::Outline => "outline",
            PreviewStyle::Solid => "solid",
        }
    }
}

/// Window spacing in points.
pub fn gap() -> f64 {
    store::get(GAP)
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|g| g.is_finite())
        .map_or(layout::DEFAULT_GAP, |g| g.clamp(0.0, MAX_GAP))
}

pub fn set_gap(g: f64) {
    store::set(GAP, &format!("{g}"));
}

/// A shortcut as stored by `shortcuts`; None means the default.
pub fn shortcut(key: &str) -> Option<String> {
    store::get(key)
}

pub fn set_shortcut(key: &str, value: Option<&str>) {
    match value {
        Some(v) => store::set(key, v),
        None => store::remove(key),
    }
}

pub fn glide() -> Glide {
    Glide::from_key(store::get(GLIDE).as_deref())
}

pub fn set_glide(g: Glide) {
    store::set(GLIDE, g.key());
}

pub fn preview_style() -> PreviewStyle {
    let key = store::get(PREVIEW);
    PreviewStyle::ALL.into_iter().find(|s| Some(s.key()) == key.as_deref()).unwrap_or(PreviewStyle::Glass)
}

pub fn set_preview_style(s: PreviewStyle) {
    store::set(PREVIEW, s.key());
}

/// Trackpad tick while dragging (Force Touch trackpads, macOS only).
#[cfg(target_os = "macos")]
pub fn haptics() -> bool {
    store::get(HAPTICS).as_deref() != Some("off")
}

#[cfg(target_os = "macos")]
pub fn set_haptics(on: bool) {
    store::set(HAPTICS, if on { "on" } else { "off" });
}

/// Ring flash around the window a Focus shortcut switches to.
pub fn highlight_focus() -> bool {
    store::get(HIGHLIGHT).as_deref() != Some("off")
}

pub fn set_highlight_focus(on: bool) {
    store::set(HIGHLIGHT, if on { "on" } else { "off" });
}

#[cfg(windows)]
thread_local! {
    /// Read on every window frame lookup, so kept in memory.
    static HIDE_TITLES_ON: std::cell::Cell<bool> = std::cell::Cell::new(store::get(HIDE_TITLES).as_deref() == Some("on"));
}

/// Snapped windows put their title bar just above the slot (Windows only).
#[cfg(windows)]
pub fn hide_title_bars() -> bool {
    HIDE_TITLES_ON.get()
}

#[cfg(windows)]
pub fn set_hide_title_bars(on: bool) {
    HIDE_TITLES_ON.set(on);
    store::set(HIDE_TITLES, if on { "on" } else { "off" });
}
