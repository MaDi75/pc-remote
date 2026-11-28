// PC Remote — by MaDi75
// Copyright (c) 2026 MaDi75. All rights reserved.
//
// Настройки: %APPDATA%\PcRemote\config.json. Токен хранится только в зашифрованном виде.

use serde::{Deserialize, Serialize};
use std::fs;

use crate::util;

/// Кнопка быстрого запуска: название и путь к программе/файлу.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Shortcut {
    pub name: String,
    pub path: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Config {
    /// Токен бота, зашифрованный DPAPI (base64). В интерфейс не отдаётся.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub token_enc: String,
    /// @username бота — для ссылок и отображения.
    pub bot_username: String,
    /// Единственный, кому бот подчиняется.
    pub owner_id: Option<i64>,
    pub owner_name: String,
    /// Бот работает (выключатель на главной и в трее).
    pub enabled: bool,
    /// Спрашивать подтверждение перед выключением, перезагрузкой, завершением процессов.
    pub confirm_dangerous: bool,
    /// Написать, когда ПК включился.
    pub notify_startup: bool,
    /// Сообщать владельцу о сообщениях от посторонних.
    pub notify_intruders: bool,
    /// Написать, когда ПК выключается или уходит в сон.
    pub notify_shutdown: bool,
    /// Написать, когда кто-то вошёл в Windows или разблокировал сеанс.
    pub notify_logon: bool,
    pub start_minimized: bool,
    /// Значок в трее скрыт (управление — только из Telegram).
    pub tray_hidden: bool,
    /// Куда сохранять файлы из Telegram. Пусто — «Загрузки\PC Remote».
    pub files_dir: String,
    /// Кнопки быстрого запуска.
    pub shortcuts: Vec<Shortcut>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            token_enc: String::new(),
            bot_username: String::new(),
            owner_id: None,
            owner_name: String::new(),
            enabled: true,
            confirm_dangerous: true,
            notify_startup: true,
            notify_intruders: true,
            notify_shutdown: true,
            notify_logon: true,
            start_minimized: false,
            tray_hidden: false,
            files_dir: String::new(),
            shortcuts: Vec::new(),
        }
    }
}

/// То, что видит интерфейс: без токена.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Public {
    pub has_token: bool,
    pub bot_username: String,
    pub owner_id: Option<i64>,
    pub owner_name: String,
    pub enabled: bool,
    pub confirm_dangerous: bool,
    pub notify_startup: bool,
    pub notify_intruders: bool,
    pub notify_shutdown: bool,
    pub notify_logon: bool,
    pub start_minimized: bool,
    pub tray_hidden: bool,
    /// Итоговая папка для файлов из Telegram.
    pub files_dir: String,
    /// Задана ли своя папка (для кнопки «Сбросить»).
    pub files_dir_custom: bool,
    pub shortcuts: Vec<Shortcut>,
}

/// Изменяемые из интерфейса флажки.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Prefs {
    pub confirm_dangerous: bool,
    pub notify_startup: bool,
    pub notify_intruders: bool,
    pub notify_shutdown: bool,
    pub notify_logon: bool,
    pub start_minimized: bool,
}

impl Config {
    pub fn token(&self) -> Option<String> {
        crate::dpapi::unprotect(&self.token_enc)
    }
    pub fn public(&self) -> Public {
        Public {
            has_token: !self.token_enc.is_empty(),
            bot_username: self.bot_username.clone(),
            owner_id: self.owner_id,
            owner_name: self.owner_name.clone(),
            enabled: self.enabled,
            confirm_dangerous: self.confirm_dangerous,
            notify_startup: self.notify_startup,
            notify_intruders: self.notify_intruders,
            notify_shutdown: self.notify_shutdown,
            notify_logon: self.notify_logon,
            start_minimized: self.start_minimized,
            tray_hidden: self.tray_hidden,
            files_dir: self.files_dir().to_string_lossy().into_owned(),
            files_dir_custom: !self.files_dir.trim().is_empty(),
            shortcuts: self.shortcuts.clone(),
        }
    }
    /// Папка для файлов, присланных боту (создаётся при необходимости).
    pub fn files_dir(&self) -> std::path::PathBuf {
        if self.files_dir.trim().is_empty() {
            crate::files::known_folder(crate::files::Known::Downloads).join("PC Remote")
        } else {
            std::path::PathBuf::from(self.files_dir.trim())
        }
    }
}

fn path() -> std::path::PathBuf {
    util::data_dir().join("config.json")
}

pub fn load() -> Config {
    fs::read_to_string(path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

pub fn save(c: &Config) -> Result<(), String> {
    let json = serde_json::to_string_pretty(c).map_err(|e| e.to_string())?;
    let tmp = path().with_extension("json.tmp");
    fs::write(&tmp, json).map_err(|e| format!("Не удалось сохранить настройки: {e}"))?;
    fs::rename(&tmp, path()).map_err(|e| format!("Не удалось сохранить настройки: {e}"))
}
