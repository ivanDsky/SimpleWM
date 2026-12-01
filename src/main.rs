// No console window on Windows; release builds only, so `cargo run` still prints.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod layout;
mod motion;
mod prefs;
mod shortcuts;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos as platform;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as platform;

fn main() {
    platform::run();
}

#[cfg(not(any(target_os = "macos", windows)))]
compile_error!("SimpleWM runs on macOS and Windows.");
