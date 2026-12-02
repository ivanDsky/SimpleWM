//! Platform-independent slot geometry. All rects use top-left-origin global
//! coordinates (y grows downward), matching both macOS AX/CG and Win32.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub const fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self { x, y, w, h }
    }

    pub fn right(&self) -> f64 {
        self.x + self.w
    }

    pub fn center(&self) -> (f64, f64) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    pub fn contains(&self, (px, py): (f64, f64)) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }

    pub fn inset(&self, d: f64) -> Rect {
        Rect::new(self.x + d, self.y + d, self.w - 2.0 * d, self.h - 2.0 * d)
    }
}

/// One display: `frame` is the whole display, `visible` excludes menu bar / dock / taskbar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Screen {
    pub frame: Rect,
    pub visible: Rect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Left,
    Middle,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    Left,
    Right,
}

/// Which way a Focus shortcut goes: across columns (left/right) or through
/// the stack in the focused window's column (up/down).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FocusDir {
    Left,
    Right,
    Up,
    Down,
}

/// Edge tolerance (points) when deciding whether a window already sits in a slot.
const TOLERANCE: f64 = 4.0;
/// Default space between neighbouring windows and between windows and the
/// screen edge; the user picks their own in Settings.
pub const DEFAULT_GAP: f64 = 2.0;

/// Where the slots meet: left/middle and middle/right, at 1/4 and 3/4 of `area`.
fn boundaries(area: Rect) -> (f64, f64) {
    let q = (area.w / 4.0).round();
    (area.x + q, area.right() - q)
}

/// Left 1/4, middle 1/2, right 1/4 of `area`, full height, with `gap` between
/// slots and around the edges.
pub fn slot_rect(area: Rect, slot: Slot, gap: f64) -> Rect {
    let inner = area.inset(gap);
    let (b1, b2) = boundaries(area);
    let half = gap / 2.0;
    let (x, right) = match slot {
        Slot::Left => (inner.x, b1 - half),
        Slot::Middle => (b1 + half, b2 - half),
        Slot::Right => (b2 + half, inner.right()),
    };
    Rect::new(x, inner.y, right - x, inner.h)
}

/// Drop zone under the cursor: the same quarters as the slots themselves.
pub fn slot_at_x(area: Rect, x: f64) -> Slot {
    let (b1, b2) = boundaries(area);
    if x < b1 {
        Slot::Left
    } else if x >= b2 {
        Slot::Right
    } else {
        Slot::Middle
    }
}

/// Origin of a `w`×`h` window centered in `frame`, rounded once at the end so
/// a gliding (unrounded) `frame` never makes the window step back and forth.
/// Glide frames use it too, so a glide ends where `place` puts the window.
pub fn align(frame: Rect, (w, h): (f64, f64)) -> (f64, f64) {
    ((frame.x + (frame.w - w) / 2.0).round(), (frame.y + (frame.h - h) / 2.0).round())
}

/// Keeps a `w`-wide window inside the gapped area: a window wider than its
/// slot (fixed size, minimum width) rests against the screen edge instead.
pub fn clamp_x(area: Rect, x: f64, w: f64, gap: f64) -> f64 {
    let inner = area.inset(gap);
    x.min(inner.right() - w).max(inner.x)
}

/// Final origin once the app has applied its own size constraints (fixed
/// size, min width, character-cell rounding): centered in the slot, kept
/// inside the gapped area.
pub fn place(area: Rect, slot: Slot, (w, h): (f64, f64), gap: f64) -> (f64, f64) {
    let (x, y) = align(slot_rect(area, slot, gap), (w, h));
    (clamp_x(area, x, w, gap), y.max(area.inset(gap).y))
}

/// Slot a window currently occupies: the one `place` would have put it in
/// with spacing `gap`.
pub fn snapped_slot(area: Rect, frame: Rect, gap: f64) -> Option<Slot> {
    let inner = area.inset(gap);
    let near = |a: f64, b: f64| (a - b).abs() <= TOLERANCE;
    if !near(frame.y, inner.y) && !near(frame.center().1, inner.center().1) {
        return None;
    }
    [Slot::Middle, Slot::Left, Slot::Right]
        .into_iter()
        .find(|&slot| near(frame.x, place(area, slot, (frame.w, frame.h), gap).0))
}

/// How far `frame` sticks out of `bounds`, summed over all four edges.
#[cfg(any(target_os = "macos", test))]
fn overflow(frame: Rect, bounds: Rect) -> f64 {
    (bounds.x - frame.x).max(0.0)
        + (frame.right() - bounds.right()).max(0.0)
        + (bounds.y - frame.y).max(0.0)
        + (frame.y + frame.h - (bounds.y + bounds.h)).max(0.0)
}

