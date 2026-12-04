//! AliExpress Takip — ortak çekirdek.
//!
//! Hem sunucu (Cloudflare Worker, WASM) hem de Windows uygulaması bu modülü kullanır.

pub mod aliexpress;
pub mod diff;
pub mod model;
pub mod rules;

pub use diff::{diff, Change, ChangeKind};
pub use model::{ProductStatus, ShippingOption, Sku, Snapshot};
pub use rules::Rules;

/// Telegram (HTML) için kaçış.
pub fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// Bir ürünün değişiklikleri için Telegram mesajı (HTML biçimi).
pub fn telegram_change_message(label: &str, url: &str, changes: &[Change]) -> String {
    let mut s = format!("🔔 <b>{}</b>\n", html_escape(label));
    for c in changes.iter().take(25) {
        s.push_str(&format!("{} {}\n", c.emoji(), html_escape(&c.message)));
    }
    if changes.len() > 25 {
        s.push_str(&format!("… ve {} değişiklik daha\n", changes.len() - 25));
    }
    s.push_str(&format!("<a href=\"{}\">Ürüne git</a>", html_escape(url)));
    s
}

/// Ürün için kısa etiket: kullanıcı etiketi > başlık > ürün no.
pub fn display_label(label: Option<&str>, title: Option<&str>, product_id: &str) -> String {
    if let Some(l) = label.filter(|l| !l.trim().is_empty()) {
        return l.trim().to_string();
    }
    if let Some(t) = title.filter(|t| !t.trim().is_empty()) {
        let t = t.trim();
        return if t.chars().count() > 60 {
            format!("{}…", t.chars().take(60).collect::<String>())
        } else {
            t.to_string()
        };
    }
    format!("Ürün {product_id}")
}
