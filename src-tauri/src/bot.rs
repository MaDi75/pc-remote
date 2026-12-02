// PC Remote — by MaDi75
// Copyright (c) 2026 MaDi75. All rights reserved.
//
// Telegram-бот: цикл опроса, привязка владельца, меню на кнопках и команды.

use serde_json::{json, Value};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Manager};

use crate::power::{self, Action};
use crate::state::{self, journal, ConnState, Pending, PendingKind, Shared, Timer};
use crate::telegram::{btn, keyboard, Api, Error, POLL_TIMEOUT};
use crate::{audio, files, procs, screen, stats, util};

#[path = "bot_files.rs"]
mod fui;
#[path = "bot_extra.rs"]
mod ex;
#[path = "bot_live.rs"]
mod lv;

/// Сообщения старше этого (ПК был выключен или без сети) не выполняем.
const STALE_SECS: i64 = 120;
/// Сколько живёт кнопка подтверждения.
const CONFIRM_SECS: i64 = 60;
/// Как часто сообщать владельцу об одном и том же постороннем.
const INTRUDER_COOLDOWN_MS: i64 = 10 * 60_000;

#[derive(Clone)]
struct Ctx {
    app: AppHandle,
    sh: Arc<Shared>,
    api: Api,
}

type Panel = (String, Value);

pub fn start(app: AppHandle) {
    tauri::async_runtime::spawn(run(app));
}

async fn pause(sh: &Shared, secs: u64) {
    tokio::select! {
        _ = tokio::time::sleep(Duration::from_secs(secs)) => {}
        _ = sh.wake.notified() => {}
    }
}

async fn run(app: AppHandle) {
    let sh = app.state::<Arc<Shared>>().inner().clone();
    let mut offset = 0i64;
    let mut announced = false;
    let mut backoff = 2u64;
    let mut last_error = String::new();
    loop {
        let gen = sh.generation.load(Ordering::SeqCst);
        let (token, enabled) = {
            let c = sh.cfg.read().unwrap();
            (c.token(), c.enabled)
        };
        let Some(token) = token else {
            sh.set_conn(&app, ConnState::Setup, "");
            sh.wake.notified().await;
            continue;
        };
        if !enabled {
            sh.set_conn(&app, ConnState::Off, "");
            sh.wake.notified().await;
            continue;
        }
        let api = Api::new(&token);
        if sh.conn.lock().unwrap().state != ConnState::Error {
            sh.set_conn(&app, ConnState::Connecting, "");
        }
        match api.get_me().await {
            Ok(me) => {
                let name = me["username"].as_str().unwrap_or_default().to_string();
                if sh.cfg.read().unwrap().bot_username != name {
                    let _ = sh.update_cfg(|c| c.bot_username = name);
                }
                setup_commands(&api).await;
                backoff = 2;
            }
            Err(e) => {
                let msg = e.to_string();
                if msg != last_error {
                    journal(&app, "error", &format!("Бот не подключился: {msg}"));
                    last_error = msg.clone();
                }
                sh.set_conn(&app, ConnState::Error, &msg);
                if e.is_auth() {
                    sh.wake.notified().await;
                } else {
                    pause(&sh, backoff).await;
                    backoff = (backoff * 2).min(60);
                }
                continue;
            }
        }
        if !last_error.is_empty() {
            journal(&app, "info", "Связь с Telegram восстановлена");
            last_error.clear();
        }
        sh.set_conn(&app, ConnState::Online, "");
        let ctx = Ctx { app: app.clone(), sh: sh.clone(), api: api.clone() };
        if !announced {
            announced = true;
            tauri::async_runtime::spawn(startup_notice(ctx.clone()));
        }

        loop {
            if sh.generation.load(Ordering::SeqCst) != gen {
                break;
            }
            if let Some(since) = sh.resumed.lock().unwrap().take() {
                tauri::async_runtime::spawn(resume_notice(ctx.clone(), since));
            }
            let r = tokio::select! {
                r = api.get_updates(offset, POLL_TIMEOUT) => Some(r),
                _ = sh.wake.notified() => None,
            };
            let Some(r) = r else { continue };
            match r {
                Ok(updates) => {
                    backoff = 2;
                    if !last_error.is_empty() {
                        journal(&app, "info", "Связь с Telegram восстановлена");
                        last_error.clear();
                    }
                    sh.set_conn(&app, ConnState::Online, "");
                    for u in updates {
                        offset = offset.max(u["update_id"].as_i64().unwrap_or(0) + 1);
                        let c = ctx.clone();
                        tauri::async_runtime::spawn(async move { handle(c, u).await });
                    }
                }
                Err(e) => {
                    let msg = e.to_string();
                    if msg != last_error {
                        journal(&app, "error", &format!("Ошибка связи: {msg}"));
                        last_error = msg.clone();
                    }
                    sh.set_conn(&app, ConnState::Error, &msg);
                    if e.is_auth() {
                        break;
                    }
                    let wait = if matches!(e, Error::Api(409, _)) { 15 } else { backoff };
                    pause(&sh, wait).await;
                    backoff = (backoff * 2).min(60);
                }
            }
        }
    }
}

async fn setup_commands(api: &Api) {
    let cmds = [
        ("menu", "Главное меню"),
        ("screen", "Скриншот экрана"),
        ("stats", "Состояние ПК"),
        ("lock", "Заблокировать"),
        ("shutdown", "Выключить"),
        ("restart", "Перезагрузить"),
        ("sleep", "Сон"),
        ("timer", "Таймер выключения"),
        ("cancel", "Отменить таймер"),
        ("volume", "Громкость, например /volume 30"),
        ("apps", "Запущенные программы"),
        ("files", "Файлы на компьютере"),
        ("clip", "Буфер обмена"),
        ("live", "Живой экран, например /live 5"),
        ("rec", "Запись экрана"),
        ("type", "Напечатать текст, например /type привет"),
        ("say", "Сообщение на экран ПК"),
        ("apps_run", "Быстрый запуск программ"),
        ("hide", "Скрыть пульт из трея"),
        ("show", "Показать пульт в трее"),
        ("quit", "Закрыть PC Remote"),
        ("help", "Что умеет бот"),
    ];
    let list: Vec<Value> = cmds.iter().map(|(c, d)| json!({ "command": c, "description": d })).collect();
    let _ = api.call("setMyCommands", json!({ "commands": list })).await;
}

/// Api и chat_id владельца — для уведомлений вне цикла (таймер, отвязка).
pub fn owner_api(sh: &Shared) -> Option<(Api, i64)> {
    let c = sh.cfg.read().unwrap();
    Some((Api::new(&c.token()?), c.owner_id?))
}

// ---------- Время ----------

fn clock(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|d| d.with_timezone(&chrono::Local).format("%H:%M").to_string())
        .unwrap_or_default()
}

pub(crate) fn when(ms: i64) -> String {
    let Some(d) = chrono::DateTime::from_timestamp_millis(ms).map(|d| d.with_timezone(&chrono::Local)) else {
        return String::new();
    };
    let today = chrono::Local::now().date_naive();
    let day = d.date_naive();
    if day == today {
        format!("сегодня в {}", d.format("%H:%M"))
    } else if Some(day) == today.pred_opt() {
        format!("вчера в {}", d.format("%H:%M"))
    } else {
        d.format("%d.%m в %H:%M").to_string()
    }
}

fn mins_left(at: i64) -> String {
    let s = ((at - util::now_ms()).max(0) / 1000) as u64;
    util::fmt_duration(s.max(60).div_ceil(60) * 60)
}

// ---------- Обработка обновлений ----------

async fn handle(ctx: Ctx, u: Value) {
    if let Some(m) = u.get("message") {
        on_message(&ctx, m).await;
    } else if let Some(q) = u.get("callback_query") {
        on_callback(&ctx, q).await;
    }
}

fn person(from: &Value) -> String {
    let mut n = from["first_name"].as_str().unwrap_or("").to_string();
    if let Some(l) = from["last_name"].as_str() {
        n = format!("{n} {l}");
    }
    if let Some(u) = from["username"].as_str() {
        n = format!("{n} (@{u})");
    }
    n.trim().to_string()
}

