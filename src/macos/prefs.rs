//! User preferences (NSUserDefaults, stored as readable strings) and the
//! launch-at-login LaunchAgent.

use std::path::PathBuf;
use std::{env, fs, io};

use objc2::runtime::AnyObject;
use objc2_foundation::{NSString, NSUserDefaults};

use crate::layout;
use crate::motion::Glide;

const GLIDE: &str = "glide";
const PREVIEW: &str = "preview";
const HAPTICS: &str = "haptics";
const GAP: &str = "gap";
/// Widest window spacing Settings offers, in points.
pub const MAX_GAP: f64 = 24.0;
const AGENT_LABEL: &str = "com.simplewm.agent";

/// Look of the drop preview while dragging.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewStyle {
    /// Blur with a blue tint and border (default).
    Glass,
    /// Blue border only.
    Outline,
    /// Flat blue fill.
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

fn get(key: &str) -> Option<String> {
    NSUserDefaults::standardUserDefaults().stringForKey(&NSString::from_str(key)).map(|s| s.to_string())
}

fn set(key: &str, value: &str) {
    let value = NSString::from_str(value);
    let obj: &AnyObject = &value;
    unsafe { NSUserDefaults::standardUserDefaults().setObject_forKey(Some(obj), &NSString::from_str(key)) };
}

fn remove(key: &str) {
    NSUserDefaults::standardUserDefaults().removeObjectForKey(&NSString::from_str(key));
}

/// Window spacing in points.
pub fn gap() -> f64 {
    get(GAP)
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|g| g.is_finite())
        .map_or(layout::DEFAULT_GAP, |g| g.clamp(0.0, MAX_GAP))
}

pub fn set_gap(g: f64) {
    set(GAP, &format!("{g}"));
}

/// A shortcut as stored by `shortcuts`; None means the default.
pub fn shortcut(key: &str) -> Option<String> {
    get(key)
}

pub fn set_shortcut(key: &str, value: Option<&str>) {
    match value {
        Some(v) => set(key, v),
        None => remove(key),
    }
}

pub fn glide() -> Glide {
    Glide::from_key(get(GLIDE).as_deref())
}

pub fn set_glide(g: Glide) {
    set(GLIDE, g.key());
}

pub fn preview_style() -> PreviewStyle {
    let key = get(PREVIEW);
    PreviewStyle::ALL.into_iter().find(|s| Some(s.key()) == key.as_deref()).unwrap_or(PreviewStyle::Glass)
}

pub fn set_preview_style(s: PreviewStyle) {
    set(PREVIEW, s.key());
}

pub fn haptics() -> bool {
    get(HAPTICS).as_deref() != Some("off")
}

pub fn set_haptics(on: bool) {
    set(HAPTICS, if on { "on" } else { "off" });
}

fn agent_path() -> Option<PathBuf> {
    let home = env::var_os("HOME")?;
    Some(PathBuf::from(home).join("Library/LaunchAgents").join(format!("{AGENT_LABEL}.plist")))
}

pub fn launch_at_login() -> bool {
    agent_path().is_some_and(|p| p.exists())
}

/// Adds or removes a per-user LaunchAgent that starts this binary at login.
/// (SMAppService needs an app bundle; SimpleWM is a bare executable.)
pub fn set_launch_at_login(on: bool) -> io::Result<()> {
    let path = agent_path().ok_or_else(|| io::Error::other("HOME is not set"))?;
    if !on {
        return match fs::remove_file(&path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    let exe = env::current_exe()?;
    let exe = xml_escape(&exe.to_string_lossy());
    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>{AGENT_LABEL}</string>
    <key>ProgramArguments</key>
    <array>
        <string>{exe}</string>
    </array>
    <key>RunAtLoad</key>
    <true/>
    <key>ProcessType</key>
    <string>Interactive</string>
</dict>
</plist>
"#
    );
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    fs::write(path, plist)
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}
