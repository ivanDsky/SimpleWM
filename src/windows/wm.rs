//! What the shortcuts do: move the foreground window a slot left/right,
//! focus the neighbouring window, or open Settings; plus re-tiling after a
//! spacing change.

use super::window::Window;
use super::{animate, flash, screens, settings};
use crate::layout::{self, Dir, Rect};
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

/// Moves every window sitting in a slot laid out with `old_gap` (points)
/// into the same slot with the current spacing. Others stay put.
pub fn retile(old_gap: f64) {
    let all = screens::all();
    if all.is_empty() {
        return;
    }
    for win in arrangeable() {
        if win.is_maximized() {
            continue;
        }
        let Some(frame) = frame_of(win) else { continue };
        let area = all[layout::screen_at(&all, frame.center())].visible;
        if let Some(slot) = layout::snapped_slot(area, frame, screens::px(old_gap, area)) {
            animate::snap(win, area, slot, true);
        }
    }
}

/// Focuses the nearest window left/right of the foreground one, across
/// monitors. Windows are ordered by centre x, then by id, so presses walk
/// through windows stacked in one slot before moving on to the next slot.
fn focus_neighbor(dir: Dir) {
    let key = |w: Window| frame_of(w).map(|f| (f.center().0, w.id()));
    let cmp = |a: &(f64, usize), b: &(f64, usize)| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1));

    let wins: Vec<(f64, usize)> = arrangeable().into_iter().filter_map(key).collect();
    let focused = Window::foreground().and_then(|w| wins.iter().copied().find(|k| k.1 == w.id()));
    // Nothing arrangeable focused (e.g. the desktop): start from the far edge.
    let origin = focused.unwrap_or(match dir {
        Dir::Right => (f64::NEG_INFINITY, 0),
        Dir::Left => (f64::INFINITY, usize::MAX),
    });
    let next = wins.into_iter().filter(|k| match dir {
        Dir::Right => cmp(k, &origin).is_gt(),
        Dir::Left => cmp(k, &origin).is_lt(),
    });
    let next = match dir {
        Dir::Right => next.min_by(cmp),
        Dir::Left => next.max_by(cmp),
    };
    if let Some((_, id)) = next {
        let win = Window(id as _);
        if win.focus()
            && prefs::highlight_focus()
            && let Some(frame) = frame_of(win)
        {
            flash::show(frame, !win.is_maximized());
        }
    }
}
