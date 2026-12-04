//! İki snapshot arasındaki farkları bulur.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::model::{ProductStatus, ShippingOption, Snapshot};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ChangeKind {
    ProductOffline,
    ProductBackOnline,
    TitleChanged { old: String, new: String },
    PriceChanged { sku_id: String, sku_name: String, old: f64, new: f64 },
    SkuAdded { sku_id: String, sku_name: String },
    SkuRemoved { sku_id: String, sku_name: String },
    SkuOutOfStock { sku_id: String, sku_name: String },
    SkuBackInStock { sku_id: String, sku_name: String },
    StockChanged { sku_id: String, sku_name: String, old: i64, new: i64 },
    ShipsToLost { country: String },
    ShipsToRestored { country: String },
    ShippingMethodAdded { company: String },
    ShippingMethodRemoved { company: String },
    ShippingFeeChanged { company: String, old: Option<f64>, new: Option<f64> },
    DeliveryTimeChanged {
        company: String,
        old_min: Option<i64>,
        old_max: Option<i64>,
        new_min: Option<i64>,
        new_max: Option<i64>,
    },
    ShipFromChanged { company: String, old: Option<String>, new: Option<String> },
    PromotionChanged { old: Option<String>, new: Option<String> },
    StoreChanged { old: Option<String>, new: Option<String> },
    OrdersChanged { old: i64, new: i64 },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub kind: ChangeKind,
    /// Türkçe açıklama
    pub message: String,
}

impl Change {
    /// Kısa kategori anahtarı (filtreleme ve simge için).
    pub fn category(&self) -> &'static str {
        use ChangeKind::*;
        match self.kind {
            ProductOffline | ProductBackOnline => "status",
            TitleChanged { .. } => "title",
            PriceChanged { .. } => "price",
            SkuAdded { .. } | SkuRemoved { .. } => "variant",
            SkuOutOfStock { .. } | SkuBackInStock { .. } | StockChanged { .. } => "stock",
            ShipsToLost { .. }
            | ShipsToRestored { .. }
            | ShippingMethodAdded { .. }
            | ShippingMethodRemoved { .. }
            | ShippingFeeChanged { .. }
            | DeliveryTimeChanged { .. }
            | ShipFromChanged { .. } => "shipping",
            PromotionChanged { .. } => "promotion",
            StoreChanged { .. } => "store",
            OrdersChanged { .. } => "orders",
        }
    }

    pub fn emoji(&self) -> &'static str {
        match self.category() {
            "status" => "🚫",
            "price" => "💲",
            "variant" => "🧩",
            "stock" => "📦",
            "shipping" => "🚚",
            "promotion" => "🏷️",
            "store" => "🏪",
            "orders" => "🛒",
            _ => "✏️",
        }
    }
}

fn money(v: f64, cur: &str) -> String {
    match cur {
        "USD" | "" => format!("${v:.2}"),
        "EUR" => format!("€{v:.2}"),
        "TRY" => format!("{v:.2} ₺"),
        c => format!("{v:.2} {c}"),
    }
}

fn opt_money(v: Option<f64>, cur: &str) -> String {
    match v {
        Some(x) if x == 0.0 => "Ücretsiz".into(),
        Some(x) => money(x, cur),
        None => "?".into(),
    }
}

fn days(min: Option<i64>, max: Option<i64>) -> String {
    match (min, max) {
        (Some(a), Some(b)) if a != b => format!("{a}-{b} gün"),
        (Some(a), _) | (None, Some(a)) => format!("{a} gün"),
        _ => "?".into(),
    }
}

fn mk(kind: ChangeKind, message: String) -> Change {
    Change { kind, message }
}