async fn on_message(ctx: &Ctx, m: &Value) {
    let (Some(from), Some(chat)) = (m["from"]["id"].as_i64(), m["chat"]["id"].as_i64()) else { return };
    if m["chat"]["type"].as_str() != Some("private") {
        return;
    }
    let text = m["text"].as_str().unwrap_or("").trim().to_string();
    let date = m["date"].as_i64().unwrap_or(0);
    // Файлы принимаем, даже если их прислали, пока ПК был выключен, — это безопасно и удобно.
    if text.is_empty() && ctx.sh.owner() == Some(from) && fui::on_upload(ctx, chat, m).await {
        return;
    }
    let text = if text.is_empty() {
        m["caption"].as_str().map(|c| format!("[файл] {c}")).unwrap_or_else(|| "[файл]".into())
    } else {
        text
    };
    if util::now_s() - date > STALE_SECS {
        journal(&ctx.app, "info", &format!("Пропущено старое сообщение «{}» (пришло, пока ПК был недоступен)", cut(&text, 40)));
        return;
    }
    match ctx.sh.owner() {
        None => pairing(ctx, &m["from"], from, chat, &text).await,
        Some(o) if o != from => intruder(ctx, &m["from"], from, chat, &text).await,
        Some(_) => command(ctx, chat, &text).await,
    }
}

pub(crate) fn cut(s: &str, n: usize) -> String {
    if s.chars().count() > n {
        s.chars().take(n).collect::<String>() + "…"
    } else {
        s.to_string()
    }
}

/// Нижняя клавиатура: текст кнопки → команда.
const REPLY_BUTTONS: [(&str, &str); 4] =
    [("🏠 Меню", "/menu"), ("🖼 Скриншот", "/screen"), ("📊 Состояние", "/stats"), ("🔒 Блокировка", "/lock")];

fn reply_keyboard() -> Value {
    let b = |i: usize| json!({ "text": REPLY_BUTTONS[i].0 });
    json!({
        "keyboard": [[b(0), b(1)], [b(2), b(3)]],
        "resize_keyboard": true,
        "is_persistent": true
    })
}

async fn pairing(ctx: &Ctx, from_v: &Value, from: i64, chat: i64, text: &str) {
    let host = util::esc(&util::computer_name());
    let code: String = text.trim_start_matches("/start").chars().filter(|c| c.is_ascii_digit()).collect();
    // Не больше 5 неверных попыток за 10 минут.
    {
        let mut f = ctx.sh.pair_fails.lock().unwrap();
        if let Some((n, since)) = f.get(&from).copied() {
            if util::now_ms() - since > 600_000 {
                f.remove(&from);
            } else if n >= 5 {
                return;
            }
        }
    }
    if code.is_empty() {
        let _ = ctx
            .api
            .send(
                chat,
                &format!(
                    "👋 <b>Привет!</b> Это пульт для компьютера <b>{host}</b>.\n\n\
                     Чтобы стать его владельцем, отправь <b>6-значный код</b> из программы PC Remote \
                     (раздел «Подключение») или отсканируй QR-код оттуда же."
                ),
                None,
            )
            .await;
        return;
    }
    let ok = *ctx.sh.pair_code.lock().unwrap() == code;
    if !ok {
        let left = {
            let mut f = ctx.sh.pair_fails.lock().unwrap();
            let e = f.entry(from).or_insert((0, util::now_ms()));
            e.0 += 1;
            5 - e.0.min(5)
        };
        journal(&ctx.app, "warn", &format!("Неверный код привязки от {}", person(from_v)));
        let _ = ctx
            .api
            .send(
                chat,
                &if left > 0 {
                    format!("❌ Код не подошёл. Проверь его в программе на компьютере. Осталось попыток: {left}.")
                } else {
                    "⛔ Слишком много неверных попыток. Попробуй через 10 минут.".to_string()
                },
                None,
            )
            .await;
        return;
    }
    let name = person(from_v);
    let _ = ctx.sh.update_cfg(|c| {
        c.owner_id = Some(from);
        c.owner_name = name.clone();
    });
    *ctx.sh.pair_code.lock().unwrap() = state::new_pair_code();
    ctx.sh.pair_fails.lock().unwrap().clear();
    journal(&ctx.app, "info", &format!("Бот привязан к {name}"));
    state::broadcast(&ctx.app);
    let _ = ctx
        .api
        .send(
            chat,
            &format!(
                "✅ <b>Готово!</b> Теперь ты управляешь компьютером <b>{host}</b>.\n\
                 Никто другой этим ботом пользоваться не сможет.\n\n\
                 Внизу — быстрые кнопки, а все функции — в меню 👇"
            ),
            Some(reply_keyboard()),
        )
        .await;
    send_panel(ctx, chat, main_panel(&ctx.sh)).await;
}

async fn intruder(ctx: &Ctx, from_v: &Value, from: i64, chat: i64, text: &str) {
    let now = util::now_ms();
    let fresh = {
        let mut m = ctx.sh.intruders.lock().unwrap();
        let last = m.get(&from).copied().unwrap_or(0);
        if now - last > INTRUDER_COOLDOWN_MS {
            m.insert(from, now);
            true
        } else {
            false
        }
    };
    let who = person(from_v);
    journal(&ctx.app, "warn", &format!("Посторонний {who} (id {from}) написал: «{}»", cut(text, 60)));
    if !fresh {
        return;
    }
    let _ = ctx.api.send(chat, "⛔ Это личный бот. Доступ запрещён.", None).await;
    let notify = ctx.sh.cfg.read().unwrap().notify_intruders;
    if let (true, Some(owner)) = (notify, ctx.sh.owner()) {
        let _ = ctx
            .api
            .send(
                owner,
                &format!(
                    "⚠️ <b>Кто-то пишет твоему боту</b>\n{} · id <code>{from}</code>\n«{}»\n\n\
                     <i>Доступа у него нет. Если это повторяется — смени токен в @BotFather.</i>",
                    util::esc(&who),
                    util::esc(&cut(text, 200))
                ),
                None,
            )
            .await;
    }
}

