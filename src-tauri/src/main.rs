// PC Remote — by MaDi75
// Copyright (c) 2026 MaDi75. All rights reserved.
//
// Точка входа и команды для интерфейса.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod autostart;
mod bot;
mod clip;
mod config;
mod dpapi;
mod files;
mod hub;
mod input;
mod popup;
mod power;
mod procs;
mod record;
mod screen;
mod session;
mod state;
mod stats;
mod telegram;
mod tray;
mod updates;
mod util;
mod watch;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tauri::{AppHandle, Manager, State, WindowEvent};

use state::{journal, Shared};

#[used]
static BUILD_SIGNATURE: &str = "PC Remote — by MaDi75. Copyright (c) 2026 MaDi75. All rights reserved.";

type Sh<'a> = State<'a, Arc<Shared>>;

/// Окно должно оставаться скрытым (запуск в трей), пока пользователь сам его не откроет.
static KEEP_HIDDEN: AtomicBool = AtomicBool::new(false);

pub fn show_main(app: &AppHandle) {
    KEEP_HIDDEN.store(false, Ordering::SeqCst);
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

pub fn set_enabled_inner(app: &AppHandle, sh: &Shared, on: bool) {
    let _ = sh.update_cfg(|c| c.enabled = on);
    journal(app, "info", if on { "Бот включён" } else { "Бот выключен" });
    sh.restart_bot();
    state::broadcast(app);
}

// ---------- Состояние ----------

#[tauri::command]
fn get_status(sh: Sh) -> state::Status {
    state::status(&sh)
}

#[tauri::command]
fn set_enabled(app: AppHandle, sh: Sh, on: bool) {
    set_enabled_inner(&app, &sh, on);
}

#[tauri::command]
fn save_prefs(app: AppHandle, sh: Sh, prefs: config::Prefs) -> Result<(), String> {
    sh.update_cfg(|c| {
        c.confirm_dangerous = prefs.confirm_dangerous;
        c.notify_startup = prefs.notify_startup;
        c.notify_intruders = prefs.notify_intruders;
        c.notify_shutdown = prefs.notify_shutdown;
        c.notify_logon = prefs.notify_logon;
        c.start_minimized = prefs.start_minimized;
    })?;
    state::broadcast(&app);
    Ok(())
}

// ---------- Подключение ----------

#[tauri::command]
async fn set_token(app: AppHandle, sh: Sh<'_>, token: String) -> Result<String, String> {
    let token: String = token.chars().filter(|c| !c.is_whitespace()).collect();
    if !telegram::looks_like_token(&token) {
        return Err("Это не похоже на токен. Он выглядит так: 123456789:AAH…, его выдаёт @BotFather".into());
    }
    let me = telegram::Api::new(&token).get_me().await.map_err(|e| {
        let s = e.to_string();
        let mut c = s.chars();
        c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or(s)
    })?;
    let name = me["username"].as_str().unwrap_or_default().to_string();
    let enc = dpapi::protect(&token)?;
    sh.update_cfg(|c| {
        c.token_enc = enc;
        c.bot_username = name.clone();
        c.enabled = true;
    })?;
    journal(&app, "info", &format!("Подключён бот @{name}"));
    sh.restart_bot();
    state::broadcast(&app);
    Ok(name)
}

#[tauri::command]
fn remove_token(app: AppHandle, sh: Sh) -> Result<(), String> {
    sh.update_cfg(|c| {
        c.token_enc.clear();
        c.bot_username.clear();
    })?;
    journal(&app, "info", "Токен бота удалён");
    sh.restart_bot();
    state::broadcast(&app);
    Ok(())
}

#[tauri::command]
fn new_pair_code(app: AppHandle, sh: Sh) -> String {
    let code = state::new_pair_code();
    *sh.pair_code.lock().unwrap() = code.clone();
    state::broadcast(&app);
    code
}

/// QR-код ссылки t.me/<бот>?start=<код> в виде SVG.
#[tauri::command]
fn pair_qr(sh: Sh) -> Option<String> {
    let bot = sh.cfg.read().unwrap().bot_username.clone();
    if bot.is_empty() {
        return None;
    }
    let url = format!("https://t.me/{bot}?start={}", sh.pair_code.lock().unwrap());
    let code = qrcode::QrCode::with_error_correction_level(url.as_bytes(), qrcode::EcLevel::M).ok()?;
    Some(
        code.render::<qrcode::render::svg::Color>()
            .min_dimensions(200, 200)
            .quiet_zone(false)
            .dark_color(qrcode::render::svg::Color("currentColor"))
            .light_color(qrcode::render::svg::Color("transparent"))
            .build(),
    )
}

#[tauri::command]
async fn unpair(app: AppHandle, sh: Sh<'_>) -> Result<(), String> {
    let old = bot::owner_api(&sh);
    let name = sh.cfg.read().unwrap().owner_name.clone();
    sh.update_cfg(|c| {
        c.owner_id = None;
        c.owner_name.clear();
    })?;
    *sh.pair_code.lock().unwrap() = state::new_pair_code();
    journal(&app, "info", &format!("Владелец {name} отвязан"));
    state::broadcast(&app);
    if let Some((api, owner)) = old {
        bot::notify_unpaired(api, owner).await;
    }
    Ok(())
}

#[tauri::command]
async fn send_test(sh: Sh<'_>) -> Result<(), String> {
    let (api, owner) = bot::owner_api(&sh).ok_or("Сначала подключи бота и привяжи Telegram")?;
    api.send(
        owner,
        &format!("🔔 <b>Проверка связи</b>\nКомпьютер {} на связи.", util::esc(&util::computer_name())),
        Some(telegram::keyboard(vec![vec![telegram::btn("🏠 Открыть меню", "m")]])),
    )
    .await
    .map(|_| ())
    .map_err(|e| e.to_string())
}

// ---------- Журнал, статистика, таймер ----------

#[tauri::command]
fn journal_list(sh: Sh) -> Vec<state::Entry> {
    sh.journal.lock().unwrap().iter().rev().cloned().collect()
}

#[tauri::command]
fn journal_clear(app: AppHandle) {
    state::clear_journal(&app);
}

#[tauri::command]
async fn get_stats() -> Result<stats::Snapshot, String> {
    tauri::async_runtime::spawn_blocking(stats::snapshot).await.map_err(|e| e.to_string())
}

#[tauri::command]
fn set_timer(app: AppHandle, minutes: i64, action: power::Action) -> Result<state::Timer, String> {
    if !(1..=1440).contains(&minutes) {
        return Err("От 1 минуты до 24 часов".into());
    }
    Ok(bot::set_timer(&app, util::now_ms() + minutes * 60_000, action))
}

#[tauri::command]
fn cancel_timer(app: AppHandle) -> bool {
    bot::cancel_timer(&app)
}

// ---------- Система ----------

#[tauri::command]
fn get_autostart() -> bool {
    autostart::is_enabled()
}

#[tauri::command]
fn set_autostart(app: AppHandle, on: bool) -> Result<bool, String> {
    autostart::set(on)?;
    let now = autostart::is_enabled();
    journal(&app, "info", if now { "Автозапуск включён" } else { "Автозапуск выключен" });
    Ok(now)
}

#[tauri::command]
fn open_url(url: String) {
    if url.starts_with("https://") || url.starts_with("tg://") {
        util::open(&url);
    }
}

#[tauri::command]
async fn pick_files_dir(app: AppHandle, sh: Sh<'_>) -> Result<bool, String> {
    let start = sh.cfg.read().unwrap().files_dir();
    let start = if start.exists() { start } else { files::known_folder(files::Known::Downloads) };
    let Some(dir) = tauri::async_runtime::spawn_blocking(move || files::pick_folder(&start)).await.ok().flatten() else {
        return Ok(false);
    };
    sh.update_cfg(|c| c.files_dir = dir.to_string_lossy().into_owned())?;
    journal(&app, "info", &format!("Файлы из Telegram теперь сохраняются в {}", dir.display()));
    state::broadcast(&app);
    Ok(true)
}

#[tauri::command]
fn reset_files_dir(app: AppHandle, sh: Sh) -> Result<(), String> {
    sh.update_cfg(|c| c.files_dir.clear())?;
    state::broadcast(&app);
    Ok(())
}

#[tauri::command]
fn open_files_dir(sh: Sh) -> Result<(), String> {
    let dir = sh.cfg.read().unwrap().files_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("Не удалось создать папку: {e}"))?;
    let _ = std::process::Command::new("explorer.exe").arg(dir).spawn();
    Ok(())
}

