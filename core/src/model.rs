//! Ortak veri modelleri: ürünün belirli bir andaki "fotoğrafı" (snapshot).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ProductStatus {
    /// Satışta
    OnSale,
    /// Satıştan kaldırılmış / bulunamadı
    Offline,
    #[default]
    Unknown,
}

impl ProductStatus {
    pub fn tr(&self) -> &'static str {
        match self {
            ProductStatus::OnSale => "Satışta",
            ProductStatus::Offline => "Satıştan kaldırıldı",
            ProductStatus::Unknown => "Bilinmiyor",
        }
    }
}

/// Bir varyasyon (renk/beden kombinasyonu).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Sku {
    /// AliExpress SKU kimliği
    pub id: String,
    /// Okunabilir ad, ör. "Renk: Kırmızı / Beden: XL"
    pub name: String,
    /// Normal (liste) fiyatı
    pub price: Option<f64>,
    /// İndirimli satış fiyatı
    pub sale_price: Option<f64>,
    /// Stok adedi
    pub stock: Option<i64>,
    /// Satın alınabilir mi
    pub available: bool,
}

impl Sku {
    /// Müşterinin ödeyeceği etkin fiyat.
    pub fn effective_price(&self) -> Option<f64> {
        self.sale_price.or(self.price)
    }
}

/// Bir kargo seçeneği (hedef ülke için).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ShippingOption {
    /// Kargo kodu, ör. "CAINIAO_STANDARD"
    pub code: String,
    /// Görünen ad, ör. "AliExpress Standard Shipping"
    pub company: String,
    pub fee: Option<f64>,
    pub min_days: Option<i64>,
    pub max_days: Option<i64>,
    /// Gönderim yapılan ülke/depo, ör. "CN", "US"
    pub ship_from: Option<String>,
    pub free: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Snapshot {
    pub product_id: String,
    pub title: String,
    pub status: ProductStatus,
    pub currency: String,
    pub orders: Option<i64>,
    pub rating: Option<f64>,
    pub store_name: Option<String>,
    pub store_id: Option<String>,
    /// Ürün görseli
    pub image: Option<String>,
    pub skus: Vec<Sku>,
    /// Hedef ülke, ör. "US"
    pub ship_to: String,
    /// Hedef ülkeye gönderim var mı
    pub ships_to: Option<bool>,
    pub shipping: Vec<ShippingOption>,
    /// Aktif kampanya/indirim açıklaması (varsa)
    pub promotion: Option<String>,
    /// Unix zaman damgası (ms)
    pub fetched_at: i64,
}

impl Snapshot {
    pub fn min_price(&self) -> Option<f64> {
        self.skus
            .iter()
            .filter_map(|s| s.effective_price())
            .fold(None, |acc, p| Some(acc.map_or(p, |a: f64| a.min(p))))
    }

    pub fn max_price(&self) -> Option<f64> {
        self.skus
            .iter()
            .filter_map(|s| s.effective_price())
            .fold(None, |acc, p| Some(acc.map_or(p, |a: f64| a.max(p))))
    }

    pub fn total_stock(&self) -> Option<i64> {
        let mut any = false;
        let sum = self
            .skus
            .iter()
            .filter_map(|s| s.stock)
            .inspect(|_| any = true)
            .sum();
        any.then_some(sum)
    }

    /// En ucuz kargo seçeneği.
    pub fn cheapest_shipping(&self) -> Option<&ShippingOption> {
        self.shipping.iter().min_by(|a, b| {
            a.fee
                .unwrap_or(f64::MAX)
                .partial_cmp(&b.fee.unwrap_or(f64::MAX))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
    }

    /// En hızlı kargo seçeneği (maksimum gün baz alınır).
    pub fn fastest_shipping(&self) -> Option<&ShippingOption> {
        self.shipping
            .iter()
            .filter(|s| s.max_days.is_some() || s.min_days.is_some())
            .min_by_key(|s| s.max_days.or(s.min_days).unwrap_or(i64::MAX))
    }
}
