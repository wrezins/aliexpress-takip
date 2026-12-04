//! Tek bir linkin kontrolü: veri çek → karşılaştır → kaydet → bildir.

use serde::{Deserialize, Serialize};
use takip_core::{aliexpress as ae, diff, display_label, telegram_change_message, Change, ProductStatus, Rules, Snapshot};
use worker::{D1Database, Result};

use crate::db::{self, js_i, js_ob, js_of, js_oi, js_os, js_s, now_ms, Settings};
use crate::net::{self, AeAuth};

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct DueLink {
    pub id: i64,
    pub product_id: String,
    pub url: String,
    pub label: Option<String>,
    pub title: Option<String>,
    pub rules: String,
    pub error_count: i64,
}

pub const DUE_COLUMNS: &str = "id, product_id, url, label, title, rules, error_count";

#[derive(Debug)]
pub enum CheckError {
    /// Oturum/anahtar sorunu: tüm turu durdur
    Auth(String),
    /// Bu linke özel hata
    Link(String),
}

impl DueLink {
    pub fn rules(&self) -> Rules {
        serde_json::from_str::<Rules>(&self.rules).unwrap_or_default().normalized()
    }
}

/// Ürünün güncel durumunu AliExpress API'sinden alır.
pub async fn fetch_snapshot(auth: &AeAuth, product_id: &str, s: &Settings) -> std::result::Result<Snapshot, CheckError> {
    let ship_to = s.ship_to();
    let currency = s.currency();
    let now = now_ms();

    let v = net::ae_product(auth, product_id, &ship_to, &currency)
        .await
        .map_err(|e| CheckError::Link(format!("Bağlantı hatası: {e}")))?;
    let mut snap = match ae::parse_product(&v, product_id, &ship_to, now) {
        Ok(s) => s,
        Err(e) if ae::error_means_auth(&e) => return Err(CheckError::Auth(e)),
        Err(e) => return Err(CheckError::Link(e)),
    };
    if snap.currency.is_empty() {
        snap.currency = currency.clone();
    }

    if snap.status == ProductStatus::OnSale && !snap.skus.is_empty() {
        // Kargo sorgusu için satın alınabilir en ucuz varyasyonu seç
        let sku = snap
            .skus
            .iter()
            .filter(|k| k.available)
            .min_by(|a, b| {
                a.effective_price()
                    .unwrap_or(f64::MAX)
                    .partial_cmp(&b.effective_price().unwrap_or(f64::MAX))
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .or_else(|| snap.skus.first())
            .map(|k| k.id.clone())
            .unwrap_or_default();
        match net::ae_freight(auth, product_id, &sku, &ship_to, &currency).await {
            Ok(fv) => match ae::parse_freight(&fv) {
                Ok(Some(list)) => {
                    snap.ships_to = Some(true);
                    snap.shipping = list;
                }
                Ok(None) => {
                    snap.ships_to = Some(false);
                }
                Err(e) => worker::console_warn!("kargo ayrıştırma hatası {product_id}: {e}"),
            },
            Err(e) => worker::console_warn!("kargo sorgu hatası {product_id}: {e}"),
        }
    }
    Ok(snap)
}

async fn load_snapshot(db: &D1Database, link_id: i64) -> Result<Option<Snapshot>> {
    #[derive(Deserialize)]
    struct Row {
        data: String,
    }
    let r: Option<Row> = db
        .prepare("SELECT data FROM snapshots WHERE link_id = ?1")
        .bind(&[js_i(link_id)])?
        .first(None)
        .await?;
    Ok(r.and_then(|r| serde_json::from_str(&r.data).ok()))
}

fn same_content(a: &Snapshot, b: &Snapshot) -> bool {
    let mut a = a.clone();
    let mut b = b.clone();
    a.fetched_at = 0;
    b.fetched_at = 0;
    a == b
}

/// Linki kontrol eder ve sonucu kaydeder. Bulunan değişiklikleri döner.
pub async fn check_link(
    db: &D1Database,
    s: &Settings,
    auth: &AeAuth,
    link: &DueLink,
) -> std::result::Result<Vec<Change>, CheckError> {
    let rules = link.rules();
    let now = now_ms();
    let next = now + rules.interval_minutes as i64 * 60_000;

    let mut snap = match fetch_snapshot(auth, &link.product_id, s).await {
        Ok(x) => x,
        Err(CheckError::Link(e)) => {
            record_error(db, s, link, &e, now, rules.interval_minutes).await.ok();
            return Err(CheckError::Link(e));
        }
        Err(a) => return Err(a),
    };

    let old = load_snapshot(db, link.id).await.map_err(|e| CheckError::Link(e.to_string()))?;

    // Kargo bilgisi bu sefer alınamadıysa eskisini koru (yanlış alarm olmasın)
    if snap.ships_to.is_none() {
        if let Some(o) = &old {
            snap.ships_to = o.ships_to;
            snap.shipping = o.shipping.clone();
        }
    }

    let changes = match &old {
        Some(o) => diff(o, &snap),
        None => Vec::new(),
    };

    save_results(db, link, &snap, old.as_ref(), &changes, &rules, now, next)
        .await
        .map_err(|e| CheckError::Link(format!("Kayıt hatası: {e}")))?;

    // Bildirim
    let important: Vec<Change> = changes.iter().filter(|c| rules.should_notify(c)).cloned().collect();
    if !important.is_empty() {
        let label = display_label(link.label.as_deref(), Some(&snap.title), &link.product_id);
        let msg = telegram_change_message(&label, &link.url, &important);
        if let Err(e) = net::notify(db, s, &msg).await {
            worker::console_error!("bildirim hatası: {e}");
        }
    }
    Ok(changes)
}

#[allow(clippy::too_many_arguments)]
async fn save_results(
    db: &D1Database,
    link: &DueLink,
    snap: &Snapshot,
    old: Option<&Snapshot>,
    changes: &[Change],
    rules: &Rules,
    now: i64,
    next: i64,
) -> Result<()> {
    let mut stmts = Vec::new();

    if old.map_or(true, |o| !same_content(o, snap)) {
        let data = serde_json::to_string(snap).unwrap_or_default();
        stmts.push(
            db.prepare(
                "INSERT INTO snapshots (link_id, data, updated_at) VALUES (?1, ?2, ?3) \
                 ON CONFLICT(link_id) DO UPDATE SET data = excluded.data, updated_at = excluded.updated_at",
            )
            .bind(&[js_i(link.id), js_s(&data), js_i(now)])?,
        );
    }

    for c in changes {
        let kind = serde_json::to_value(&c.kind)
            .ok()
            .and_then(|v| v.get("type").and_then(|t| t.as_str()).map(String::from))
            .unwrap_or_default();
        stmts.push(
            db.prepare(
                "INSERT INTO changes (link_id, category, kind, message, important, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )
            .bind(&[
                js_i(link.id),
                js_s(c.category()),
                js_s(&kind),
                js_s(&c.message),
                js_i(rules.should_notify(c) as i64),
                js_i(now),
            ])?,
        );
    }

    // Fiyat geçmişi: değer değiştiyse ya da son kayıttan 6 saat geçtiyse
    let (minp, maxp, stock) = (snap.min_price(), snap.max_price(), snap.total_stock());
    let changed_point = match old {
        None => true,
        Some(o) => o.min_price() != minp || o.max_price() != maxp || o.total_stock() != stock,
    };
    if changed_point || old.map_or(true, |o| now - o.fetched_at > 6 * 3_600_000) {
        stmts.push(
            db.prepare("INSERT OR REPLACE INTO price_points (link_id, ts, min_price, max_price, stock) VALUES (?1, ?2, ?3, ?4, ?5)")
                .bind(&[js_i(link.id), js_i(now), js_of(minp), js_of(maxp), js_oi(stock)])?,
        );
    }

    let ship = snap.cheapest_shipping();
    let status = match snap.status {
        ProductStatus::OnSale => "on_sale",
        ProductStatus::Offline => "offline",
        ProductStatus::Unknown => "unknown",
    };
    let title = if snap.title.is_empty() { link.title.clone() } else { Some(snap.title.clone()) };
    stmts.push(
        db.prepare(
            "UPDATE links SET title = ?2, image = COALESCE(?3, image), status = ?4, currency = ?5, min_price = ?6, max_price = ?7, \
             total_stock = ?8, sku_count = ?9, ships_to = ?10, ship_fee = ?11, ship_min_days = ?12, ship_max_days = ?13, \
             next_check_at = ?14, last_checked_at = ?15, last_change_at = CASE WHEN ?16 > 0 THEN ?15 ELSE last_change_at END, \
             last_error = NULL, error_count = 0 WHERE id = ?1",
        )
        .bind(&[
            js_i(link.id),
            js_os(title.as_deref()),
            js_os(snap.image.as_deref()),
            js_s(status),
            js_s(&snap.currency),
            js_of(minp),
            js_of(maxp),
            js_oi(stock),
            js_i(snap.skus.len() as i64),
            js_ob(snap.ships_to),
            js_of(ship.and_then(|x| x.fee)),
            js_oi(ship.and_then(|x| x.min_days)),
            js_oi(ship.and_then(|x| x.max_days)),
            js_i(next),
            js_i(now),
            js_i(changes.len() as i64),
        ])?,
    );

    db.batch(stmts).await?;
    Ok(())
}

async fn record_error(db: &D1Database, s: &Settings, link: &DueLink, e: &str, now: i64, interval_min: u32) -> Result<()> {
    let count = link.error_count + 1;
    // Hata sonrası: 15 dk, 30 dk, 60 dk... (en fazla normal aralık)
    let backoff = (15i64 << (count - 1).min(6)).min(interval_min as i64);
    db.prepare("UPDATE links SET last_error = ?2, error_count = ?3, next_check_at = ?4, last_checked_at = ?5 WHERE id = ?1")
        .bind(&[js_i(link.id), js_s(e), js_i(count), js_i(now + backoff * 60_000), js_i(now)])?
        .run()
        .await?;
    if count == 3 {
        let label = display_label(link.label.as_deref(), link.title.as_deref(), &link.product_id);
        let msg = format!(
            "⚠️ <b>{}</b>\nÜrün 3 kez üst üste kontrol edilemedi:\n<code>{}</code>",
            takip_core::html_escape(&label),
            takip_core::html_escape(e)
        );
        net::notify(db, s, &msg).await.ok();
    }
    Ok(())
}

/// Sırası gelen linkleri kontrol eder (zamanlayıcı her dakika çağırır).
pub async fn run_due(db: &D1Database, s: &Settings) -> Result<usize> {
    let now = now_ms();
    let due: Vec<DueLink> = db
        .prepare(format!(
            "SELECT {DUE_COLUMNS} FROM links WHERE active = 1 AND next_check_at <= ?1 ORDER BY next_check_at LIMIT ?2"
        ))
        .bind(&[js_i(now), js_i(s.batch_size())])?
        .all()
        .await?
        .results()?;
    if due.is_empty() {
        return Ok(0);
    }

    let auth = match net::ae_auth(db, s).await {
        Ok(a) => a,
        Err(e) => {
            warn_auth_once(db, s, &e.to_string()).await;
            return Ok(0);
        }
    };

    let mut done = 0;
    for link in &due {
        match check_link(db, s, &auth, link).await {
            Ok(_) | Err(CheckError::Link(_)) => done += 1,
            Err(CheckError::Auth(e)) => {
                warn_auth_once(db, s, &e).await;
                break;
            }
        }
    }
    Ok(done)
}

/// AliExpress bağlantı sorununu günde en fazla bir kez bildirir.
pub async fn warn_auth_once(db: &D1Database, s: &Settings, e: &str) {
    let today = db::local_day_key(now_ms());
    if s.get("ae_warned_day") == Some(today.as_str()) {
        return;
    }
    db::set_setting(db, "ae_warned_day", &today).await.ok();
    db::set_setting(db, "ae_last_error", e).await.ok();
    let msg = format!(
        "⚠️ <b>AliExpress bağlantı sorunu</b>\nÜrünler şu an kontrol edilemiyor:\n<code>{}</code>\nUygulamadan Ayarlar → AliExpress'i bağla.",
        takip_core::html_escape(e)
    );
    net::notify(db, s, &msg).await.ok();
}