#[tauri::command]
fn open_data_dir() {
    let _ = util::hidden("explorer.exe").arg(util::data_dir()).spawn();
}

#[tauri::command]
fn set_tray_hidden(app: AppHandle, sh: Sh, hidden: bool) -> Result<(), String> {
    sh.update_cfg(|c| c.tray_hidden = hidden)?;
    tray::set_hidden(&app, hidden);
    journal(&app, "info", if hidden { "Пульт скрыт из трея" } else { "Пульт показан в трее" });
    state::broadcast(&app);
    Ok(())
}

#[tauri::command]
fn shortcut_add(app: AppHandle, sh: Sh, name: String, path: String) -> Result<(), String> {
    let path = path.trim().to_string();
    if path.is_empty() {
        return Err("Не выбран файл".into());
    }
    let name = {
        let n = name.trim();
        if n.is_empty() {
            files::display_name(std::path::Path::new(&path)).trim_end_matches(".exe").trim_end_matches(".lnk").to_string()
        } else {
            n.to_string()
        }
    };
    sh.update_cfg(|c| c.shortcuts.push(config::Shortcut { name, path }))?;
    state::broadcast(&app);
    Ok(())
}

#[tauri::command]
fn shortcut_remove(app: AppHandle, sh: Sh, index: usize) -> Result<(), String> {
    sh.update_cfg(|c| {
        if index < c.shortcuts.len() {
            c.shortcuts.remove(index);
        }
    })?;
    state::broadcast(&app);
    Ok(())
}

