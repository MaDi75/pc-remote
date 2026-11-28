// PC Remote — by MaDi75
// Copyright (c) 2026 MaDi75. All rights reserved.
//
// Бот: файлы (обзор папок, отправка, приём) и буфер обмена.

use serde_json::Value;
use std::path::{Path, PathBuf};

use super::{add_pending, cut, send_panel, when, Ctx, Panel, CONFIRM_SECS};
use crate::files::{self as fsx, Item, Known};
use crate::state::{journal, PendingKind, Shared};
use crate::telegram::{btn, keyboard, Error};
use crate::{clip, util};

/// Сколько строк-кнопок в одной странице папки.
const PAGE: usize = 10;

fn menu_btn() -> Value {
    btn("🏠 Меню", "m")
}

fn code(p: &Path) -> String {
    format!("<code>{}</code>", util::esc(&p.to_string_lossy()))
}

fn label(it: &Item) -> String {
    let name = cut(&it.name, 40);
    if it.is_dir {
        format!("{} {name}", fsx::icon(it))
    } else {
        format!("{} {name} · {}", fsx::icon(it), fsx::size(it.size))
    }
}

fn open_btn(sh: &Shared, it: &Item) -> Value {
    btn(&label(it), &format!("fo:{}", sh.path_id(&it.path)))
}

// ---------- Обзор ----------

