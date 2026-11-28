// PC Remote — by MaDi75
// Copyright (c) 2026 MaDi75. All rights reserved.
//
// Запущенные программы текущего пользователя: список по памяти и завершение.

use std::collections::HashMap;
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, RefreshKind, System};

/// Системные и фоновые процессы, которые не показываем и не даём завершить.
const HIDDEN: &[&str] = &[
    "system", "registry", "idle", "csrss", "wininit", "winlogon", "services", "lsass", "smss", "svchost", "dwm",
    "fontdrvhost", "sihost", "ctfmon", "runtimebroker", "taskhostw", "conhost", "shellexperiencehost",
    "startmenuexperiencehost", "searchhost", "searchapp", "textinputhost", "dllhost", "smartscreen", "lockapp",
    "systemsettingsbroker", "applicationframehost", "backgroundtaskhost", "useroobebroker", "securityhealthsystray",
    "shellhost", "widgetservice", "crossdeviceresume", "phoneexperiencehost", "audiodg", "memory compression",
    "secure system", "wudfhost", "openconsole", "dataexchangehost", "msedgewebview2", "pc-remote",
];

#[derive(Clone)]
pub struct Group {
    /// Имя без .exe — по нему же завершаем.
    pub name: String,
    pub count: usize,
    pub memory: u64,
}

fn session_of(pid: u32) -> Option<u32> {
    let mut s = 0u32;
    let ok = unsafe { windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId(pid, &mut s) };
    (ok != 0).then_some(s)
}

fn base(name: &std::ffi::OsStr) -> String {
    let n = name.to_string_lossy();
    n.strip_suffix(".exe").or_else(|| n.strip_suffix(".EXE")).unwrap_or(&n).to_string()
}

fn load() -> System {
    let mut sys = System::new_with_specifics(RefreshKind::nothing()).unwrap_or_else(|_| System::new().expect("sysinfo"));
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing().with_memory());
    sys
}

/// Программы текущего сеанса, сгруппированные по имени, по убыванию памяти.
pub fn list(limit: usize) -> Vec<Group> {
    let me = session_of(std::process::id());
    let sys = load();
    let mut groups: HashMap<String, Group> = HashMap::new();
    for p in sys.processes().values() {
        if session_of(p.pid().as_u32()) != me {
            continue;
        }
        let name = base(p.name());
        if name.is_empty() || HIDDEN.contains(&name.to_lowercase().as_str()) {
            continue;
        }
        let g = groups.entry(name.to_lowercase()).or_insert(Group { name, count: 0, memory: 0 });
        g.count += 1;
        g.memory += p.memory();
    }
    let mut v: Vec<Group> = groups.into_values().collect();
    v.sort_by(|a, b| b.memory.cmp(&a.memory));
    v.truncate(limit);
    v
}

/// Завершить все процессы с этим именем в текущем сеансе. Возвращает (завершено, не удалось).
pub fn kill(name: &str) -> (usize, usize) {
    if HIDDEN.contains(&name.to_lowercase().as_str()) {
        return (0, 0);
    }
    let me = session_of(std::process::id());
    let sys = load();
    let (mut ok, mut fail) = (0, 0);
    for p in sys.processes().values() {
        if base(p.name()).eq_ignore_ascii_case(name) && session_of(p.pid().as_u32()) == me {
            if p.kill() { ok += 1 } else { fail += 1 }
        }
    }
    crate::util::log(&format!("Завершение {name}: {ok} ок, {fail} ошибок"));
    (ok, fail)
}
