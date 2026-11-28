// PC Remote — by MaDi75
// Copyright (c) 2026 MaDi75. All rights reserved.
//
// Выключение и сон: скрытое окно ловит сообщения Windows и успевает написать владельцу.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tauri::AppHandle;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::Shutdown::{ShutdownBlockReasonCreate, ShutdownBlockReasonDestroy};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::state::{journal, Shared};
use crate::{bot, util};

struct Ctx {
    app: AppHandle,
    sh: Arc<Shared>,
}

static CTX: OnceLock<Ctx> = OnceLock::new();
static ENDING: AtomicBool = AtomicBool::new(false);

const PBT_APMSUSPEND: usize = 4;
const ENDSESSION_LOGOFF: isize = 0x8000_0000u32 as i32 as isize;
const WM_WTSSESSION_CHANGE: u32 = 0x02B1;
const NOTIFY_FOR_THIS_SESSION: u32 = 0;
const WTS_SESSION_LOGON: usize = 0x5;
const WTS_SESSION_UNLOCK: usize = 0x8;

/// Уведомить владельца о входе/разблокировке Windows (в отдельном потоке, не блокируя окно).
fn notify_logon_event(text: String) {
    let Some(c) = CTX.get() else { return };
    if !c.sh.cfg.read().unwrap().notify_logon {
        return;
    }
    journal(&c.app, "info", "Вход в Windows / разблокировка");
    let Some((api, owner)) = bot::owner_api(&c.sh) else { return };
    std::thread::spawn(move || {
        let _ = tauri::async_runtime::block_on(async move {
            tokio::time::timeout(Duration::from_secs(6), api.send(owner, &text, None)).await
        });
    });
}

fn marker() -> std::path::PathBuf {
    util::data_dir().join("clean-exit")
}

/// Отметить, что программа завершилась штатно (для «прошлый раз выключился аварийно»).
pub fn mark_clean_exit() {
    let _ = std::fs::write(marker(), util::now_ms().to_string());
}

/// Прошлый сеанс закончился без штатного выключения? Отметку сразу стираем.
pub fn take_unclean(last_seen: Option<i64>) -> bool {
    let clean: Option<i64> = std::fs::read_to_string(marker()).ok().and_then(|s| s.trim().parse().ok());
    let _ = std::fs::remove_file(marker());
    match (last_seen, clean) {
        (None, _) => false,
        (Some(_), None) => true,
        // Отметку пишем при выключении, а «пульс» — раз в 30 с: отметка не может быть сильно старше.
        (Some(seen), Some(c)) => c < seen - 60_000,
    }
}

/// Отправить уведомление и дождаться его, но не дольше `limit` — Windows ждёт не бесконечно.
fn notify_blocking(text: String, limit: Duration) {
    let Some(c) = CTX.get() else { return };
    if !c.sh.cfg.read().unwrap().notify_shutdown {
        return;
    }
    // Если выключение запустил сам бот — владелец уже получил «До связи!».
    if util::now_ms() - c.sh.expect_off.load(Ordering::SeqCst) < 90_000 {
        return;
    }
    let Some((api, owner)) = bot::owner_api(&c.sh) else { return };
    let _ = tauri::async_runtime::block_on(async move { tokio::time::timeout(limit, api.send(owner, &text, None)).await });
}

fn worked() -> String {
    util::fmt_duration(util::uptime_secs())
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_QUERYENDSESSION => {
            if !ENDING.swap(true, Ordering::SeqCst) {
                let logoff = lp & ENDSESSION_LOGOFF != 0;
                let host = util::esc(&util::computer_name());
                let time = chrono::Local::now().format("%H:%M");
                let text = if logoff {
                    format!("🚪 <b>Выход из учётной записи</b>\n{host} · {time}\nБот будет недоступен, пока снова не войдёшь в Windows.")
                } else {
                    format!("🔴 <b>Компьютер завершает работу</b>\n{host} · {time} · работал {}", worked())
                };
                if let Some(c) = CTX.get() {
                    journal(&c.app, "info", if logoff { "Выход из учётной записи" } else { "Компьютер выключается" });
                }
                mark_clean_exit();
                // Просим Windows подождать, пока сообщение уходит.
                let reason: Vec<u16> = "Отправляю уведомление в Telegram\0".encode_utf16().collect();
                ShutdownBlockReasonCreate(hwnd, reason.as_ptr());
                notify_blocking(text, Duration::from_secs(4));
                ShutdownBlockReasonDestroy(hwnd);
            }
            1
        }
        WM_ENDSESSION => {
            if wp == 0 {
                // Выключение отменили (например, кто-то не дал закрыть программу).
                ENDING.store(false, Ordering::SeqCst);
                let _ = std::fs::remove_file(marker());
            }
            0
        }
        WM_WTSSESSION_CHANGE => {
            let host = util::esc(&util::computer_name());
            let time = chrono::Local::now().format("%H:%M");
            if wp == WTS_SESSION_UNLOCK {
                notify_logon_event(format!("🔓 <b>Компьютер разблокировали</b>\n{host} · {time}"));
            } else if wp == WTS_SESSION_LOGON {
                notify_logon_event(format!("🔓 <b>Вход в Windows</b>\n{host} · {time}"));
            }
            0
        }
        WM_POWERBROADCAST => {
            if wp == PBT_APMSUSPEND {
                if let Some(c) = CTX.get() {
                    journal(&c.app, "info", "Компьютер уходит в сон");
                }
                let text = format!(
                    "🌙 <b>Компьютер уходит в сон</b>\n{} · {}",
                    util::esc(&util::computer_name()),
                    chrono::Local::now().format("%H:%M")
                );
                notify_blocking(text, Duration::from_secs(2));
            }
            1
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// Скрытое окно верхнего уровня — только такие получают WM_QUERYENDSESSION.
pub fn start(app: AppHandle, sh: Arc<Shared>) {
    let _ = CTX.set(Ctx { app, sh });
    std::thread::spawn(|| unsafe {
        let class: Vec<u16> = "PcRemoteSessionWatcher\0".encode_utf16().collect();
        let hinst = windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null());
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: std::ptr::null_mut(),
            hCursor: std::ptr::null_mut(),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class.as_ptr(),
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class.as_ptr(),
            class.as_ptr(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            util::log("Не удалось создать окно для отслеживания выключения");
            return;
        }
        windows_sys::Win32::System::RemoteDesktop::WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION);
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    });
}
