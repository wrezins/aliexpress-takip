//! AliExpress Takip — Cloudflare Worker sunucusu.
//!
//! * Her dakika: sırası gelen linkleri kontrol eder, günlük özeti ve bekleyen bildirimleri gönderir.
//! * HTTP API: Windows uygulaması bu API ile konuşur (Bearer anahtarı ile korunur).

mod check;
mod db;
mod net;
mod summary;

use serde_json::{json, Value};
use takip_core::{aliexpress as ae, Rules};
use worker::*;

use crate::db::{js_i, js_os, js_s, now_ms, Settings};

const VERSION: &str = env!("CARGO_PKG_VERSION");

// ------------------------------------------------------------------ olaylar

#[event(scheduled)]
pub async fn scheduled(_event: ScheduledEvent, env: Env, _ctx: ScheduleContext) {
    if let Err(e) = run_cron(&env).await {
        console_error!("zamanlayıcı hatası: {e}");
    }
}

async fn run_cron(env: &Env) -> Result<()> {
    let db = env.d1("DB")?;
    let s = db::load_settings(&db).await?;
    let now = now_ms();
    db::set_setting(&db, "last_cron_at", &now.to_string()).await?;

    if let Err(e) = net::flush_outbox(&db, &s).await {
        console_error!("kuyruk gönderilemedi: {e}");
    }
    if let Err(e) = summary::maybe_send_summary(&db, &s).await {
        console_error!("özet gönderilemedi: {e}");
    }
    // Gece 04:00'te temizlik
    if db::local_hour(now) == 4 && (now / 60_000) % 60 == 0 {
        summary::cleanup(&db).await.ok();
    }
    let n = check::run_due(&db, &s).await?;
    if n > 0 {
        console_log!("{n} link kontrol edildi");
    }
    Ok(())
}

#[event(fetch)]
pub async fn fetch(req: Request, env: Env, _ctx: Context) -> Result<Response> {
    match route(req, &env).await {
        Ok(r) => Ok(r),
        Err(e) => json_err(&e.to_string(), 500),
    }
}

// ------------------------------------------------------------------ yardımcılar

fn json_ok(v: &Value) -> Result<Response> {
    Response::from_json(v)
}

fn json_err(msg: &str, status: u16) -> Result<Response> {
    Ok(Response::from_json(&json!({ "error": msg }))?.with_status(status))
}

fn query(req: &Request, key: &str) -> Option<String> {
    req.url().ok()?.query_pairs().find(|(k, _)| k == key).map(|(_, v)| v.into_owned())
}

fn origin(req: &Request) -> Result<String> {
    let u = req.url()?;
    Ok(format!("{}://{}", u.scheme(), u.host_str().unwrap_or_default()))
}

fn authorized(req: &Request, env: &Env) -> Result<bool> {
    let Ok(expected) = env.secret("APP_TOKEN") else {
        return db::err("Sunucuda APP_TOKEN ayarlanmamış");
    };
    let expected = expected.to_string();
    if expected.len() < 8 {
        return db::err("APP_TOKEN çok kısa");
    }
    let got = req.headers().get("Authorization")?.unwrap_or_default();
    Ok(got.strip_prefix("Bearer ").map_or(false, |t| t.trim() == expected))
}

fn mask(v: &str) -> String {
    let n = v.chars().count();
    if n <= 4 {
        "••••".into()
    } else {
        format!("••••{}", v.chars().skip(n - 4).collect::<String>())
    }
}

// ------------------------------------------------------------------ yönlendirme

