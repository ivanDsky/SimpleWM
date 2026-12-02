//! macOS backend: Accessibility API for windows, CGEventTap for input,
//! AppKit for the menu-bar item and drag preview.

mod animate;
mod ax;
mod ffi;
mod flash;
mod hotkeys;
pub mod keys;
mod observer;
mod overlay;
mod screens;
mod settings;
pub mod store;
mod tap;
mod timer;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::Bool;
use objc2::{MainThreadMarker, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSBezierPath, NSColor, NSImage, NSMenu, NSMenuItem, NSStatusBar,
    NSStatusItem,
};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

/// Upper bound for any single AX call, so a hung app can't stall input handling.
const AX_TIMEOUT_SECS: f32 = 1.0;
const TRUST_POLL_SECS: f64 = 1.0;

pub fn run() {
    let mtm = MainThreadMarker::new().expect("must run on the main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    let _status_item = status_item(mtm);

    ax::set_global_timeout(AX_TIMEOUT_SECS);
    // Settings is the onboarding: it explains the permission and its button
    // shows the system prompt, so startup itself does not prompt.
    if !ax::is_trusted(false) {
        settings::show(mtm);
    }
    start_when_trusted(true);
    app.run();
}

fn start_when_trusted(first: bool) {
    if !ax::is_trusted(false) {
        if first {
            eprintln!(
                "SimpleWM needs Accessibility access: System Settings > Privacy & Security > Accessibility. \
                 Waiting..."
            );
        }
        timer::run_later(TRUST_POLL_SECS, || start_when_trusted(false));
        return;
    }
    if !tap::install() {
        eprintln!("SimpleWM: could not create the event tap; hotkeys and drag snapping are off.");
    }
    observer::start();
    eprintln!("SimpleWM running. Ctrl+Left/Right moves the focused window, Ctrl+Shift+Left/Right moves focus.");
}

fn status_item(mtm: MainThreadMarker) -> Retained<NSStatusItem> {
    const VARIABLE_LENGTH: f64 = -1.0;
    let item = NSStatusBar::systemStatusBar().statusItemWithLength(VARIABLE_LENGTH);
    if let Some(button) = item.button(mtm) {
        button.setImage(Some(&status_icon()));
    }
    let menu = NSMenu::new(mtm);
    menu.addItem(&settings::menu_item(mtm));
    menu.addItem(&NSMenuItem::separatorItem(mtm));
    let quit = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            mtm.alloc(),
            &NSString::from_str("Quit SimpleWM"),
            Some(sel!(terminate:)),
            &NSString::from_str("q"),
        )
    };
    menu.addItem(&quit);
    item.setMenu(Some(&menu));
    item
}

/// Menu-bar icon drawn in code: the three slots (1/4 · 1/2 · 1/4), sides
/// outlined and the middle filled, as a template image so macOS tints it for
/// light/dark menu bars and the highlighted state.
fn status_icon() -> Retained<NSImage> {
    const W: f64 = 19.0;
    const H: f64 = 13.0;
    const GAP: f64 = 1.5;
    const LINE: f64 = 1.25;
    const RADIUS: f64 = 1.75;
    let draw = RcBlock::new(|_bounds: NSRect| -> Bool {
        let quarter = (W - 2.0 * GAP) / 4.0;
        let column = |x: f64, w: f64, inset: f64| {
            let r = NSRect::new(NSPoint::new(x + inset, inset), NSSize::new(w - 2.0 * inset, H - 2.0 * inset));
            NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(r, RADIUS - inset, RADIUS - inset)
        };
        NSColor::blackColor().set();
        for x in [0.0, W - quarter] {
            let side = column(x, quarter, LINE / 2.0);
            side.setLineWidth(LINE);
            side.stroke();
        }
        column(quarter + GAP, 2.0 * quarter, 0.0).fill();
        Bool::YES
    });
    let image = NSImage::imageWithSize_flipped_drawingHandler(NSSize::new(W, H), false, &draw);
    image.setTemplate(true);
    image.setAccessibilityDescription(Some(&NSString::from_str("SimpleWM")));
    image
}
