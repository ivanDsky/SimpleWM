//! What the shortcuts do: move the foreground window a slot left/right,
//! move focus across slots or through a stack, or open Settings; plus re-tiling after a
//! spacing change.

use super::window::Window;
use super::{animate, flash, screens, settings};
use crate::layout::{self, Dir, FocusDir, Rect};
use crate::prefs;
use crate::shortcuts::{Action, Command};

pub fn run(cmd: Command) {
    match cmd.action() {
        Action::Move(dir) => move_focused(dir),
        Action::Focus(dir) => focus_neighbor(dir),
        Action::OpenSettings => settings::show(),
    }
}

/// Where `w` is, or where it is headed mid-glide.
fn frame_of(w: Window) -> Option<Rect> {
    animate::target_of(w).or_else(|| w.frame())
}

fn move_focused(dir: Dir) {
    let Some(win) = Window::foreground().filter(|w| w.is_standard()) else { return };
    let Some(frame) = frame_of(win) else { return };
    let all = screens::all();
    if all.is_empty() {
        return;
    }
    // Monitors can differ in scale; the gap of the window's current one
    // decides which slot it sits in.
    let here = all[layout::screen_at(&all, frame.center())].visible;
    let (i, slot) = layout::step(&all, frame, dir, screens::gap(here));
    animate::snap(win, all[i].visible, slot, true);
}

/// Arrangeable windows on this desktop, front to back.
fn arrangeable() -> Vec<Window> {
    Window::all().into_iter().filter(|w| w.is_standard() && !w.is_minimized()).collect()
}

/// Every window sitting in a slot laid out with `gap` (points), with that
/// slot's monitor work area.
fn snapped(gap: f64) -> Vec<(Window, Rect, layout::Slot)> {
    let all = screens::all();
    if all.is_empty() {
        return Vec::new();
    }
    arrangeable()
        .into_iter()
        .filter(|w| !w.is_maximized())
        .filter_map(|win| {
            let frame = frame_of(win)?;
            let area = all[layout::screen_at(&all, frame.center())].visible;
            layout::snapped_slot(area, frame, screens::px(gap, area)).map(|slot| (win, area, slot))
        })
        .collect()
}

/// Moves every window sitting in a slot laid out with `old_gap` (points)
/// into the same slot with the current spacing. Others stay put.
pub fn retile(old_gap: f64) {
    for (win, area, slot) in snapped(old_gap) {
        animate::snap(win, area, slot, true);
    }
}

/// Turns "Hide title bars" on or off and re-places the snapped windows, so
/// their title bars move above the slot or back into it.
pub fn set_hide_title_bars(on: bool) {
    let wins = snapped(prefs::gap());
    prefs::set_hide_title_bars(on);
    for (win, area, slot) in wins {
        animate::snap(win, area, slot, true);
    }
}

/// Focuses the window `dir` leads to (see `layout::focus_target`) and flashes
/// a ring around it.
fn focus_neighbor(dir: FocusDir) {
    let wins: Vec<(f64, usize)> =
        arrangeable().into_iter().filter_map(|w| frame_of(w).map(|f| (f.center().0, w.id()))).collect();
    let focused = Window::foreground().map(|w| w.id());
    if let Some(id) = layout::focus_target(&wins, focused, dir) {
        let win = Window(id as _);
        if win.focus()
            && prefs::highlight_focus()
            && let Some(frame) = frame_of(win)
        {
            flash::show(frame, !win.is_maximized());
        }
    }
}
