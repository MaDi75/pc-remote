// PC Remote — by MaDi75
// Copyright (c) 2026 MaDi75. All rights reserved.
//
// Минимальный клиент Telegram Bot API: long polling, сообщения, кнопки, фото и файлы.

use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

/// Сколько секунд Telegram держит запрос getUpdates открытым.
pub const POLL_TIMEOUT: u64 = 30;

#[derive(Clone)]
pub struct Api {
    token: String,
    http: reqwest::Client,
}

#[derive(Deserialize)]
struct Resp {
    ok: bool,
    result: Option<Value>,
    description: Option<String>,
    error_code: Option<i64>,
}

#[derive(Debug)]
pub enum Error {
    /// Нет сети или Telegram не ответил.
    Network(String),
    /// Telegram ответил ошибкой.
    Api(i64, String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Network(e) => write!(f, "нет связи с Telegram ({e})"),
            Error::Api(401, _) | Error::Api(404, _) => write!(f, "неверный токен бота"),
            Error::Api(409, _) => write!(f, "этот бот уже запущен в другой программе или на другом ПК"),
            Error::Api(c, d) => write!(f, "Telegram: {d} ({c})"),
        }
    }
}

impl Error {
    pub fn is_auth(&self) -> bool {
        matches!(self, Error::Api(401, _) | Error::Api(404, _))
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// Кнопка inline-клавиатуры.
pub fn btn(text: &str, data: &str) -> Value {
    json!({ "text": text, "callback_data": data })
}

pub fn keyboard(rows: Vec<Vec<Value>>) -> Value {
    json!({ "inline_keyboard": rows })
}

impl Api {
    pub fn new(token: &str) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(POLL_TIMEOUT + 15))
            .connect_timeout(Duration::from_secs(10))
            .user_agent("PcRemote/1.1")
            .build()
            .expect("http client");
        Self { token: token.to_string(), http }
    }

    fn url(&self, method: &str) -> String {
        format!("https://api.telegram.org/bot{}/{}", self.token, method)
    }

    async fn parse(r: reqwest::Response) -> Result<Value> {
        let status = r.status().as_u16() as i64;
        let body: Resp = r.json().await.map_err(|e| Error::Network(e.to_string()))?;
        if body.ok {
            Ok(body.result.unwrap_or(Value::Null))
        } else {
            Err(Error::Api(body.error_code.unwrap_or(status), body.description.unwrap_or_default()))
        }
    }

    pub async fn call(&self, method: &str, params: Value) -> Result<Value> {
        let r = self
            .http
            .post(self.url(method))
            .json(&params)
            .send()
            .await
            .map_err(|e| Error::Network(short(&e)))?;
        Self::parse(r).await
    }

    pub async fn get_me(&self) -> Result<Value> {
        self.call("getMe", json!({})).await
    }

    pub async fn get_updates(&self, offset: i64, timeout: u64) -> Result<Vec<Value>> {
        let v = self
            .call(
                "getUpdates",
                json!({ "offset": offset, "timeout": timeout, "allowed_updates": ["message", "callback_query"] }),
            )
            .await?;
        Ok(v.as_array().cloned().unwrap_or_default())
    }

    pub async fn send(&self, chat: i64, text: &str, markup: Option<Value>) -> Result<Value> {
        let mut p = json!({ "chat_id": chat, "text": text, "parse_mode": "HTML", "link_preview_options": { "is_disabled": true } });
        if let Some(m) = markup {
            p["reply_markup"] = m;
        }
        self.call("sendMessage", p).await
    }

    /// Изменить сообщение-панель. «message is not modified» — не ошибка.
    pub async fn edit(&self, chat: i64, msg: i64, text: &str, markup: Option<Value>) -> Result<()> {
        let mut p = json!({ "chat_id": chat, "message_id": msg, "text": text, "parse_mode": "HTML", "link_preview_options": { "is_disabled": true } });
        if let Some(m) = markup {
            p["reply_markup"] = m;
        }
        match self.call("editMessageText", p).await {
            Ok(_) => Ok(()),
            Err(Error::Api(400, d)) if d.contains("not modified") => Ok(()),
            Err(e) => Err(e),
        }
    }

    pub async fn answer(&self, callback_id: &str, text: Option<&str>, alert: bool) {
        let mut p = json!({ "callback_query_id": callback_id, "show_alert": alert });
        if let Some(t) = text {
            p["text"] = json!(t);
        }
        let _ = self.call("answerCallbackQuery", p).await;
    }

    pub async fn action(&self, chat: i64, action: &str) {
        let _ = self.call("sendChatAction", json!({ "chat_id": chat, "action": action })).await;
    }

