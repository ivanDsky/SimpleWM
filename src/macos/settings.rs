//! Settings window: toolbar tabs (General, Permissions, Shortcuts, Animation).
//! Status on each tab updates live while the window is open, and tabs that
//! need action get an attention dot.

use std::cell::{Cell, OnceCell, RefCell};
use std::ptr::{self, NonNull};

use block2::{RcBlock, StackBlock};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Sel};
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAnimatablePropertyContainer, NSAnimationContext, NSApplication, NSBeep, NSBezelStyle, NSButton, NSColor,
    NSControlStateValueOff, NSControlStateValueOn, NSEvent, NSEventMask, NSEventModifierFlags, NSFont, NSImage,
    NSItemBadge, NSLayoutAttribute, NSLayoutConstraintOrientation, NSMenuItem, NSResponder, NSScreen,
    NSSegmentDistribution, NSSegmentSwitchTracking, NSSegmentedControl, NSSlider, NSStackView, NSSwitch, NSTabView,
    NSTabViewController, NSTabViewControllerTabStyle, NSTabViewItem, NSTextField, NSUserInterfaceLayoutOrientation,
    NSView, NSViewController, NSWindow, NSWindowStyleMask, NSWindowToolbarStyle, NSWorkspace,
};
use objc2_foundation::{NSArray, NSEdgeInsets, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString, NSURL};
use objc2_quartz_core::CAMediaTimingFunction;

use super::{animate, ax, hotkeys, store, tap, timer};
use crate::layout::{self, FocusDir, Rect, Slot};
use crate::motion::Glide;
use crate::prefs::{self, PreviewStyle};
use crate::shortcuts::{self, Action, Command, Shortcut};

const ACCESSIBILITY_URL: &str = "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility";
const KEYBOARD_URL: &str = "x-apple.systempreferences:com.apple.Keyboard-Settings.extension";
const DISPLAY_URL: &str = "x-apple.systempreferences:com.apple.preference.universalaccess?Seeing_Display";

/// Page width and the inner width rows stretch to.
const WIDTH: f64 = 520.0;
const PAD: f64 = 20.0;
const CONTENT_W: f64 = WIDTH - 2.0 * PAD;
/// Wrap width for row descriptions, leaving room for the control on the right.
const TEXT_W: f64 = 330.0;
const REFRESH_SECS: f64 = 1.0;
/// Width of a shortcut recorder button.
const RECORDER_W: f64 = 110.0;
/// Virtual key code of Esc, which cancels recording a shortcut.
const ESCAPE: u16 = 53;

const GENERAL: isize = 0;
const PERMISSIONS: isize = 1;
const SHORTCUTS: isize = 2;
/// Toolbar labels, in tab order.
const TABS: [&str; 4] = ["General", "Permissions", "Shortcuts", "Animation"];

/// Demo screen size and the order the demo window visits slots.
const DEMO: NSSize = NSSize::new(240.0, 120.0);
const DEMO_PATH: [Slot; 4] = [Slot::Left, Slot::Middle, Slot::Right, Slot::Middle];

const GLIDES: [Glide; 5] = Glide::ALL;
const PREVIEWS: [PreviewStyle; 3] = PreviewStyle::ALL;

