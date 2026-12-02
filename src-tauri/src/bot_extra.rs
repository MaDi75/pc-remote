// PC Remote — by MaDi75
// Copyright (c) 2026 MaDi75. All rights reserved.
//
// Бот: запись экрана, мышь и клавиатура, сообщение на экран, быстрый запуск, скрытый режим.

use serde_json::Value;

use super::{cut, Ctx, Panel};
use crate::state::{journal, Shared};
use crate::telegram::{btn, keyboard};
use crate::{screen, util};

fn menu_btn() -> Value {
    btn("🏠 Меню", "m")
}

// ---------- Меню «Ещё» ----------

pub(super) fn more_panel(sh: &Shared) -> Panel {
    let hidden = sh.cfg.read().unwrap().tray_hidden;
    let stealth = if hidden { btn("👁 Показать пульт", "show") } else { btn("🙈 Скрыть пульт", "hide") };
    (
        "🧰 <b>Дополнительно</b>\nУправление, живой экран, запись и наблюдение.".into(),
        keyboard(vec![
            vec![btn("🔴 Живой экран", "lv:s:a"), btn("🎥 Запись экрана", "rec")],
            vec![btn("🪟 Что открыто", "win")],
            vec![btn("⌨️ Клавиши", "kb"), btn("🖱 Мышь", "ms")],
            vec![btn("🚀 Быстрый запуск", "ql"), btn("💬 Сообщение на экран", "say")],
            vec![stealth],
            vec![menu_btn()],
        ]),
    )
}

// ---------- Запись экрана ----------

/// Код монитора для кнопок: «a» — все, иначе номер.
pub(super) fn which_of(code: &str) -> Option<usize> {
    if code == "a" {
        None
    } else {
        code.parse().ok().or(Some(0))
    }
}

fn which_name(which: Option<usize>, mons: usize) -> String {
    match which {
        Some(i) => format!("монитор {} из {mons}", i + 1),
        None if mons > 1 => format!("все мониторы ({mons})"),
        None => "экран".into(),
    }
}

pub(super) async fn record_panel(which: Option<usize>) -> Panel {
    let mons = tokio::task::spawn_blocking(screen::monitor_count).await.unwrap_or(1).max(1);
    let which = match which {
        Some(i) if i < mons => Some(i),
        None => None,
        _ => Some(0),
    };
    let code = which.map(|i| i.to_string()).unwrap_or_else(|| "a".into());
    let mut rows = vec![vec![
        btn("3 сек", &format!("rec:3:{code}")),
        btn("6 сек", &format!("rec:6:{code}")),
        btn("10 сек", &format!("rec:10:{code}")),
    ]];
    if mons > 1 {
        let mut r = vec![btn(if which.is_none() { "• Все •" } else { "Все" }, "rec:p:a")];
        for i in 0..mons.min(4) {
            let label = if which == Some(i) { format!("• {} •", i + 1) } else { format!("Монитор {}", i + 1) };
            r.push(btn(&label, &format!("rec:p:{i}")));
        }
        rows.push(r);
    }
    rows.push(vec![btn("◀ Ещё", "more"), menu_btn()]);
    (
        format!(
            "🎥 <b>Запись экрана</b>\nСниму короткое видео (GIF) · {}.\nВыбери {}длительность:",
            which_name(which, mons),
            if mons > 1 { "монитор и " } else { "" }
        ),
        keyboard(rows),
    )
}

pub(super) async fn do_record(ctx: &Ctx, chat: i64, secs: u32, which: Option<usize>) {
    ctx.api.action(chat, "upload_video").await;
    let r = tokio::task::spawn_blocking(move || crate::record::gif(secs, which)).await.unwrap_or_else(|e| Err(e.to_string()));
    let mons = screen::monitor_count().max(1);
    match r {
        Ok(bytes) => {
            let caption = format!(
                "🎥 <b>{}</b> · {} · запись {secs} с · {}",
                util::esc(&util::computer_name()),
                which_name(which, mons),
                chrono::Local::now().format("%H:%M:%S")
            );
            let name = format!("screen_{}.gif", chrono::Local::now().format("%Y-%m-%d_%H-%M-%S"));
            let kb = keyboard(vec![vec![btn("🔄 Ещё раз", "rec"), menu_btn()]]);
            match ctx.api.send_file("sendAnimation", "animation", chat, bytes, &name, "image/gif", &caption, Some(kb)).await {
                Ok(_) => journal(&ctx.app, "cmd", &format!("🎥 Запись экрана ({secs} с)")),
                Err(e) => {
                    journal(&ctx.app, "error", &format!("Не удалось отправить запись: {e}"));
                    let _ = ctx.api.send(chat, &format!("❌ Не удалось отправить запись: {}", util::esc(&e.to_string())), None).await;
                }
            }
        }
        Err(e) => {
            journal(&ctx.app, "error", &format!("Запись экрана: {e}"));
            let _ = ctx.api.send(chat, &format!("❌ {}", util::esc(&e)), None).await;
        }
    }
}

