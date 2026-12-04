//! Dış servis çağrıları: AliExpress ve Telegram.

use serde_json::{json, Value};
use takip_core::aliexpress as ae;
use wasm_bindgen::JsValue;
use worker::{D1Database, Fetch, Headers, Method, Request, RequestInit, RequestRedirect, Result};

use crate::db::{self, err, now_ms, Settings};

async fn send_text(url: &str, method: Method, content_type: Option<&str>, body: Option<String>) -> Result<(u16, String)> {
    let headers = Headers::new();
    if let Some(ct) = content_type {
        headers.set("Content-Type", ct)?;
    }
    headers.set("User-Agent", "aliexpress-takip/1.0")?;
    let mut init = RequestInit::new();
    init.with_method(method).with_headers(headers);
    if let Some(b) = body {
        init.with_body(Some(JsValue::from_str(&b)));
    }
    let req = Request::new_with_init(url, &init)?;
    let mut resp = Fetch::Request(req).send().await?;
    let status = resp.status_code();
    Ok((status, resp.text().await?))
}

fn parse_json(text: &str) -> Result<Value> {
    serde_json::from_str(text).or_else(|e| {
        let head: String = text.chars().take(200).collect();
        err(format!("Geçersiz JSON yanıtı ({e}): {head}"))
    })
}

pub async fn post_form(url: &str, params: &[(String, String)]) -> Result<Value> {
    let (_, text) = send_text(
        url,
        Method::Post,
        Some("application/x-www-form-urlencoded;charset=utf-8"),
        Some(ae::form_body(params)),
    )
    .await?;
    parse_json(&text)
}

// ------------------------------------------------------------ AliExpress

pub struct AeAuth {
    pub app_key: String,
    pub app_secret: String,
    pub access_token: String,
}

impl AeAuth {
    pub fn creds(&self) -> ae::Credentials<'_> {
        ae::Credentials {
            app_key: &self.app_key,
            app_secret: &self.app_secret,
            access_token: &self.access_token,
        }
    }
}

/// Geçerli bir erişim anahtarı döndürür; süresi yaklaşmışsa yeniler.
pub async fn ae_auth(db: &D1Database, s: &Settings) -> Result<AeAuth> {
    let (Some(key), Some(secret)) = (s.get("ae_app_key"), s.get("ae_app_secret")) else {
        return err("AliExpress App Key / App Secret ayarlanmamış");
    };
    let Some(token) = s.get("ae_access_token") else {
        return err("AliExpress hesabı bağlanmamış (Ayarlar → AliExpress'i bağla)");
    };
    let now = now_ms();
    let expires = s.int("ae_expires_at").unwrap_or(i64::MAX);
    // Süresi 2 günden az kaldıysa yenile
    if expires - now < 2 * 86_400_000 {
        if let Some(refresh) = s.get("ae_refresh_token") {
            match refresh_token(db, key, secret, refresh).await {
                Ok(t) => {
                    return Ok(AeAuth { app_key: key.into(), app_secret: secret.into(), access_token: t })
                }
                Err(e) => {
                    worker::console_error!("token yenileme hatası: {e}");
                    if expires <= now {
                        return err(format!("AliExpress oturumu sona erdi, tekrar bağlayın ({e})"));
                    }
                }
            }
        } else if expires <= now {
            return err("AliExpress oturumu sona erdi, tekrar bağlayın");
        }
    }
    Ok(AeAuth { app_key: key.into(), app_secret: secret.into(), access_token: token.into() })
}

pub async fn save_token(db: &D1Database, t: &ae::TokenInfo) -> Result<()> {
    db::set_setting(db, "ae_access_token", &t.access_token).await?;
    if let Some(r) = &t.refresh_token {
        db::set_setting(db, "ae_refresh_token", r).await?;
    }
    if let Some(x) = t.expires_at {
        db::set_setting(db, "ae_expires_at", &x.to_string()).await?;
    }
    if let Some(x) = t.refresh_expires_at {
        db::set_setting(db, "ae_refresh_expires_at", &x.to_string()).await?;
    }
    if let Some(a) = &t.account {
        db::set_setting(db, "ae_account", a).await?;
    }
    Ok(())
}

async fn refresh_token(db: &D1Database, key: &str, secret: &str, refresh: &str) -> Result<String> {
    let now = now_ms();
    let (url, params) = ae::token_refresh_params(key, secret, refresh, now);
    let v = post_form(&url, &params).await?;
    let t = ae::parse_token(&v, now).or_else(|e| err(e))?;
    save_token(db, &t).await?;
    Ok(t.access_token)
}

pub async fn exchange_code(db: &D1Database, s: &Settings, code: &str) -> Result<ae::TokenInfo> {
    let (Some(key), Some(secret)) = (s.get("ae_app_key"), s.get("ae_app_secret")) else {
        return err("AliExpress App Key / App Secret ayarlanmamış");
    };
    let now = now_ms();
    let (url, params) = ae::token_create_params(key, secret, code, now);
    let v = post_form(&url, &params).await?;
    let t = ae::parse_token(&v, now).or_else(|e| err(e))?;
    save_token(db, &t).await?;
    Ok(t)
}