async fn route(mut req: Request, env: &Env) -> Result<Response> {
    let path = req.path();
    let segs: Vec<String> = path.trim_matches('/').split('/').map(String::from).collect();
    let segs: Vec<&str> = segs.iter().map(|s| s.as_str()).collect();
    let method = req.method();

    // Herkese açık uçlar
    match (&method, segs.as_slice()) {
        (Method::Get, [""]) => {
            return Response::ok(format!("AliExpress Takip sunucusu çalışıyor (v{VERSION})"));
        }
        (Method::Get, ["oauth", "callback"]) => return oauth_callback(&req, env).await,
        _ => {}
    }

    if segs.first() != Some(&"api") {
        return json_err("Bulunamadı", 404);
    }
    if !authorized(&req, env)? {
        return json_err("Yetkisiz: erişim anahtarı hatalı", 401);
    }

    let db = env.d1("DB")?;
    let s = db::load_settings(&db).await?;

    match (method, &segs[1..]) {
        (Method::Get, ["status"]) => status(&db, &s).await,

        (Method::Get, ["links"]) => {
            let rows: Vec<Value> = db
                .prepare("SELECT * FROM links ORDER BY created_at DESC")
                .all()
                .await?
                .results()?;
            json_ok(&json!({ "links": rows }))
        }
        (Method::Post, ["links"]) => {
            let body: Value = req.json().await.unwrap_or(Value::Null);
            add_links(&db, &s, &body).await
        }
        (Method::Get, ["links", id]) => link_detail(&db, parse_id(id)?).await,
        (Method::Patch, ["links", id]) => {
            let body: Value = req.json().await.unwrap_or(Value::Null);
            update_link(&db, parse_id(id)?, &body).await
        }
        (Method::Delete, ["links", id]) => {
            let id = parse_id(id)?;
            db.batch(vec![
                db.prepare("DELETE FROM links WHERE id = ?1").bind(&[js_i(id)])?,
                db.prepare("DELETE FROM snapshots WHERE link_id = ?1").bind(&[js_i(id)])?,
                db.prepare("DELETE FROM changes WHERE link_id = ?1").bind(&[js_i(id)])?,
                db.prepare("DELETE FROM price_points WHERE link_id = ?1").bind(&[js_i(id)])?,
            ])
            .await?;
            json_ok(&json!({ "ok": true }))
        }
        (Method::Post, ["links", id, "check"]) => check_now(&db, &s, parse_id(id)?).await,

        (Method::Get, ["changes"]) => {
            let limit = query(&req, "limit").and_then(|v| v.parse::<i64>().ok()).unwrap_or(200).clamp(1, 2000);
            let only_imp = query(&req, "important").as_deref() == Some("1");
            let sql = format!(
                "SELECT c.*, l.label, l.title, l.product_id, l.url FROM changes c JOIN links l ON l.id = c.link_id {} \
                 ORDER BY c.id DESC LIMIT ?1",
                if only_imp { "WHERE c.important = 1" } else { "" }
            );
            let rows: Vec<Value> = db.prepare(sql).bind(&[js_i(limit)])?.all().await?.results()?;
            json_ok(&json!({ "changes": rows }))
        }

        (Method::Get, ["settings"]) => {
            let mut out = serde_json::Map::new();
            for k in db::EDITABLE_SETTINGS {
                let v = s.get(k).unwrap_or("");
                let shown = if db::SECRET_SETTINGS.contains(k) && !v.is_empty() { mask(v) } else { v.to_string() };
                out.insert(k.to_string(), Value::String(shown));
            }
            if !out.get("default_rules").and_then(|v| v.as_str()).is_some_and(|s| !s.is_empty()) {
                out.insert("default_rules".into(), Value::String(serde_json::to_string(&Rules::default()).unwrap()));
            }
            json_ok(&Value::Object(out))
        }
        (Method::Put, ["settings"]) => {
            let body: Value = req.json().await.unwrap_or(Value::Null);
            let Some(map) = body.as_object() else { return json_err("Geçersiz istek", 400) };
            for (k, v) in map {
                if !db::EDITABLE_SETTINGS.contains(&k.as_str()) {
                    continue;
                }
                let v = match v {
                    Value::String(x) => x.trim().to_string(),
                    Value::Null => String::new(),
                    other => other.to_string(),
                };
                if v.starts_with("••••") {
                    continue; // maskeli değer geri geldi: değiştirilmedi
                }
                if k == "default_rules" && !v.is_empty() {
                    let r: Rules = serde_json::from_str(&v).map_err(|e| Error::RustError(format!("Kural hatası: {e}")))?;
                    db::set_setting(&db, k, &serde_json::to_string(&r.normalized()).unwrap()).await?;
                    continue;
                }
                if v.is_empty() {
                    db::del_setting(&db, k).await?;
                } else {
                    db::set_setting(&db, k, &v).await?;
                }
                if k == "ae_app_key" || k == "ae_app_secret" {
                    db::del_setting(&db, "ae_warned_day").await?;
                }
            }
            json_ok(&json!({ "ok": true }))
        }

        (Method::Post, ["telegram", "detect"]) => {
            let Some(token) = s.get("tg_bot_token") else { return json_err("Önce Telegram bot anahtarını kaydedin", 400) };
            match net::telegram_detect_chat(token).await? {
                Some((id, name)) => {
                    db::set_setting(&db, "tg_chat_id", &id).await?;
                    net::telegram_send(token, &id, "✅ AliExpress Takip bağlandı. Bildirimler bu sohbete gelecek.").await?;
                    json_ok(&json!({ "ok": true, "chat_id": id, "name": name }))
                }
                None => json_err("Bota henüz mesaj atılmamış. Telegram'da botunuza /start yazıp tekrar deneyin.", 400),
            }
        }
        (Method::Post, ["telegram", "test"]) => {
            let Some((t, c)) = s.telegram() else { return json_err("Telegram ayarlanmamış", 400) };
            net::telegram_send(&t, &c, "🔔 Test bildirimi — AliExpress Takip").await?;
            json_ok(&json!({ "ok": true }))
        }
        (Method::Post, ["summary", "send"]) => {
            let Some((t, c)) = s.telegram() else { return json_err("Telegram ayarlanmamış", 400) };
            let text = summary::build_summary(&db, &s).await?;
            net::telegram_send(&t, &c, &text).await?;
            json_ok(&json!({ "ok": true }))
        }

        (Method::Get, ["ae", "authorize-url"]) => {
            let Some(key) = s.get("ae_app_key") else { return json_err("Önce AliExpress App Key kaydedin", 400) };
            let state = ae::sign(None, &[("t".into(), now_ms().to_string())], key)[..24].to_string();
            db::set_setting(&db, "ae_oauth_state", &state).await?;
            let redirect = format!("{}/oauth/callback", origin(&req)?);
            let url = format!("{}&state={}", ae::authorize_url(key, &redirect), state);
            json_ok(&json!({ "url": url, "redirect_uri": redirect }))
        }
        (Method::Post, ["ae", "disconnect"]) => {
            for k in ["ae_access_token", "ae_refresh_token", "ae_expires_at", "ae_refresh_expires_at", "ae_account"] {
                db::del_setting(&db, k).await?;
            }
            json_ok(&json!({ "ok": true }))
        }
        (Method::Get, ["ae", "debug"]) => {
            // Ham API yanıtı (alan adlarını doğrulamak için)
            let Some(pid) = query(&req, "id").and_then(|u| ae::extract_product_id(&u)) else {
                return json_err("id parametresi gerekli", 400);
            };
            let auth = net::ae_auth(&db, &s).await?;
            let p = net::ae_product(&auth, &pid, &s.ship_to(), &s.currency()).await?;
            let sku = query(&req, "sku").unwrap_or_default();
            let f = net::ae_freight(&auth, &pid, &sku, &s.ship_to(), &s.currency()).await?;
            json_ok(&json!({ "product": p, "freight": f }))
        }

        (Method::Post, ["run"]) => {
            let n = check::run_due(&db, &s).await?;
            json_ok(&json!({ "checked": n }))
        }

        _ => json_err("Bulunamadı", 404),
    }
}