/// Eski ve yeni snapshot'ı karşılaştırır.
pub fn diff(old: &Snapshot, new: &Snapshot) -> Vec<Change> {
    let mut out = Vec::new();
    let cur = if new.currency.is_empty() { &old.currency } else { &new.currency };

    // --- Ürün durumu ---
    match (old.status, new.status) {
        (ProductStatus::OnSale, ProductStatus::Offline) => out.push(mk(
            ChangeKind::ProductOffline,
            "Ürün satıştan kaldırıldı veya artık bulunamıyor".into(),
        )),
        (ProductStatus::Offline, ProductStatus::OnSale) => out.push(mk(
            ChangeKind::ProductBackOnline,
            "Ürün tekrar satışta".into(),
        )),
        _ => {}
    }

    // Ürün kapalıysa veri büyük ihtimalle eksik gelir; geri kalanını karşılaştırma.
    if new.status == ProductStatus::Offline {
        return out;
    }

    if !old.title.is_empty() && !new.title.is_empty() && old.title != new.title {
        out.push(mk(
            ChangeKind::TitleChanged { old: old.title.clone(), new: new.title.clone() },
            format!("Başlık değişti: \"{}\"", new.title),
        ));
    }

    // --- Varyasyonlar ---
    let old_map: HashMap<&str, _> = old.skus.iter().map(|s| (s.id.as_str(), s)).collect();
    let new_map: HashMap<&str, _> = new.skus.iter().map(|s| (s.id.as_str(), s)).collect();

    // Varyasyon listesi boş geldiyse (veri alınamadı) varyasyon karşılaştırmasını atla
    if !new.skus.is_empty() {
        for o in &old.skus {
            if !new_map.contains_key(o.id.as_str()) {
                out.push(mk(
                    ChangeKind::SkuRemoved { sku_id: o.id.clone(), sku_name: o.name.clone() },
                    format!("Varyasyon kaldırıldı: {}", o.name),
                ));
            }
        }
    }
    for n in &new.skus {
        let Some(o) = old_map.get(n.id.as_str()) else {
            if !old.skus.is_empty() {
                out.push(mk(
                    ChangeKind::SkuAdded { sku_id: n.id.clone(), sku_name: n.name.clone() },
                    format!(
                        "Yeni varyasyon eklendi: {} ({})",
                        n.name,
                        opt_money(n.effective_price(), cur)
                    ),
                ));
            }
            continue;
        };

        // Fiyat
        if let (Some(op), Some(np)) = (o.effective_price(), n.effective_price()) {
            if (op - np).abs() >= 0.005 {
                let pct = if op > 0.0 { (np - op) / op * 100.0 } else { 0.0 };
                let arrow = if np > op { "⬆️" } else { "⬇️" };
                out.push(mk(
                    ChangeKind::PriceChanged {
                        sku_id: n.id.clone(),
                        sku_name: n.name.clone(),
                        old: op,
                        new: np,
                    },
                    format!(
                        "{arrow} Fiyat: {} → {} ({:+.1}%) — {}",
                        money(op, cur),
                        money(np, cur),
                        pct,
                        n.name
                    ),
                ));
            }
        }

        // Stok
        let o_in = o.available && o.stock.map_or(true, |s| s > 0);
        let n_in = n.available && n.stock.map_or(true, |s| s > 0);
        if o_in && !n_in {
            out.push(mk(
                ChangeKind::SkuOutOfStock { sku_id: n.id.clone(), sku_name: n.name.clone() },
                format!("Stok bitti: {}", n.name),
            ));
        } else if !o_in && n_in {
            out.push(mk(
                ChangeKind::SkuBackInStock { sku_id: n.id.clone(), sku_name: n.name.clone() },
                format!(
                    "Stok geldi: {}{}",
                    n.name,
                    n.stock.map(|s| format!(" ({s} adet)")).unwrap_or_default()
                ),
            ));
        } else if let (Some(os), Some(ns)) = (o.stock, n.stock) {
            if os != ns {
                out.push(mk(
                    ChangeKind::StockChanged {
                        sku_id: n.id.clone(),
                        sku_name: n.name.clone(),
                        old: os,
                        new: ns,
                    },
                    format!("Stok: {os} → {ns} — {}", n.name),
                ));
            }
        }
    }

    // --- Gönderim ---
    diff_shipping(old, new, cur, &mut out);

    // --- Kampanya ---
    if old.promotion != new.promotion && !(old.promotion.is_none() && new.promotion.is_none()) {
        let msg = match &new.promotion {
            Some(p) => format!("Kampanya/indirim: {p}"),
            None => "Kampanya/indirim sona erdi".into(),
        };
        out.push(mk(
            ChangeKind::PromotionChanged { old: old.promotion.clone(), new: new.promotion.clone() },
            msg,
        ));
    }

    // --- Mağaza ---
    if old.store_id.is_some() && new.store_id.is_some() && old.store_id != new.store_id {
        out.push(mk(
            ChangeKind::StoreChanged { old: old.store_name.clone(), new: new.store_name.clone() },
            format!(
                "Satıcı değişti: {} → {}",
                old.store_name.as_deref().unwrap_or("?"),
                new.store_name.as_deref().unwrap_or("?")
            ),
        ));
    }

    // --- Sipariş sayısı ---
    if let (Some(o), Some(n)) = (old.orders, new.orders) {
        if o != n {
            out.push(mk(
                ChangeKind::OrdersChanged { old: o, new: n },
                format!("Sipariş sayısı: {o} → {n}"),
            ));
        }
    }

    out
}