async fn command(ctx: &Ctx, chat: i64, text: &str) {
    // Кнопки нижней клавиатуры: эмодзи могут прийти с невидимым селектором U+FE0F.
    let norm = |s: &str| s.replace('\u{fe0f}', "").trim().to_lowercase();
    let full = norm(text);
    let alias = REPLY_BUTTONS.iter().find(|(label, _)| norm(label) == full).map(|(_, c)| *c);
    let mut parts = text.splitn(2, char::is_whitespace);
    let head = parts.next().unwrap_or("").to_lowercase();
    let arg = parts.next().unwrap_or("").trim();
    // «/screen@MyBot» → «/screen»
    let cmd = alias.unwrap_or_else(|| head.split('@').next().unwrap_or(""));
    match cmd {
        "/start" => {
            let _ = ctx.api.send(chat, "👋 Пульт на связи. Быстрые кнопки — внизу.", Some(reply_keyboard())).await;
            send_panel(ctx, chat, main_panel(&ctx.sh)).await;
        }
        "/menu" | "меню" => {
            send_panel(ctx, chat, main_panel(&ctx.sh)).await;
        }
        "/screen" | "/screenshot" | "скрин" | "скриншот" => screenshot(ctx, chat, None, false).await,
        "/live" | "/stream" | "трансляция" => lv::start(ctx, chat, None, lv::parse_minutes(arg)).await,
        "/stats" | "состояние" => {
            let p = stats_panel().await;
            send_panel(ctx, chat, p).await;
        }
        "/lock" | "блок" => {
            let id = send_panel(ctx, chat, (format!("{} Блокирую…", Action::Lock.icon()), json!({}))).await;
            if let Some(id) = id {
                exec_power(ctx, chat, id, Action::Lock).await;
            }
        }
        "/shutdown" | "/off" => ask_power_new(ctx, chat, Action::Shutdown).await,
        "/restart" | "/reboot" => ask_power_new(ctx, chat, Action::Restart).await,
        "/sleep" => ask_power_new(ctx, chat, Action::Sleep).await,
        "/hibernate" => ask_power_new(ctx, chat, Action::Hibernate).await,
        "/timer" => match parse_minutes(arg) {
            Some(m) => {
                let action = *ctx.sh.timer_pref.lock().unwrap();
                let t = set_timer(&ctx.app, util::now_ms() + m * 60_000, action);
                send_panel(ctx, chat, timer_panel(&ctx.sh, Some(&t))).await;
            }
            None => {
                send_panel(ctx, chat, timer_panel(&ctx.sh, None)).await;
            }
        },
        "/cancel" => {
            let msg = if cancel_timer(&ctx.app) { "❌ Таймер отменён." } else { "Таймер и так не установлен." };
            let _ = ctx.api.send(chat, msg, None).await;
        }
        "/volume" | "/vol" | "звук" => {
            if let Ok(v) = arg.trim_end_matches('%').parse::<i32>() {
                let _ = tokio::task::spawn_blocking(move || audio::set(v)).await;
                journal(&ctx.app, "cmd", &format!("🔊 Громкость {v}%"));
            }
            let p = audio_panel().await;
            send_panel(ctx, chat, p).await;
        }
        "/apps" | "/procs" | "программы" => {
            let p = procs_panel(&ctx.sh).await;
            send_panel(ctx, chat, p).await;
        }
        "/files" | "/file" | "файлы" => match files::parse_path(arg) {
            Some(p) => fui::open_typed(ctx, chat, p).await,
            None => {
                let p = fui::root_panel(&ctx.sh).await;
                send_panel(ctx, chat, p).await;
            }
        },
        "/recent" => {
            let p = fui::recent_panel(&ctx.sh).await;
            send_panel(ctx, chat, p).await;
        }
        "/clip" | "буфер" => {
            if arg.is_empty() {
                let p = fui::clip_panel(ctx, chat).await;
                send_panel(ctx, chat, p).await;
            } else {
                let a = arg.to_string();
                let r = tokio::task::spawn_blocking(move || crate::clip::set_text(&a)).await.unwrap_or_else(|e| Err(e.to_string()));
                let msg = match r {
                    Ok(()) => {
                        journal(&ctx.app, "cmd", "📋 Текст в буфере");
                        "✅ Скопировано в буфер обмена ПК".to_string()
                    }
                    Err(e) => format!("❌ {}", util::esc(&e)),
                };
                let _ = ctx.api.send(chat, &msg, None).await;
            }
        }
        "/rec" | "/record" | "/video" => {
            let secs = arg.trim().trim_end_matches(|c: char| !c.is_ascii_digit()).parse::<u32>().ok().filter(|s| (1..=20).contains(s));
            match secs {
                Some(s) => ex::do_record(ctx, chat, s, None).await,
                None => {
                    let p = ex::record_panel(Some(0)).await;
                    send_panel(ctx, chat, p).await;
                }
            }
        }
        "/type" | "/печать" => {
            if arg.is_empty() {
                let _ = ctx.api.send(chat, "✍ После команды напиши текст: <code>/type привет</code>", None).await;
            } else {
                let tip = ex::do_type(ctx, arg).await;
                let _ = ctx.api.send(chat, &tip, None).await;
            }
        }
        "/say" => {
            if arg.is_empty() {
                send_panel(ctx, chat, ex::say_panel()).await;
            } else {
                ex::do_say(ctx, arg);
                let _ = ctx.api.send(chat, "💬 Показал на экране ПК", None).await;
            }
        }
        "/keys" => {
            send_panel(ctx, chat, ex::keys_panel()).await;
        }
        "/mouse" => {
            send_panel(ctx, chat, ex::mouse_panel()).await;
        }
        "/apps_run" | "/quick" => {
            let p = ex::apps_panel(&ctx.sh);
            send_panel(ctx, chat, p).await;
        }
        "/watch" | "/active" => {
            let p = ex::watch_panel().await;
            send_panel(ctx, chat, p).await;
        }
        "/open" => {
            if arg.starts_with("http://") || arg.starts_with("https://") {
                util::open(arg);
                journal(&ctx.app, "cmd", &format!("🌐 Открыта ссылка на ПК: {}", cut(arg, 60)));
                let _ = ctx.api.send(chat, "🌐 Открываю на ПК", None).await;
            } else {
                let _ = ctx.api.send(chat, "Укажи ссылку: <code>/open https://…</code>", None).await;
            }
        }
        "/show" => {
            ex::reveal(ctx);
            let _ = ctx.api.send(chat, "👁 Пульт снова виден в трее на ПК.", None).await;
        }
        "/hide" => {
            ex::hide(ctx);
            let _ = ctx.api.send(chat, "🙈 Значок пульта скрыт из трея. Вернуть: /show", None).await;
        }
        "/quit" | "/exit" => {
            send_panel(ctx, chat, ex::quit_panel()).await;
        }
        "/help" => {
            let _ = ctx.api.send(chat, HELP, Some(keyboard(vec![vec![btn("🏠 Меню", "m")]]))).await;
        }
        _ if text.starts_with('/') => {
            let _ = ctx
                .api
                .send(chat, "🤔 Не знаю такой команды. Всё, что я умею, — в меню.", Some(keyboard(vec![vec![btn("🏠 Меню", "m")]])))
                .await;
        }
        _ => match files::parse_path(text) {
            Some(p) => fui::open_typed(ctx, chat, p).await,
            // Обычный текст или ссылка — предложим, что с ними сделать.
            None => ex::offer(ctx, chat, text).await,
        },
    }
}

const HELP: &str = "<b>Что умеет PC Remote</b>\n\n\
/menu — главное меню\n\
/screen — скриншот экрана\n\
/stats — процессор, память, видеокарта, диски\n\
/lock — заблокировать компьютер\n\
/shutdown, /restart, /sleep — питание\n\
/timer 30 — выключить через 30 минут (или «/timer 1ч30м»)\n\
/cancel — отменить таймер\n\
/volume 40 — громкость 40%\n\
/apps — запущенные программы\n\
/files — файлы: получить любой файл с ПК\n\
/clip — что в буфере обмена\n\
/live — живой экран: фото само обновляется (/live 5 — на 5 минут)\n\
/rec — короткая запись экрана\n\
/type текст — напечатать текст на ПК\n\
/keys, /mouse — клавиатура и мышь\n\
/say текст — показать сообщение на экране ПК\n\
/open ссылка — открыть ссылку в браузере на ПК\n\
/apps_run — быстрый запуск программ\n\
/watch — что сейчас открыто и время за программами\n\
/hide, /show — скрыть/показать пульт в трее\n\
/quit — закрыть программу\n\n\
📥 <b>Пришли файл или фото</b> — сохраню на ПК.\n\
📋 <b>Пришли текст</b> — в буфер или на экран ПК.\n\
🔗 <b>Пришли ссылку</b> — открою в браузере на ПК.\n\
📂 <b>Пришли путь</b> (D:\\загрузки) — открою папку.\n\n\
<i>Опасные действия бот подтверждает кнопкой. Сообщения, отправленные, пока компьютер был выключен, не выполняются.</i>";

/// «30», «1ч», «1ч30м», «90м», «1.5ч» → минуты.
fn parse_minutes(s: &str) -> Option<i64> {
    let s = s.trim().to_lowercase().replace(' ', "").replace(',', ".");
    if s.is_empty() {
        return None;
    }
    if let Ok(n) = s.parse::<f64>() {
        return (n > 0.0 && n <= 1440.0).then_some(n.round() as i64);
    }
    let mut total = 0f64;
    let mut num = String::new();
    for c in s.chars() {
        if c.is_ascii_digit() || c == '.' {
            num.push(c);
        } else {
            let n: f64 = num.parse().ok()?;
            num.clear();
            match c {
                'ч' | 'h' => total += n * 60.0,
                'м' | 'm' => total += n,
                _ => {}
            }
        }
    }
    if !num.is_empty() {
        total += num.parse::<f64>().ok()?;
    }
    let m = total.round() as i64;
    (1..=1440).contains(&m).then_some(m)
}

