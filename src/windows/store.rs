//! Preference storage for `crate::prefs`: REG_SZ values under
//! HKCU\Software\SimpleWM. Launch at login: a value in the per-user Run key.

use std::{env, io, ptr};

use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, WIN32_ERROR};
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};

use super::util::{from_wide, wide};

const KEY: &str = r"Software\SimpleWM";
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "SimpleWM";

fn read(key: &str, name: &str) -> Option<String> {
    let (key, name) = (wide(key), wide(name));
    let mut bytes = 0u32;
    let size = |data: *mut u16, bytes: &mut u32| unsafe {
        RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, ptr::null_mut(), data.cast(), bytes)
    };
    if size(ptr::null_mut(), &mut bytes) != ERROR_SUCCESS {
        return None;
    }
    let mut buf = vec![0u16; (bytes as usize).div_ceil(2)];
    (size(buf.as_mut_ptr(), &mut bytes) == ERROR_SUCCESS).then(|| from_wide(&buf))
}

fn write(key: &str, name: &str, value: &str) -> WIN32_ERROR {
    let (key, name, value) = (wide(key), wide(name), wide(value));
    let bytes = (value.len() * 2) as u32;
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), REG_SZ, value.as_ptr().cast(), bytes) }
}

fn delete(key: &str, name: &str) -> WIN32_ERROR {
    let (key, name) = (wide(key), wide(name));
    unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) }
}

fn result(e: WIN32_ERROR) -> io::Result<()> {
    if e == ERROR_SUCCESS { Ok(()) } else { Err(io::Error::from_raw_os_error(e as i32)) }
}

pub fn get(key: &str) -> Option<String> {
    read(KEY, key)
}

pub fn set(key: &str, value: &str) {
    if let Err(e) = result(write(KEY, key, value)) {
        eprintln!("SimpleWM: could not save {key}: {e}");
    }
}

pub fn remove(key: &str) {
    delete(KEY, key);
}

pub fn launch_at_login() -> bool {
    read(RUN_KEY, RUN_VALUE).is_some()
}

pub fn set_launch_at_login(on: bool) -> io::Result<()> {
    if !on {
        return match delete(RUN_KEY, RUN_VALUE) {
            ERROR_FILE_NOT_FOUND => Ok(()),
            e => result(e),
        };
    }
    let exe = env::current_exe()?;
    result(write(RUN_KEY, RUN_VALUE, &format!("\"{}\"", exe.display())))
}