/// Whether to resize before moving when jumping from `current` to `target`:
/// picks the order whose intermediate frame sticks out of `bounds` less, since
/// macOS clamps off-screen windows and that clamping shows as a jump.
/// (Same idea as Rectangle's and Loop's frame ordering.)
#[cfg(any(target_os = "macos", test))]
pub fn size_first(current: Rect, target: Rect, bounds: Rect, changes_screen: bool) -> bool {
    if changes_screen {
        return true;
    }
    if (current.w - target.w).abs() < 1.0 && (current.h - target.h).abs() < 1.0 {
        return false;
    }
    if overflow(current, bounds) > 1.0 {
        return true;
    }
    let sized_first = overflow(Rect::new(current.x, current.y, target.w, target.h), bounds);
    let moved_first = overflow(Rect::new(target.x, target.y, current.w, current.h), bounds);
    sized_first <= moved_first + 1.0
}

/// Index of the screen containing `point`, else the one whose center is nearest.
/// `screens` must be non-empty.
pub fn screen_at(screens: &[Screen], point: (f64, f64)) -> usize {
    if let Some(i) = screens.iter().position(|s| s.frame.contains(point)) {
        return i;
    }
    let dist = |s: &Screen| {
        let (cx, cy) = s.frame.center();
        (cx - point.0).powi(2) + (cy - point.1).powi(2)
    };
    (0..screens.len())
        .min_by(|&a, &b| dist(&screens[a]).total_cmp(&dist(&screens[b])))
        .unwrap_or(0)
}

/// Win+Arrow-style move: step one slot in `dir`, crossing to the neighbouring
/// screen at the edge. An unsnapped window goes to the edge slot in `dir`.
/// Returns (screen index, slot). `screens` must be non-empty.
pub fn step(screens: &[Screen], frame: Rect, dir: Dir, gap: f64) -> (usize, Slot) {
    let i = screen_at(screens, frame.center());
    let mut order: Vec<usize> = (0..screens.len()).collect();
    order.sort_by(|&a, &b| screens[a].frame.x.total_cmp(&screens[b].frame.x));
    let pos = order.iter().position(|&k| k == i).unwrap_or(0);

    let Some(current) = snapped_slot(screens[i].visible, frame, gap) else {
        return match dir {
            Dir::Left => (i, Slot::Left),
            Dir::Right => (i, Slot::Right),
        };
    };
    match (current, dir) {
        (Slot::Left, Dir::Right) | (Slot::Right, Dir::Left) => (i, Slot::Middle),
        (Slot::Middle, Dir::Right) => (i, Slot::Right),
        (Slot::Middle, Dir::Left) => (i, Slot::Left),
        (Slot::Right, Dir::Right) => match order.get(pos + 1) {
            Some(&next) => (next, Slot::Left),
            None => (i, Slot::Right),
        },
        (Slot::Left, Dir::Left) => match pos.checked_sub(1).map(|p| order[p]) {
            Some(prev) => (prev, Slot::Right),
            None => (i, Slot::Left),
        },
    }
}