define_class!(
    // SAFETY: NSObject has no subclassing requirements and Handler has no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "SimpleWMSettingsHandler"]
    struct Handler;

    impl Handler {
        #[unsafe(method(openSettings:))]
        fn open_settings(&self, _sender: Option<&AnyObject>) {
            show(MainThreadMarker::from(self));
        }

        #[unsafe(method(showPermissions:))]
        fn show_permissions(&self, _sender: Option<&AnyObject>) {
            select(PERMISSIONS);
        }

        #[unsafe(method(showShortcuts:))]
        fn show_shortcuts(&self, _sender: Option<&AnyObject>) {
            select(SHORTCUTS);
        }

        #[unsafe(method(openAccessibility:))]
        fn open_accessibility(&self, _sender: Option<&AnyObject>) {
            // The prompt also adds SimpleWM to the list, so there is a switch to turn on.
            ax::is_trusted(true);
            open_url(ACCESSIBILITY_URL);
        }

        #[unsafe(method(openKeyboard:))]
        fn open_keyboard(&self, _sender: Option<&AnyObject>) {
            open_url(KEYBOARD_URL);
        }

        #[unsafe(method(openDisplay:))]
        fn open_display(&self, _sender: Option<&AnyObject>) {
            open_url(DISPLAY_URL);
        }

        #[unsafe(method(turnOffSpaceKeys:))]
        fn turn_off_space_keys(&self, _sender: Option<&AnyObject>) {
            if !hotkeys::disable() {
                eprintln!("SimpleWM: could not turn off the Mission Control shortcuts.");
            }
            refresh();
        }

        #[unsafe(method(loginChanged:))]
        fn login_changed(&self, _sender: Option<&AnyObject>) {
            let on = with_ui(|u| u.login.state() == NSControlStateValueOn).unwrap_or(false);
            if let Err(e) = store::set_launch_at_login(on) {
                eprintln!("SimpleWM: could not change launch at login: {e}");
            }
            refresh();
        }

        #[unsafe(method(glideChanged:))]
        fn glide_changed(&self, _sender: Option<&AnyObject>) {
            let picked = with_ui(|u| GLIDES.get(u.glide.selectedSegment() as usize).copied()).flatten();
            if let Some(g) = picked {
                prefs::set_glide(g);
                refresh();
                play_demo();
            }
        }

        #[unsafe(method(previewChanged:))]
        fn preview_changed(&self, _sender: Option<&AnyObject>) {
            let picked = with_ui(|u| PREVIEWS.get(u.preview.selectedSegment() as usize).copied()).flatten();
            if let Some(s) = picked {
                prefs::set_preview_style(s);
            }
        }

        #[unsafe(method(hapticsChanged:))]
        fn haptics_changed(&self, _sender: Option<&AnyObject>) {
            if let Some(on) = with_ui(|u| u.haptics.state() == NSControlStateValueOn) {
                prefs::set_haptics(on);
            }
        }

        #[unsafe(method(highlightChanged:))]
        fn highlight_changed(&self, _sender: Option<&AnyObject>) {
            if let Some(on) = with_ui(|u| u.highlight.state() == NSControlStateValueOn) {
                prefs::set_highlight_focus(on);
            }
        }

        #[unsafe(method(replayDemo:))]
        fn replay_demo(&self, _sender: Option<&AnyObject>) {
            play_demo();
        }

        #[unsafe(method(gapChanged:))]
        fn gap_changed(&self, _sender: Option<&AnyObject>) {
            let Some(new) = with_ui(|u| u.gap_slider.doubleValue().round()) else { return };
            let old = prefs::gap();
            if new == old {
                return;
            }
            prefs::set_gap(new);
            refresh();
            tap::retile(old, MainThreadMarker::from(self));
        }

        #[unsafe(method(recordShortcut:))]
        fn record_shortcut(&self, sender: Option<&NSButton>) {
            if let Some(cmd) = sender.and_then(command_of) {
                record(cmd);
            }
        }

        #[unsafe(method(resetShortcut:))]
        fn reset_shortcut(&self, sender: Option<&NSButton>) {
            if let Some(cmd) = sender.and_then(command_of) {
                stop_recording();
                shortcuts::set(cmd, None);
                refresh();
            }
        }

        #[unsafe(method(quit:))]
        fn quit(&self, _sender: Option<&AnyObject>) {
            NSApplication::sharedApplication(MainThreadMarker::from(self)).terminate(None);
        }
    }

    unsafe impl NSObjectProtocol for Handler {}
);

impl Handler {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(());
        unsafe { msg_send![super(this), init] }
    }
}

define_class!(
    // SAFETY: NSTabViewController has no subclassing requirements and Tabs has no Drop.
    #[unsafe(super(NSTabViewController, NSViewController, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "SimpleWMSettingsTabs"]
    struct Tabs;

    impl Tabs {
        /// AppKit resizes the window on a tab switch with its top edge fixed,
        /// so it only ever grows downward. Resizing around the vertical center
        /// first leaves it nothing to resize.
        #[unsafe(method(tabView:willSelectTabViewItem:))]
        fn will_select(&self, tab_view: &NSTabView, item: Option<&NSTabViewItem>) {
            if let Some(page) = item.and_then(|i| i.viewController(self.mtm())) {
                let size = page.view().fittingSize();
                page.setPreferredContentSize(size);
                page.view().setFrameSize(size);
                if let Some(window) = self.view().window() {
                    resize_centered(&window, size);
                }
                self.setPreferredContentSize(size);
            }
            unsafe { msg_send![super(self), tabView: tab_view, willSelectTabViewItem: item] }
        }
    }

    unsafe impl NSObjectProtocol for Tabs {}
);

impl Tabs {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(());
        unsafe { msg_send![super(this), init] }
    }
}

/// The shortcut being recorded and the key monitor recording it.
struct Recording {
    cmd: Command,
    monitor: Retained<AnyObject>,
    _block: RcBlock<dyn Fn(NonNull<NSEvent>) -> *mut NSEvent>,
}

