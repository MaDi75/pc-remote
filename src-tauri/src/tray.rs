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
    update: MenuItem<Wry>,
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
    let (upd_label, upd_on) = crate::updates::menu_label();
    let update = MenuItem::with_id(app, "update", upd_label, upd_on, None::<&str>)?;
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
            &update,
            &quit,
        ],
    )?;
    TrayIconBuilder::with_id("main")
        .icon(Image::from_bytes(ICON_OFF)?)
        .tooltip("PC Remote")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, ev| handle(app, ev.id().as_ref()))
        .on_tray_icon_event(|tray, ev| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev {
                crate::show_main(tray.app_handle());
            }
        })
        .build(app)?;
    app.manage(TrayItems { status, enabled, timer, cancel, update, online: Mutex::new(None) });
    refresh_visible(app);
    state::broadcast(app);
    Ok(())
}

fn stealth(app: &AppHandle) -> bool {
    app.state::<Arc<Shared>>().cfg.read().unwrap().tray_hidden
}

/// Значок виден, только если нет скрытого режима и не запущен TrayHub.
fn refresh_visible(app: &AppHandle) {
    let visible = !stealth(app) && !crate::hub::tray_hidden();
    if let Some(tray) = app.tray_by_id("main") {
        let _ = tray.set_visible(visible);
    }
}

/// Скрыть или показать значок в трее (управление скрытым режимом из Telegram).
/// В скрытом режиме пульта нет и в TrayHub — иначе его можно было бы закрыть оттуда.
pub fn set_hidden(app: &AppHandle, hidden: bool) {
    refresh_visible(app);
    if hidden {
        crate::hub::withdraw(HUB_ID);
    }
}

/// TrayHub запущен — прячем свой значок; закрылся — возвращаем.
pub fn apply_hub(app: &AppHandle, _hub_running: bool) {
    refresh_visible(app);
}

/// Нажатие пункта меню — из своего трея или из TrayHub (`--hub=<id>`).
pub fn handle(app: &AppHandle, id: &str) {
    // В скрытом режиме управлять пультом можно только из Telegram:
    // `pc-remote.exe --hub=quit` не должен его закрывать.
    if stealth(app) {
        return;
    }
    if crate::updates::handle(app, id) {
        return;
    }
    let sh = app.state::<Arc<Shared>>().inner().clone();
    match id {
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
}

const HUB_ID: &str = "pcremote";

/// То же меню — для TrayHub.
fn publish(app: &AppHandle, st: &Status, status: &str, timer: &str, has_timer: bool) {
    use crate::hub::{self, Item};
    if stealth(app) {
        hub::withdraw(HUB_ID);
        return;
    }
    let items = vec![
        Item::action("open", "Открыть PC Remote"),
        Item::Sep,
        Item::check("toggle", "Бот включён", st.cfg.enabled).enabled(st.cfg.has_token),
        Item::Sep,
        Item::info(timer),
        Item::action("cancel", "Отменить таймер").enabled(has_timer),
        Item::Sep,
        Item::action("update", crate::updates::menu_label().0).enabled(crate::updates::menu_label().1),
        Item::action("quit", "Выход"),
    ];
    // Внимание: бот включён, но связи с Telegram нет — или вышло обновление.
    let attention = if st.cfg.enabled && st.cfg.has_token && st.conn.state == ConnState::Error {
        Some("Нет связи с Telegram".to_string())
    } else {
        crate::updates::attention()
    };
    hub::put_icon(HUB_ID, if st.conn.state == ConnState::Online { ICON_ON } else { ICON_OFF });
    hub::publish_full(HUB_ID, "PC Remote", status, attention.as_deref(), &items);
}

pub fn update(app: &AppHandle, st: &Status) {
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
    let timer = match &st.timer {
        Some(t) => {
            let at = chrono::DateTime::from_timestamp_millis(t.at)
                .map(|d| d.with_timezone(&chrono::Local).format("%H:%M").to_string())
                .unwrap_or_default();
            format!("{} {} в {at}", t.action.icon(), t.action.verb())
        }
        None => "Таймер не установлен".to_string(),
    };
    publish(app, st, &label, &timer, st.timer.is_some());
    let Some(items) = app.try_state::<TrayItems>() else { return };
    let _ = items.status.set_text(&label);
    let _ = items.enabled.set_checked(st.cfg.enabled);
    let _ = items.enabled.set_enabled(st.cfg.has_token);
    let _ = items.timer.set_text(&timer);
    let _ = items.cancel.set_enabled(st.timer.is_some());
    let (upd_label, upd_on) = crate::updates::menu_label();
    let _ = items.update.set_text(upd_label);
    let _ = items.update.set_enabled(upd_on);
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