fn parse_id(s: &str) -> Result<i64> {
    s.parse().map_err(|_| Error::RustError("Geçersiz kimlik".into()))
}

// ------------------------------------------------------------------ işleyiciler

async fn status(db: &D1Database, s: &Settings) -> Result<Response> {
    #[derive(serde::Deserialize)]
    struct C {
        total: i64,
        active: Option<i64>,
        errors: Option<i64>,
    }
    let c: Option<C> = db
        .prepare(
            "SELECT COUNT(*) AS total, SUM(active) AS active, SUM(CASE WHEN error_count > 0 THEN 1 ELSE 0 END) AS errors FROM links",
        )
        .first(None)
        .await?;
    let c = c.unwrap_or(C { total: 0, active: None, errors: None });
    json_ok(&json!({
        "version": VERSION,
        "now": now_ms(),
        "ae_configured": s.get("ae_app_key").is_some() && s.get("ae_app_secret").is_some(),
        "ae_connected": s.get("ae_access_token").is_some(),
        "ae_account": s.get("ae_account"),
        "ae_expires_at": s.int("ae_expires_at"),
        "ae_last_error": s.get("ae_last_error"),
        "telegram_connected": s.telegram().is_some(),
        "links_total": c.total,
        "links_active": c.active.unwrap_or(0),
        "links_error": c.errors.unwrap_or(0),
        "last_cron_at": s.int("last_cron_at"),
        "ship_to": s.ship_to(),
        "currency": s.currency(),
    }))
}

