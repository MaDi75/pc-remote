// PC Remote — by MaDi75
// Copyright (c) 2026 MaDi75. All rights reserved.
//
// Бот: «живой экран» — одно фото в чате, которое само обновляется каждые несколько секунд.
//
// Как устроено: отправляем первый кадр обычным sendPhoto, потом в фоне меняем картинку
// в том же сообщении через editMessageMedia. Одновременно идёт только одна трансляция —
// её параметры лежат в LIVE, кнопки под фото меняют их, а цикл подхватывает на следующем кадре.
// Если экран не изменился, кадр не отправляем — экономим трафик и лимиты Telegram.

use serde_json::Value;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use tokio::sync::Notify;

use super::ex::which_of;
use super::Ctx;
use crate::state::journal;
use crate::telegram::{btn, keyboard, retry_after, Error};
use crate::{screen, util};

/// Длительность по умолчанию и пределы, минуты.
pub(super) const DEFAULT_MIN: i64 = 2;
const MAX_MIN: i64 = 15;
/// Интервалы между кадрами, которые перебирает кнопка «⏱».
const SPEEDS: [u64; 3] = [2, 3, 5];
/// Длинная сторона кадра и качество JPEG: быстрее грузится, читается с телефона.
const FRAME_SIDE: u32 = 1600;
const FRAME_QUALITY: u8 = 72;
/// Подряд неудачных отправок, после которых сдаёмся.
const MAX_FAILS: u32 = 5;

#[derive(Clone)]
struct Live {
    id: u64,
    chat: i64,
    msg: i64,
    which: Option<usize>,
    until: i64,
    every: u64,
}

static LIVE: Mutex<Option<Live>> = Mutex::new(None);
static NEXT_ID: Mutex<u64> = Mutex::new(1);

fn kick() -> &'static Notify {
    static N: OnceLock<Notify> = OnceLock::new();
    N.get_or_init(Notify::new)
}

fn code_of(which: Option<usize>) -> String {
    which.map(|i| i.to_string()).unwrap_or_else(|| "a".into())
}

fn mmss(ms: i64) -> String {
    let s = (ms.max(0) + 999) / 1000;
    format!("{}:{:02}", s / 60, s % 60)
}

fn which_name(which: Option<usize>, mons: usize) -> String {
    match which {
        Some(i) => format!("монитор {} из {mons}", i + 1),
        None if mons > 1 => format!("все мониторы ({mons})"),
        None => "экран".into(),
    }
}

fn live_kb(l: &Live, mons: usize) -> Value {
    let mut rows = vec![vec![
        btn("⏹ Стоп", "lv:x"),
        btn("➕ 1 мин", "lv:+"),
        btn(&format!("⏱ {} с", l.every), "lv:f"),
    ]];
    if mons > 1 {
        let mut r = vec![btn(if l.which.is_none() { "• Все •" } else { "Все" }, "lv:m:a")];
        for i in 0..mons.min(4) {
            let label = if l.which == Some(i) { format!("• {} •", i + 1) } else { (i + 1).to_string() };
            r.push(btn(&label, &format!("lv:m:{i}")));
        }
        rows.push(r);
    }
    keyboard(rows)
}

fn live_caption(l: &Live, mons: usize, note: &str) -> String {
    let mut t = format!(
        "🔴 <b>{}</b> · живой экран · {}\nобновлено {} · осталось {} · кадр раз в {} с",
        util::esc(&util::computer_name()),
        which_name(l.which, mons),
        chrono::Local::now().format("%H:%M:%S"),
        mmss(l.until - util::now_ms()),
        l.every
    );
    if !note.is_empty() {
        t += &format!("\n{note}");
    }
    t
}

fn done_kb(which: Option<usize>) -> Value {
    let c = code_of(which);
    keyboard(vec![
        vec![btn("🔴 Ещё раз", &format!("lv:s:{c}")), btn("🖼 Скриншот", &format!("sc:{c}"))],
        vec![btn("🏠 Меню", "m")],
    ])
}