/// Controls whose content changes after the window is built.
struct Ui {
    window: Retained<NSWindow>,
    tabs: Retained<Tabs>,
    pages: Vec<Retained<NSViewController>>,
    // General
    acc_status: Retained<NSTextField>,
    acc_fix: Retained<NSButton>,
    keys_status: Retained<NSTextField>,
    keys_fix: Retained<NSButton>,
    login: Retained<NSSwitch>,
    gap_slider: Retained<NSSlider>,
    gap_val: Retained<NSTextField>,
    // Permissions
    perm_pill: Retained<NSTextField>,
    perm_steps: Retained<NSStackView>,
    perm_done: Retained<NSStackView>,
    // Shortcuts
    conf_pill: Retained<NSTextField>,
    conf_text: Retained<NSTextField>,
    conf_steps: Retained<NSStackView>,
    conf_done: Retained<NSStackView>,
    /// Recorder and reset buttons, in `Command::ALL` order.
    recorders: Vec<Retained<NSButton>>,
    resets: Vec<Retained<NSButton>>,
    // Animation
    glide: Retained<NSSegmentedControl>,
    glide_val: Retained<NSTextField>,
    preview: Retained<NSSegmentedControl>,
    haptics: Retained<NSSwitch>,
    highlight: Retained<NSSwitch>,
    rm_warn: Retained<NSTextField>,
    rm_foot: Retained<NSStackView>,
    demo_win: Retained<NSView>,
    demo_step: Cell<usize>,
}

thread_local! {
    static HANDLER: OnceCell<Retained<Handler>> = const { OnceCell::new() };
    static UI: RefCell<Option<Ui>> = const { RefCell::new(None) };
    static POLLING: Cell<bool> = const { Cell::new(false) };
    static RECORDING: RefCell<Option<Recording>> = const { RefCell::new(None) };
}

fn handler(mtm: MainThreadMarker) -> Retained<Handler> {
    HANDLER.with(|h| h.get_or_init(|| Handler::new(mtm)).clone())
}

fn with_ui<R>(f: impl FnOnce(&Ui) -> R) -> Option<R> {
    UI.with_borrow(|u| u.as_ref().map(f))
}

/// "Settings…" (⌘,) for the status-item menu.
pub fn menu_item(mtm: MainThreadMarker) -> Retained<NSMenuItem> {
    let item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            mtm.alloc(),
            &NSString::from_str("Settings…"),
            Some(sel!(openSettings:)),
            &NSString::from_str(","),
        )
    };
    let target = handler(mtm);
    // Menu targets are weak; HANDLER keeps it alive.
    unsafe { item.setTarget(Some(&target)) };
    item
}

/// Opens the window (building it on first use) on the tab that needs
/// attention, if any, and brings SimpleWM forward.
pub fn show(mtm: MainThreadMarker) {
    let first = UI.with_borrow(|u| u.is_none());
    if first {
        let ui = build(mtm);
        UI.set(Some(ui));
    }
    refresh();
    if !ax::is_trusted(false) {
        select(PERMISSIONS);
    } else if hotkeys::conflict() {
        select(SHORTCUTS);
    }
    with_ui(|u| {
        if first {
            // `center()` puts windows a third from the top; center exactly.
            if let Some(screen) = NSScreen::mainScreen(mtm) {
                let area = screen.visibleFrame();
                let size = u.window.frame().size;
                let origin = NSPoint::new(
                    (area.origin.x + (area.size.width - size.width) / 2.0).round(),
                    (area.origin.y + (area.size.height - size.height) / 2.0).round(),
                );
                u.window.setFrameOrigin(origin);
            } else {
                u.window.center();
            }
        }
        #[allow(deprecated)] // `activate()` is macOS 14+.
        NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
        u.window.makeKeyAndOrderFront(None);
    });
    if !POLLING.replace(true) {
        schedule_refresh();
    }
}

/// Re-checks permissions and shortcuts every second while the window is open.
fn schedule_refresh() {
    timer::run_later(REFRESH_SECS, || {
        let open = with_ui(|u| u.window.isVisible() || u.window.isMiniaturized()).unwrap_or(false);
        if open {
            refresh();
            schedule_refresh();
        } else {
            POLLING.set(false);
            stop_recording();
        }
    });
}

fn select(tab: isize) {
    with_ui(|u| u.tabs.setSelectedTabViewItemIndex(tab));
    fit_window();
}