    /// Скачать присланный файл (Telegram отдаёт ботам файлы до 20 МБ).
    pub async fn download(&self, file_id: &str) -> Result<Vec<u8>> {
        let f = self.call("getFile", json!({ "file_id": file_id })).await?;
        let path = f["file_path"].as_str().ok_or_else(|| Error::Api(400, "нет пути к файлу".into()))?;
        let url = format!("https://api.telegram.org/file/bot{}/{}", self.token, path);
        let r = self
            .http
            .get(url)
            .timeout(Duration::from_secs(600))
            .send()
            .await
            .map_err(|e| Error::Network(short(&e)))?;
        if !r.status().is_success() {
            return Err(Error::Api(r.status().as_u16() as i64, "не удалось скачать файл".into()));
        }
        Ok(r.bytes().await.map_err(|e| Error::Network(short(&e)))?.to_vec())
    }

    /// Отправить картинку как фото (method = sendPhoto, field = photo) или как файл (sendDocument, document).
    pub async fn send_file(
        &self,
        method: &str,
        field: &str,
        chat: i64,
        bytes: Vec<u8>,
        file_name: &str,
        mime: &str,
        caption: &str,
        markup: Option<Value>,
    ) -> Result<Value> {
        let part = reqwest::multipart::Part::bytes(bytes)
            .file_name(file_name.to_string())
            .mime_str(mime)
            .map_err(|e| Error::Network(e.to_string()))?;
        let mut form = reqwest::multipart::Form::new()
            .text("chat_id", chat.to_string())
            .text("caption", caption.to_string())
            .text("parse_mode", "HTML")
            .part(field.to_string(), part);
        if let Some(m) = markup {
            form = form.text("reply_markup", m.to_string());
        }
        let r = self
            .http
            .post(self.url(method))
            .timeout(Duration::from_secs(900))
            .multipart(form)
            .send()
            .await
            .map_err(|e| Error::Network(short(&e)))?;
        Self::parse(r).await
    }

    /// Заменить картинку в уже отправленном сообщении (kind = "photo" или "document").
    /// «message is not modified» — не ошибка.
    pub async fn edit_media(
        &self,
        chat: i64,
        msg: i64,
        kind: &str,
        bytes: Vec<u8>,
        file_name: &str,
        mime: &str,
        caption: &str,
        markup: Option<Value>,
    ) -> Result<()> {
        let part = reqwest::multipart::Part::bytes(bytes)
            .file_name(file_name.to_string())
            .mime_str(mime)
            .map_err(|e| Error::Network(e.to_string()))?;
        let media = json!({ "type": kind, "media": "attach://frame", "caption": caption, "parse_mode": "HTML" });
        let mut form = reqwest::multipart::Form::new()
            .text("chat_id", chat.to_string())
            .text("message_id", msg.to_string())
            .text("media", media.to_string())
            .part("frame", part);
        if let Some(m) = markup {
            form = form.text("reply_markup", m.to_string());
        }
        let r = self
            .http
            .post(self.url("editMessageMedia"))
            .timeout(Duration::from_secs(60))
            .multipart(form)
            .send()
            .await
            .map_err(|e| Error::Network(short(&e)))?;
        match Self::parse(r).await {
            Ok(_) => Ok(()),
            Err(Error::Api(400, d)) if d.contains("not modified") => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// Изменить подпись под фото/файлом.
    pub async fn edit_caption(&self, chat: i64, msg: i64, caption: &str, markup: Option<Value>) -> Result<()> {
        let mut p = json!({ "chat_id": chat, "message_id": msg, "caption": caption, "parse_mode": "HTML" });
        if let Some(m) = markup {
            p["reply_markup"] = m;
        }
        match self.call("editMessageCaption", p).await {
            Ok(_) => Ok(()),
            Err(Error::Api(400, d)) if d.contains("not modified") => Ok(()),
            Err(e) => Err(e),
        }
    }
}

/// Сколько секунд Telegram просит подождать при ошибке 429 («retry after N»).
pub fn retry_after(e: &Error) -> Option<u64> {
    match e {
        Error::Api(429, d) => Some(d.rsplit(' ').next().and_then(|n| n.trim().parse().ok()).unwrap_or(5)),
        _ => None,
    }
}

/// Текст ошибки без URL (в нём токен).
fn short(e: &reqwest::Error) -> String {
    if e.is_timeout() {
        "превышено время ожидания".into()
    } else if e.is_connect() {
        "нет подключения".into()
    } else {
        let text = e.to_string();
        match e.url() {
            Some(u) => text.replace(u.as_str(), "api.telegram.org"),
            None => text,
        }
    }
}

/// Похож ли текст на токен бота: «123456789:AA…».
pub fn looks_like_token(t: &str) -> bool {
    let Some((id, secret)) = t.split_once(':') else { return false };
    !id.is_empty()
        && id.chars().all(|c| c.is_ascii_digit())
        && secret.len() >= 30
        && secret.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

#[cfg(test)]
mod tests {
    #[test]
    fn token_shape() {
        assert!(super::looks_like_token("123456789:AAHdqTcvCH1vGWJxfSeofSAs0K5PALDsaw0"));
        assert!(!super::looks_like_token("hello"));
        assert!(!super::looks_like_token("12a:AAHdqTcvCH1vGWJxfSeofSAs0K5PALDsaw0"));
    }
}
