// PC Remote — by MaDi75
// Copyright (c) 2026 MaDi75. All rights reserved.
//
// Мелкие утилиты: папка данных, лог, время, форматирование, запуск без окна консоли.

use std::fs;
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;

/// Флаг CreateProcess: не показывать чёрное окно консоли.
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn now_ms() -> i64 {
    chrono::Local::now().timestamp_millis()
}

pub fn now_s() -> i64 {
    chrono::Utc::now().timestamp()
}

/// Папка с данными: %APPDATA%\PcRemote
pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    let dir = base.join("PcRemote");
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn log(msg: &str) {
    let path = data_dir().join("log.txt");
    if let Ok(m) = fs::metadata(&path) {
        if m.len() > 1024 * 1024 {
            let _ = fs::rename(&path, path.with_extension("old.txt"));
        }
    }
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "{}  {}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"), msg);
    }
}

/// Команда, запускаемая без окна консоли.
pub fn hidden(program: &str) -> Command {
    let mut c = Command::new(program);
    c.creation_flags(CREATE_NO_WINDOW);
    c
}

/// Открыть ссылку или путь программой по умолчанию.
pub fn open(target: &str) {
    let _ = hidden("rundll32.exe").args(["url.dll,FileProtocolHandler", target]).spawn();
}

/// Экранирование для Telegram HTML.
pub fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

pub fn plural<'a>(n: u64, one: &'a str, few: &'a str, many: &'a str) -> &'a str {
    let (a, b) = (n % 100, n % 10);
    if (11..=14).contains(&a) {
        many
    } else if b == 1 {
        one
    } else if (2..=4).contains(&b) {
        few
    } else {
        many
    }
}

/// «3 ч 12 мин», «5 мин», «2 д 4 ч».
pub fn fmt_duration(secs: u64) -> String {
    let (d, h, m) = (secs / 86400, secs % 86400 / 3600, secs % 3600 / 60);
    if d > 0 {
        format!("{d} д {h} ч")
    } else if h > 0 {
        format!("{h} ч {m} мин")
    } else if m > 0 {
        format!("{m} мин")
    } else {
        format!("{} сек", secs.max(1))
    }
}

pub fn fmt_gb(bytes: u64) -> String {
    let g = bytes as f64 / 1024f64.powi(3);
    if g >= 100.0 {
        format!("{g:.0}")
    } else {
        format!("{g:.1}").replace('.', ",")
    }
}

/// Полоска заполнения: ▰▰▰▱▱▱▱▱▱▱
pub fn bar(frac: f64, cells: usize) -> String {
    let f = frac.clamp(0.0, 1.0);
    let full = (f * cells as f64).round() as usize;
    "▰".repeat(full) + &"▱".repeat(cells - full)
}

pub fn computer_name() -> String {
    std::env::var("COMPUTERNAME").unwrap_or_else(|_| "ПК".into())
}

pub fn user_name() -> String {
    std::env::var("USERNAME").unwrap_or_default()
}

/// Сколько секунд прошло с включения ПК.
pub fn uptime_secs() -> u64 {
    unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() / 1000 }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plurals() {
        assert_eq!(plural(1, "команда", "команды", "команд"), "команда");
        assert_eq!(plural(3, "команда", "команды", "команд"), "команды");
        assert_eq!(plural(12, "команда", "команды", "команд"), "команд");
        assert_eq!(plural(21, "команда", "команды", "команд"), "команда");
    }
    #[test]
    fn durations() {
        assert_eq!(fmt_duration(30), "30 сек");
        assert_eq!(fmt_duration(3 * 3600 + 12 * 60), "3 ч 12 мин");
        assert_eq!(fmt_duration(2 * 86400 + 4 * 3600), "2 д 4 ч");
    }
    #[test]
    fn bars() {
        assert_eq!(bar(0.5, 10), "▰▰▰▰▰▱▱▱▱▱");
        assert_eq!(bar(2.0, 4), "▰▰▰▰");
    }
}