fn refresh() {
    let trusted = ax::is_trusted(false);
    let conflict = hotkeys::conflict();
    let reduce = animate::reduce_motion();
    let login = store::launch_at_login();
    let glide = prefs::glide();
    let gap = prefs::gap();
    // Recording only while the window has the keyboard; elsewhere the keys
    // would never reach it and the shortcuts would stay switched off.
    if !with_ui(|u| u.window.isKeyWindow()).unwrap_or(false) {
        stop_recording();
    }
    let recording = RECORDING.with_borrow(|r| r.as_ref().map(|r| r.cmd));
    with_ui(|u| {
        status(&u.acc_status, trusted, "Granted", "Not granted");
        u.acc_fix.setHidden(trusted);
        status(&u.keys_status, !conflict, "Free", "Taken by Mission Control");
        u.keys_fix.setHidden(!conflict);
        u.login.setState(if login { NSControlStateValueOn } else { NSControlStateValueOff });
        u.gap_slider.setDoubleValue(gap);
        u.gap_val.setStringValue(&NSString::from_str(&format!("{gap:.0} pt")));

        status(&u.perm_pill, trusted, "Granted", "Not granted");
        u.perm_steps.setHidden(trusted);
        u.perm_done.setHidden(!trusted);

        status(&u.conf_pill, !conflict, "No conflict", "Conflict");
        u.conf_text.setStringValue(&NSString::from_str(if conflict {
            "Has shortcuts on keys SimpleWM uses. macOS takes them before SimpleWM."
        } else {
            "Uses none of SimpleWM's shortcuts. All of them reach SimpleWM."
        }));
        u.conf_steps.setHidden(!conflict);
        u.conf_done.setHidden(conflict);

        for (cmd, (rec, reset)) in Command::ALL.into_iter().zip(u.recorders.iter().zip(&u.resets)) {
            let s = shortcuts::get(cmd);
            let title = if recording == Some(cmd) { "Press keys…".to_string() } else { s.label() };
            rec.setTitle(&NSString::from_str(&title));
            reset.setHidden(s == cmd.default_shortcut());
        }

        u.glide_val.setStringValue(&NSString::from_str(&match glide.secs() {
            Some(s) => format!("{s:.2} s"),
            None => "Instant".into(),
        }));
        u.rm_warn.setHidden(!reduce);
        u.rm_foot.setHidden(reduce);

        badge(&u.window, TABS[PERMISSIONS as usize], !trusted);
        badge(&u.window, TABS[SHORTCUTS as usize], conflict);
    });
    fit_window();
}

fn status(label: &NSTextField, ok: bool, good: &str, bad: &str) {
    label.setStringValue(&NSString::from_str(&format!("● {}", if ok { good } else { bad })));
    let color = if ok { NSColor::systemGreenColor() } else { NSColor::systemOrangeColor() };
    label.setTextColor(Some(&color));
}

/// Attention dot on a toolbar tab (macOS 14+; skipped on older systems).
fn badge(window: &NSWindow, label: &str, on: bool) {
    let Some(toolbar) = window.toolbar() else { return };
    for item in toolbar.items() {
        if item.label().to_string() == label && item.respondsToSelector(sel!(setBadge:)) {
            let dot = on.then(NSItemBadge::indicatorBadge);
            item.setBadge(dot.as_deref());
        }
    }
}

/// Sizes every page to its content and resizes the window around its vertical
/// center when the visible page grew or shrank (steps appear and disappear).
fn fit_window() {
    with_ui(|u| {
        for vc in &u.pages {
            let size = vc.view().fittingSize();
            if vc.preferredContentSize() != size {
                vc.setPreferredContentSize(size);
                vc.view().setFrameSize(size);
            }
        }
        let Some(page) = u.pages.get(u.tabs.selectedTabViewItemIndex() as usize) else { return };
        let size = page.preferredContentSize();
        // The window sizes itself to its content view controller, the tab
        // controller, which only picks up a page's size on a tab switch.
        // Without this the window snaps back to the stale size on every
        // layout pass, and re-fitting around the center walks it down.
        if u.tabs.preferredContentSize() != size {
            u.tabs.setPreferredContentSize(size);
        }
        resize_centered(&u.window, size);
    });
}

/// Resizes the window's content to `size`, keeping the window's vertical
/// center where it is.
fn resize_centered(window: &NSWindow, size: NSSize) {
    let frame = window.frame();
    let content = window.contentRectForFrameRect(frame);
    if content.size == size {
        return;
    }
    let target = window.frameRectForContentRect(NSRect::new(content.origin, size));
    // Truncated toward zero so growing then shrinking back lands on the same
    // origin; rounding would creep a point per round trip.
    let shift = ((frame.size.height - target.size.height) / 2.0).trunc();
    let origin = NSPoint::new(frame.origin.x, frame.origin.y + shift);
    window.setFrame_display_animate(NSRect::new(origin, target.size), true, window.isVisible());
}

fn command_of(button: &NSButton) -> Option<Command> {
    usize::try_from(button.tag()).ok().and_then(|i| Command::ALL.get(i).copied())
}

/// Starts recording a new shortcut for `cmd`; clicking the same button again
/// cancels.
fn record(cmd: Command) {
    let again = RECORDING.with_borrow(|r| r.as_ref().map(|r| r.cmd)) == Some(cmd);
    stop_recording();
    if !again {
        let block = RcBlock::new(move |event: NonNull<NSEvent>| -> *mut NSEvent {
            on_record_key(cmd, unsafe { event.as_ref() });
            ptr::null_mut() // swallow: no beeps, no menu shortcuts while recording
        });
        let monitor = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown, &block) };
        if let Some(monitor) = monitor {
            shortcuts::set_recording(true);
            RECORDING.set(Some(Recording { cmd, monitor, _block: block }));
        }
    }
    refresh();
}