// ---------- Кнопки ----------

async fn on_callback(ctx: &Ctx, q: &Value) {
    let id = q["id"].as_str().unwrap_or("").to_string();
    let from = q["from"]["id"].as_i64().unwrap_or(0);
    let data = q["data"].as_str().unwrap_or("").to_string();
    let chat = q["message"]["chat"]["id"].as_i64().unwrap_or(0);
    let msg = q["message"]["message_id"].as_i64().unwrap_or(0);
    let is_media = q["message"]["photo"].is_array() || q["message"]["document"].is_object();
    if ctx.sh.owner() != Some(from) {
        ctx.api.answer(&id, Some("⛔ Нет доступа"), true).await;
        journal(&ctx.app, "warn", &format!("Посторонний {} нажал кнопку", person(&q["from"])));
        return;
    }
    let parts: Vec<&str> = data.split(':').collect();
    let show = |p: Panel| async move {
        if is_media {
            send_panel(ctx, chat, p).await;
        } else if ctx.api.edit(chat, msg, &p.0, Some(p.1.clone())).await.is_err() {
            send_panel(ctx, chat, p).await;
        }
    };
    match parts.as_slice() {
        ["m"] => {
            ctx.api.answer(&id, None, false).await;
            show(main_panel(&ctx.sh)).await;
        }
        ["pw"] => {
            ctx.api.answer(&id, None, false).await;
            show(power_panel()).await;
        }
        ["pw", code] => {
            let Some(a) = Action::from_code(code) else { return };
            ctx.api.answer(&id, None, false).await;
            if a.is_dangerous() && ctx.sh.cfg.read().unwrap().confirm_dangerous {
                show(confirm_power(&ctx.sh, a)).await;
            } else if is_media {
                if let Some(nm) = send_panel(ctx, chat, (a.progress().to_string(), json!({}))).await {
                    exec_power(ctx, chat, nm, a).await;
                }
            } else {
                exec_power(ctx, chat, msg, a).await;
            }
        }
        ["ok", nonce] => {
            let p = {
                let mut m = ctx.sh.pending.lock().unwrap();
                let now = util::now_s();
                m.retain(|_, p| p.expires > now);
                m.remove(*nonce)
            };
            let Some(p) = p else {
                ctx.api.answer(&id, Some("⌛ Кнопка устарела — выбери действие заново"), true).await;
                show(main_panel(&ctx.sh)).await;
                return;
            };
            // Остальные кнопки этого же подтверждения больше не нужны.
            ctx.sh.pending.lock().unwrap().clear();
            match p.kind {
                PendingKind::Power(a) => {
                    ctx.api.answer(&id, None, false).await;
                    exec_power(ctx, chat, msg, a).await
                }
                PendingKind::Kill(name) => {
                    let text = kill(ctx, &name).await;
                    ctx.api.answer(&id, Some(&text), false).await;
                    let p = procs_panel(&ctx.sh).await;
                    show((format!("{text}\n\n{}", p.0), p.1)).await;
                }
                PendingKind::Delete(path) => {
                    let (tip, p) = fui::delete(ctx, path).await;
                    ctx.api.answer(&id, Some(&tip), false).await;
                    show(p).await;
                }
                PendingKind::Run(path) => {
                    let tip = fui::run(ctx, &path).await;
                    ctx.api.answer(&id, Some(&tip), false).await;
                    let p = fui::open_panel(&ctx.sh, path, 0).await;
                    show(p).await;
                }
            }
        }
        ["tm"] => {
            ctx.api.answer(&id, None, false).await;
            show(timer_panel(&ctx.sh, None)).await;
        }
        ["tm", "a", code] => {
            if let Some(a) = Action::from_code(code) {
                *ctx.sh.timer_pref.lock().unwrap() = a;
            }
            ctx.api.answer(&id, None, false).await;
            show(timer_panel(&ctx.sh, None)).await;
        }
        ["tm", "x"] => {
            let had = cancel_timer(&ctx.app);
            ctx.api.answer(&id, Some(if had { "Таймер отменён" } else { "Таймера нет" }), false).await;
            show(timer_panel(&ctx.sh, None)).await;
        }
        ["tm", "+15"] => {
            let cur = ctx.sh.timer.lock().unwrap().clone();
            match cur {
                Some(t) => {
                    let t = set_timer(&ctx.app, t.at.max(util::now_ms()) + 15 * 60_000, t.action);
                    ctx.api.answer(&id, Some(&format!("Перенесено на {}", clock(t.at))), false).await;
                    show(timer_panel(&ctx.sh, Some(&t))).await;
                }
                None => {
                    ctx.api.answer(&id, Some("Таймер уже сработал или отменён"), true).await;
                    show(timer_panel(&ctx.sh, None)).await;
                }
            }
        }
        ["tm", mins] => {
            let Ok(m) = mins.parse::<i64>() else { return };
            let action = *ctx.sh.timer_pref.lock().unwrap();
            let t = set_timer(&ctx.app, util::now_ms() + m * 60_000, action);
            ctx.api.answer(&id, Some(&format!("⏲ {} в {}", action.verb(), clock(t.at))), false).await;
            show(timer_panel(&ctx.sh, Some(&t))).await;
        }
        ["st"] => {
            ctx.api.answer(&id, Some("Обновляю…"), false).await;
            let p = stats_panel().await;
            show(p).await;
        }
        ["sc", rest @ ..] => {
            ctx.api.answer(&id, Some("📸 Снимаю…"), false).await;
            let which = rest.first().and_then(|s| s.parse::<usize>().ok());
            let png = rest.get(1) == Some(&"p");
            screenshot(ctx, chat, which, png).await;
        }
        ["au", op] => {
            let op = op.to_string();
            let r = tokio::task::spawn_blocking(move || match op.as_str() {
                // Просто открыть панель — громкость не трогаем.
                "0" => Ok(()),
                "m" => audio::toggle_mute().map(|_| ()),
                "pp" => Ok(audio::media(audio::MediaKey::PlayPause)),
                "next" => Ok(audio::media(audio::MediaKey::Next)),
                "prev" => Ok(audio::media(audio::MediaKey::Prev)),
                o if o.starts_with('=') => audio::set(o[1..].parse().unwrap_or(50)).map(|_| ()),
                o => audio::step(o.parse().unwrap_or(0)).map(|_| ()),
            })
            .await
            .unwrap_or_else(|e| Err(e.to_string()));
            let tip = match (parts[1], &r) {
                (_, Err(e)) => e.clone(),
                ("pp", _) => "⏯ Пауза / воспроизведение".into(),
                ("next", _) => "⏭ Следующий трек".into(),
                ("prev", _) => "⏮ Предыдущий трек".into(),
                _ => String::new(),
            };
            ctx.api.answer(&id, (!tip.is_empty()).then_some(tip.as_str()), r.is_err()).await;
            let p = audio_panel().await;
            show(p).await;
        }
        ["pr"] => {
            ctx.api.answer(&id, None, false).await;
            let p = procs_panel(&ctx.sh).await;
            show(p).await;
        }
        ["pr", "k", idx] => {
            let name = idx.parse::<usize>().ok().and_then(|i| ctx.sh.procs.lock().unwrap().get(i).cloned());
            let Some(name) = name else {
                ctx.api.answer(&id, Some("Список устарел — обновляю"), false).await;
                let p = procs_panel(&ctx.sh).await;
                show(p).await;
                return;
            };
            if ctx.sh.cfg.read().unwrap().confirm_dangerous {
                ctx.api.answer(&id, None, false).await;
                let nonce = add_pending(&ctx.sh, PendingKind::Kill(name.clone()));
                show((
                    format!(
                        "✖ <b>Закрыть {}?</b>\nВсе её окна закроются, несохранённые данные пропадут.\n<i>Кнопка действует {CONFIRM_SECS} секунд.</i>",
                        util::esc(&name)
                    ),
                    keyboard(vec![
                        vec![btn("✅ Да, закрыть", &format!("ok:{nonce}"))],
                        vec![btn("◀ Назад", "pr")],
                    ]),
                ))
                .await;
            } else {
                let text = kill(ctx, &name).await;
                ctx.api.answer(&id, Some(&text), false).await;
                let p = procs_panel(&ctx.sh).await;
                show(p).await;
            }
        }
        ["fs"] => {
            ctx.api.answer(&id, None, false).await;
            let p = fui::root_panel(&ctx.sh).await;
            show(p).await;
        }
        ["fs", "n"] => ctx.api.answer(&id, None, false).await,
        ["fs", "r"] => {
            ctx.api.answer(&id, None, false).await;
            let p = fui::recent_panel(&ctx.sh).await;
            show(p).await;
        }
        ["fo", pid, rest @ ..] => {
            let Some(path) = ctx.sh.path(pid) else {
                ctx.api.answer(&id, Some("Кнопка устарела — открой файлы заново"), true).await;
                let p = fui::root_panel(&ctx.sh).await;
                show(p).await;
                return;
            };
            ctx.api.answer(&id, None, false).await;
            let page = rest.first().and_then(|s| s.parse().ok()).unwrap_or(0);
            let p = fui::open_panel(&ctx.sh, path, page).await;
            show(p).await;
        }
        ["fs", op, pid] => {
            let Some(path) = ctx.sh.path(pid) else {
                ctx.api.answer(&id, Some("Кнопка устарела — открой файлы заново"), true).await;
                return;
            };
            let confirm = ctx.sh.cfg.read().unwrap().confirm_dangerous;
            match *op {
                "s" => {
                    ctx.api.answer(&id, Some("📤 Отправляю…"), false).await;
                    fui::send_path(ctx, chat, path).await;
                }
                "z" => {
                    ctx.api.answer(&id, Some("📦 Упаковываю…"), false).await;
                    fui::send_zip(ctx, chat, path).await;
                }
                "e" => {
                    files::reveal(&path);
                    journal(&ctx.app, "cmd", &format!("📂 Показан в проводнике: {}", path.display()));
                    ctx.api.answer(&id, Some("📂 Открыл проводник на ПК"), false).await;
                }
                "x" if confirm && files::is_program(&files::display_name(&path)) => {
                    ctx.api.answer(&id, None, false).await;
                    show(fui::confirm_run(&ctx.sh, &path)).await;
                }
                "x" => {
                    let tip = fui::run(ctx, &path).await;
                    ctx.api.answer(&id, Some(&tip), false).await;
                }
                "d" if confirm => {
                    ctx.api.answer(&id, None, false).await;
                    show(fui::confirm_delete(&ctx.sh, &path)).await;
                }
                "d" => {
                    let (tip, p) = fui::delete(ctx, path).await;
                    ctx.api.answer(&id, Some(&tip), false).await;
                    show(p).await;
                }
                _ => ctx.api.answer(&id, Some("Эта кнопка больше не работает"), false).await,
            }
        }
        ["cb"] => {
            ctx.api.answer(&id, None, false).await;
            let p = fui::clip_panel(ctx, chat).await;
            show(p).await;
        }
        ["cb", "c"] => {
            let tip = fui::clip_clear(ctx).await;
            ctx.api.answer(&id, Some(&tip), false).await;
            let p = fui::clip_panel(ctx, chat).await;
            show(p).await;
        }
        ["cb", "f"] => {
            ctx.api.answer(&id, Some("📄 Отправляю файлом…"), false).await;
            fui::clip_as_file(ctx, chat).await;
        }
        ["cb", "fi", pid] => {
            let tip = match ctx.sh.path(pid) {
                Some(p) => fui::clip_image(ctx, p).await,
                None => "Кнопка устарела".into(),
            };
            ctx.api.answer(&id, Some(&tip), false).await;
        }
        ["cb", op @ ("s" | "v"), key] => {
            let (tip, panel) = fui::clip_put(ctx, key, *op == "v").await;
            ctx.api.answer(&id, Some(&tip), panel.is_none()).await;
            if let Some(p) = panel {
                show(p).await;
            }
        }
        ["lv", "s", code] => {
            ctx.api.answer(&id, Some("🔴 Запускаю трансляцию…"), false).await;
            lv::start(ctx, chat, ex::which_of(code), lv::DEFAULT_MIN).await;
        }
        ["lv", op, rest @ ..] => {
            let tip = lv::control(msg, op, rest.first().copied());
            ctx.api.answer(&id, Some(&tip), false).await;
        }
        ["more"] => {
            ctx.api.answer(&id, None, false).await;
            show(ex::more_panel(&ctx.sh)).await;
        }
        ["rec"] => {
            ctx.api.answer(&id, None, false).await;
            show(ex::record_panel(Some(0)).await).await;
        }
        ["rec", "p", code] => {
            ctx.api.answer(&id, None, false).await;
            show(ex::record_panel(ex::which_of(code)).await).await;
        }
        ["rec", secs, code] => {
            if let Ok(s) = secs.parse::<u32>() {
                ctx.api.answer(&id, Some("🎥 Записываю…"), false).await;
                ex::do_record(ctx, chat, s, ex::which_of(code)).await;
            }
        }
        ["kb"] => {
            ctx.api.answer(&id, None, false).await;
            show(ex::keys_panel()).await;
        }
        ["kb", key] => {
            let tip = ex::do_key(ctx, key.to_string()).await;
            ctx.api.answer(&id, Some(&tip), false).await;
        }
        ["ms"] => {
            ctx.api.answer(&id, None, false).await;
            show(ex::mouse_panel()).await;
        }
        ["ms", "n"] => ctx.api.answer(&id, None, false).await,
        ["ms", op] => {
            let tip = ex::do_mouse(ctx, op.to_string()).await;
            ctx.api.answer(&id, Some(&tip), false).await;
        }
        ["win"] => {
            ctx.api.answer(&id, Some("Обновляю…"), false).await;
            show(ex::watch_panel().await).await;
        }
        ["ql"] => {
            ctx.api.answer(&id, None, false).await;
            show(ex::apps_panel(&ctx.sh)).await;
        }
        ["ql", idx] => {
            if let Ok(i) = idx.parse::<usize>() {
                let tip = ex::do_launch(ctx, i).await;
                ctx.api.answer(&id, Some(&tip), false).await;
            }
        }
        ["say"] => {
            ctx.api.answer(&id, None, false).await;
            show(ex::say_panel()).await;
        }
        ["hide"] => {
            ex::hide(ctx);
            ctx.api.answer(&id, Some("🙈 Скрыто. Вернуть: /show"), true).await;
            show(ex::more_panel(&ctx.sh)).await;
        }
        ["show"] => {
            ex::reveal(ctx);
            ctx.api.answer(&id, Some("👁 Значок снова в трее"), false).await;
            show(ex::more_panel(&ctx.sh)).await;
        }
        ["qt"] => {
            ctx.api.answer(&id, None, false).await;
            show(ex::quit_panel()).await;
        }
        ["qt", "y"] => {
            ctx.api.answer(&id, Some("Закрываю PC Remote…"), false).await;
            journal(&ctx.app, "info", "PC Remote закрыт по команде из Telegram");
            let _ = ctx.api.edit(chat, msg, "⏹ <b>PC Remote закрыт.</b>\nПульт снова заработает после запуска программы на ПК.", None).await;
            crate::session::mark_clean_exit();
            ctx.app.exit(0);
        }
        ["ou", key] => match ex::stored(ctx, key) {
            Some(u) if u.starts_with("http://") || u.starts_with("https://") => {
                util::open(&u);
                journal(&ctx.app, "cmd", &format!("🌐 Открыта ссылка на ПК: {}", cut(&u, 60)));
                ctx.api.answer(&id, Some("🌐 Открываю на ПК"), false).await;
            }
            _ => ctx.api.answer(&id, Some("Ссылка устарела — пришли её ещё раз"), true).await,
        },
        ["scr", key] => match ex::stored(ctx, key) {
            Some(t) => {
                ex::do_say(ctx, &t);
                ctx.api.answer(&id, Some("💬 Показал на экране ПК"), false).await;
            }
            None => ctx.api.answer(&id, Some("Текст устарел — пришли его ещё раз"), true).await,
        },
        _ => ctx.api.answer(&id, Some("Эта кнопка больше не работает"), false).await,
    }
}