async fn add_links(db: &D1Database, s: &Settings, body: &Value) -> Result<Response> {
    let mut urls: Vec<String> = Vec::new();
    if let Some(u) = body["url"].as_str() {
        urls.push(u.to_string());
    }
    if let Some(arr) = body["urls"].as_array() {
        urls.extend(arr.iter().filter_map(|v| v.as_str().map(String::from)));
    }
    if let Some(text) = body["text"].as_str() {
        urls.extend(text.split(|c: char| c.is_whitespace() || c == ',' || c == ';').map(String::from));
    }
    let label = body["label"].as_str().map(str::trim).filter(|x| !x.is_empty());
    let tag = body["tag"].as_str().map(str::trim).filter(|x| !x.is_empty());
    let rules: Rules = match body.get("rules").filter(|v| v.is_object()) {
        Some(r) => serde_json::from_value(r.clone()).unwrap_or_else(|_| s.default_rules()),
        None => s.default_rules(),
    }
    .normalized();
    let rules_json = serde_json::to_string(&rules).unwrap();

    let current: Option<serde_json::Value> = db.prepare("SELECT COUNT(*) AS n FROM links").first(None).await?;
    let mut count = current.and_then(|v| v["n"].as_i64()).unwrap_or(0);

    let mut added = Vec::new();
    let mut errors = Vec::new();
    let mut duplicates = 0;
    let now = now_ms();
    for raw in urls.iter().map(|u| u.trim()).filter(|u| !u.is_empty()) {
        if count >= 1000 {
            errors.push(json!({ "url": raw, "error": "Link sınırına ulaşıldı (1000)" }));
            continue;
        }
        let mut url = raw.to_string();
        if ae::is_short_link(&url) {
            match net::resolve_short_link(&url).await {
                Ok(u) => url = u,
                Err(e) => {
                    errors.push(json!({ "url": raw, "error": format!("Kısa link çözülemedi: {e}") }));
                    continue;
                }
            }
        }
        let Some(pid) = ae::extract_product_id(&url) else {
            errors.push(json!({ "url": raw, "error": "Bu bir AliExpress ürün linki değil" }));
            continue;
        };
        let res = db
            .prepare(
                "INSERT OR IGNORE INTO links (product_id, url, label, tag, rules, active, next_check_at, created_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, 1, 0, ?6)",
            )
            .bind(&[js_s(&pid), js_s(&ae::canonical_url(&pid)), js_os(label), js_os(tag), js_s(&rules_json), js_i(now)])?
            .run()
            .await?;
        let changed = res.meta()?.and_then(|m| m.changes).unwrap_or(0);
        if changed > 0 {
            count += 1;
            added.push(pid);
        } else {
            duplicates += 1;
        }
    }
    json_ok(&json!({ "added": added, "duplicates": duplicates, "errors": errors }))
}

async fn link_detail(db: &D1Database, id: i64) -> Result<Response> {
    let link: Option<Value> = db.prepare("SELECT * FROM links WHERE id = ?1").bind(&[js_i(id)])?.first(None).await?;
    let Some(link) = link else { return json_err("Link bulunamadı", 404) };
    let snap: Option<Value> = db
        .prepare("SELECT data FROM snapshots WHERE link_id = ?1")
        .bind(&[js_i(id)])?
        .first(None)
        .await?;
    let snapshot = snap
        .and_then(|v| v["data"].as_str().map(String::from))
        .and_then(|d| serde_json::from_str::<Value>(&d).ok())
        .unwrap_or(Value::Null);
    let changes: Vec<Value> = db
        .prepare("SELECT * FROM changes WHERE link_id = ?1 ORDER BY id DESC LIMIT 300")
        .bind(&[js_i(id)])?
        .all()
        .await?
        .results()?;
    let points: Vec<Value> = db
        .prepare("SELECT ts, min_price, max_price, stock FROM (SELECT * FROM price_points WHERE link_id = ?1 ORDER BY ts DESC LIMIT 1000) ORDER BY ts")
        .bind(&[js_i(id)])?
        .all()
        .await?
        .results()?;
    json_ok(&json!({ "link": link, "snapshot": snapshot, "changes": changes, "points": points }))
}