fn on_record_key(cmd: Command, event: &NSEvent) {
    let code = event.keyCode();
    let mods = event.modifierFlags().0 as u64;
    if code == ESCAPE && mods & shortcuts::MODIFIERS == 0 {
        stop_recording();
        refresh();
        return;
    }
    let chars = event.charactersIgnoringModifiers().map(|s| s.to_string()).unwrap_or_default();
    match Shortcut::new(code, mods, &chars).filter(Shortcut::is_valid) {
        // Taken by another command, or plain typing: keep listening.
        Some(s) if shortcuts::owner(s).is_none_or(|c| c == cmd) => {
            stop_recording();
            shortcuts::set(cmd, Some(s));
            refresh();
        }
        _ => NSBeep(),
    }
}

fn stop_recording() {
    let Some(r) = RECORDING.take() else { return };
    unsafe { NSEvent::removeMonitor(&r.monitor) };
    shortcuts::set_recording(false);
    // This may run inside the monitor's own handler: keep its block alive
    // until the handler has returned.
    timer::run_later(0.0, move || drop(r));
}

/// Moves the demo window to the next slot with the chosen glide.
fn play_demo() {
    let secs = prefs::glide().secs().filter(|_| !animate::reduce_motion());
    with_ui(|u| {
        let step = (u.demo_step.get() + 1) % DEMO_PATH.len();
        u.demo_step.set(step);
        let target = demo_slot(DEMO_PATH[step]);
        let Some(secs) = secs else {
            u.demo_win.setFrame(target);
            return;
        };
        // Same ease-out cubic as the real glide.
        let timing = CAMediaTimingFunction::functionWithControlPoints(0.33, 1.0, 0.68, 1.0);
        let group = StackBlock::new(|ctx: NonNull<NSAnimationContext>| {
            let ctx = unsafe { ctx.as_ref() };
            ctx.setDuration(secs);
            ctx.setTimingFunction(Some(&timing));
            u.demo_win.animator().setFrame(target);
        });
        NSAnimationContext::runAnimationGroup_completionHandler(&group, None);
    });
}

fn demo_slot(slot: Slot) -> NSRect {
    const INSET: f64 = 4.0;
    let r = layout::slot_rect(Rect::new(0.0, 0.0, DEMO.width, DEMO.height), slot, layout::DEFAULT_GAP);
    // Slots span the full height, so top-left and bottom-left agree.
    NSRect::new(NSPoint::new(r.x + INSET, r.y + INSET), NSSize::new(r.w - 2.0 * INSET, r.h - 2.0 * INSET))
}

fn open_url(url: &str) {
    if let Some(url) = NSURL::URLWithString(&NSString::from_str(url)) {
        NSWorkspace::sharedWorkspace().openURL(&url);
    }
}

// ---------------------------------------------------------------- building