async fn send_panel(ctx: &Ctx, chat: i64, p: Panel) -> Option<i64> {
    let markup = if p.1.is_object() && p.1.as_object().is_some_and(|o| !o.is_empty()) { Some(p.1) } else { None };
    ctx.api.send(chat, &p.0, markup).await.ok().and_then(|m| m["message_id"].as_i64())
}

fn add_pending(sh: &Shared, kind: PendingKind) -> String {
    let nonce = format!("{:08x}", rand::random::<u32>());
    sh.pending.lock().unwrap().insert(nonce.clone(), Pending { kind, expires: util::now_s() + CONFIRM_SECS });
    nonce
}

// ---------- Действия ----------

async fn exec_power(ctx: &Ctx, chat: i64, msg: i64, a: Action) {
    journal(&ctx.app, "cmd", &format!("{} {}", a.icon(), a.verb()));
    if a.goes_offline() {
        let _ = ctx
            .api
            .edit(chat, msg, &format!("{} <b>{}</b>\nДо связи! Напишу, когда компьютер снова будет онлайн.", a.icon(), a.progress()), None)
            .await;
        ctx.sh.expect_off.store(util::now_ms(), Ordering::SeqCst);
        // Даём Telegram доставить ответ до того, как пропадёт сеть.
        tokio::time::sleep(Duration::from_millis(1500)).await;
    }
    let r = tokio::task::spawn_blocking(move || power::run(a)).await.unwrap_or_else(|e| Err(e.to_string()));
    let back = keyboard(vec![vec![btn("🏠 Меню", "m")]]);
    match r {
        Ok(()) if !a.goes_offline() => {
            let _ = ctx.api.edit(chat, msg, &format!("{} <b>{}</b>", a.icon(), a.progress()), Some(back)).await;
        }
        Ok(()) => {}
        Err(e) => {
            journal(&ctx.app, "error", &format!("{}: {e}", a.verb()));
            let _ = ctx.api.edit(chat, msg, &format!("❌ <b>Не получилось</b>\n{}", util::esc(&e)), Some(back)).await;
        }
    }
}