/// Снять кадр: (jpeg, хеш пикселей, число мониторов). `skip` — хеш прошлого кадра: если совпал, jpeg пустой.
fn grab(which: Option<usize>, skip: Option<u64>) -> Result<(Vec<u8>, u64, usize), String> {
    let mons = screen::monitor_count().max(1);
    let which = which.filter(|&i| i < mons);
    let img = screen::capture(which)?;
    let mut h = DefaultHasher::new();
    img.dimensions().hash(&mut h);
    img.as_raw().hash(&mut h);
    let hash = h.finish();
    if skip == Some(hash) {
        return Ok((Vec::new(), hash, mons));
    }
    Ok((screen::to_jpeg(&img, FRAME_SIDE, FRAME_QUALITY)?, hash, mons))
}

/// Запустить трансляцию: новое сообщение с первым кадром. Прежняя трансляция (если была) останавливается.
pub(super) async fn start(ctx: &Ctx, chat: i64, which: Option<usize>, minutes: i64) {
    ctx.api.action(chat, "upload_photo").await;
    let first = tokio::task::spawn_blocking(move || grab(which, None)).await.unwrap_or_else(|e| Err(e.to_string()));
    let (bytes, hash, mons) = match first {
        Ok(v) => v,
        Err(e) => {
            let _ = ctx.api.send(chat, &format!("❌ Живой экран не запустился\n{}", util::esc(&e)), None).await;
            return;
        }
    };
    let which = which.filter(|&i| i < mons);
    let id = {
        let mut n = NEXT_ID.lock().unwrap();
        *n += 1;
        *n
    };
    let mut l = Live {
        id,
        chat,
        msg: 0,
        which,
        until: util::now_ms() + minutes.clamp(1, MAX_MIN) * 60_000,
        every: SPEEDS[1],
    };
    let caption = live_caption(&l, mons, "");
    let kb = live_kb(&l, mons);
    let mut kind = "photo";
    let mut sent = ctx
        .api
        .send_file("sendPhoto", "photo", chat, bytes.clone(), "live.jpg", "image/jpeg", &caption, Some(kb.clone()))
        .await;
    // Очень широкая склейка мониторов не принимается как фото — тогда файлом.
    if let Err(Error::Api(400, _)) = sent {
        kind = "document";
        sent = ctx.api.send_file("sendDocument", "document", chat, bytes, "live.jpg", "image/jpeg", &caption, Some(kb)).await;
    }
    let msg = match sent {
        Ok(v) => v["message_id"].as_i64().unwrap_or(0),
        Err(e) => {
            let _ = ctx.api.send(chat, &format!("❌ Не удалось отправить кадр: {}", util::esc(&e.to_string())), None).await;
            return;
        }
    };
    l.msg = msg;
    // Новая трансляция вытесняет старую: та увидит чужой id и закроется сама.
    *LIVE.lock().unwrap() = Some(l.clone());
    kick().notify_waiters();
    journal(&ctx.app, "cmd", &format!("🔴 Живой экран на {} мин ({})", minutes.clamp(1, MAX_MIN), which_name(which, mons)));
    let ctx = ctx.clone();
    tauri::async_runtime::spawn(async move { run(ctx, l, kind, hash).await });
}