fn build(mtm: MainThreadMarker) -> Ui {
    let h = handler(mtm);
    let target: &AnyObject = &h;

    // General
    let acc_status = label("", mtm);
    let acc_fix = button("Fix…", sel!(showPermissions:), target, mtm);
    let keys_status = label("", mtm);
    let keys_fix = button("Fix…", sel!(showShortcuts:), target, mtm);
    let login = switch(sel!(loginChanged:), target, mtm);
    let gap_slider = unsafe {
        NSSlider::sliderWithValue_minValue_maxValue_target_action(
            prefs::gap(),
            0.0,
            prefs::MAX_GAP,
            Some(target),
            Some(sel!(gapChanged:)),
            mtm,
        )
    };
    gap_slider.setNumberOfTickMarks((prefs::MAX_GAP / 2.0) as isize + 1);
    gap_slider.setAllowsTickMarkValuesOnly(true);
    gap_slider.setContinuous(true);
    gap_slider.widthAnchor().constraintEqualToConstant(160.0).setActive(true);
    let gap_val = label("", mtm);
    gap_val.setTextColor(Some(&NSColor::secondaryLabelColor()));
    gap_val.setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(13.0, 0.0)));
    let quit = button("Quit  ⌘Q", sel!(quit:), target, mtm);
    quit.setKeyEquivalent(&NSString::from_str("q"));
    quit.setKeyEquivalentModifierMask(NSEventModifierFlags::Command);
    let general = page(
        &[
            &header("Status", mtm),
            &row("Accessibility", None, &[&acc_status, &acc_fix], mtm),
            &row("Shortcuts", None, &[&keys_status, &keys_fix], mtm),
            &header("Layout", mtm),
            &row(
                "Window spacing",
                Some("Space between windows and around the screen edges."),
                &[&gap_slider, &gap_val],
                mtm,
            ),
            &header("Startup", mtm),
            &row("Launch at login", Some("Start SimpleWM when you sign in."), &[&login], mtm),
            &row("Quit SimpleWM", Some("Windows stay where they are."), &[&quit], mtm),
            &caption(&format!("SimpleWM {} · lives in the menu bar", env!("CARGO_PKG_VERSION")), mtm),
        ],
        mtm,
    );

    // Permissions
    let perm_pill = label("", mtm);
    let open_acc = button("Open Accessibility Settings", sel!(openAccessibility:), target, mtm);
    open_acc.setKeyEquivalent(&NSString::from_str("\r"));
    let perm_steps = vstack(
        &[
            &label("1. Click Open Accessibility Settings.", mtm),
            &label("2. Switch on SimpleWM in the list.", mtm),
            &label("3. Come back. This page updates by itself.", mtm),
            &open_acc,
        ],
        6.0,
        mtm,
    );
    let perm_done = row(
        "",
        Some("SimpleWM is switched on under Privacy & Security › Accessibility."),
        &[&button("Open Settings", sel!(openAccessibility:), target, mtm)],
        mtm,
    );
    let permissions = page(
        &[
            &row("Accessibility", Some("Lets SimpleWM move windows and catch its shortcuts."), &[&perm_pill], mtm),
            &perm_steps,
            &perm_done,
            &caption("One permission covers moving windows and the keys. SimpleWM asks for nothing else.", mtm),
        ],
        mtm,
    );

    // Shortcuts
    let conf_pill = label("", mtm);
    let conf_text = caption("", mtm);
    let conf_row = row_view("Mission Control", Some(&conf_text), &[&conf_pill], CONTENT_W, mtm);
    let conf_steps = vstack(
        &[
            &label("1. Click Open Keyboard Settings, then Keyboard Shortcuts… › Mission Control.", mtm),
            &label("2. Untick the ones on SimpleWM's keys, such as Move left a space and Move right a space.", mtm),
            &label("3. Come back. This page updates by itself.", mtm),
            &hstack(
                &[
                    &button("Open Keyboard Settings", sel!(openKeyboard:), target, mtm),
                    &button("Turn off for me", sel!(turnOffSpaceKeys:), target, mtm),
                ],
                8.0,
                mtm,
            ),
            &caption(
                "“Turn off for me” edits the macOS setting com.apple.symbolichotkeys. \
                 Switch them back on in the same pane.",
                mtm,
            ),
        ],
        6.0,
        mtm,
    );
    let conf_done = row(
        "",
        Some("Its shortcuts on SimpleWM's keys are off or changed."),
        &[&button("Open Keyboard Settings", sel!(openKeyboard:), target, mtm)],
        mtm,
    );
    let mut recorders = Vec::new();
    let mut resets = Vec::new();
    let mut shortcut_rows = Vec::new();
    for (i, cmd) in Command::ALL.into_iter().enumerate() {
        let rec = button("", sel!(recordShortcut:), target, mtm);
        rec.setTag(i as isize);
        rec.widthAnchor().constraintEqualToConstant(RECORDER_W).setActive(true);
        let reset = button("↺", sel!(resetShortcut:), target, mtm);
        reset.setTag(i as isize);
        reset.setToolTip(Some(&NSString::from_str(&format!("Reset to {}", cmd.default_shortcut().label()))));
        let detail = match cmd.action() {
            Action::Move(_) => "To the next slot. At the screen edge it moves on to the next display.",
            Action::Focus(FocusDir::Left | FocusDir::Right) => {
                "To the front window in the next slot on that side, across displays."
            }
            Action::Focus(_) => "Through the windows stacked in the current slot.",
            Action::OpenSettings => "Opens this window from any app.",
        };
        shortcut_rows.push(row(cmd.title(), Some(detail), &[&reset, &rec], mtm));
        recorders.push(rec);
        resets.push(reset);
    }
    let conf_header = header("Conflict check", mtm);
    let keys_header = header("Your shortcuts", mtm);
    let record_hint = caption("Click a shortcut, then press the new keys. Use ⌃, ⌥ or ⌘, or an F-key. Esc cancels.", mtm);
    let new_windows = caption("New windows open in the middle slot.", mtm);
    let top: [&NSView; 5] = [&conf_header, &conf_row, &conf_steps, &conf_done, &keys_header];
    let mut views = top.to_vec();
    views.extend(shortcut_rows.iter().map(|r| -> &NSView { r }));
    views.extend::<[&NSView; 2]>([&record_hint, &new_windows]);
    let shortcuts = page(&views, mtm);

    // Animation
    let (screen, demo_win) = demo(mtm);
    let replay = button("Replay", sel!(replayDemo:), target, mtm);
    let glide = segmented(&["Off", "Brisk", "Snappy", "Smooth", "Ultra slow"], sel!(glideChanged:), target, mtm);
    let current = prefs::glide();
    glide.setSelectedSegment(GLIDES.iter().position(|&g| g == current).unwrap_or(2) as isize);
    let glide_val = label("", mtm);
    glide_val.setTextColor(Some(&NSColor::secondaryLabelColor()));
    let preview = segmented(&["Glass", "Outline", "Solid"], sel!(previewChanged:), target, mtm);
    let style = prefs::preview_style();
    preview.setSelectedSegment(PREVIEWS.iter().position(|&s| s == style).unwrap_or(0) as isize);
    let haptics = switch(sel!(hapticsChanged:), target, mtm);
    haptics.setState(if prefs::haptics() { NSControlStateValueOn } else { NSControlStateValueOff });
    let highlight = switch(sel!(highlightChanged:), target, mtm);
    highlight.setState(if prefs::highlight_focus() { NSControlStateValueOn } else { NSControlStateValueOff });
    let rm_warn = caption(
        "Reduce Motion or Low Power Mode is on. Windows jump into place and the preview only fades, \
         whatever you pick above.",
        mtm,
    );
    rm_warn.setTextColor(Some(&NSColor::systemOrangeColor()));
    let rm_foot = row(
        "",
        Some("With macOS Reduce Motion on, windows jump and the preview only fades."),
        &[&button("Open Display Settings", sel!(openDisplay:), target, mtm)],
        mtm,
    );
    let demo_row = hstack(&[&screen, &replay], 16.0, mtm);
    let animation = page(
        &[
            &demo_row,
            &row(
                "Window glide",
                Some("How long a window takes to slide into a slot. Snappy is the default."),
                &[&glide_val],
                mtm,
            ),
            &glide,
            &row("Drop preview", Some("What shows under the window while you drag it. Glass is the default."), &[], mtm),
            &preview,
            &row(
                "Haptic tick",
                Some("A light trackpad tap when the drop target changes. Force Touch trackpads only."),
                &[&haptics],
                mtm,
            ),
            &row(
                "Highlight focused window",
                Some("Briefly outline the window that a Focus shortcut switches to."),
                &[&highlight],
                mtm,
            ),
            &rm_warn,
            &rm_foot,
        ],
        mtm,
    );

    let tabs = Tabs::new(mtm);
    tabs.setTabStyle(NSTabViewControllerTabStyle::Toolbar);
    let pages = vec![general, permissions, shortcuts, animation];
    let symbols = ["gearshape", "lock", "keyboard", "wand.and.stars"];
    for ((vc, title), symbol) in pages.iter().zip(TABS).zip(symbols) {
        let title = NSString::from_str(title);
        vc.setTitle(Some(&title));
        let item = NSTabViewItem::tabViewItemWithViewController(vc);
        item.setLabel(&title);
        item.setImage(NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(symbol), Some(&title)).as_deref());
        tabs.addTabViewItem(&item);
    }
    tabs.setSelectedTabViewItemIndex(GENERAL);

    let window = NSWindow::windowWithContentViewController(&tabs);
    window.setStyleMask(NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::Miniaturizable);
    window.setToolbarStyle(NSWindowToolbarStyle::Preference);
    // Kept in UI and reopened from the menu.
    unsafe { window.setReleasedWhenClosed(false) };

    let ui = Ui {
        window,
        tabs,
        pages,
        acc_status,
        acc_fix,
        keys_status,
        keys_fix,
        login,
        gap_slider,
        gap_val,
        perm_pill,
        perm_steps,
        perm_done,
        conf_pill,
        conf_text,
        conf_steps,
        conf_done,
        recorders,
        resets,
        glide,
        glide_val,
        preview,
        haptics,
        highlight,
        rm_warn,
        rm_foot,
        demo_win,
        demo_step: Cell::new(0),
    };
    ui.demo_win.setFrame(demo_slot(DEMO_PATH[0]));
    ui
}