async fn ask_power_new(ctx: &Ctx, chat: i64, a: Action) {
    if ctx.sh.cfg.read().unwrap().confirm_dangerous {
        send_panel(ctx, chat, confirm_power(&ctx.sh, a)).await;
    } else if let Some(id) = send_panel(ctx, chat, (a.progress().to_string(), json!({}))).await {
        exec_power(ctx, chat, id, a).await;
    }
}

async fn kill(ctx: &Ctx, name: &str) -> String {
    let n = name.to_string();
    let (ok, fail) = tokio::task::spawn_blocking(move || procs::kill(&n)).await.unwrap_or((0, 0));
    journal(&ctx.app, "cmd", &format!("✖ Закрыта программа {name}"));
    match (ok, fail) {
        (0, 0) => format!("{name} уже не запущена"),
        (_, 0) => format!("✅ {name} закрыта"),
        (0, _) => format!("❌ Не удалось закрыть {name} (нужны права администратора?)"),
        _ => format!("⚠️ {name}: закрыто {ok}, не удалось {fail}"),
    }
}

async fn screenshot(ctx: &Ctx, chat: i64, which: Option<usize>, png: bool) {
    ctx.api.action(chat, if png { "upload_document" } else { "upload_photo" }).await;
    let r = tokio::task::spawn_blocking(move || -> Result<(Vec<u8>, usize, u32, u32), String> {
        let mons = screen::monitor_count();
        let img = screen::capture(which)?;
        let (w, h) = img.dimensions();
        let bytes = if png { screen::to_png(&img)? } else { screen::to_jpeg(&img, 2560, 88)? };
        Ok((bytes, mons, w, h))
    })
    .await
    .unwrap_or_else(|e| Err(e.to_string()));
    let (bytes, mons, w, h) = match r {
        Ok(v) => v,
        Err(e) => {
            journal(&ctx.app, "error", &format!("Скриншот: {e}"));
            let _ = ctx.api.send(chat, &format!("❌ Скриншот не получился\n{}", util::esc(&e)), None).await;
            return;
        }
    };
    let w_code = which.map(|i| i.to_string()).unwrap_or_else(|| "a".into());
    let what = match which {
        Some(i) => format!("монитор {} из {mons}", i + 1),
        None if mons > 1 => format!("все мониторы ({mons})"),
        None => "экран".into(),
    };
    let caption = format!(
        "🖼 <b>{}</b> · {what} · {}\n{w}×{h}",
        util::esc(&util::computer_name()),
        chrono::Local::now().format("%H:%M:%S")
    );
    let mut rows = vec![
        vec![btn("🔄 Ещё раз", &format!("sc:{w_code}")), btn("📄 Без сжатия", &format!("sc:{w_code}:p"))],
        vec![btn("🔴 Живой экран", &format!("lv:s:{w_code}"))],
    ];
    if mons > 1 {
        let mut r = vec![btn(if which.is_none() { "• Все •" } else { "Все" }, "sc:a")];
        for i in 0..mons.min(4) {
            let label = if which == Some(i) { format!("• {} •", i + 1) } else { format!("Монитор {}", i + 1) };
            r.push(btn(&label, &format!("sc:{i}")));
        }
        rows.push(r);
    }
    rows.push(vec![btn("🏠 Меню", "m")]);
    let kb = keyboard(rows);
    let stamp = chrono::Local::now().format("%Y-%m-%d_%H-%M-%S");
    let res = if png {
        ctx.api
            .send_file("sendDocument", "document", chat, bytes, &format!("screen_{stamp}.png"), "image/png", &caption, Some(kb))
            .await
    } else {
        let r = ctx
            .api
            .send_file("sendPhoto", "photo", chat, bytes.clone(), &format!("screen_{stamp}.jpg"), "image/jpeg", &caption, Some(kb.clone()))
            .await;
        match r {
            // Необычные пропорции (много мониторов) Telegram не принимает как фото — шлём файлом.
            Err(Error::Api(400, _)) => {
                ctx.api
                    .send_file("sendDocument", "document", chat, bytes, &format!("screen_{stamp}.jpg"), "image/jpeg", &caption, Some(kb))
                    .await
            }
            r => r,
        }
    };
    match res {
        Ok(_) => journal(&ctx.app, "cmd", &format!("🖼 Скриншот ({what})")),
        Err(e) => {
            journal(&ctx.app, "error", &format!("Не удалось отправить скриншот: {e}"));
            let _ = ctx.api.send(chat, &format!("❌ Не удалось отправить скриншот: {}", util::esc(&e.to_string())), None).await;
        }
    }
}

// ---------- Таймер ----------