// ---------- Клавиатура ----------

pub(super) fn keys_panel() -> Panel {
    (
        "⌨️ <b>Клавиши</b>\nНажми — отправлю клавишу активному окну на ПК.\n<i>Напечатать текст: пришли</i> <code>/type привет</code>".into(),
        keyboard(vec![
            vec![btn("⏎ Enter", "kb:enter"), btn("Esc", "kb:esc"), btn("Tab", "kb:tab")],
            vec![btn("⌫", "kb:bsp"), btn("Del", "kb:del"), btn("␣ Пробел", "kb:space")],
            vec![btn("←", "kb:left"), btn("↑", "kb:up"), btn("↓", "kb:down"), btn("→", "kb:right")],
            vec![btn("Ctrl+C", "kb:copy"), btn("Ctrl+V", "kb:paste"), btn("Ctrl+Z", "kb:undo")],
            vec![btn("Alt+F4", "kb:altf4"), btn("⊞ Win", "kb:win"), btn("Диспетчер", "kb:taskmgr")],
            vec![btn("◀ Ещё", "more"), menu_btn()],
        ]),
    )
}

pub(super) async fn do_key(ctx: &Ctx, key: String) -> String {
    let tip = tokio::task::spawn_blocking(move || crate::input::key_action(&key).map(|s| s.to_string()))
        .await
        .ok()
        .flatten();
    match tip {
        Some(t) => {
            journal(&ctx.app, "cmd", &format!("⌨️ {t}"));
            t
        }
        None => "Неизвестная клавиша".into(),
    }
}

/// Напечатать текст (команда /type).
pub(super) async fn do_type(ctx: &Ctx, text: &str) -> String {
    let t = text.to_string();
    let n = t.chars().count();
    let _ = tokio::task::spawn_blocking(move || crate::input::type_text(&t)).await;
    journal(&ctx.app, "cmd", &format!("⌨️ Напечатан текст ({n} симв.)"));
    format!("⌨️ Напечатал {n} симв. в активном окне ПК")
}

// ---------- Мышь ----------

pub(super) fn mouse_panel() -> Panel {
    (
        "🖱 <b>Мышь</b>\nСтрелки двигают курсор, кнопки — клики и прокрутка.".into(),
        keyboard(vec![
            vec![btn("·", "ms:n"), btn("⬆", "ms:u"), btn("·", "ms:n")],
            vec![btn("⬅", "ms:l"), btn("🖱 клик", "ms:cl"), btn("➡", "ms:r")],
            vec![btn("·", "ms:n"), btn("⬇", "ms:d"), btn("·", "ms:n")],
            vec![btn("Правый клик", "ms:rc"), btn("Двойной", "ms:dc")],
            vec![btn("Прокрутка ↑", "ms:su"), btn("Прокрутка ↓", "ms:sd")],
            vec![btn("◀ Ещё", "more"), menu_btn()],
        ]),
    )
}

pub(super) async fn do_mouse(ctx: &Ctx, op: String) -> String {
    let tip = tokio::task::spawn_blocking(move || crate::input::mouse_action(&op).map(|s| s.to_string()))
        .await
        .ok()
        .flatten();
    match tip {
        Some(t) => {
            journal(&ctx.app, "cmd", &format!("🖱 {t}"));
            t
        }
        None => "Непонятное действие".into(),
    }
}

// ---------- Наблюдение ----------

pub(super) async fn watch_panel() -> Panel {
    let (title, exe, idle, top) = tokio::task::spawn_blocking(crate::watch::snapshot)
        .await
        .unwrap_or((String::new(), String::new(), false, Vec::new()));
    let mut t = String::from("🪟 <b>Что сейчас открыто</b>\n");
    if exe.is_empty() {
        t += "Активное окно определить не удалось.";
    } else {
        t += &format!("Активно: <b>{}</b>", util::esc(&exe));
        if !title.is_empty() {
            t += &format!("\n<i>{}</i>", util::esc(&cut(&title, 80)));
        }
        if idle {
            t += "\n💤 За компьютером сейчас никого — нет ввода.";
        }
    }
    if top.is_empty() {
        t += "\n\n<i>Статистика за сегодня пока пустая.</i>";
    } else {
        t += "\n\n<b>Время за программами сегодня</b>\n";
        for (n, s) in &top {
            t += &format!("• {} — {}\n", util::esc(n), util::fmt_duration(*s));
        }
    }
    (t, keyboard(vec![vec![btn("🔄 Обновить", "win"), btn("◀ Ещё", "more")], vec![menu_btn()]]))
}

// ---------- Быстрый запуск ----------