fn diff_shipping(old: &Snapshot, new: &Snapshot, cur: &str, out: &mut Vec<Change>) {
    // Kargo verisi alınamadıysa (None) karşılaştırma yapma
    let (Some(o_ships), Some(n_ships)) = (old.ships_to, new.ships_to) else {
        return;
    };
    let country = new.ship_to.clone();
    if o_ships && !n_ships {
        out.push(mk(
            ChangeKind::ShipsToLost { country: country.clone() },
            format!("Artık {country} ülkesine gönderim YOK"),
        ));
        return;
    }
    if !o_ships && n_ships {
        out.push(mk(
            ChangeKind::ShipsToRestored { country: country.clone() },
            format!("{country} ülkesine gönderim tekrar açıldı"),
        ));
    }
    if !n_ships {
        return;
    }

    let key = |s: &ShippingOption| {
        if s.code.is_empty() { s.company.clone() } else { s.code.clone() }
    };
    let o_map: HashMap<String, &ShippingOption> = old.shipping.iter().map(|s| (key(s), s)).collect();
    let n_map: HashMap<String, &ShippingOption> = new.shipping.iter().map(|s| (key(s), s)).collect();

    for (k, o) in &o_map {
        if !n_map.contains_key(k) {
            out.push(mk(
                ChangeKind::ShippingMethodRemoved { company: o.company.clone() },
                format!("Kargo seçeneği kaldırıldı: {}", o.company),
            ));
        }
    }
    for (k, n) in &n_map {
        let Some(o) = o_map.get(k) else {
            if !old.shipping.is_empty() {
                out.push(mk(
                    ChangeKind::ShippingMethodAdded { company: n.company.clone() },
                    format!(
                        "Yeni kargo seçeneği: {} ({}, {})",
                        n.company,
                        opt_money(n.fee, cur),
                        days(n.min_days, n.max_days)
                    ),
                ));
            }
            continue;
        };
        let fee_changed = match (o.fee, n.fee) {
            (Some(a), Some(b)) => (a - b).abs() >= 0.005,
            (a, b) => a.is_some() != b.is_some(),
        };
        if fee_changed {
            out.push(mk(
                ChangeKind::ShippingFeeChanged { company: n.company.clone(), old: o.fee, new: n.fee },
                format!(
                    "Kargo ücreti ({}): {} → {}",
                    n.company,
                    opt_money(o.fee, cur),
                    opt_money(n.fee, cur)
                ),
            ));
        }
        if o.min_days != n.min_days || o.max_days != n.max_days {
            out.push(mk(
                ChangeKind::DeliveryTimeChanged {
                    company: n.company.clone(),
                    old_min: o.min_days,
                    old_max: o.max_days,
                    new_min: n.min_days,
                    new_max: n.max_days,
                },
                format!(
                    "Teslim süresi ({}): {} → {}",
                    n.company,
                    days(o.min_days, o.max_days),
                    days(n.min_days, n.max_days)
                ),
            ));
        }
        if o.ship_from.is_some() && n.ship_from.is_some() && o.ship_from != n.ship_from {
            out.push(mk(
                ChangeKind::ShipFromChanged {
                    company: n.company.clone(),
                    old: o.ship_from.clone(),
                    new: n.ship_from.clone(),
                },
                format!(
                    "Gönderim deposu ({}): {} → {}",
                    n.company,
                    o.ship_from.as_deref().unwrap_or("?"),
                    n.ship_from.as_deref().unwrap_or("?")
                ),
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Sku;
    use crate::rules::Rules;

    fn base() -> Snapshot {
        Snapshot {
            product_id: "1".into(),
            title: "Test".into(),
            status: ProductStatus::OnSale,
            currency: "USD".into(),
            skus: vec![
                Sku { id: "a".into(), name: "Kırmızı".into(), price: Some(10.0), sale_price: Some(8.0), stock: Some(50), available: true },
                Sku { id: "b".into(), name: "Mavi".into(), price: Some(10.0), sale_price: None, stock: Some(5), available: true },
            ],
            ship_to: "US".into(),
            ships_to: Some(true),
            shipping: vec![ShippingOption {
                code: "STD".into(),
                company: "AliExpress Standard".into(),
                fee: Some(0.0),
                min_days: Some(7),
                max_days: Some(12),
                ship_from: Some("CN".into()),
                free: true,
            }],
            ..Default::default()
        }
    }

    #[test]
    fn no_change() {
        assert!(diff(&base(), &base()).is_empty());
    }

    #[test]
    fn detects_changes() {
        let old = base();
        let mut new = base();
        new.skus[0].sale_price = Some(9.0);
        new.skus[1].stock = Some(0);
        new.skus.push(Sku { id: "c".into(), name: "Yeşil".into(), price: Some(11.0), available: true, ..Default::default() });
        new.shipping[0].max_days = Some(20);
        new.shipping[0].fee = Some(2.5);
        let ch = diff(&old, &new);
        let cats: Vec<_> = ch.iter().map(|c| c.category()).collect();
        assert!(cats.contains(&"price"));
        assert!(cats.contains(&"stock"));
        assert!(cats.contains(&"variant"));
        assert_eq!(cats.iter().filter(|c| **c == "shipping").count(), 2);
        let rules = Rules::default();
        assert!(ch.iter().all(|c| rules.should_notify(c)));
    }

    #[test]
    fn ships_to_lost() {
        let mut new = base();
        new.ships_to = Some(false);
        new.shipping.clear();
        let ch = diff(&base(), &new);
        assert_eq!(ch.len(), 1);
        assert!(matches!(ch[0].kind, ChangeKind::ShipsToLost { .. }));
    }

    #[test]
    fn price_threshold() {
        let mut new = base();
        new.skus[0].sale_price = Some(8.2); // %2.5
        let ch = diff(&base(), &new);
        let rules = Rules { price_threshold_pct: 5.0, ..Default::default() };
        assert!(!rules.should_notify(&ch[0]));
        let rules = Rules { price_threshold_pct: 2.0, ..Default::default() };
        assert!(rules.should_notify(&ch[0]));
    }

    #[test]
    fn stock_low_threshold() {
        let mut new = base();
        new.skus[0].stock = Some(8);
        let ch = diff(&base(), &new);
        assert!(!Rules::default().should_notify(&ch[0]));
        let rules = Rules { stock_low_threshold: Some(10), ..Default::default() };
        assert!(rules.should_notify(&ch[0]));
    }
}
