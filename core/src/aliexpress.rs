//! AliExpress Open Platform (Dropshipping API) yardımcıları:
//! imzalama, istek parametreleri ve yanıt ayrıştırma.
//!
//! Yanıt alan adları sürüme göre küçük farklılıklar gösterebildiği için
//! ayrıştırma "toleranslı" yazıldı: birden fazla olası alan adı denenir.

use hmac::{Hmac, Mac};
use serde_json::{json, Value};
use sha2::Sha256;

use crate::model::{ProductStatus, ShippingOption, Sku, Snapshot};

pub const GATEWAY_SYNC: &str = "https://api-sg.aliexpress.com/sync";
pub const GATEWAY_REST: &str = "https://api-sg.aliexpress.com/rest";
pub const OAUTH_AUTHORIZE: &str = "https://api-sg.aliexpress.com/oauth/authorize";

pub const METHOD_PRODUCT: &str = "aliexpress.ds.product.get";
pub const METHOD_FREIGHT: &str = "aliexpress.ds.freight.query";

// ---------------------------------------------------------------- imzalama

/// AliExpress IOP imzası (HMAC-SHA256, büyük harf hex).
/// `api_path` yalnızca sistem API'leri (ör. "/auth/token/create") için verilir.
pub fn sign(api_path: Option<&str>, params: &[(String, String)], secret: &str) -> String {
    let mut sorted: Vec<&(String, String)> = params.iter().filter(|(k, _)| k != "sign").collect();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    let mut base = String::new();
    if let Some(p) = api_path {
        base.push_str(p);
    }
    for (k, v) in sorted {
        base.push_str(k);
        base.push_str(v);
    }
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("hmac key");
    mac.update(base.as_bytes());
    hex::encode_upper(mac.finalize().into_bytes())
}

fn common(app_key: &str, timestamp_ms: i64) -> Vec<(String, String)> {
    vec![
        ("app_key".into(), app_key.into()),
        ("timestamp".into(), timestamp_ms.to_string()),
        ("sign_method".into(), "sha256".into()),
    ]
}

fn finish(api_path: Option<&str>, mut p: Vec<(String, String)>, secret: &str) -> Vec<(String, String)> {
    let s = sign(api_path, &p, secret);
    p.push(("sign".into(), s));
    p
}

pub struct Credentials<'a> {
    pub app_key: &'a str,
    pub app_secret: &'a str,
    pub access_token: &'a str,
}

/// `aliexpress.ds.product.get` parametreleri (form gövdesi olarak gönderilir).
pub fn product_params(
    c: &Credentials,
    product_id: &str,
    ship_to: &str,
    currency: &str,
    timestamp_ms: i64,
) -> Vec<(String, String)> {
    let mut p = common(c.app_key, timestamp_ms);
    p.push(("method".into(), METHOD_PRODUCT.into()));
    p.push(("session".into(), c.access_token.into()));
    p.push(("product_id".into(), product_id.into()));
    p.push(("ship_to_country".into(), ship_to.into()));
    p.push(("target_currency".into(), currency.into()));
    p.push(("target_language".into(), "en".into()));
    finish(None, p, c.app_secret)
}

/// `aliexpress.ds.freight.query` parametreleri.
pub fn freight_params(
    c: &Credentials,
    product_id: &str,
    sku_id: &str,
    ship_to: &str,
    currency: &str,
    timestamp_ms: i64,
) -> Vec<(String, String)> {
    let req = json!({
        "quantity": 1,
        "shipToCountry": ship_to,
        "productId": product_id,
        "selectedSkuId": sku_id,
        "language": "en_US",
        "currency": currency,
        "locale": "en_US",
    });
    let mut p = common(c.app_key, timestamp_ms);
    p.push(("method".into(), METHOD_FREIGHT.into()));
    p.push(("session".into(), c.access_token.into()));
    p.push(("queryDeliveryReq".into(), req.to_string()));
    finish(None, p, c.app_secret)
}

/// OAuth `code` → erişim anahtarı. Döner: (tam URL, form parametreleri).
pub fn token_create_params(app_key: &str, app_secret: &str, code: &str, timestamp_ms: i64) -> (String, Vec<(String, String)>) {
    let path = "/auth/token/create";
    let mut p = common(app_key, timestamp_ms);
    p.push(("code".into(), code.into()));
    (format!("{GATEWAY_REST}{path}"), finish(Some(path), p, app_secret))
}