fn page(views: &[&NSView], mtm: MainThreadMarker) -> Retained<NSViewController> {
    let stack = vstack(views, 10.0, mtm);
    stack.setEdgeInsets(NSEdgeInsets { top: PAD, left: PAD, bottom: PAD, right: PAD });
    stack.widthAnchor().constraintEqualToConstant(WIDTH).setActive(true);
    let vc = NSViewController::new(mtm);
    vc.setView(&stack);
    vc
}

fn vstack(views: &[&NSView], spacing: f64, mtm: MainThreadMarker) -> Retained<NSStackView> {
    let stack = NSStackView::stackViewWithViews(&NSArray::from_slice(views), mtm);
    stack.setOrientation(NSUserInterfaceLayoutOrientation::Vertical);
    stack.setAlignment(NSLayoutAttribute::Leading);
    stack.setSpacing(spacing);
    stack.setDetachesHiddenViews(true);
    stack
}

fn hstack(views: &[&NSView], spacing: f64, mtm: MainThreadMarker) -> Retained<NSStackView> {
    let stack = NSStackView::stackViewWithViews(&NSArray::from_slice(views), mtm);
    stack.setOrientation(NSUserInterfaceLayoutOrientation::Horizontal);
    stack.setAlignment(NSLayoutAttribute::CenterY);
    stack.setSpacing(spacing);
    stack.setDetachesHiddenViews(true);
    stack
}