async fn run(ctx: Ctx, mut l: Live, kind: &'static str, mut last_hash: u64) {
    let mut frames = 1u32;
    let mut fails = 0u32;
    let mut mons = 1usize;
    let mut note = String::new();
    // Когда последний раз меняли подпись: на статичном экране всё равно обновляем «осталось».
    let mut last_edit = std::time::Instant::now();
    let reason = loop {
        // Ждём интервал или нажатие кнопки.
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(l.every)) => {}
            _ = kick().notified() => {}
        }
        let cur = LIVE.lock().unwrap().clone();
        let Some(cur) = cur.filter(|c| c.id == l.id) else { break "остановлена" };
        let settings_changed = cur.which != l.which || cur.every != l.every || cur.until != l.until;
        l = cur;
        if util::now_ms() >= l.until {
            let mut g = LIVE.lock().unwrap();
            if g.as_ref().map(|c| c.id) == Some(l.id) {
                *g = None;
            }
            break "время вышло";
        }
        let which = l.which;
        let skip = (!settings_changed).then_some(last_hash);
        let shot = tokio::task::spawn_blocking(move || grab(which, skip)).await.unwrap_or_else(|e| Err(e.to_string()));
        let bytes = match shot {
            Ok((b, h, m)) => {
                mons = m;
                last_hash = h;
                note.clear();
                b
            }
            Err(e) => {
                // Экран блокировки или смена режима монитора — ждём, не выходим.
                let n = format!("⚠️ {}", util::esc(&e));
                if n != note {
                    note = n;
                    let _ = ctx.api.edit_caption(l.chat, l.msg, &live_caption(&l, mons, &note), Some(live_kb(&l, mons))).await;
                }
                continue;
            }
        };
        if bytes.is_empty() {
            // Кадр не изменился — картинку не шлём, только изредка освежаем подпись.
            if last_edit.elapsed() >= Duration::from_secs(15) {
                last_edit = std::time::Instant::now();
                let _ = ctx.api.edit_caption(l.chat, l.msg, &live_caption(&l, mons, "кадр не менялся"), Some(live_kb(&l, mons))).await;
            }
            continue;
        }
        last_edit = std::time::Instant::now();
        let caption = live_caption(&l, mons, "");
        let r = ctx
            .api
            .edit_media(l.chat, l.msg, kind, bytes, "live.jpg", "image/jpeg", &caption, Some(live_kb(&l, mons)))
            .await;
        match r {
            Ok(()) => {
                frames += 1;
                fails = 0;
            }
            Err(e) => {
                if let Some(wait) = retry_after(&e) {
                    tokio::time::sleep(Duration::from_secs(wait.min(30))).await;
                    continue;
                }
                if let Error::Api(400, d) = &e {
                    if d.contains("not found") || d.contains("can't be edited") {
                        break "сообщение удалено";
                    }
                }
                fails += 1;
                if fails >= MAX_FAILS {
                    journal(&ctx.app, "error", &format!("Живой экран: {e}"));
                    break "нет связи с Telegram";
                }
            }
        }
    };
    {
        let mut g = LIVE.lock().unwrap();
        if g.as_ref().map(|c| c.id) == Some(l.id) {
            *g = None;
        }
    }
    if reason != "сообщение удалено" {
        let text = format!(
            "⏹ <b>{}</b> · трансляция {reason}\n{} · кадров: {frames}",
            util::esc(&util::computer_name()),
            chrono::Local::now().format("%H:%M:%S")
        );
        let _ = ctx.api.edit_caption(l.chat, l.msg, &text, Some(done_kb(l.which))).await;
    }
}

/// Кнопки под живым фото. Возвращает подсказку для всплывашки.
pub(super) fn control(msg: i64, op: &str, arg: Option<&str>) -> String {
    let mut g = LIVE.lock().unwrap();
    let Some(l) = g.as_mut().filter(|l| l.msg == msg) else {
        return "Эта трансляция уже закончилась".into();
    };
    let tip = match op {
        "x" => {
            *g = None;
            "⏹ Останавливаю".to_string()
        }
        "+" => {
            let now = util::now_ms();
            l.until = (l.until.max(now) + 60_000).min(now + MAX_MIN * 60_000);
            format!("⏳ Осталось {}", mmss(l.until - now))
        }
        "f" => {
            let i = SPEEDS.iter().position(|&s| s == l.every).unwrap_or(0);
            l.every = SPEEDS[(i + 1) % SPEEDS.len()];
            format!("⏱ Кадр раз в {} с", l.every)
        }
        "m" => {
            l.which = which_of(arg.unwrap_or("a"));
            match l.which {
                Some(i) => format!("🖥 Монитор {}", i + 1),
                None => "🖥 Все мониторы".into(),
            }
        }
        _ => String::new(),
    };
    drop(g);
    kick().notify_waiters();
    tip
}

/// «/live 5» → 5 минут; пусто → по умолчанию.
pub(super) fn parse_minutes(arg: &str) -> i64 {
    arg.trim()
        .trim_end_matches(|c: char| !c.is_ascii_digit())
        .parse::<i64>()
        .ok()
        .filter(|m| (1..=MAX_MIN).contains(m))
        .unwrap_or(DEFAULT_MIN)
}

#[cfg(test)]
mod tests {
    #[test]
    fn minutes() {
        assert_eq!(super::parse_minutes(""), 2);
        assert_eq!(super::parse_minutes("5"), 5);
        assert_eq!(super::parse_minutes("5м"), 5);
        assert_eq!(super::parse_minutes("99"), 2);
    }

    #[test]
    fn clock() {
        assert_eq!(super::mmss(61_000), "1:01");
        assert_eq!(super::mmss(-5), "0:00");
    }
}
