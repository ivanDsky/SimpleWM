mod layout;
mod motion;

#[cfg(target_os = "macos")]
mod macos;

#[cfg(target_os = "macos")]
fn main() {
    macos::run();
}

#[cfg(not(target_os = "macos"))]
compile_error!("SimpleWM only has a macOS backend so far.");