#[tauri::command]
async fn pick_exe() -> Option<String> {
    tauri::async_runtime::spawn_blocking(|| files::pick_file().map(|p| p.to_string_lossy().into_owned()))
        .await
        .ok()
        .flatten()
}

#[tauri::command]
fn app_info() -> serde_json::Value {
    serde_json::json!({
        "version": env!("CARGO_PKG_VERSION"),
        "author": "MaDi75",
        "host": util::computer_name(),
        "dataDir": util::data_dir().to_string_lossy(),
    })
}

fn has_minimized_flag<S: AsRef<str>>(args: &[S]) -> bool {
    args.iter().any(|a| a.as_ref() == "--minimized")
}

/// Сразу после входа в Windows панель задач может быть не готова — пробуем снова в течение минуты.
fn create_tray_with_retry(app: &AppHandle) {
    let Err(e) = tray::create(app) else { return };
    util::log(&format!("Трей пока недоступен ({e}), пробую ещё раз"));
    let app = app.clone();
    std::thread::spawn(move || {
        for _ in 0..30 {
            std::thread::sleep(std::time::Duration::from_secs(2));
            let (tx, rx) = std::sync::mpsc::channel();
            let h = app.clone();
            if app.run_on_main_thread(move || { let _ = tx.send(tray::create(&h).is_ok()); }).is_err() {
                return;
            }
            if rx.recv().unwrap_or(false) {
                return;
            }
        }
        let h = app.clone();
        let _ = app.run_on_main_thread(move || show_main(&h));
    });
}

fn main() {
    let first_run = !util::data_dir().join("config.json").exists();
    let cfg = config::load();
    if first_run {
        // Пульт имеет смысл, только если запускается вместе с Windows.
        let _ = autostart::set(true);
        let _ = config::save(&cfg);
    }
    let args: Vec<String> = std::env::args().collect();
    // Пока бот не настроен, окно всегда показываем — иначе непонятно, что делать.
    // Из TrayHub (--hub=open) окно нужно показать, даже сразу после включения ПК.
    let hub_action = hub::action(&args);
    let start_minimized = !cfg.token_enc.is_empty()
        && cfg.owner_id.is_some()
        && hub_action.as_deref() != Some("open")
        && (hub_action.is_some()
            || cfg.start_minimized
            || has_minimized_flag(&args)
            || (util::uptime_secs() < 180 && autostart::is_enabled()));
    KEEP_HIDDEN.store(start_minimized, Ordering::SeqCst);
    let shared = Arc::new(Shared::new(cfg));

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            if let Some(a) = hub::action(&args) {
                tray::handle(app, &a);
            } else if !has_minimized_flag(&args) {
                show_main(app);
            }
        }))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(shared.clone())
        .setup(move |app| {
            stats::start_sampler();
            watch::start();
            state::start_heartbeat(shared.clone());
            session::start(app.handle().clone(), shared.clone());
            hub::watch(app.handle(), tray::apply_hub);
            updates::start(app.handle(), state::broadcast);
            create_tray_with_retry(app.handle());
            journal(app.handle(), "info", "PC Remote запущен");
            bot::start(app.handle().clone());
            if start_minimized {
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.hide();
                }
            } else {
                show_main(app.handle());
            }
            Ok(())
        })
        .on_page_load(|webview, _| {
            if KEEP_HIDDEN.load(Ordering::SeqCst) {
                let _ = webview.window().hide();
            }
        })
        .on_window_event(|w, e| {
            if let WindowEvent::CloseRequested { api, .. } = e {
                api.prevent_close();
                let _ = w.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_status,
            set_enabled,
            save_prefs,
            set_token,
            remove_token,
            new_pair_code,
            pair_qr,
            unpair,
            send_test,
            journal_list,
            journal_clear,
            get_stats,
            set_timer,
            cancel_timer,
            get_autostart,
            set_autostart,
            open_url,
            open_data_dir,
            pick_files_dir,
            reset_files_dir,
            open_files_dir,
            app_info,
            set_tray_hidden,
            shortcut_add,
            shortcut_remove,
            pick_exe,
        ])
        .run(tauri::generate_context!())
        .expect("PC Remote failed to start");
}
