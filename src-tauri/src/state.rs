// PC Remote — by MaDi75
// Copyright (c) 2026 MaDi75. All rights reserved.
//
// Общее состояние программы, журнал событий и рассылка изменений в интерфейс.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::{Mutex, RwLock};
use tauri::{AppHandle, Emitter, Manager};

use crate::config::{self, Config};
use crate::power::Action;
use crate::util;

/// Состояние подключения к Telegram.
#[derive(Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum ConnState {
    /// Нет токена.
    Setup,
    /// Выключен пользователем.
    Off,
    Connecting,
    Online,
    Error,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Conn {
    pub state: ConnState,
    pub error: String,
    pub since: i64,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Timer {
    pub id: u64,
    pub at: i64,
    pub action: Action,
}

/// Подтверждение опасного действия, ждущее нажатия кнопки.
pub enum PendingKind {
    Power(Action),
    Kill(String),
    Delete(PathBuf),
    Run(PathBuf),
}

pub struct Pending {
    pub kind: PendingKind,
    pub expires: i64,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub ts: i64,
    /// cmd | info | warn | error
    pub kind: String,
    pub text: String,
}

pub struct Shared {
    pub cfg: RwLock<Config>,
    pub conn: Mutex<Conn>,
    pub pair_code: Mutex<String>,
    pub pending: Mutex<HashMap<String, Pending>>,
    pub timer: Mutex<Option<Timer>>,
    /// Какое действие предлагать в меню таймера (выключение или сон).
    pub timer_pref: Mutex<Action>,
    /// Последний показанный список программ: индекс кнопки → имя.
    pub procs: Mutex<Vec<String>>,
    pub journal: Mutex<VecDeque<Entry>>,
    /// Посторонние: id → когда последний раз сообщали владельцу.
    pub intruders: Mutex<HashMap<i64, i64>>,
    /// Неверные коды привязки: id → (попыток, с какого момента).
    pub pair_fails: Mutex<HashMap<i64, (u32, i64)>>,
    /// Пробуждает цикл бота при смене токена / включении.
    pub wake: tokio::sync::Notify,
    /// Растёт при каждой смене токена — старый цикл опроса понимает, что пора остановиться.
    pub generation: AtomicU64,
    /// ПК вышел из сна — нужно сообщить владельцу.
    pub resumed: Mutex<Option<i64>>,
    /// Когда ПК последний раз был в сети до этого запуска.
    pub last_seen: Option<i64>,
    /// Прошлый раз ПК выключился без штатного завершения (свет, зависание).
    pub unclean: bool,
    pub seq: AtomicU64,
    /// Когда бот сам запустил выключение/сон — чтобы не дублировать уведомление.
    pub expect_off: AtomicI64,
    /// Пути для кнопок (в callback_data помещается только 64 байта): номер → путь.
    pub paths: Mutex<Paths>,
    /// Присланный текст, ждущий «положить в буфер»: ключ → текст.
    pub clips: Mutex<VecDeque<(String, String)>>,
}

#[derive(Default)]
pub struct Paths {
    list: Vec<PathBuf>,
    index: HashMap<PathBuf, usize>,
}

impl Paths {
    const MAX: usize = 20_000;
    pub fn id(&mut self, p: &std::path::Path) -> usize {
        if let Some(&i) = self.index.get(p) {
            return i;
        }
        if self.list.len() >= Self::MAX {
            // Старые кнопки после этого скажут «устарела» — это лучше, чем расти бесконечно.
            self.list.clear();
            self.index.clear();
        }
        self.list.push(p.to_path_buf());
        self.index.insert(p.to_path_buf(), self.list.len() - 1);
        self.list.len() - 1
    }
    pub fn get(&self, id: usize) -> Option<PathBuf> {
        self.list.get(id).cloned()
    }
}

const JOURNAL_MAX: usize = 500;

fn journal_path() -> std::path::PathBuf {
    util::data_dir().join("journal.jsonl")
}

fn heartbeat_path() -> std::path::PathBuf {
    util::data_dir().join("heartbeat")
}

pub fn new_pair_code() -> String {
    format!("{:06}", rand::random_range(0..1_000_000u32))
}

impl Shared {
    pub fn new(cfg: Config) -> Self {
        let journal: VecDeque<Entry> = fs::read_to_string(journal_path())
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect();
        let skip = journal.len().saturating_sub(JOURNAL_MAX);
        let state = if cfg.token_enc.is_empty() {
            ConnState::Setup
        } else if !cfg.enabled {
            ConnState::Off
        } else {
            ConnState::Connecting
        };
        let last_seen = fs::read_to_string(heartbeat_path()).ok().and_then(|s| s.trim().parse().ok());
        let unclean = crate::session::take_unclean(last_seen);
        Self {
            cfg: RwLock::new(cfg),
            conn: Mutex::new(Conn { state, error: String::new(), since: util::now_ms() }),
            pair_code: Mutex::new(new_pair_code()),
            pending: Mutex::new(HashMap::new()),
            timer: Mutex::new(None),
            timer_pref: Mutex::new(Action::Shutdown),
            procs: Mutex::new(Vec::new()),
            journal: Mutex::new(journal.into_iter().skip(skip).collect()),
            intruders: Mutex::new(HashMap::new()),
            pair_fails: Mutex::new(HashMap::new()),
            wake: tokio::sync::Notify::new(),
            generation: AtomicU64::new(0),
            resumed: Mutex::new(None),
            last_seen,
            unclean,
            seq: AtomicU64::new(1),
            expect_off: AtomicI64::new(0),
            paths: Mutex::new(Paths::default()),
            clips: Mutex::new(VecDeque::new()),
        }
    }

    pub fn next_id(&self) -> u64 {
        self.seq.fetch_add(1, Ordering::Relaxed)
    }

    pub fn path_id(&self, p: &std::path::Path) -> usize {
        self.paths.lock().unwrap().id(p)
    }

    pub fn path(&self, id: &str) -> Option<PathBuf> {
        self.paths.lock().unwrap().get(id.parse().ok()?)
    }

    pub fn owner(&self) -> Option<i64> {
        self.cfg.read().unwrap().owner_id
    }

    pub fn update_cfg(&self, f: impl FnOnce(&mut Config)) -> Result<(), String> {
        let mut c = self.cfg.write().unwrap();
        f(&mut c);
        config::save(&c)
    }

    pub fn set_conn(&self, app: &AppHandle, state: ConnState, error: &str) {
        let changed = {
            let mut c = self.conn.lock().unwrap();
            if c.state != state || c.error != error {
                *c = Conn { state, error: error.to_string(), since: util::now_ms() };
                true
            } else {
                false
            }
        };
        if changed {
            broadcast(app);
        }
    }

    /// Перезапустить цикл бота (новый токен, включение/выключение).
    pub fn restart_bot(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.wake.notify_one();
    }
}

/// Записать событие в журнал (и в интерфейс).
pub fn journal(app: &AppHandle, kind: &str, text: &str) {
    let e = Entry { ts: util::now_ms(), kind: kind.into(), text: text.into() };
    util::log(&format!("[{kind}] {text}"));
    let sh = app.state::<std::sync::Arc<Shared>>();
    let rewrite = {
        let mut j = sh.journal.lock().unwrap();
        j.push_back(e.clone());
        if j.len() > JOURNAL_MAX {
            j.pop_front();
        }
        j.len() == JOURNAL_MAX
    };
    if rewrite && rand::random_range(0..50) == 0 {
        // Иногда переписываем файл целиком, чтобы он не рос бесконечно.
        let j = sh.journal.lock().unwrap();
        let body: String = j.iter().filter_map(|e| serde_json::to_string(e).ok()).map(|l| l + "\n").collect();
        let _ = fs::write(journal_path(), body);
    } else if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(journal_path()) {
        let _ = writeln!(f, "{}", serde_json::to_string(&e).unwrap_or_default());
    }
    let _ = app.emit("journal", e);
}

pub fn clear_journal(app: &AppHandle) {
    let sh = app.state::<std::sync::Arc<Shared>>();
    sh.journal.lock().unwrap().clear();
    let _ = fs::remove_file(journal_path());
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub conn: Conn,
    pub cfg: config::Public,
    pub pair_code: String,
    pub timer: Option<Timer>,
    pub commands_today: usize,
    pub last_command: Option<Entry>,
    pub host: String,
}

pub fn status(sh: &Shared) -> Status {
    let today = chrono::Local::now().date_naive();
    let j = sh.journal.lock().unwrap();
    let cmds = j.iter().filter(|e| e.kind == "cmd");
    let commands_today = cmds
        .clone()
        .filter(|e| chrono::DateTime::from_timestamp_millis(e.ts).map(|d| d.with_timezone(&chrono::Local).date_naive()) == Some(today))
        .count();
    Status {
        conn: sh.conn.lock().unwrap().clone(),
        cfg: sh.cfg.read().unwrap().public(),
        pair_code: sh.pair_code.lock().unwrap().clone(),
        timer: sh.timer.lock().unwrap().clone(),
        commands_today,
        last_command: cmds.last().cloned(),
        host: util::computer_name(),
    }
}

pub fn broadcast(app: &AppHandle) {
    let sh = app.state::<std::sync::Arc<Shared>>();
    let st = status(&sh);
    crate::tray::update(app, &st);
    let _ = app.emit("status", st);
}

/// Раз в 30 секунд отмечаем «в сети» — чтобы при следующем запуске знать, когда ПК выключился,
/// и замечать выход из сна (большой разрыв между отметками).
pub fn start_heartbeat(sh: std::sync::Arc<Shared>) {
    std::thread::spawn(move || {
        let mut last = util::now_ms();
        loop {
            let now = util::now_ms();
            if now - last > 120_000 {
                *sh.resumed.lock().unwrap() = Some(last);
                sh.wake.notify_one();
            }
            last = now;
            let _ = fs::write(heartbeat_path(), now.to_string());
            std::thread::sleep(std::time::Duration::from_secs(30));
        }
    });
}