/// Yenileme anahtarı ile erişim anahtarını yeniler.
pub fn token_refresh_params(app_key: &str, app_secret: &str, refresh_token: &str, timestamp_ms: i64) -> (String, Vec<(String, String)>) {
    let path = "/auth/token/refresh";
    let mut p = common(app_key, timestamp_ms);
    p.push(("refresh_token".into(), refresh_token.into()));
    (format!("{GATEWAY_REST}{path}"), finish(Some(path), p, app_secret))
}

pub fn authorize_url(app_key: &str, redirect_uri: &str) -> String {
    format!(
        "{OAUTH_AUTHORIZE}?response_type=code&force_auth=true&client_id={}&redirect_uri={}",
        url_encode(app_key),
        url_encode(redirect_uri)
    )
}

pub fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub fn form_body(params: &[(String, String)]) -> String {
    params
        .iter()
        .map(|(k, v)| format!("{}={}", url_encode(k), url_encode(v)))
        .collect::<Vec<_>>()
        .join("&")
}

#[derive(Debug, Clone, PartialEq)]
pub struct TokenInfo {
    pub access_token: String,
    pub refresh_token: Option<String>,
    /// Bitiş zamanı (ms)
    pub expires_at: Option<i64>,
    pub refresh_expires_at: Option<i64>,
    pub account: Option<String>,
}

pub fn parse_token(v: &Value, now_ms: i64) -> Result<TokenInfo, String> {
    if let Some(e) = api_error(v) {
        return Err(e);
    }
    let access = str_of(v.get("access_token")).ok_or("access_token yok")?;
    let abs_or_rel = |abs: &str, rel: &str| -> Option<i64> {
        num_i64(v.get(abs)).or_else(|| num_i64(v.get(rel)).map(|s| now_ms + s * 1000))
    };
    Ok(TokenInfo {
        access_token: access,
        refresh_token: str_of(v.get("refresh_token")),
        expires_at: abs_or_rel("expire_time", "expires_in"),
        refresh_expires_at: abs_or_rel("refresh_token_valid_time", "refresh_expires_in"),
        account: str_of(v.get("account")).or_else(|| str_of(v.get("user_nick"))),
    })
}

// ---------------------------------------------------------------- URL

/// AliExpress linkinden ürün numarasını çıkarır.
/// Kısa linkler (a.aliexpress.com/_xxx) önce yönlendirme ile çözülmelidir.
pub fn extract_product_id(url: &str) -> Option<String> {
    let u = url.trim();
    if !u.is_empty() && u.len() >= 8 && u.chars().all(|c| c.is_ascii_digit()) {
        return Some(u.to_string());
    }
    for marker in ["/item/", "/i/", "productId=", "product_id=", "/store/product/"] {
        if let Some(pos) = u.find(marker) {
            let rest = &u[pos + marker.len()..];
            // "/store/product/xxx/1234_5678.html" gibi biçimler için son rakam bloğunu al
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if digits.len() >= 8 {
                return Some(digits);
            }
        }
    }
    // Son çare: URL içindeki en uzun 12+ haneli sayı
    let mut best = String::new();
    let mut cur = String::new();
    for c in u.chars() {
        if c.is_ascii_digit() {
            cur.push(c);
        } else {
            if cur.len() > best.len() {
                best = std::mem::take(&mut cur);
            }
            cur.clear();
        }
    }
    if cur.len() > best.len() {
        best = cur;
    }
    (best.len() >= 12).then_some(best)
}

pub fn is_short_link(url: &str) -> bool {
    let u = url.to_ascii_lowercase();
    u.contains("a.aliexpress.com/") || u.contains("s.click.aliexpress.com/")
}

pub fn canonical_url(product_id: &str) -> String {
    format!("https://www.aliexpress.com/item/{product_id}.html")
}

// ---------------------------------------------------------------- JSON yardımcıları

fn find<'a>(v: &'a Value, names: &[&str]) -> Option<&'a Value> {
    match v {
        Value::Object(m) => {
            for n in names {
                if let Some(x) = m.get(*n) {
                    if !x.is_null() {
                        return Some(x);
                    }
                }
            }
            m.values().find_map(|x| find(x, names))
        }
        Value::Array(a) => a.iter().find_map(|x| find(x, names)),
        _ => None,
    }
}