pub fn set_timer(app: &AppHandle, at: i64, action: Action) -> Timer {
    let sh = app.state::<Arc<Shared>>().inner().clone();
    let t = Timer { id: sh.next_id(), at, action };
    *sh.timer.lock().unwrap() = Some(t.clone());
    journal(app, "cmd", &format!("⏲ Таймер: {} в {}", action.verb().to_lowercase(), clock(at)));
    state::broadcast(app);
    let app = app.clone();
    let tt = t.clone();
    tauri::async_runtime::spawn(async move {
        let current = |sh: &Shared| sh.timer.lock().unwrap().as_ref().map(|x| x.id) == Some(tt.id);
        // Спим короткими шагами по настенным часам — так таймер не «уплывает» после сна ПК.
        let sleep_until = |target: i64| async move {
            loop {
                let left = target - util::now_ms();
                if left <= 0 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(left.min(5000) as u64)).await;
            }
        };
        let warn_at = tt.at - 60_000;
        if warn_at - util::now_ms() > 30_000 {
            sleep_until(warn_at).await;
            if !current(&sh) {
                return;
            }
            if let Some((api, owner)) = owner_api(&sh) {
                let _ = api
                    .send(
                        owner,
                        &format!("⏲ <b>Через минуту:</b> {} {}", tt.action.icon(), tt.action.verb().to_lowercase()),
                        Some(keyboard(vec![vec![btn("❌ Отменить", "tm:x"), btn("➕ 15 мин", "tm:+15")]])),
                    )
                    .await;
            }
        }
        sleep_until(tt.at).await;
        if !current(&sh) {
            return;
        }
        *sh.timer.lock().unwrap() = None;
        state::broadcast(&app);
        journal(&app, "cmd", &format!("⏲ Таймер сработал: {}", tt.action.verb().to_lowercase()));
        if let Some((api, owner)) = owner_api(&sh) {
            let _ = api.send(owner, &format!("{} <b>Таймер сработал.</b> {}", tt.action.icon(), tt.action.progress()), None).await;
            tokio::time::sleep(Duration::from_millis(1500)).await;
        }
        let a = tt.action;
        sh.expect_off.store(util::now_ms(), Ordering::SeqCst);
        if let Err(e) = tokio::task::spawn_blocking(move || power::run(a)).await.unwrap_or_else(|e| Err(e.to_string())) {
            journal(&app, "error", &format!("Таймер: {e}"));
            if let Some((api, owner)) = owner_api(&sh) {
                let _ = api.send(owner, &format!("❌ Таймер не смог выполнить действие: {}", util::esc(&e)), None).await;
            }
        }
    });
    t
}

pub fn cancel_timer(app: &AppHandle) -> bool {
    let sh = app.state::<Arc<Shared>>();
    let had = sh.timer.lock().unwrap().take().is_some();
    if had {
        journal(app, "cmd", "⏲ Таймер отменён");
        state::broadcast(app);
    }
    had
}

// ---------- Панели ----------

fn timer_line(t: &Timer) -> String {
    format!("{} {} в <b>{}</b> (через {})", t.action.icon(), t.action.verb().to_lowercase(), clock(t.at), mins_left(t.at))
}

fn main_panel(sh: &Shared) -> Panel {
    let (cpu, ram) = stats::quick();
    let vol = audio::get().ok();
    let mut text = format!(
        "🖥 <b>{}</b>\n🟢 В сети · работает {}\n\nCPU <b>{cpu:.0}%</b> · RAM <b>{ram:.0}%</b>",
        util::esc(&util::computer_name()),
        util::fmt_duration(util::uptime_secs())
    );
    if let Some((v, muted)) = vol {
        text += &if muted { " · 🔇 без звука".to_string() } else { format!(" · 🔊 {v}%") };
    }
    if let Some(t) = sh.timer.lock().unwrap().as_ref() {
        text += &format!("\n\n⏲ {}", timer_line(t));
    }
    let kb = keyboard(vec![
        vec![btn("⚡ Питание", "pw"), btn("⏲ Таймер", "tm")],
        vec![btn("📊 Состояние", "st"), btn("🖼 Скриншот", "sc")],
        vec![btn("📁 Файлы", "fs"), btn("📋 Буфер обмена", "cb")],
        vec![btn("🔊 Звук", "au:0"), btn("🧩 Программы", "pr")],
        vec![btn("🧰 Ещё", "more"), btn("🔒 Заблокировать", "pw:lock")],
    ]);
    (text, kb)
}

fn power_panel() -> Panel {
    let mut sleep_row = vec![btn("🌙 Сон", "pw:slp")];
    if power::hibernate_available() {
        sleep_row.push(btn("💤 Гибернация", "pw:hib"));
    }
    (
        "⚡ <b>Питание</b>\nЧто сделать с компьютером?".into(),
        keyboard(vec![
            vec![btn("⏻ Выключить", "pw:off"), btn("🔄 Перезагрузить", "pw:rst")],
            sleep_row,
            vec![btn("🔒 Заблокировать", "pw:lock"), btn("🚪 Выйти из системы", "pw:out")],
            vec![btn("⏲ Таймер выключения", "tm")],
            vec![btn("🏠 Меню", "m")],
        ]),
    )
}

fn confirm_power(sh: &Shared, a: Action) -> Panel {
    sh.pending.lock().unwrap().clear();
    let nonce = add_pending(sh, PendingKind::Power(a));
    let (question, note) = match a {
        Action::Shutdown | Action::ShutdownForce => (
            "Выключить компьютер?",
            "Программы закроются. Если что-то не сохранено, Windows может ждать — тогда жми «Принудительно».",
        ),
        Action::Restart | Action::RestartForce => (
            "Перезагрузить компьютер?",
            "Программы закроются. Бот снова выйдет на связь после загрузки Windows (если включён автозапуск).",
        ),
        Action::Sleep => ("Перевести компьютер в сон?", "Разбудить его можно с клавиатуры/мыши или по Wake-on-LAN."),
        Action::Hibernate => ("Перевести в гибернацию?", "Всё открытое сохранится на диск, компьютер выключится."),
        Action::Logoff => ("Выйти из учётной записи?", "Все программы закроются, бот будет недоступен до входа."),
        Action::Lock => ("Заблокировать?", ""),
    };
    let mut rows = vec![vec![btn(&format!("✅ Да, {}", a.verb().to_lowercase()), &format!("ok:{nonce}"))]];
    let force = match a {
        Action::Shutdown => Some(Action::ShutdownForce),
        Action::Restart => Some(Action::RestartForce),
        _ => None,
    };
    if let Some(f) = force {
        let n2 = add_pending(sh, PendingKind::Power(f));
        rows.push(vec![btn("⚠️ Принудительно", &format!("ok:{n2}"))]);
    }
    rows.push(vec![btn("✖ Отмена", "pw")]);
    (
        format!("{} <b>{question}</b>\n{note}\n\n<i>Кнопка действует {CONFIRM_SECS} секунд.</i>", a.icon()),
        keyboard(rows),
    )
}

fn timer_panel(sh: &Shared, just_set: Option<&Timer>) -> Panel {
    let cur = sh.timer.lock().unwrap().clone();
    let pref = *sh.timer_pref.lock().unwrap();
    let mut text = "⏲ <b>Таймер</b>\n".to_string();
    match (&cur, just_set) {
        (Some(t), Some(_)) => text += &format!("✅ Установлен: {}\nЗа минуту до срабатывания я напомню.", timer_line(t)),
        (Some(t), None) => text += &format!("Сейчас: {}", timer_line(t)),
        (None, _) => text += "Таймер не установлен.",
    }
    text += "\n\nЧто сделать и через сколько?";
    let mark = |a: Action, label: &str| if pref == a { format!("✓ {label}") } else { label.to_string() };
    let mut rows = vec![
        vec![
            btn(&mark(Action::Shutdown, "⏻ Выключить"), "tm:a:off"),
            btn(&mark(Action::Sleep, "🌙 Сон"), "tm:a:slp"),
            btn(&mark(Action::Restart, "🔄 Перезагрузка"), "tm:a:rst"),
        ],
        vec![btn("15 мин", "tm:15"), btn("30 мин", "tm:30"), btn("45 мин", "tm:45")],
        vec![btn("1 час", "tm:60"), btn("1,5 часа", "tm:90"), btn("2 часа", "tm:120")],
        vec![btn("3 часа", "tm:180"), btn("4 часа", "tm:240")],
    ];
    if cur.is_some() {
        rows.push(vec![btn("➕ 15 мин", "tm:+15"), btn("❌ Отменить таймер", "tm:x")]);
    }
    rows.push(vec![btn("🏠 Меню", "m")]);
    (text, keyboard(rows))
}

