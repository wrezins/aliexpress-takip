//! D1 veritabanı yardımcıları ve ayarlar.

use std::collections::HashMap;

use serde::Deserialize;
use wasm_bindgen::JsValue;
use worker::{D1Database, Date, Error, Result};

pub fn now_ms() -> i64 {
    Date::now().as_millis() as i64
}

pub fn err<T>(msg: impl Into<String>) -> Result<T> {
    Err(Error::RustError(msg.into()))
}

// ---- JsValue dönüştürücüler

pub fn js_s(s: &str) -> JsValue {
    JsValue::from_str(s)
}
pub fn js_i(v: i64) -> JsValue {
    JsValue::from_f64(v as f64)
}
pub fn js_os(v: Option<&str>) -> JsValue {
    v.map(JsValue::from_str).unwrap_or(JsValue::NULL)
}
pub fn js_of(v: Option<f64>) -> JsValue {
    v.map(JsValue::from_f64).unwrap_or(JsValue::NULL)
}
pub fn js_oi(v: Option<i64>) -> JsValue {
    v.map(|x| JsValue::from_f64(x as f64)).unwrap_or(JsValue::NULL)
}
pub fn js_ob(v: Option<bool>) -> JsValue {
    v.map(|b| JsValue::from_f64(if b { 1.0 } else { 0.0 })).unwrap_or(JsValue::NULL)
}

// ---- Ayarlar

/// Uygulamadan değiştirilebilen ayar anahtarları.
pub const EDITABLE_SETTINGS: &[&str] = &[
    "ae_app_key",
    "ae_app_secret",
    "tg_bot_token",
    "tg_chat_id",
    "summary_enabled",
    "summary_hour",
    "quiet_start",
    "quiet_end",
    "ship_to",
    "currency",
    "default_rules",
    "batch_size",
];

/// Gizli tutulan (maskelenerek gösterilen) ayarlar.
pub const SECRET_SETTINGS: &[&str] = &["ae_app_secret", "tg_bot_token", "ae_access_token", "ae_refresh_token"];

#[derive(Clone, Default)]
pub struct Settings(pub HashMap<String, String>);

impl Settings {
    pub fn get(&self, k: &str) -> Option<&str> {
        self.0.get(k).map(|s| s.as_str()).filter(|s| !s.is_empty())
    }
    pub fn int(&self, k: &str) -> Option<i64> {
        self.get(k).and_then(|v| v.trim().parse().ok())
    }
    pub fn ship_to(&self) -> String {
        self.get("ship_to").unwrap_or("US").to_ascii_uppercase()
    }
    pub fn currency(&self) -> String {
        self.get("currency").unwrap_or("USD").to_ascii_uppercase()
    }
    pub fn summary_enabled(&self) -> bool {
        self.get("summary_enabled").map_or(true, |v| v != "0" && v != "false")
    }
    pub fn summary_hour(&self) -> i64 {
        self.int("summary_hour").unwrap_or(9).clamp(0, 23)
    }
    pub fn batch_size(&self) -> i64 {
        self.int("batch_size").unwrap_or(6).clamp(1, 20)
    }
    pub fn telegram(&self) -> Option<(String, String)> {
        Some((self.get("tg_bot_token")?.to_string(), self.get("tg_chat_id")?.to_string()))
    }
    pub fn default_rules(&self) -> takip_core::Rules {
        self.get("default_rules")
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or_default()
    }
    /// Şu an sessiz saatlerde miyiz? (Türkiye saati)
    pub fn is_quiet(&self, now: i64) -> bool {
        let (Some(s), Some(e)) = (self.int("quiet_start"), self.int("quiet_end")) else {
            return false;
        };
        if s == e {
            return false;
        }
        let h = local_hour(now);
        if s < e {
            h >= s && h < e
        } else {
            h >= s || h < e
        }
    }
}

pub async fn load_settings(db: &D1Database) -> Result<Settings> {
    #[derive(Deserialize)]
    struct Row {
        key: String,
        value: String,
    }
    let rows: Vec<Row> = db.prepare("SELECT key, value FROM settings").all().await?.results()?;
    Ok(Settings(rows.into_iter().map(|r| (r.key, r.value)).collect()))
}

pub async fn set_setting(db: &D1Database, key: &str, value: &str) -> Result<()> {
    db.prepare("INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value")
        .bind(&[js_s(key), js_s(value)])?
        .run()
        .await?;
    Ok(())
}

pub async fn del_setting(db: &D1Database, key: &str) -> Result<()> {
    db.prepare("DELETE FROM settings WHERE key = ?1").bind(&[js_s(key)])?.run().await?;
    Ok(())
}

// ---- Zaman (Türkiye: UTC+3, yaz saati uygulaması yok)

pub const TZ_OFFSET_MS: i64 = 3 * 3600 * 1000;

pub fn local_hour(now: i64) -> i64 {
    ((now + TZ_OFFSET_MS) / 3_600_000).rem_euclid(24)
}

/// (yıl, ay, gün) — Türkiye saatine göre.
pub fn local_date(now: i64) -> (i64, i64, i64) {
    let days = (now + TZ_OFFSET_MS).div_euclid(86_400_000);
    // Howard Hinnant'ın civil_from_days algoritması
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

pub fn local_date_str(now: i64) -> String {
    let (y, m, d) = local_date(now);
    format!("{d:02}.{m:02}.{y}")
}

pub fn local_day_key(now: i64) -> String {
    let (y, m, d) = local_date(now);
    format!("{y}-{m:02}-{d:02}")
}