fn get<'a>(v: &'a Value, names: &[&str]) -> Option<&'a Value> {
    let m = v.as_object()?;
    names.iter().find_map(|n| m.get(*n).filter(|x| !x.is_null()))
}

/// `{"x_d_t_o": [..]}` gibi sarmalanmış listeleri açar.
fn list(v: &Value) -> Vec<&Value> {
    match v {
        Value::Array(a) => a.iter().collect(),
        Value::Object(m) if m.len() == 1 => {
            let inner = m.values().next().unwrap();
            match inner {
                Value::Array(a) => a.iter().collect(),
                Value::Object(_) => vec![inner],
                _ => vec![],
            }
        }
        Value::Object(_) => vec![v],
        _ => vec![],
    }
}

fn str_of(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn num_f64(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => {
            let cleaned: String = s.chars().filter(|c| c.is_ascii_digit() || *c == '.' || *c == '-').collect();
            cleaned.parse().ok()
        }
        _ => None,
    }
}

fn num_i64(v: Option<&Value>) -> Option<i64> {
    match v? {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Value::String(s) => s.trim().parse::<f64>().ok().map(|f| f as i64),
        _ => None,
    }
}

fn bool_of(v: Option<&Value>) -> Option<bool> {
    match v? {
        Value::Bool(b) => Some(*b),
        Value::String(s) => match s.to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" => Some(true),
            "false" | "0" | "no" => Some(false),
            _ => None,
        },
        Value::Number(n) => n.as_i64().map(|x| x != 0),
        _ => None,
    }
}

/// Yanıtta hata varsa açıklamasını döner.
pub fn api_error(v: &Value) -> Option<String> {
    if let Some(e) = v.get("error_response") {
        let code = str_of(e.get("code")).unwrap_or_default();
        let msg = str_of(e.get("msg")).or_else(|| str_of(e.get("sub_msg"))).unwrap_or_default();
        return Some(format!("{code} {msg}").trim().to_string());
    }
    let code = v.get("code").and_then(|c| match c {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    });
    match code.as_deref() {
        None | Some("0") | Some("") => None,
        Some(c) => {
            let msg = str_of(v.get("message")).or_else(|| str_of(v.get("msg"))).unwrap_or_default();
            Some(format!("{c} {msg}").trim().to_string())
        }
    }
}

/// Hata mesajı ürünün artık mevcut olmadığını mı söylüyor?
pub fn error_means_offline(err: &str) -> bool {
    let e = err.to_ascii_lowercase();
    ["not exist", "not_exist", "offline", "off shelf", "off_shelf", "unavailable", "not found", "product_not", "invalid product"]
        .iter()
        .any(|k| e.contains(k))
}

/// Hata, erişim anahtarının geçersiz olduğunu mu söylüyor?
pub fn error_means_auth(err: &str) -> bool {
    let e = err.to_ascii_lowercase();
    ["illegalaccesstoken", "invalid session", "session", "access token", "accesstoken", "token expired"]
        .iter()
        .any(|k| e.contains(k))
}

// ---------------------------------------------------------------- ürün