async fn stats_panel() -> Panel {
    let s = tokio::task::spawn_blocking(stats::snapshot).await.ok();
    let back = keyboard(vec![vec![btn("🔄 Обновить", "st"), btn("🏠 Меню", "m")]]);
    let Some(s) = s else { return ("❌ Не удалось получить данные".into(), back) };
    let mut t = format!(
        "📊 <b>{}</b> · {}\n⏱ Работает <b>{}</b>\n",
        util::esc(&s.host),
        util::esc(&s.user),
        util::fmt_duration(s.uptime)
    );
    t += &format!(
        "\n<b>Процессор</b> · {:.0}%\n<code>{}</code> {}, {} {}\n",
        s.cpu,
        util::bar(s.cpu as f64 / 100.0, 10),
        util::esc(&s.cpu_name),
        s.cores,
        util::plural(s.cores as u64, "поток", "потока", "потоков")
    );
    let rf = s.ram_used as f64 / s.ram_total.max(1) as f64;
    t += &format!(
        "\n<b>Память</b> · {} из {} ГБ\n<code>{}</code> {:.0}%\n",
        util::fmt_gb(s.ram_used),
        util::fmt_gb(s.ram_total),
        util::bar(rf, 10),
        rf * 100.0
    );
    if let Some(g) = &s.gpu {
        let hot = if g.temp >= 85 { " 🔥" } else { "" };
        t += &format!(
            "\n<b>Видеокарта</b> · {}\n<code>{}</code> {}% · {}°C{hot} · {} из {} ГБ\n",
            util::esc(&g.name),
            util::bar(g.load as f64 / 100.0, 10),
            g.load,
            g.temp,
            util::fmt_gb(g.mem_used),
            util::fmt_gb(g.mem_total)
        );
    }
    if !s.disks.is_empty() {
        t += "\n<b>Диски</b>\n";
        for d in &s.disks {
            let used = 1.0 - d.free as f64 / d.total.max(1) as f64;
            let warn = if used > 0.92 { " ⚠️" } else { "" };
            t += &format!(
                "{} <code>{}</code> свободно {} из {} ГБ{warn}\n",
                util::esc(&d.mount),
                util::bar(used, 8),
                util::fmt_gb(d.free),
                util::fmt_gb(d.total)
            );
        }
    }
    t += &format!(
        "\n🌐 {} · <i>обновлено {}</i>",
        s.ip.as_deref().unwrap_or("нет сети"),
        chrono::Local::now().format("%H:%M:%S")
    );
    (t, back)
}

async fn audio_panel() -> Panel {
    let v = tokio::task::spawn_blocking(audio::get).await.unwrap_or_else(|e| Err(e.to_string()));
    let mut rows = Vec::new();
    let text = match &v {
        Ok((vol, muted)) => {
            rows.push(vec![
                btn("🔉 −10", "au:-10"),
                btn(if *muted { "🔊 Включить" } else { "🔇 Без звука" }, "au:m"),
                btn("🔊 +10", "au:10"),
            ]);
            rows.push(
                [0, 25, 50, 75, 100]
                    .iter()
                    .map(|p| {
                        let label = if *vol == *p as u32 { format!("•{p}•") } else { p.to_string() };
                        btn(&label, &format!("au:={p}"))
                    })
                    .collect(),
            );
            format!(
                "🔊 <b>Звук</b>\nГромкость <b>{vol}%</b>{}\n<code>{}</code>",
                if *muted { " · 🔇 выключен" } else { "" },
                util::bar(if *muted { 0.0 } else { *vol as f64 / 100.0 }, 12)
            )
        }
        Err(e) => format!("🔊 <b>Звук</b>\n❌ {}", util::esc(e)),
    };
    rows.push(vec![btn("⏮", "au:prev"), btn("⏯", "au:pp"), btn("⏭", "au:next")]);
    rows.push(vec![btn("🏠 Меню", "m")]);
    (text, keyboard(rows))
}

async fn procs_panel(sh: &Shared) -> Panel {
    let list = tokio::task::spawn_blocking(|| procs::list(12)).await.unwrap_or_default();
    *sh.procs.lock().unwrap() = list.iter().map(|g| g.name.clone()).collect();
    let mut rows: Vec<Vec<Value>> = list
        .iter()
        .enumerate()
        .map(|(i, g)| {
            let count = if g.count > 1 { format!(" ×{}", g.count) } else { String::new() };
            let mem = if g.memory >= 1 << 30 {
                format!("{} ГБ", util::fmt_gb(g.memory))
            } else {
                format!("{} МБ", g.memory / (1 << 20))
            };
            vec![btn(&format!("✖ {}{count} · {mem}", g.name), &format!("pr:k:{i}"))]
        })
        .collect();
    rows.push(vec![btn("🔄 Обновить", "pr"), btn("🏠 Меню", "m")]);
    let text = if list.is_empty() {
        "🧩 <b>Программы</b>\nНичего не нашлось.".to_string()
    } else {
        format!("🧩 <b>Программы</b> · по памяти\nНажми на программу, чтобы закрыть её.\n<i>{}</i>", chrono::Local::now().format("%H:%M:%S"))
    };
    (text, keyboard(rows))
}

// ---------- Уведомления ----------

async fn startup_notice(ctx: Ctx) {
    let cfg = ctx.sh.cfg.read().unwrap().clone();
    let (Some(owner), true) = (cfg.owner_id, cfg.notify_startup) else { return };
    let boot = util::uptime_secs() < 600;
    let mut text = if boot {
        format!("🟢 <b>Компьютер включён</b>\n{} · {}", util::esc(&util::computer_name()), clock(util::now_ms()))
    } else {
        format!("🟢 <b>PC Remote запущен</b>\n{} · {}", util::esc(&util::computer_name()), clock(util::now_ms()))
    };
    if let (true, Some(seen)) = (boot, ctx.sh.last_seen) {
        text += &format!("\nДо этого был в сети {}", when(seen));
        if ctx.sh.unclean {
            text += "\n⚠️ <i>В прошлый раз выключился без завершения работы — пропал свет, завис или выключен кнопкой.</i>";
        }
    }
    let _ = ctx.api.send(owner, &text, Some(keyboard(vec![vec![btn("🏠 Открыть меню", "m")]]))).await;
    if boot {
        journal(&ctx.app, "info", "Компьютер включён — владелец уведомлён");
    }
}

async fn resume_notice(ctx: Ctx, since: i64) {
    journal(&ctx.app, "info", "Компьютер вышел из сна");
    let cfg = ctx.sh.cfg.read().unwrap().clone();
    let (Some(owner), true) = (cfg.owner_id, cfg.notify_startup) else { return };
    let slept = ((util::now_ms() - since) / 1000) as u64;
    let text = format!(
        "☀️ <b>Компьютер проснулся</b>\nСпал с {} ({})",
        clock(since),
        util::fmt_duration(slept)
    );
    // Сразу после сна сеть может подниматься несколько секунд.
    for _ in 0..6 {
        if ctx.api.send(owner, &text, Some(keyboard(vec![vec![btn("🏠 Открыть меню", "m")]]))).await.is_ok() {
            return;
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}

/// Сообщить старому владельцу, что бот отвязан (вызывается из интерфейса).
pub async fn notify_unpaired(api: Api, owner: i64) {
    let _ = api
        .send(
            owner,
            &format!("🔌 Бот отвязан от компьютера <b>{}</b>. Команды больше не принимаются.", util::esc(&util::computer_name())),
            Some(json!({ "remove_keyboard": true })),
        )
        .await;
}

#[cfg(test)]
mod tests {
    use super::parse_minutes;
    #[test]
    fn minutes() {
        assert_eq!(parse_minutes("30"), Some(30));
        assert_eq!(parse_minutes("1ч30м"), Some(90));
        assert_eq!(parse_minutes("1.5ч"), Some(90));
        assert_eq!(parse_minutes("2h"), Some(120));
        assert_eq!(parse_minutes("1 ч 15"), Some(75));
        assert_eq!(parse_minutes(""), None);
        assert_eq!(parse_minutes("0"), None);
        assert_eq!(parse_minutes("abc"), None);
    }
}