pub(super) async fn root_panel(sh: &Shared) -> Panel {
    let disks = tokio::task::spawn_blocking(|| {
        let mut v: Vec<(String, u64)> = sysinfo::Disks::new_with_refreshed_list()
            .map(|d| {
                d.iter()
                    .filter(|d| d.total_space() > 0)
                    .map(|d| (d.mount_point().to_string_lossy().into_owned(), d.available_space()))
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        v.dedup_by(|a, b| a.0 == b.0);
        v
    })
    .await
    .unwrap_or_default();
    let recv = sh.cfg.read().unwrap().files_dir();
    let folder = |k: Known, title: &str| btn(title, &format!("fo:{}", sh.path_id(&fsx::known_folder(k))));
    let mut rows = vec![
        vec![folder(Known::Desktop, "🖥 Рабочий стол"), folder(Known::Downloads, "📥 Загрузки")],
        vec![folder(Known::Documents, "📄 Документы"), folder(Known::Pictures, "🖼 Изображения")],
        vec![btn("📨 Присланные боту", &format!("fo:{}", sh.path_id(&recv))), btn("🕘 Недавние", "fs:r")],
    ];
    for pair in disks.chunks(2) {
        rows.push(
            pair.iter()
                .map(|(m, free)| {
                    let id = sh.path_id(Path::new(m));
                    btn(&format!("💽 {} · {} своб.", m.trim_end_matches('\\'), fsx::size(*free)), &format!("fo:{id}"))
                })
                .collect(),
        );
    }
    rows.push(vec![menu_btn()]);
    let text = format!(
        "📁 <b>Файлы</b>\nВыбери папку или пришли путь, например <code>D:\\загрузки</code>.\n\n\
         📥 <b>Закинуть на ПК</b> — просто отправь сюда файл или фото. Сохраню в {}",
        code(&recv)
    );
    (text, keyboard(rows))
}

pub(super) async fn recent_panel(sh: &Shared) -> Panel {
    let list = tokio::task::spawn_blocking(|| fsx::recent(12)).await.unwrap_or_default();
    let mut rows: Vec<Vec<Value>> = list.iter().map(|it| vec![open_btn(sh, it)]).collect();
    rows.push(vec![btn("🔄 Обновить", "fs:r"), btn("◀ Файлы", "fs")]);
    let text = if list.is_empty() {
        "🕘 <b>Недавние файлы</b>\nВ «Загрузках» и на рабочем столе пусто.".to_string()
    } else {
        "🕘 <b>Недавние файлы</b>\nСвежие файлы из «Загрузок» и с рабочего стола. Нажми, чтобы получить.".to_string()
    };
    (text, keyboard(rows))
}

/// Папка → список, файл → карточка.
pub(super) async fn open_panel(sh: &Shared, path: PathBuf, page: usize) -> Panel {
    let p = path.clone();
    let info = tokio::task::spawn_blocking(move || fsx::item(&p)).await.ok().flatten();
    let Some(it) = info else {
        return (
            format!("❌ <b>Не найдено</b>\n{}\nВозможно, файл переместили или удалили.", code(&path)),
            keyboard(vec![vec![btn("◀ Файлы", "fs"), menu_btn()]]),
        );
    };
    if it.is_dir {
        dir_panel(sh, &it, page).await
    } else {
        file_card(sh, &it)
    }
}

fn up_btn(sh: &Shared, p: &Path) -> Value {
    match p.parent() {
        Some(parent) => btn("⬆ Вверх", &format!("fo:{}", sh.path_id(parent))),
        None => btn("💽 Диски", "fs"),
    }
}

async fn dir_panel(sh: &Shared, it: &Item, page: usize) -> Panel {
    let p = it.path.clone();
    let r = tokio::task::spawn_blocking(move || fsx::list_dir(&p)).await.unwrap_or_else(|e| Err(e.to_string()));
    let id = sh.path_id(&it.path);
    let title = format!("📂 <b>{}</b>\n{}", util::esc(&it.name), code(&it.path));
    let list = match r {
        Ok(l) => l,
        Err(e) => {
            return (
                format!("{title}\n\n❌ {}", util::esc(&e)),
                keyboard(vec![vec![up_btn(sh, &it.path), menu_btn()]]),
            )
        }
    };
    let dirs = list.iter().filter(|i| i.is_dir).count();
    let files = list.len() - dirs;
    let pages = list.len().div_ceil(PAGE).max(1);
    let page = page.min(pages - 1);
    let mut text = format!("{title}\n");
    text += &match (dirs, files) {
        (0, 0) => "Папка пустая.".to_string(),
        _ => format!(
            "{dirs} {} · {files} {}{}",
            util::plural(dirs as u64, "папка", "папки", "папок"),
            util::plural(files as u64, "файл", "файла", "файлов"),
            if files > 1 { " (новые выше)" } else { "" }
        ),
    };
    let mut rows: Vec<Vec<Value>> = list.iter().skip(page * PAGE).take(PAGE).map(|i| vec![open_btn(sh, i)]).collect();
    if pages > 1 {
        let prev = if page > 0 { btn("◀", &format!("fo:{id}:{}", page - 1)) } else { btn("·", "fs:n") };
        let next = if page + 1 < pages { btn("▶", &format!("fo:{id}:{}", page + 1)) } else { btn("·", "fs:n") };
        rows.push(vec![prev, btn(&format!("{} / {pages}", page + 1), "fs:n"), next]);
    }
    let mut bottom = vec![up_btn(sh, &it.path)];
    if files > 0 && it.path.parent().is_some() {
        bottom.push(btn("📦 Архивом", &format!("fs:z:{id}")));
    }
    bottom.push(menu_btn());
    rows.push(bottom);
    (text, keyboard(rows))
}

fn file_card(sh: &Shared, it: &Item) -> Panel {
    let id = sh.path_id(&it.path);
    let mut text = format!(
        "{} <b>{}</b>\n{}\n{} · изменён {}",
        fsx::icon(it),
        util::esc(&it.name),
        code(&it.path),
        fsx::size(it.size),
        when(it.modified)
    );
    let mut rows = Vec::new();
    if it.size > fsx::SEND_LIMIT {
        text += "\n\n<i>Больше 50 МБ — Telegram не даст боту его отправить.</i>";
    } else {
        rows.push(vec![btn("📤 Отправить мне", &format!("fs:s:{id}"))]);
    }
    rows.push(vec![btn("▶ Открыть на ПК", &format!("fs:x:{id}")), btn("📂 Показать в папке", &format!("fs:e:{id}"))]);
    let mut extra = Vec::new();
    if fsx::is_image(&it.name) {
        extra.push(btn("📋 В буфер обмена", &format!("cb:fi:{id}")));
    }
    extra.push(btn("🗑 В корзину", &format!("fs:d:{id}")));
    rows.push(extra);
    rows.push(vec![up_btn(sh, &it.path), menu_btn()]);
    (text, keyboard(rows))
}

pub(super) fn confirm_delete(sh: &Shared, path: &Path) -> Panel {
    let nonce = add_pending(sh, PendingKind::Delete(path.to_path_buf()));
    (
        format!(
            "🗑 <b>Удалить {}?</b>\nФайл попадёт в корзину — его можно будет восстановить.\n<i>Кнопка действует {CONFIRM_SECS} секунд.</i>",
            util::esc(&fsx::display_name(path))
        ),
        keyboard(vec![
            vec![btn("✅ Да, в корзину", &format!("ok:{nonce}"))],
            vec![btn("✖ Отмена", &format!("fo:{}", sh.path_id(path)))],
        ]),
    )
}

pub(super) fn confirm_run(sh: &Shared, path: &Path) -> Panel {
    let nonce = add_pending(sh, PendingKind::Run(path.to_path_buf()));
    (
        format!(
            "⚙ <b>Запустить {}?</b>\nЭто программа или скрипт — она выполнится на компьютере.\n<i>Кнопка действует {CONFIRM_SECS} секунд.</i>",
            util::esc(&fsx::display_name(path))
        ),
        keyboard(vec![
            vec![btn("✅ Да, запустить", &format!("ok:{nonce}"))],
            vec![btn("✖ Отмена", &format!("fo:{}", sh.path_id(path)))],
        ]),
    )
}

/// В корзину; возвращает (подсказка, панель родительской папки).
pub(super) async fn delete(ctx: &Ctx, path: PathBuf) -> (String, Panel) {
    let p = path.clone();
    let r = tokio::task::spawn_blocking(move || fsx::recycle(&p)).await.unwrap_or_else(|e| Err(e.to_string()));
    let name = fsx::display_name(&path);
    let tip = match &r {
        Ok(()) => {
            journal(&ctx.app, "cmd", &format!("🗑 В корзину: {}", path.display()));
            format!("🗑 {name} — в корзине")
        }
        Err(e) => format!("❌ {e}"),
    };
    let parent = path.parent().map(Path::to_path_buf).unwrap_or(path);
    let p = open_panel(&ctx.sh, parent, 0).await;
    (tip.clone(), (format!("{}\n\n{}", util::esc(&tip), p.0), p.1))
}

pub(super) async fn run(ctx: &Ctx, path: &Path) -> String {
    let p = path.to_path_buf();
    match tokio::task::spawn_blocking(move || fsx::open(&p)).await.unwrap_or_else(|e| Err(e.to_string())) {
        Ok(()) => {
            journal(&ctx.app, "cmd", &format!("▶ Открыт файл {}", path.display()));
            format!("▶ Открываю {} на ПК", fsx::display_name(path))
        }
        Err(e) => format!("❌ {e}"),
    }
}

// ---------- Отправка с ПК ----------

pub(super) async fn send_path(ctx: &Ctx, chat: i64, path: PathBuf) {
    ctx.api.action(chat, "upload_document").await;
    let p = path.clone();
    let r = tokio::task::spawn_blocking(move || fsx::read_for_send(&p)).await.unwrap_or_else(|e| Err(e.to_string()));
    let name = fsx::display_name(&path);
    let bytes = match r {
        Ok(b) => b,
        Err(e) => {
            let _ = ctx.api.send(chat, &format!("❌ <b>{}</b>\n{}", util::esc(&name), util::esc(&e)), None).await;
            return;
        }
    };
    let size = bytes.len() as u64;
    let caption = format!("📄 {}", code(&path));
    let id = ctx.sh.path_id(&path);
    let kb = path
        .parent()
        .map(|parent| keyboard(vec![vec![btn("📂 К папке", &format!("fo:{}", ctx.sh.path_id(parent))), btn("📋 Карточка", &format!("fo:{id}"))]]));
    match ctx.api.send_file("sendDocument", "document", chat, bytes, &name, fsx::mime(&name), &caption, kb).await {
        Ok(_) => journal(&ctx.app, "cmd", &format!("📤 Отправлен файл {} ({})", path.display(), fsx::size(size))),
        Err(e) => {
            journal(&ctx.app, "error", &format!("Не удалось отправить {}: {e}", path.display()));
            let _ = ctx.api.send(chat, &format!("❌ Не удалось отправить {}: {}", util::esc(&name), util::esc(&e.to_string())), None).await;
        }
    }
}

pub(super) async fn send_zip(ctx: &Ctx, chat: i64, dir: PathBuf) {
    ctx.api.action(chat, "upload_document").await;
    let d = dir.clone();
    let r = tokio::task::spawn_blocking(move || fsx::zip_dir(&d)).await.unwrap_or_else(|e| Err(e.to_string()));
    let name = fsx::display_name(&dir);
    match r {
        Ok((bytes, n)) => {
            let size = bytes.len() as u64;
            let caption = format!(
                "📦 {} · {n} {} · {}",
                code(&dir),
                util::plural(n as u64, "файл", "файла", "файлов"),
                fsx::size(size)
            );
            let file = format!("{}.zip", fsx::sanitize(&name.replace(':', "")));
            match ctx.api.send_file("sendDocument", "document", chat, bytes, &file, "application/zip", &caption, None).await {
                Ok(_) => journal(&ctx.app, "cmd", &format!("📦 Отправлена папка {} архивом ({})", dir.display(), fsx::size(size))),
                Err(e) => {
                    let _ = ctx.api.send(chat, &format!("❌ Не удалось отправить архив: {}", util::esc(&e.to_string())), None).await;
                }
            }
        }
        Err(e) => {
            let _ = ctx.api.send(chat, &format!("❌ <b>{}</b>\n{}", util::esc(&name), util::esc(&e)), None).await;
        }
    }
}

// ---------- Приём на ПК ----------

/// Файл, присланный в чат. Возвращает false, если в сообщении нет файла.
pub(super) async fn on_upload(ctx: &Ctx, chat: i64, m: &Value) -> bool {
    let stamp = chrono::DateTime::from_timestamp(m["date"].as_i64().unwrap_or(0), 0)
        .map(|d| d.with_timezone(&chrono::Local))
        .unwrap_or_else(chrono::Local::now)
        .format("%Y-%m-%d_%H-%M-%S")
        .to_string();
    let named = |v: &Value, prefix: &str, ext: &str| -> (String, String, u64) {
        let name = v["file_name"].as_str().map(str::to_string).unwrap_or_else(|| format!("{prefix}_{stamp}.{ext}"));
        (v["file_id"].as_str().unwrap_or("").to_string(), name, v["file_size"].as_u64().unwrap_or(0))
    };
    let mut compressed = false;
    let (fid, name, size) = if m["document"].is_object() {
        named(&m["document"], "file", "bin")
    } else if let Some(p) = m["photo"].as_array().and_then(|a| a.last()) {
        compressed = true;
        named(p, "photo", "jpg")
    } else if m["video"].is_object() {
        named(&m["video"], "video", "mp4")
    } else if m["audio"].is_object() {
        named(&m["audio"], "audio", "mp3")
    } else if m["voice"].is_object() {
        named(&m["voice"], "voice", "ogg")
    } else if m["video_note"].is_object() {
        named(&m["video_note"], "circle", "mp4")
    } else if m["animation"].is_object() {
        named(&m["animation"], "gif", "mp4")
    } else {
        return false;
    };
    if fid.is_empty() {
        return false;
    }
    if size > fsx::RECEIVE_LIMIT {
        let _ = ctx
            .api
            .send(
                chat,
                &format!(
                    "❌ <b>{}</b> весит {}.\nTelegram разрешает ботам скачивать файлы только до 20 МБ — большой файл лучше передать через облако.",
                    util::esc(&name),
                    fsx::size(size)
                ),
                None,
            )
            .await;
        return true;
    }
    ctx.api.action(chat, "typing").await;
    let dir = ctx.sh.cfg.read().unwrap().files_dir();
    let saved = match ctx.api.download(&fid).await {
        Ok(bytes) => {
            let d = dir.clone();
            tokio::task::spawn_blocking(move || fsx::save_unique(&d, &name, &bytes)).await.unwrap_or_else(|e| Err(e.to_string()))
        }
        Err(Error::Api(400, d)) if d.contains("too big") => Err("Файл больше 20 МБ — Telegram не отдаёт такие ботам".into()),
        Err(e) => Err(e.to_string()),
    };
    let path = match saved {
        Ok(p) => p,
        Err(e) => {
            journal(&ctx.app, "error", &format!("Не удалось принять файл: {e}"));
            let _ = ctx.api.send(chat, &format!("❌ Не удалось сохранить файл\n{}", util::esc(&e)), None).await;
            return true;
        }
    };
    let it = fsx::item(&path).unwrap_or(Item { path: path.clone(), name: fsx::display_name(&path), is_dir: false, size, modified: 0 });
    journal(&ctx.app, "cmd", &format!("📥 Получен файл {} ({})", path.display(), fsx::size(it.size)));
    let id = ctx.sh.path_id(&path);
    let mut text = format!(
        "✅ <b>Сохранено на ПК</b>\n{} {} · {}\n📂 {}",
        fsx::icon(&it),
        util::esc(&it.name),
        fsx::size(it.size),
        code(&dir)
    );
    if compressed {
        text += "\n<i>Фото сжато Telegram. Нужен оригинал — отправляй как файл.</i>";
    }
    let mut rows = vec![vec![btn("▶ Открыть на ПК", &format!("fs:x:{id}")), btn("📂 Показать в папке", &format!("fs:e:{id}"))]];
    let mut extra = Vec::new();
    if fsx::is_image(&it.name) {
        extra.push(btn("📋 В буфер обмена", &format!("cb:fi:{id}")));
    }
    extra.push(btn("🗑 Удалить", &format!("fs:d:{id}")));
    rows.push(extra);
    let _ = ctx.api.send(chat, &text, Some(keyboard(rows))).await;
    true
}

// ---------- Буфер обмена ----------

const CLIP_HINT: &str = "\n\n<i>Чтобы положить текст в буфер ПК — просто пришли его мне.</i>";

pub(super) async fn clip_panel(ctx: &Ctx, chat: i64) -> Panel {
    let r = tokio::task::spawn_blocking(clip::get).await.unwrap_or_else(|e| Err(e.to_string()));
    let refresh = btn("🔄 Обновить", "cb");
    let head = "📋 <b>Буфер обмена</b>";
    match r {
        Err(e) => (format!("{head}\n❌ {}", util::esc(&e)), keyboard(vec![vec![refresh, menu_btn()]])),
        Ok(clip::Content::Empty) => (format!("{head}\nПусто.{CLIP_HINT}"), keyboard(vec![vec![refresh, menu_btn()]])),
        Ok(clip::Content::Text(t)) => {
            let n = t.chars().count();
            let long = n > 3000;
            let mut text = format!(
                "{head} · текст, {n} {}\n<pre>{}</pre>",
                util::plural(n as u64, "символ", "символа", "символов"),
                util::esc(&cut(&t, 3000))
            );
            if long {
                text += "\n<i>Показано начало — целиком пришлю файлом.</i>";
            }
            text += CLIP_HINT;
            let mut row = vec![refresh];
            if long {
                row.push(btn("📄 Файлом", "cb:f"));
            }
            row.push(btn("🧹 Очистить", "cb:c"));
            (text, keyboard(vec![row, vec![menu_btn()]]))
        }
        Ok(clip::Content::Image(png, w, h)) => {
            ctx.api.action(chat, "upload_photo").await;
            let caption = format!("📋 Картинка из буфера обмена · {w}×{h}");
            let name = format!("clipboard_{}.png", chrono::Local::now().format("%Y-%m-%d_%H-%M-%S"));
            let sent = match ctx.api.send_file("sendPhoto", "photo", chat, png.clone(), &name, "image/png", &caption, None).await {
                Err(Error::Api(400, _)) => ctx.api.send_file("sendDocument", "document", chat, png, &name, "image/png", &caption, None).await,
                r => r,
            };
            let text = match sent {
                Ok(_) => format!("{head} · картинка {w}×{h}\nОтправил её выше 👆{CLIP_HINT}"),
                Err(e) => format!("{head} · картинка {w}×{h}\n❌ Не удалось отправить: {}", util::esc(&e.to_string())),
            };
            (text, keyboard(vec![vec![refresh, btn("🧹 Очистить", "cb:c")], vec![menu_btn()]]))
        }
        Ok(clip::Content::Files(list)) => {
            let n = list.len();
            let mut text = format!(
                "{head} · {n} {}\nСкопированы в проводнике. Нажми, чтобы получить:",
                util::plural(n as u64, "файл", "файла", "файлов")
            );
            let mut rows = Vec::new();
            for p in list.iter().take(8) {
                match fsx::item(p) {
                    Some(it) => rows.push(vec![open_btn(&ctx.sh, &it)]),
                    None => text += &format!("\n• {} (не найден)", util::esc(&fsx::display_name(p))),
                }
            }
            if n > 8 {
                text += &format!("\n<i>…и ещё {}</i>", n - 8);
            }
            rows.push(vec![refresh, menu_btn()]);
            (text, keyboard(rows))
        }
    }
}

/// Текст целиком — файлом (когда он не помещается в сообщение).
pub(super) async fn clip_as_file(ctx: &Ctx, chat: i64) {
    let r = tokio::task::spawn_blocking(clip::get).await.unwrap_or_else(|e| Err(e.to_string()));
    let Ok(clip::Content::Text(t)) = r else {
        let _ = ctx.api.send(chat, "В буфере больше нет текста.", None).await;
        return;
    };
    let name = format!("clipboard_{}.txt", chrono::Local::now().format("%Y-%m-%d_%H-%M-%S"));
    let _ = ctx
        .api
        .send_file("sendDocument", "document", chat, t.into_bytes(), &name, "text/plain", "📋 Текст из буфера обмена", None)
        .await;
}

/// Положить сохранённый текст в буфер (и, если нужно, вставить). → (подсказка, панель)
pub(super) async fn clip_put(ctx: &Ctx, key: &str, paste: bool) -> (String, Option<Panel>) {
    let text = ctx.sh.clips.lock().unwrap().iter().find(|(k, _)| k == key).map(|(_, t)| t.clone());
    let Some(text) = text else { return ("⌛ Текст устарел — пришли его ещё раз".into(), None) };
    let t = text.clone();
    let r = tokio::task::spawn_blocking(move || {
        clip::set_text(&t)?;
        if paste {
            clip::paste();
        }
        Ok::<(), String>(())
    })
    .await
    .unwrap_or_else(|e| Err(e.to_string()));
    match r {
        Ok(()) => {
            let n = text.chars().count();
            journal(&ctx.app, "cmd", &if paste { format!("📋 Вставлен текст ({n} симв.)") } else { format!("📋 Текст в буфере ({n} симв.)") });
            let head = if paste { "✅ <b>Вставлено в активное окно</b>" } else { "✅ <b>Скопировано в буфер обмена ПК</b>" };
            let mut rows = Vec::new();
            if !paste {
                rows.push(vec![btn("📋 Вставить (Ctrl+V)", &format!("cb:v:{key}"))]);
            }
            rows.push(vec![btn("📋 Буфер", "cb"), menu_btn()]);
            (
                if paste { "Вставлено".into() } else { "Скопировано".into() },
                Some((format!("{head}\n<i>{}</i>", util::esc(&cut(&text, 300))), keyboard(rows))),
            )
        }
        Err(e) => (format!("❌ {e}"), None),
    }
}

pub(super) async fn clip_image(ctx: &Ctx, path: PathBuf) -> String {
    let p = path.clone();
    match tokio::task::spawn_blocking(move || clip::set_image_file(&p)).await.unwrap_or_else(|e| Err(e.to_string())) {
        Ok((w, h)) => {
            journal(&ctx.app, "cmd", &format!("📋 Картинка в буфере: {}", fsx::display_name(&path)));
            format!("📋 Картинка {w}×{h} в буфере обмена ПК")
        }
        Err(e) => format!("❌ {e}"),
    }
}

pub(super) async fn clip_clear(ctx: &Ctx) -> String {
    match tokio::task::spawn_blocking(clip::clear).await.unwrap_or_else(|e| Err(e.to_string())) {
        Ok(()) => {
            journal(&ctx.app, "cmd", "🧹 Буфер обмена очищен");
            "🧹 Буфер очищен".into()
        }
        Err(e) => format!("❌ {e}"),
    }
}

/// Открыть путь, присланный текстом.
pub(super) async fn open_typed(ctx: &Ctx, chat: i64, path: PathBuf) {
    let p = open_panel(&ctx.sh, path, 0).await;
    send_panel(ctx, chat, p).await;
}