pub(super) fn apps_panel(sh: &Shared) -> Panel {
    let list = sh.cfg.read().unwrap().shortcuts.clone();
    let mut rows: Vec<Vec<Value>> =
        list.iter().enumerate().map(|(i, s)| vec![btn(&format!("🚀 {}", cut(&s.name, 40)), &format!("ql:{i}"))]).collect();
    rows.push(vec![btn("◀ Ещё", "more"), menu_btn()]);
    let text = if list.is_empty() {
        "🚀 <b>Быстрый запуск</b>\nСписок пуст. Добавь программы в окне PC Remote: «Настройки» → «Быстрый запуск»."
            .to_string()
    } else {
        "🚀 <b>Быстрый запуск</b>\nНажми, чтобы запустить программу на ПК.".to_string()
    };
    (text, keyboard(rows))
}

pub(super) async fn do_launch(ctx: &Ctx, idx: usize) -> String {
    let sc = ctx.sh.cfg.read().unwrap().shortcuts.get(idx).cloned();
    let Some(sc) = sc else { return "Список устарел — открой «Быстрый запуск» заново".into() };
    let p = std::path::PathBuf::from(&sc.path);
    let r = tokio::task::spawn_blocking(move || crate::files::open(&p)).await.unwrap_or_else(|e| Err(e.to_string()));
    match r {
        Ok(()) => {
            journal(&ctx.app, "cmd", &format!("🚀 Запуск: {}", sc.name));
            format!("🚀 Запускаю {}", sc.name)
        }
        Err(e) => format!("❌ {e}"),
    }
}

// ---------- Сообщение на экран ----------

pub(super) fn say_panel() -> Panel {
    (
        "💬 <b>Сообщение на экран ПК</b>\nОтправь команду <code>/say текст</code> — он всплывёт окном поверх всех на компьютере. \
         Или просто пришли текст и выбери «Показать на экране»."
            .into(),
        keyboard(vec![vec![btn("◀ Ещё", "more"), menu_btn()]]),
    )
}

pub(super) fn do_say(ctx: &Ctx, text: &str) {
    crate::popup::show(text, "Сообщение");
    journal(&ctx.app, "cmd", &format!("💬 Сообщение на экран: {}", cut(text, 60)));
}

// ---------- Скрытый режим ----------

pub(super) fn hide(ctx: &Ctx) {
    let _ = ctx.sh.update_cfg(|c| c.tray_hidden = true);
    crate::tray::set_hidden(&ctx.app, true);
    journal(&ctx.app, "info", "Пульт скрыт из трея (по команде из Telegram)");
    crate::state::broadcast(&ctx.app);
}

pub(super) fn reveal(ctx: &Ctx) {
    let _ = ctx.sh.update_cfg(|c| c.tray_hidden = false);
    crate::tray::set_hidden(&ctx.app, false);
    journal(&ctx.app, "info", "Пульт снова виден в трее");
    crate::state::broadcast(&ctx.app);
}

pub(super) fn quit_panel() -> Panel {
    (
        "⏹ <b>Закрыть PC Remote?</b>\nПрограмма полностью выключится, и пульт перестанет принимать команды до следующего запуска компьютера (или ручного запуска).".into(),
        keyboard(vec![vec![btn("✅ Да, закрыть", "qt:y")], vec![btn("✖ Отмена", "m")]]),
    )
}

// ---------- Предложение по присланному тексту/ссылке ----------

fn store(ctx: &Ctx, text: &str) -> String {
    let key = format!("{:06x}", rand::random::<u32>() & 0xff_ffff);
    let mut c = ctx.sh.clips.lock().unwrap();
    c.push_back((key.clone(), text.to_string()));
    while c.len() > 30 {
        c.pop_front();
    }
    key
}

fn is_url(t: &str) -> bool {
    let t = t.trim();
    (t.starts_with("http://") || t.starts_with("https://")) && !t.chars().any(char::is_whitespace)
}

/// Прислали обычный текст или ссылку — предлагаем, что с ними сделать.
pub(super) async fn offer(ctx: &Ctx, chat: i64, text: &str) {
    let key = store(ctx, text);
    if is_url(text) {
        let _ = ctx
            .api
            .send(
                chat,
                &format!("🔗 <b>Ссылка</b>\n<i>{}</i>", util::esc(&cut(text, 200))),
                Some(keyboard(vec![
                    vec![btn("🌐 Открыть на ПК", &format!("ou:{key}"))],
                    vec![btn("📋 В буфер", &format!("cb:s:{key}"))],
                    vec![menu_btn()],
                ])),
            )
            .await;
    } else {
        let _ = ctx
            .api
            .send(
                chat,
                &format!("✍ <b>Текст</b>\n<i>{}</i>", util::esc(&cut(text, 300))),
                Some(keyboard(vec![
                    vec![btn("📋 В буфер", &format!("cb:s:{key}")), btn("📋 И вставить", &format!("cb:v:{key}"))],
                    vec![btn("💬 Показать на экране ПК", &format!("scr:{key}"))],
                    vec![menu_btn()],
                ])),
            )
            .await;
    }
}

/// Достать сохранённый текст по ключу.
pub(super) fn stored(ctx: &Ctx, key: &str) -> Option<String> {
    ctx.sh.clips.lock().unwrap().iter().find(|(k, _)| k == key).map(|(_, t)| t.clone())
}