/// Full-width row: title and optional description on the left, controls on the right.
/// An empty title leaves only the description.
fn row(title: &str, detail: Option<&str>, accessories: &[&NSView], mtm: MainThreadMarker) -> Retained<NSStackView> {
    let detail = detail.map(|d| caption(d, mtm));
    row_view(title, detail.as_deref().map(|d| d.as_ref()), accessories, CONTENT_W, mtm)
}

fn row_view(
    title: &str,
    detail: Option<&NSView>,
    accessories: &[&NSView],
    width: f64,
    mtm: MainThreadMarker,
) -> Retained<NSStackView> {
    let col = vstack(&[], 2.0, mtm);
    if !title.is_empty() {
        col.addArrangedSubview(&label(title, mtm));
    }
    if let Some(detail) = detail {
        col.addArrangedSubview(detail);
    }
    // The text column takes the slack so controls sit at the right edge.
    col.setHuggingPriority_forOrientation(1.0, NSLayoutConstraintOrientation::Horizontal);
    let row = hstack(&[&col], 8.0, mtm);
    for view in accessories {
        row.addArrangedSubview(view);
    }
    row.widthAnchor().constraintEqualToConstant(width).setActive(true);
    row
}

fn label(text: &str, mtm: MainThreadMarker) -> Retained<NSTextField> {
    NSTextField::labelWithString(&NSString::from_str(text), mtm)
}

fn header(text: &str, mtm: MainThreadMarker) -> Retained<NSTextField> {
    let l = label(text, mtm);
    l.setFont(Some(&NSFont::boldSystemFontOfSize(13.0)));
    l
}

/// Small grey wrapping text.
fn caption(text: &str, mtm: MainThreadMarker) -> Retained<NSTextField> {
    let l = NSTextField::wrappingLabelWithString(&NSString::from_str(text), mtm);
    l.setFont(Some(&NSFont::systemFontOfSize(11.0)));
    l.setTextColor(Some(&NSColor::secondaryLabelColor()));
    l.setPreferredMaxLayoutWidth(TEXT_W);
    l
}

fn button(title: &str, action: Sel, target: &AnyObject, mtm: MainThreadMarker) -> Retained<NSButton> {
    let b = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str(title), Some(target), Some(action), mtm) };
    b.setBezelStyle(NSBezelStyle::Push);
    b
}

fn switch(action: Sel, target: &AnyObject, mtm: MainThreadMarker) -> Retained<NSSwitch> {
    let s = NSSwitch::new(mtm);
    unsafe {
        s.setTarget(Some(target));
        s.setAction(Some(action));
    }
    s
}

fn segmented(labels: &[&str], action: Sel, target: &AnyObject, mtm: MainThreadMarker) -> Retained<NSSegmentedControl> {
    let labels: Vec<Retained<NSString>> = labels.iter().map(|l| NSString::from_str(l)).collect();
    let labels = NSArray::from_retained_slice(&labels);
    let c = unsafe {
        NSSegmentedControl::segmentedControlWithLabels_trackingMode_target_action(
            &labels,
            NSSegmentSwitchTracking::SelectOne,
            Some(target),
            Some(action),
            mtm,
        )
    };
    c.setSegmentDistribution(NSSegmentDistribution::FillEqually);
    c.widthAnchor().constraintEqualToConstant(CONTENT_W).setActive(true);
    c
}

/// Mini screen with three slot outlines and a window that glides between them.
fn demo(mtm: MainThreadMarker) -> (Retained<NSView>, Retained<NSView>) {
    let screen = NSView::initWithFrame(mtm.alloc(), NSRect::new(NSPoint::ZERO, DEMO));
    screen.setWantsLayer(true);
    screen.widthAnchor().constraintEqualToConstant(DEMO.width).setActive(true);
    screen.heightAnchor().constraintEqualToConstant(DEMO.height).setActive(true);
    if let Some(layer) = screen.layer() {
        layer.setCornerRadius(8.0);
        layer.setBackgroundColor(Some(&NSColor::quaternaryLabelColor().CGColor()));
    }
    for slot in [Slot::Left, Slot::Middle, Slot::Right] {
        let outline = NSView::initWithFrame(mtm.alloc(), demo_slot(slot));
        outline.setWantsLayer(true);
        if let Some(layer) = outline.layer() {
            layer.setCornerRadius(4.0);
            layer.setBorderWidth(1.0);
            layer.setBorderColor(Some(&NSColor::tertiaryLabelColor().CGColor()));
        }
        screen.addSubview(&outline);
    }
    let win = NSView::initWithFrame(mtm.alloc(), NSRect::ZERO);
    win.setWantsLayer(true);
    if let Some(layer) = win.layer() {
        let blue = NSColor::systemBlueColor();
        layer.setCornerRadius(4.0);
        layer.setBorderWidth(1.5);
        layer.setBackgroundColor(Some(&blue.colorWithAlphaComponent(0.45).CGColor()));
        layer.setBorderColor(Some(&blue.CGColor()));
    }
    screen.addSubview(&win);
    (screen, win)
}