/// `aliexpress.ds.product.get` yanıtını snapshot'a çevirir (kargo seçenekleri hariç).
pub fn parse_product(v: &Value, product_id: &str, ship_to: &str, now_ms: i64) -> Result<Snapshot, String> {
    if let Some(e) = api_error(v) {
        if error_means_offline(&e) {
            return Ok(Snapshot {
                product_id: product_id.into(),
                status: ProductStatus::Offline,
                ship_to: ship_to.into(),
                fetched_at: now_ms,
                ..Default::default()
            });
        }
        return Err(e);
    }
    let resp = get(v, &["aliexpress_ds_product_get_response"]).unwrap_or(v);
    if let Some(code) = str_of(get(resp, &["rsp_code"])) {
        if code != "200" && code != "0" {
            let msg = str_of(get(resp, &["rsp_msg"])).unwrap_or_default();
            let e = format!("{code} {msg}");
            if error_means_offline(&e) {
                return Ok(Snapshot {
                    product_id: product_id.into(),
                    status: ProductStatus::Offline,
                    ship_to: ship_to.into(),
                    fetched_at: now_ms,
                    ..Default::default()
                });
            }
            return Err(e);
        }
    }
    let result = get(resp, &["result"]).ok_or("yanıtta 'result' yok")?;
    let base = find(result, &["ae_item_base_info_dto"]).cloned().unwrap_or(Value::Null);

    let status_raw = str_of(get(&base, &["product_status_type", "product_status"])).unwrap_or_default();
    let status = match status_raw.to_ascii_lowercase().as_str() {
        "onselling" | "on_selling" | "active" => ProductStatus::OnSale,
        "" => ProductStatus::OnSale,
        _ => ProductStatus::Offline,
    };

    let mut skus = Vec::new();
    if let Some(sku_root) = find(result, &["ae_item_sku_info_dtos"]) {
        for s in list(sku_root) {
            let id = str_of(get(s, &["sku_id", "id", "sku_attr"])).unwrap_or_default();
            let mut parts = Vec::new();
            if let Some(props) = get(s, &["ae_sku_property_dtos"]) {
                for p in list(props) {
                    let name = str_of(get(p, &["sku_property_name"])).unwrap_or_default();
                    let val = str_of(get(p, &["property_value_definition_name"]))
                        .or_else(|| str_of(get(p, &["sku_property_value"])))
                        .unwrap_or_default();
                    if name.is_empty() {
                        parts.push(val);
                    } else {
                        parts.push(format!("{name}: {val}"));
                    }
                }
            }
            let stock = num_i64(get(s, &["sku_available_stock", "s_k_u_available_stock", "ipm_sku_stock"]));
            let available = bool_of(get(s, &["sku_stock"])).unwrap_or(stock.map_or(true, |x| x > 0));
            let price = num_f64(get(s, &["sku_price"]));
            let sale_price = num_f64(get(s, &["offer_sale_price"])).filter(|p| *p > 0.0);
            skus.push(Sku {
                name: if parts.is_empty() { "Standart".into() } else { parts.join(" / ") },
                id,
                price,
                sale_price,
                stock,
                available,
            });
        }
    }

    let store = find(result, &["ae_store_info"]).cloned().unwrap_or(Value::Null);
    let image = find(result, &["image_urls"])
        .and_then(|x| str_of(Some(x)))
        .and_then(|s| s.split(';').next().map(|x| x.to_string()));

    let discounted = skus
        .iter()
        .any(|s| matches!((s.price, s.sale_price), (Some(p), Some(sp)) if sp < p - 0.005));

    Ok(Snapshot {
        product_id: product_id.into(),
        title: str_of(get(&base, &["subject"])).unwrap_or_default(),
        status,
        currency: str_of(get(&base, &["currency_code"])).unwrap_or_default(),
        orders: num_i64(get(&base, &["sales_count", "order_count", "lastest_volume"])),
        rating: num_f64(get(&base, &["avg_evaluation_rating"])),
        store_name: str_of(get(&store, &["store_name"])),
        store_id: str_of(get(&store, &["store_id"])),
        image,
        skus,
        ship_to: ship_to.into(),
        ships_to: None,
        shipping: Vec::new(),
        promotion: discounted.then(|| "İndirimli fiyat aktif".to_string()),
        fetched_at: now_ms,
    })
}

// ---------------------------------------------------------------- kargo

