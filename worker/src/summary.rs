//! Günlük özet mesajı.

use serde::Deserialize;
use takip_core::{display_label, html_escape};
use worker::{D1Database, Result};

use crate::db::{self, js_i, now_ms, Settings};
use crate::net;

#[derive(Deserialize)]
struct Count {
    n: i64,
}

async fn count(db: &D1Database, sql: &str, args: &[wasm_bindgen::JsValue]) -> Result<i64> {
    let r: Option<Count> = db.prepare(sql).bind(args)?.first(None).await?;
    Ok(r.map_or(0, |c| c.n))
}

pub async fn build_summary(db: &D1Database, s: &Settings) -> Result<String> {
    let now = now_ms();
    let since = now - 86_400_000;

    let total = count(db, "SELECT COUNT(*) AS n FROM links", &[]).await?;
    let active = count(db, "SELECT COUNT(*) AS n FROM links WHERE active = 1", &[]).await?;
    let offline = count(db, "SELECT COUNT(*) AS n FROM links WHERE active = 1 AND status = 'offline'", &[]).await?;
    let no_ship = count(db, "SELECT COUNT(*) AS n FROM links WHERE active = 1 AND ships_to = 0", &[]).await?;
    let errors = count(db, "SELECT COUNT(*) AS n FROM links WHERE active = 1 AND error_count > 0", &[]).await?;
    let ch_total = count(db, "SELECT COUNT(*) AS n FROM changes WHERE created_at >= ?1", &[js_i(since)]).await?;
    let ch_imp = count(db, "SELECT COUNT(*) AS n FROM changes WHERE created_at >= ?1 AND important = 1", &[js_i(since)]).await?;

    #[derive(Deserialize)]
    struct Cat {
        category: String,
        n: i64,
    }
    let cats: Vec<Cat> = db
        .prepare("SELECT category, COUNT(*) AS n FROM changes WHERE created_at >= ?1 GROUP BY category ORDER BY n DESC")
        .bind(&[js_i(since)])?
        .all()
        .await?
        .results()?;

    #[derive(Deserialize)]
    struct Top {
        product_id: String,
        label: Option<String>,
        title: Option<String>,
        n: i64,
    }
    let top: Vec<Top> = db
        .prepare(
            "SELECT l.product_id, l.label, l.title, COUNT(*) AS n FROM changes c JOIN links l ON l.id = c.link_id \
             WHERE c.created_at >= ?1 AND c.important = 1 GROUP BY c.link_id ORDER BY n DESC LIMIT 8",
        )
        .bind(&[js_i(since)])?
        .all()
        .await?
        .results()?;

    let cat_name = |c: &str| match c {
        "price" => "💲 Fiyat",
        "stock" => "📦 Stok",
        "shipping" => "🚚 Kargo",
        "variant" => "🧩 Varyasyon",
        "status" => "🚫 Durum",
        "promotion" => "🏷️ Kampanya",
        "store" => "🏪 Satıcı",
        "orders" => "🛒 Sipariş",
        "title" => "✏️ Başlık",
        _ => "• Diğer",
    };

    let mut m = format!("📊 <b>Günlük Özet — {}</b>\n\n", db::local_date_str(now));
    m.push_str(&format!("Takip edilen: <b>{total}</b> link (aktif {active})\n"));
    m.push_str(&format!("Son 24 saatte: <b>{ch_total}</b> değişiklik ({ch_imp} önemli)\n"));
    if !cats.is_empty() {
        let parts: Vec<String> = cats.iter().map(|c| format!("{}: {}", cat_name(&c.category), c.n)).collect();
        m.push_str(&parts.join(" | "));
        m.push('\n');
    }
    m.push('\n');
    if offline > 0 {
        m.push_str(&format!("🚫 Satışta olmayan: {offline}\n"));
    }
    if no_ship > 0 {
        m.push_str(&format!("⛔ {} ülkesine gönderilmeyen: {no_ship}\n", s.ship_to()));
    }
    if errors > 0 {
        m.push_str(&format!("⚠️ Kontrol hatası olan: {errors}\n"));
    }
    if offline == 0 && no_ship == 0 && errors == 0 {
        m.push_str("✅ Sorunlu ürün yok\n");
    }
    if !top.is_empty() {
        m.push_str("\n<b>En çok değişen:</b>\n");
        for t in &top {
            let l = display_label(t.label.as_deref(), t.title.as_deref(), &t.product_id);
            m.push_str(&format!("• {} ({})\n", html_escape(&l), t.n));
        }
    }
    if s.get("ae_access_token").is_none() {
        m.push_str("\n⚠️ AliExpress hesabı bağlı değil, kontroller yapılamıyor.");
    }
    Ok(m)
}

/// Saat geldiyse ve bugün gönderilmediyse günlük özeti gönderir.
pub async fn maybe_send_summary(db: &D1Database, s: &Settings) -> Result<()> {
    if !s.summary_enabled() || s.telegram().is_none() {
        return Ok(());
    }
    let now = now_ms();
    if db::local_hour(now) != s.summary_hour() {
        return Ok(());
    }
    let today = db::local_day_key(now);
    if s.get("last_summary_day") == Some(today.as_str()) {
        return Ok(());
    }
    db::set_setting(db, "last_summary_day", &today).await?;
    let (token, chat) = s.telegram().unwrap();
    let text = build_summary(db, s).await?;
    // Özet sessiz saatlere takılmasın: doğrudan gönder
    net::telegram_send(&token, &chat, &text).await
}

/// Eski kayıtları temizler (veritabanı şişmesin).
pub async fn cleanup(db: &D1Database) -> Result<()> {
    let now = now_ms();
    db.prepare("DELETE FROM changes WHERE created_at < ?1")
        .bind(&[js_i(now - 180 * 86_400_000)])?
        .run()
        .await?;
    db.prepare("DELETE FROM price_points WHERE ts < ?1")
        .bind(&[js_i(now - 365 * 86_400_000)])?
        .run()
        .await?;
    Ok(())
}
