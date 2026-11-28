// PC Remote — by MaDi75
// Copyright (c) 2026 MaDi75. All rights reserved.
//
// Питание: выключение, перезагрузка, сон, гибернация, блокировка, выход из системы.

use serde::{Deserialize, Serialize};

use crate::util;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    Shutdown,
    ShutdownForce,
    Restart,
    RestartForce,
    Sleep,
    Hibernate,
    Lock,
    Logoff,
}

impl Action {
    pub fn code(self) -> &'static str {
        match self {
            Action::Shutdown => "off",
            Action::ShutdownForce => "offf",
            Action::Restart => "rst",
            Action::RestartForce => "rstf",
            Action::Sleep => "slp",
            Action::Hibernate => "hib",
            Action::Lock => "lock",
            Action::Logoff => "out",
        }
    }

    pub fn from_code(s: &str) -> Option<Self> {
        Some(match s {
            "off" => Action::Shutdown,
            "offf" => Action::ShutdownForce,
            "rst" => Action::Restart,
            "rstf" => Action::RestartForce,
            "slp" => Action::Sleep,
            "hib" => Action::Hibernate,
            "lock" => Action::Lock,
            "out" => Action::Logoff,
            _ => return None,
        })
    }

    pub fn icon(self) -> &'static str {
        match self {
            Action::Shutdown | Action::ShutdownForce => "⏻",
            Action::Restart | Action::RestartForce => "🔄",
            Action::Sleep => "🌙",
            Action::Hibernate => "💤",
            Action::Lock => "🔒",
            Action::Logoff => "🚪",
        }
    }

    /// «Выключить», «Перезагрузить»…
    pub fn verb(self) -> &'static str {
        match self {
            Action::Shutdown => "Выключить",
            Action::ShutdownForce => "Выключить принудительно",
            Action::Restart => "Перезагрузить",
            Action::RestartForce => "Перезагрузить принудительно",
            Action::Sleep => "Перевести в сон",
            Action::Hibernate => "Гибернация",
            Action::Lock => "Заблокировать",
            Action::Logoff => "Выйти из системы",
        }
    }

    /// «Выключаю компьютер…»
    pub fn progress(self) -> &'static str {
        match self {
            Action::Shutdown | Action::ShutdownForce => "Выключаю компьютер…",
            Action::Restart | Action::RestartForce => "Перезагружаю компьютер…",
            Action::Sleep => "Перевожу компьютер в сон…",
            Action::Hibernate => "Перевожу компьютер в гибернацию…",
            Action::Lock => "Компьютер заблокирован",
            Action::Logoff => "Выхожу из учётной записи…",
        }
    }

    /// Действие, после которого программа перестанет работать или сеанс прервётся.
    pub fn is_dangerous(self) -> bool {
        !matches!(self, Action::Lock)
    }

    /// После действия бот не сможет ответить сразу.
    pub fn goes_offline(self) -> bool {
        !matches!(self, Action::Lock)
    }
}

/// Есть ли файл гибернации (без него SetSuspendState(TRUE) не сработает).
pub fn hibernate_available() -> bool {
    use windows_sys::Win32::System::Power::{GetPwrCapabilities, SYSTEM_POWER_CAPABILITIES};
    unsafe {
        let mut caps: SYSTEM_POWER_CAPABILITIES = std::mem::zeroed();
        GetPwrCapabilities(&mut caps) && caps.HiberFilePresent
    }
}

fn shutdown_exe(args: &[&str]) -> Result<(), String> {
    let out = util::hidden("shutdown.exe").args(args).output().map_err(|e| format!("shutdown.exe: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        let msg = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if msg.is_empty() { format!("shutdown.exe завершился с кодом {:?}", out.status.code()) } else { msg })
    }
}

pub fn run(a: Action) -> Result<(), String> {
    util::log(&format!("Питание: {:?}", a));
    match a {
        Action::Shutdown => shutdown_exe(&["/s", "/t", "0"]),
        Action::ShutdownForce => shutdown_exe(&["/s", "/f", "/t", "0"]),
        Action::Restart => shutdown_exe(&["/r", "/t", "0"]),
        Action::RestartForce => shutdown_exe(&["/r", "/f", "/t", "0"]),
        Action::Logoff => shutdown_exe(&["/l"]),
        Action::Lock => {
            let ok = unsafe { windows_sys::Win32::System::Shutdown::LockWorkStation() };
            if ok != 0 { Ok(()) } else { Err("Windows не дала заблокировать сеанс".into()) }
        }
        Action::Sleep | Action::Hibernate => {
            let hib = a == Action::Hibernate;
            if hib && !hibernate_available() {
                return Err("Гибернация отключена в Windows. Включить: powercfg /h on (от администратора)".into());
            }
            let ok = unsafe { windows_sys::Win32::System::Power::SetSuspendState(hib, false, false) };
            if ok { Ok(()) } else { Err("Windows отказалась уходить в сон".into()) }
        }
    }
}