async fn update_link(db: &D1Database, id: i64, body: &Value) -> Result<Response> {
    let mut stmts = Vec::new();
    if let Some(l) = body.get("label") {
        stmts.push(db.prepare("UPDATE links SET label = ?2 WHERE id = ?1").bind(&[js_i(id), js_os(l.as_str().map(str::trim).filter(|x| !x.is_empty()))])?);
    }
    if let Some(t) = body.get("tag") {
        stmts.push(db.prepare("UPDATE links SET tag = ?2 WHERE id = ?1").bind(&[js_i(id), js_os(t.as_str().map(str::trim).filter(|x| !x.is_empty()))])?);
    }
    if let Some(a) = body.get("active").and_then(|v| v.as_bool()) {
        stmts.push(db.prepare("UPDATE links SET active = ?2 WHERE id = ?1").bind(&[js_i(id), js_i(a as i64)])?);
    }
    if let Some(r) = body.get("rules").filter(|v| v.is_object()) {
        let rules: Rules = serde_json::from_value(r.clone()).map_err(|e| Error::RustError(format!("Kural hatası: {e}")))?;
        let rules = rules.normalized();
        stmts.push(
            db.prepare(
                "UPDATE links SET rules = ?2, next_check_at = MIN(next_check_at, COALESCE(last_checked_at, 0) + ?3) WHERE id = ?1",
            )
            .bind(&[js_i(id), js_s(&serde_json::to_string(&rules).unwrap()), js_i(rules.interval_minutes as i64 * 60_000)])?,
        );
    }
    if !stmts.is_empty() {
        db.batch(stmts).await?;
    }
    json_ok(&json!({ "ok": true }))
}

async fn check_now(db: &D1Database, s: &Settings, id: i64) -> Result<Response> {
    let link: Option<check::DueLink> = db
        .prepare(format!("SELECT {} FROM links WHERE id = ?1", check::DUE_COLUMNS))
        .bind(&[js_i(id)])?
        .first(None)
        .await?;
    let Some(link) = link else { return json_err("Link bulunamadı", 404) };
    let auth = net::ae_auth(db, s).await?;
    match check::check_link(db, s, &auth, &link).await {
        Ok(changes) => json_ok(&json!({ "ok": true, "changes": changes })),
        Err(check::CheckError::Auth(e)) => json_err(&format!("AliExpress oturum hatası: {e}"), 502),
        Err(check::CheckError::Link(e)) => json_err(&e, 502),
    }
}

async fn oauth_callback(req: &Request, env: &Env) -> Result<Response> {
    let page = |title: &str, msg: &str| {
        Response::from_html(format!(
            "<!doctype html><meta charset=utf-8><title>{title}</title>\
             <body style='font-family:Segoe UI,sans-serif;background:#0f1115;color:#e8e8e8;display:grid;place-items:center;height:100vh;margin:0'>\
             <div style='text-align:center'><h2>{title}</h2><p>{msg}</p></div></body>"
        ))
    };
    let db = env.d1("DB")?;
    let s = db::load_settings(&db).await?;
    let (Some(code), Some(state)) = (query(req, "code"), query(req, "state")) else {
        return page("Hata", "Yetkilendirme kodu gelmedi.");
    };
    if s.get("ae_oauth_state") != Some(state.as_str()) {
        return page("Hata", "Güvenlik doğrulaması başarısız. Uygulamadan tekrar deneyin.");
    }
    db::del_setting(&db, "ae_oauth_state").await?;
    match net::exchange_code(&db, &s, &code).await {
        Ok(t) => {
            db::del_setting(&db, "ae_warned_day").await?;
            db::del_setting(&db, "ae_last_error").await?;
            page(
                "✅ AliExpress bağlandı",
                &format!(
                    "Hesap: {}. Bu pencereyi kapatıp uygulamaya dönebilirsiniz.",
                    takip_core::html_escape(t.account.as_deref().unwrap_or("-"))
                ),
            )
        }
        Err(e) => page("Hata", &format!("Anahtar alınamadı: {}", takip_core::html_escape(&e.to_string()))),
    }
}
