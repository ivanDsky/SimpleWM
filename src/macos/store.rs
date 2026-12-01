//! Preference storage (NSUserDefaults) for `crate::prefs`, and the
//! launch-at-login LaunchAgent.

use std::path::PathBuf;
use std::{env, fs, io};

use objc2::runtime::AnyObject;
use objc2_foundation::{NSString, NSUserDefaults};

const AGENT_LABEL: &str = "com.simplewm.agent";

pub fn get(key: &str) -> Option<String> {
    NSUserDefaults::standardUserDefaults().stringForKey(&NSString::from_str(key)).map(|s| s.to_string())
}

pub fn set(key: &str, value: &str) {
    let value = NSString::from_str(value);
    let obj: &AnyObject = &value;
    unsafe { NSUserDefaults::standardUserDefaults().setObject_forKey(Some(obj), &NSString::from_str(key)) };
}

pub fn remove(key: &str) {
    NSUserDefaults::standardUserDefaults().removeObjectForKey(&NSString::from_str(key));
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
