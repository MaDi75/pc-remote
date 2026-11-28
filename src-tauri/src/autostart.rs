// PC Remote — by MaDi75
// Copyright (c) 2026 MaDi75. All rights reserved.
//
// Автозапуск через HKCU\Software\Microsoft\Windows\CurrentVersion\Run.

use std::ptr::null_mut;
use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegQueryValueExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
    KEY_READ, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ,
};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const NAME: &str = "PcRemote";

fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

struct Key(HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        unsafe { RegCloseKey(self.0) };
    }
}

fn open() -> Result<Key, String> {
    let mut h: HKEY = null_mut();
    let r = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            w(RUN).as_ptr(),
            0,
            null_mut(),
            REG_OPTION_NON_VOLATILE,
            KEY_READ | KEY_WRITE,
            null_mut(),
            &mut h,
            null_mut(),
        )
    };
    if r != ERROR_SUCCESS {
        return Err(format!("Нет доступа к реестру (код {r})"));
    }
    Ok(Key(h))
}

fn command() -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    Ok(format!("\"{}\" --minimized", exe.display()))
}

/// Включён, и запись указывает на этот exe.
pub fn is_enabled() -> bool {
    let Ok(k) = open() else { return false };
    let mut buf = vec![0u16; 2048];
    let mut len = (buf.len() * 2) as u32;
    let r = unsafe {
        RegQueryValueExW(k.0, w(NAME).as_ptr(), null_mut(), null_mut(), buf.as_mut_ptr() as *mut u8, &mut len)
    };
    if r != ERROR_SUCCESS {
        return false;
    }
    let s = String::from_utf16_lossy(&buf[..(len as usize / 2)]);
    let s = s.trim_end_matches('\0');
    command().map(|c| c.eq_ignore_ascii_case(s)).unwrap_or(false)
}

pub fn set(on: bool) -> Result<(), String> {
    let k = open()?;
    let r = if on {
        let data = w(&command()?);
        unsafe {
            RegSetValueExW(k.0, w(NAME).as_ptr(), 0, REG_SZ, data.as_ptr() as *const u8, (data.len() * 2) as u32)
        }
    } else {
        let r = unsafe { RegDeleteValueW(k.0, w(NAME).as_ptr()) };
        if r == 2 { ERROR_SUCCESS } else { r } // ERROR_FILE_NOT_FOUND — уже выключено
    };
    if r != ERROR_SUCCESS {
        return Err(format!("Не удалось изменить автозапуск (код {r})"));
    }
    Ok(())
}
