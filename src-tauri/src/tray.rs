// PC Remote — by MaDi75
// Copyright (c) 2026 MaDi75. All rights reserved.
//
// Иконка в трее: статус бота, включение, таймер.

use std::sync::{Arc, Mutex};
use tauri::image::Image;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, Wry};

use crate::state::{self, ConnState, Shared, Status};

pub struct TrayItems {
    status: MenuItem<Wry>,
    enabled: CheckMenuItem<Wry>,
    timer: MenuItem<Wry>,
    cancel: MenuItem<Wry>,
    online: Mutex<Option<bool>>,
}

static ICON_ON: &[u8] = include_bytes!("../icons/tray.png");
static ICON_OFF: &[u8] = include_bytes!("../icons/tray-off.png");

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Открыть PC Remote", true, None::<&str>)?;
    let status = MenuItem::with_id(app, "status", "Подключение…", false, None::<&str>)?;
    let enabled = CheckMenuItem::with_id(app, "toggle", "Бот включён", true, true, None::<&str>)?;
    let timer = MenuItem::with_id(app, "timer", "Таймер не установлен", false, None::<&str>)?;
    let cancel = MenuItem::with_id(app, "cancel", "Отменить таймер", false, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Выход", true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &open,
            &PredefinedMenuItem::separator(app)?,
            &status,
            &enabled,
            &PredefinedMenuItem::separator(app)?,
            &timer,
            &cancel,
            &PredefinedMenuItem::separator(app)?,
            &quit,
        ],
    )?;
    TrayIconBuilder::with_id("main")
        .icon(Image::from_bytes(ICON_OFF)?)
        .tooltip("PC Remote")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, ev| {
            let sh = app.state::<Arc<Shared>>().inner().clone();
            match ev.id().as_ref() {
                "open" => crate::show_main(app),
                "toggle" => {
                    let on = !sh.cfg.read().unwrap().enabled;
                    crate::set_enabled_inner(app, &sh, on);
                }
                "cancel" => {
                    crate::bot::cancel_timer(app);
                }
                "quit" => {
                    crate::session::mark_clean_exit();
                    app.exit(0)
                }
                _ => {}
            }
        })
        .on_tray_icon_event(|tray, ev| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev {
                crate::show_main(tray.app_handle());
            }
        })
        .build(app)?;
    app.manage(TrayItems { status, enabled, timer, cancel, online: Mutex::new(None) });
    if app.state::<Arc<Shared>>().cfg.read().unwrap().tray_hidden {
        set_hidden(app, true);
    }
    state::broadcast(app);
    Ok(())
}

/// Скрыть или показать значок в трее (управление скрытым режимом из Telegram).
pub fn set_hidden(app: &AppHandle, hidden: bool) {
    if let Some(tray) = app.tray_by_id("main") {
        let _ = tray.set_visible(!hidden);
    }
}

pub fn update(app: &AppHandle, st: &Status) {
    let Some(items) = app.try_state::<TrayItems>() else { return };
    let (label, tip) = match st.conn.state {
        ConnState::Setup => ("Бот не настроен".to_string(), "PC Remote — нужна настройка".to_string()),
        ConnState::Off => ("Бот выключен".into(), "PC Remote — выключен".into()),
        ConnState::Connecting => ("Подключение…".into(), "PC Remote — подключение".into()),
        ConnState::Online => {
            let name = if st.cfg.bot_username.is_empty() { String::new() } else { format!(" · @{}", st.cfg.bot_username) };
            (format!("В сети{name}"), format!("PC Remote — в сети{name}"))
        }
        ConnState::Error => (format!("Ошибка: {}", st.conn.error), "PC Remote — нет связи".into()),
    };
    let _ = items.status.set_text(label);
    let _ = items.enabled.set_checked(st.cfg.enabled);
    let _ = items.enabled.set_enabled(st.cfg.has_token);
    match &st.timer {
        Some(t) => {
            let at = chrono::DateTime::from_timestamp_millis(t.at)
                .map(|d| d.with_timezone(&chrono::Local).format("%H:%M").to_string())
                .unwrap_or_default();
            let _ = items.timer.set_text(format!("{} {} в {at}", t.action.icon(), t.action.verb()));
            let _ = items.cancel.set_enabled(true);
        }
        None => {
            let _ = items.timer.set_text("Таймер не установлен");
            let _ = items.cancel.set_enabled(false);
        }
    }
    let online = st.conn.state == ConnState::Online;
    let mut prev = items.online.lock().unwrap();
    if let Some(tray) = app.tray_by_id("main") {
        let _ = tray.set_tooltip(Some(tip));
        if *prev != Some(online) {
            if let Ok(img) = Image::from_bytes(if online { ICON_ON } else { ICON_OFF }) {
                let _ = tray.set_icon(Some(img));
            }
        }
    }
    *prev = Some(online);
}