/// The window a Focus shortcut moves to. `wins` holds each window's centre x
/// and id, front to back. Windows whose centres line up form a column: a slot
/// and the windows stacked in it.
///
/// - Left/Right go to the neighbouring column, across displays, and pick its
///   frontmost window, so a stack keeps the window last used on top. In the
///   outermost column they step through its stack instead, like Down.
/// - Up/Down step through the focused window's column in id order, wrapping.
/// - Nothing focused: Left/Right start from the far edge; Up/Down do nothing.
pub fn focus_target<Id: Copy + Ord>(wins: &[(f64, Id)], focused: Option<Id>, dir: FocusDir) -> Option<Id> {
    // Column of each window: sorted by x, a new column starts once a centre
    // is more than TOLERANCE right of the column's first one.
    let mut by_x: Vec<usize> = (0..wins.len()).collect();
    by_x.sort_by(|&a, &b| wins[a].0.total_cmp(&wins[b].0));
    let mut column = vec![0; wins.len()];
    let (mut count, mut first_x) = (0, f64::NEG_INFINITY);
    for &i in &by_x {
        if count == 0 || wins[i].0 - first_x > TOLERANCE {
            count += 1;
            first_x = wins[i].0;
        }
        column[i] = count - 1;
    }
    let front = |c: usize| (0..wins.len()).find(|&i| column[i] == c).map(|i| wins[i].1);

    let Some(f) = focused.and_then(|id| wins.iter().position(|w| w.1 == id)) else {
        return match dir {
            FocusDir::Right if count > 0 => front(0),
            FocusDir::Left if count > 0 => front(count - 1),
            _ => None,
        };
    };
    let here = column[f];
    let cycle = |forward: bool| {
        let mut stack: Vec<Id> = (0..wins.len()).filter(|&i| column[i] == here).map(|i| wins[i].1).collect();
        stack.sort();
        let n = stack.len();
        let pos = stack.iter().position(|&id| id == wins[f].1)?;
        (n > 1).then(|| stack[if forward { (pos + 1) % n } else { (pos + n - 1) % n }])
    };
    match dir {
        FocusDir::Left if here > 0 => front(here - 1),
        FocusDir::Right if here + 1 < count => front(here + 1),
        FocusDir::Up => cycle(false),
        FocusDir::Left | FocusDir::Right | FocusDir::Down => cycle(true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect::new(0.0, 25.0, 1440.0, 875.0);
    const G: f64 = DEFAULT_GAP;

    fn screen(x: f64) -> Screen {
        Screen {
            frame: Rect::new(x, 0.0, 1440.0, 900.0),
            visible: Rect::new(x, 25.0, 1440.0, 875.0),
        }
    }

    #[test]
    fn slots_tile_the_area_with_gaps() {
        let l = slot_rect(AREA, Slot::Left, G);
        let m = slot_rect(AREA, Slot::Middle, G);
        let r = slot_rect(AREA, Slot::Right, G);
        assert_eq!(l, Rect::new(2.0, 27.0, 357.0, 871.0));
        assert_eq!(m, Rect::new(361.0, 27.0, 718.0, 871.0));
        assert_eq!(r, Rect::new(1081.0, 27.0, 357.0, 871.0));
        assert_eq!(m.x - l.right(), G);
        assert_eq!(r.x - m.right(), G);
    }

    #[test]
    fn wider_gap_spaces_slots_evenly_and_still_detects_them() {
        let g = 12.0;
        let l = slot_rect(AREA, Slot::Left, g);
        let m = slot_rect(AREA, Slot::Middle, g);
        let r = slot_rect(AREA, Slot::Right, g);
        assert_eq!((l.x, l.y), (12.0, 37.0));
        assert_eq!((m.x - l.right(), r.x - m.right(), AREA.right() - r.right()), (g, g, g));
        assert_eq!(snapped_slot(AREA, m, g), Some(Slot::Middle));
        // A side window laid out with the old spacing no longer counts as
        // snapped (the middle one does: it is still centered).
        assert_eq!(snapped_slot(AREA, slot_rect(AREA, Slot::Left, G), g), None);
    }

    #[test]
    fn drop_zones_match_slots() {
        assert_eq!(slot_at_x(AREA, 359.0), Slot::Left);
        assert_eq!(slot_at_x(AREA, 360.0), Slot::Middle);
        assert_eq!(slot_at_x(AREA, 1079.0), Slot::Middle);
        assert_eq!(slot_at_x(AREA, 1080.0), Slot::Right);
    }

    #[test]
    fn wide_window_in_right_slot_hugs_right_edge_and_is_detected() {
        // App refuses to go narrower than 500pt.
        let (x, y) = place(AREA, Slot::Right, (500.0, 871.0), G);
        assert_eq!((x, y), (938.0, 27.0));
        let frame = Rect::new(x, y, 500.0, 871.0);
        assert_eq!(snapped_slot(AREA, frame, G), Some(Slot::Right));
    }

    #[test]
    fn cell_rounded_terminal_in_middle_is_detected() {
        let (x, y) = place(AREA, Slot::Middle, (713.0, 866.0), G);
        assert_eq!(snapped_slot(AREA, Rect::new(x, y, 713.0, 866.0), G), Some(Slot::Middle));
    }

    #[test]
    fn fixed_size_window_is_centered_and_detected() {
        let (x, y) = place(AREA, Slot::Middle, (520.0, 400.0), G);
        assert_eq!((x, y), (460.0, 263.0));
        assert_eq!(snapped_slot(AREA, Rect::new(x, y, 520.0, 400.0), G), Some(Slot::Middle));
        // Wider than the side slot: rests against the screen edge.
        let (x, y) = place(AREA, Slot::Left, (520.0, 400.0), G);
        assert_eq!((x, y), (2.0, 263.0));
        assert_eq!(snapped_slot(AREA, Rect::new(x, y, 520.0, 400.0), G), Some(Slot::Left));
    }

    #[test]
    fn narrow_fixed_size_window_is_centered_in_side_slots_and_detected() {
        let (x, y) = place(AREA, Slot::Left, (300.0, 400.0), G);
        assert_eq!((x, y), (31.0, 263.0));
        assert_eq!(snapped_slot(AREA, Rect::new(x, y, 300.0, 400.0), G), Some(Slot::Left));
        let (x, y) = place(AREA, Slot::Right, (300.0, 400.0), G);
        assert_eq!((x, y), (1110.0, 263.0));
        assert_eq!(snapped_slot(AREA, Rect::new(x, y, 300.0, 400.0), G), Some(Slot::Right));
    }

    #[test]
    fn free_floating_window_is_not_snapped() {
        assert_eq!(snapped_slot(AREA, Rect::new(200.0, 120.0, 800.0, 600.0), G), None);
    }

    #[test]
    fn step_walks_slots_on_one_screen() {
        let s = [screen(0.0)];
        let left = slot_rect(s[0].visible, Slot::Left, G);
        let mid = slot_rect(s[0].visible, Slot::Middle, G);
        assert_eq!(step(&s, left, Dir::Right, G), (0, Slot::Middle));
        assert_eq!(step(&s, mid, Dir::Right, G), (0, Slot::Right));
        assert_eq!(step(&s, mid, Dir::Left, G), (0, Slot::Left));
        assert_eq!(step(&s, left, Dir::Left, G), (0, Slot::Left));
    }

    #[test]
    fn unsnapped_window_jumps_to_edge_slot() {
        let s = [screen(0.0)];
        let floating = Rect::new(200.0, 120.0, 800.0, 600.0);
        assert_eq!(step(&s, floating, Dir::Right, G), (0, Slot::Right));
        assert_eq!(step(&s, floating, Dir::Left, G), (0, Slot::Left));
    }

    #[test]
    fn step_crosses_screens_by_x_order() {
        // Listed out of x order on purpose: index 0 is the right-hand display.
        let s = [screen(1440.0), screen(0.0)];
        let right_on_left_display = slot_rect(s[1].visible, Slot::Right, G);
        assert_eq!(step(&s, right_on_left_display, Dir::Right, G), (0, Slot::Left));
        let left_on_right_display = slot_rect(s[0].visible, Slot::Left, G);
        assert_eq!(step(&s, left_on_right_display, Dir::Left, G), (1, Slot::Right));
        let right_on_right_display = slot_rect(s[0].visible, Slot::Right, G);
        assert_eq!(step(&s, right_on_right_display, Dir::Right, G), (0, Slot::Right));
    }

    #[test]
    fn wide_window_going_right_shrinks_before_moving() {
        // Moving a 720pt middle window to the right slot first would push it 360pt off screen.
        let mid = slot_rect(AREA, Slot::Middle, G);
        let right = slot_rect(AREA, Slot::Right, G);
        assert!(size_first(mid, right, AREA, false));
    }

    #[test]
    fn narrow_window_growing_near_right_edge_moves_before_resizing() {
        // Growing the right-slot window in place would overflow the right edge.
        let right = slot_rect(AREA, Slot::Right, G);
        let mid = slot_rect(AREA, Slot::Middle, G);
        assert!(!size_first(right, mid, AREA, false));
    }

    // Focus: left column x=180 (ids 1, 2), middle x=720 (ids 3, 4, 5; 5 in
    // front), right x=1260 (id 6). Listed front to back.
    const WINS: [(f64, u32); 6] = [(720.0, 5), (1260.0, 6), (180.0, 2), (720.0, 3), (721.5, 4), (180.0, 1)];

    #[test]
    fn left_right_land_on_the_front_window_of_a_stack() {
        assert_eq!(focus_target(&WINS, Some(6), FocusDir::Left), Some(5));
        assert_eq!(focus_target(&WINS, Some(2), FocusDir::Right), Some(5));
        assert_eq!(focus_target(&WINS, Some(3), FocusDir::Left), Some(2));
        assert_eq!(focus_target(&WINS, Some(4), FocusDir::Right), Some(6));
    }

    #[test]
    fn up_down_cycle_within_the_column() {
        assert_eq!(focus_target(&WINS, Some(3), FocusDir::Down), Some(4));
        assert_eq!(focus_target(&WINS, Some(5), FocusDir::Down), Some(3));
        assert_eq!(focus_target(&WINS, Some(3), FocusDir::Up), Some(5));
        assert_eq!(focus_target(&WINS, Some(6), FocusDir::Down), None);
    }

    #[test]
    fn outer_columns_step_through_their_own_stack() {
        assert_eq!(focus_target(&WINS, Some(1), FocusDir::Left), Some(2));
        assert_eq!(focus_target(&WINS, Some(2), FocusDir::Left), Some(1));
        assert_eq!(focus_target(&WINS, Some(6), FocusDir::Right), None);
    }

    #[test]
    fn nothing_focused_starts_from_the_far_edge() {
        assert_eq!(focus_target(&WINS, None, FocusDir::Right), Some(2));
        assert_eq!(focus_target(&WINS, Some(99), FocusDir::Left), Some(6));
        assert_eq!(focus_target(&WINS, None, FocusDir::Up), None);
        assert_eq!(focus_target::<u32>(&[], None, FocusDir::Right), None);
    }
}