pub async fn ae_product(auth: &AeAuth, product_id: &str, ship_to: &str, currency: &str) -> Result<Value> {
    let p = ae::product_params(&auth.creds(), product_id, ship_to, currency, now_ms());
    post_form(ae::GATEWAY_SYNC, &p).await
}

pub async fn ae_freight(auth: &AeAuth, product_id: &str, sku_id: &str, ship_to: &str, currency: &str) -> Result<Value> {
    let p = ae::freight_params(&auth.creds(), product_id, sku_id, ship_to, currency, now_ms());
    post_form(ae::GATEWAY_SYNC, &p).await
}

/// Kısa linkleri (a.aliexpress.com/_xxx) yönlendirmeleri takip ederek çözer.
pub async fn resolve_short_link(url: &str) -> Result<String> {
    let mut current = url.to_string();
    for _ in 0..6 {
        let mut init = RequestInit::new();
        init.with_method(Method::Get).with_redirect(RequestRedirect::Manual);
        let req = Request::new_with_init(&current, &init)?;
        let resp = Fetch::Request(req).send().await?;
        match resp.headers().get("Location")? {
            Some(loc) if (300..400).contains(&resp.status_code()) => {
                if ae::extract_product_id(&loc).is_some() && !ae::is_short_link(&loc) {
                    return Ok(loc);
                }
                current = loc;
            }
            _ => break,
        }
    }
    Ok(current)
}

// ------------------------------------------------------------ Telegram

pub async fn telegram_send(token: &str, chat_id: &str, text: &str) -> Result<()> {
    let body = json!({
        "chat_id": chat_id,
        "text": text,
        "parse_mode": "HTML",
        "disable_web_page_preview": true,
    });
    let url = format!("https://api.telegram.org/bot{token}/sendMessage");
    let (status, resp) = send_text(&url, Method::Post, Some("application/json"), Some(body.to_string())).await?;
    if status != 200 {
        let head: String = resp.chars().take(200).collect();
        return err(format!("Telegram hatası ({status}): {head}"));
    }
    Ok(())
}

/// Bota en son mesaj atan sohbetin kimliğini bulur.
pub async fn telegram_detect_chat(token: &str) -> Result<Option<(String, String)>> {
    let url = format!("https://api.telegram.org/bot{token}/getUpdates?limit=50");
    let (status, text) = send_text(&url, Method::Get, None, None).await?;
    if status != 200 {
        return err(format!("Telegram bot anahtarı geçersiz olabilir ({status})"));
    }
    let v = parse_json(&text)?;
    let updates = v["result"].as_array().cloned().unwrap_or_default();
    for u in updates.iter().rev() {
        let msg = u.get("message").or_else(|| u.get("my_chat_member")).or_else(|| u.get("channel_post"));
        if let Some(chat) = msg.and_then(|m| m.get("chat")) {
            let id = match &chat["id"] {
                Value::Number(n) => n.to_string(),
                Value::String(s) => s.clone(),
                _ => continue,
            };
            let name = chat["title"]
                .as_str()
                .or(chat["first_name"].as_str())
                .or(chat["username"].as_str())
                .unwrap_or("")
                .to_string();
            return Ok(Some((id, name)));
        }
    }
    Ok(None)
}

/// Bildirim gönderir; sessiz saatlerdeyse kuyruğa alır.
pub async fn notify(db: &D1Database, s: &Settings, text: &str) -> Result<()> {
    let Some((token, chat)) = s.telegram() else {
        return Ok(());
    };
    let now = now_ms();
    if s.is_quiet(now) {
        db.prepare("INSERT INTO outbox (text, created_at) VALUES (?1, ?2)")
            .bind(&[db::js_s(text), db::js_i(now)])?
            .run()
            .await?;
        return Ok(());
    }
    telegram_send(&token, &chat, text).await
}

/// Sessiz saatler bittiyse kuyruktaki mesajları toplu gönderir.
pub async fn flush_outbox(db: &D1Database, s: &Settings) -> Result<()> {
    let Some((token, chat)) = s.telegram() else { return Ok(()) };
    if s.is_quiet(now_ms()) {
        return Ok(());
    }
    #[derive(serde::Deserialize)]
    struct Row {
        id: i64,
        text: String,
    }
    let rows: Vec<Row> = db
        .prepare("SELECT id, text FROM outbox ORDER BY id LIMIT 40")
        .all()
        .await?
        .results()?;
    if rows.is_empty() {
        return Ok(());
    }
    let mut chunk = String::from("🌙 <b>Sessiz saatlerde biriken bildirimler</b>\n\n");
    let mut chunks = Vec::new();
    for r in &rows {
        if chunk.len() + r.text.len() > 3800 {
            chunks.push(std::mem::take(&mut chunk));
        }
        chunk.push_str(&r.text);
        chunk.push_str("\n\n");
    }
    if !chunk.is_empty() {
        chunks.push(chunk);
    }
    for c in chunks {
        telegram_send(&token, &chat, &c).await?;
    }
    let max_id = rows.iter().map(|r| r.id).max().unwrap_or(0);
    db.prepare("DELETE FROM outbox WHERE id <= ?1").bind(&[db::js_i(max_id)])?.run().await?;
    Ok(())
}
