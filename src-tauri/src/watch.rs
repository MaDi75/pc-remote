// PC Remote — by MaDi75
// Copyright (c) 2026 MaDi75. All rights reserved.
//
// Наблюдение: активное окно и сколько времени за день проведено в каждой программе.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
};

const SAMPLE_SECS: u64 = 3;
/// Нет ввода дольше этого — считаем, что за ПК никого нет, время не копим.
const IDLE_SECS: u32 = 90;

struct Usage {
    day: chrono::NaiveDate,
    secs: HashMap<String, u64>,
    title: String,
    exe: String,
    idle: bool,
}

fn state() -> &'static Mutex<Usage> {
    static S: OnceLock<Mutex<Usage>> = OnceLock::new();
    S.get_or_init(|| {
        Mutex::new(Usage {
            day: chrono::Local::now().date_naive(),
            secs: HashMap::new(),
            title: String::new(),
            exe: String::new(),
            idle: false,
        })
    })
}

fn idle_secs() -> u32 {
    let mut lii = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    unsafe {
        if GetLastInputInfo(&mut lii) == 0 {
            return 0;
        }
        let now = windows_sys::Win32::System::SystemInformation::GetTickCount();
        now.wrapping_sub(lii.dwTime) / 1000
    }
}

fn exe_of(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = vec![0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(h);
        if ok == 0 {
            return None;
        }
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        let base = full.rsplit(['\\', '/']).next().unwrap_or(&full);
        Some(base.strip_suffix(".exe").or_else(|| base.strip_suffix(".EXE")).unwrap_or(base).to_string())
    }
}

/// Активное окно: (заголовок, имя программы).
fn foreground() -> (String, String) {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return (String::new(), String::new());
        }
        let len = GetWindowTextLengthW(hwnd);
        let title = if len > 0 {
            let mut buf = vec![0u16; len as usize + 1];
            let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
            String::from_utf16_lossy(&buf[..n as usize])
        } else {
            String::new()
        };
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        (title, exe_of(pid).unwrap_or_default())
    }
}

/// Фоновый поток: раз в несколько секунд обновляет активное окно и копит время по программам.
pub fn start() {
    std::thread::spawn(|| loop {
        let (title, exe) = foreground();
        let idle = idle_secs() >= IDLE_SECS;
        let today = chrono::Local::now().date_naive();
        {
            let mut u = state().lock().unwrap();
            if u.day != today {
                u.day = today;
                u.secs.clear();
            }
            u.title = title;
            u.idle = idle;
            if !idle && !exe.is_empty() {
                *u.secs.entry(exe.clone()).or_insert(0) += SAMPLE_SECS;
            }
            u.exe = exe;
        }
        std::thread::sleep(Duration::from_secs(SAMPLE_SECS));
    });
}

/// (заголовок активного окна, программа, за ПК никого, топ программ по времени сегодня).
pub fn snapshot() -> (String, String, bool, Vec<(String, u64)>) {
    let u = state().lock().unwrap();
    let mut top: Vec<(String, u64)> = u.secs.iter().map(|(k, v)| (k.clone(), *v)).collect();
    top.sort_by(|a, b| b.1.cmp(&a.1));
    top.truncate(8);
    (u.title.clone(), u.exe.clone(), u.idle, top)
}