/// `aliexpress.ds.freight.query` yanıtını ayrıştırır.
/// Döner: Ok(Some(liste)) gönderim var, Ok(None) gönderim yok, Err hata.
pub fn parse_freight(v: &Value) -> Result<Option<Vec<ShippingOption>>, String> {
    if let Some(e) = api_error(v) {
        return Err(e);
    }
    let resp = get(v, &["aliexpress_ds_freight_query_response"]).unwrap_or(v);
    let result = get(resp, &["result"]).unwrap_or(resp);

    let success = bool_of(get(result, &["success"]));
    let opts_root = find(result, &["delivery_options", "delivery_option_d_t_o", "delivery_option"]);
    let mut out = Vec::new();
    if let Some(root) = opts_root {
        for o in list(root) {
            let code = str_of(get(o, &["code", "service_name"])).unwrap_or_default();
            let company = str_of(get(o, &["company", "service_display_name", "service_name"])).unwrap_or_else(|| code.clone());
            // Not: alan adı "cent" olsa da değer genelde ondalıklı tutar olarak gelir ("1.99").
            let fee = num_f64(get(o, &["shipping_fee_cent", "shipping_fee", "freight_amount"]));
            let free = bool_of(get(o, &["free_shipping"])).unwrap_or(fee.map_or(false, |f| f == 0.0));
            out.push(ShippingOption {
                code,
                company,
                fee: if free { Some(0.0) } else { fee },
                min_days: num_i64(get(o, &["min_delivery_days"])),
                max_days: num_i64(get(o, &["max_delivery_days", "guaranteed_delivery_days"])),
                ship_from: str_of(get(o, &["ship_from_country", "ship_from"])),
                free,
            });
        }
    }
    if !out.is_empty() {
        return Ok(Some(out));
    }
    if success == Some(false) {
        let msg = str_of(get(result, &["msg", "error_desc", "message"])).unwrap_or_default();
        let m = msg.to_ascii_lowercase();
        if m.is_empty() || m.contains("deliver") || m.contains("ship") || m.contains("country") || m.contains("logistic") {
            return Ok(None);
        }
        return Err(msg);
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn product_ids() {
        assert_eq!(
            extract_product_id("https://www.aliexpress.com/item/1005006123456789.html?spm=a2g0o").as_deref(),
            Some("1005006123456789")
        );
        assert_eq!(
            extract_product_id("https://tr.aliexpress.com/item/1005006123456789.html").as_deref(),
            Some("1005006123456789")
        );
        assert_eq!(extract_product_id("1005006123456789").as_deref(), Some("1005006123456789"));
        assert_eq!(extract_product_id("https://google.com"), None);
    }

    #[test]
    fn signature_is_deterministic() {
        let p = vec![("b".to_string(), "2".to_string()), ("a".to_string(), "1".to_string())];
        let s1 = sign(None, &p, "secret");
        let s2 = sign(None, &[p[1].clone(), p[0].clone()], "secret");
        assert_eq!(s1, s2);
        assert_eq!(s1.len(), 64);
    }

    #[test]
    fn parses_product() {
        let v: Value = serde_json::from_str(r#"{
          "aliexpress_ds_product_get_response": {
            "rsp_code": 200,
            "result": {
              "ae_item_base_info_dto": {"subject": "Kulaklık", "product_status_type": "onSelling", "currency_code": "USD", "sales_count": "120"},
              "ae_store_info": {"store_id": 99, "store_name": "Mağaza"},
              "ae_item_sku_info_dtos": {"ae_item_sku_info_d_t_o": [
                 {"sku_id": "111", "sku_price": "10.00", "offer_sale_price": "7.50", "sku_available_stock": 30, "sku_stock": true,
                  "ae_sku_property_dtos": {"ae_sku_property_d_t_o": [{"sku_property_name": "Color", "sku_property_value": "Black"}]}},
                 {"sku_id": "222", "sku_price": "10.00", "sku_available_stock": 0, "sku_stock": false}
              ]}
            }
          }
        }"#).unwrap();
        let s = parse_product(&v, "1", "US", 0).unwrap();
        assert_eq!(s.title, "Kulaklık");
        assert_eq!(s.status, ProductStatus::OnSale);
        assert_eq!(s.skus.len(), 2);
        assert_eq!(s.skus[0].name, "Color: Black");
        assert_eq!(s.skus[0].effective_price(), Some(7.5));
        assert!(!s.skus[1].available);
        assert_eq!(s.store_id.as_deref(), Some("99"));
        assert_eq!(s.orders, Some(120));
    }

    #[test]
    fn parses_freight() {
        let v: Value = serde_json::from_str(r#"{
          "aliexpress_ds_freight_query_response": {"result": {"success": true,
            "delivery_options": {"delivery_option_d_t_o": [
              {"code": "CAINIAO_STANDARD", "company": "AliExpress Standard Shipping", "shipping_fee_cent": "1.99",
               "min_delivery_days": 7, "max_delivery_days": 15, "ship_from_country": "CN", "free_shipping": false}
            ]}}}
        }"#).unwrap();
        let o = parse_freight(&v).unwrap().unwrap();
        assert_eq!(o.len(), 1);
        assert_eq!(o[0].fee, Some(1.99));
        assert_eq!(o[0].max_days, Some(15));

        let none: Value = serde_json::from_str(r#"{"aliexpress_ds_freight_query_response": {"result": {"success": false, "msg": "No delivery options to this country"}}}"#).unwrap();
        assert_eq!(parse_freight(&none).unwrap(), None);
    }
}
