//! Link bazında takip kuralları.

use serde::{Deserialize, Serialize};

use crate::diff::{Change, ChangeKind};

/// En kısa kontrol aralığı (dakika).
pub const MIN_INTERVAL_MINUTES: u32 = 60;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rules {
    /// Kontrol aralığı (dakika, en az 60)
    pub interval_minutes: u32,
    /// Bu link için bildirimleri tamamen kapat (değişiklikler yine kaydedilir)
    pub muted: bool,

    /// Fiyat değişimlerini bildir
    pub watch_price: bool,
    /// Yalnızca bu yüzdeden büyük fiyat değişimlerini bildir (0 = her değişim)
    pub price_threshold_pct: f64,

    /// Stok bitti / stok geldi bildir
    pub watch_stock: bool,
    /// Stok bu sayının altına düşünce bildir (boş = kapalı)
    pub stock_low_threshold: Option<i64>,
    /// Her stok adedi değişimini bildir (çok bildirim üretir)
    pub notify_every_stock_change: bool,

    /// Varyasyon eklendi / kaldırıldı bildir
    pub watch_variants: bool,
    /// Ürün satıştan kalktı / geri geldi bildir
    pub watch_status: bool,

    /// Gönderim (ülkeye gidiyor mu, kargo ücreti, süre, depo) bildir
    pub watch_shipping: bool,
    /// Teslim süresi en az bu kadar gün değişirse bildir
    pub delivery_days_threshold: i64,
    /// Kargo ücreti bu tutardan fazla değişirse bildir (0 = her değişim)
    pub shipping_fee_threshold: f64,

    pub watch_promotion: bool,
    pub watch_title: bool,
    pub watch_store: bool,
    /// Sipariş sayısı değişimleri (varsayılan kapalı, çok sık değişir)
    pub watch_orders: bool,
}

impl Default for Rules {
    fn default() -> Self {
        Rules {
            interval_minutes: 60,
            muted: false,
            watch_price: true,
            price_threshold_pct: 0.0,
            watch_stock: true,
            stock_low_threshold: None,
            notify_every_stock_change: false,
            watch_variants: true,
            watch_status: true,
            watch_shipping: true,
            delivery_days_threshold: 1,
            shipping_fee_threshold: 0.0,
            watch_promotion: true,
            watch_title: false,
            watch_store: true,
            watch_orders: false,
        }
    }
}

impl Rules {
    /// Geçersiz değerleri düzeltir.
    pub fn normalized(mut self) -> Self {
        if self.interval_minutes < MIN_INTERVAL_MINUTES {
            self.interval_minutes = MIN_INTERVAL_MINUTES;
        }
        if self.price_threshold_pct < 0.0 {
            self.price_threshold_pct = 0.0;
        }
        if self.delivery_days_threshold < 0 {
            self.delivery_days_threshold = 0;
        }
        self
    }

    /// Bu değişiklik için bildirim gönderilmeli mi?
    pub fn should_notify(&self, change: &Change) -> bool {
        if self.muted {
            return false;
        }
        use ChangeKind::*;
        match &change.kind {
            ProductOffline | ProductBackOnline => self.watch_status,
            TitleChanged { .. } => self.watch_title,
            PriceChanged { old, new, .. } => {
                if !self.watch_price {
                    return false;
                }
                if self.price_threshold_pct <= 0.0 || *old <= 0.0 {
                    return true;
                }
                ((new - old).abs() / old * 100.0) >= self.price_threshold_pct
            }
            SkuAdded { .. } | SkuRemoved { .. } => self.watch_variants,
            SkuOutOfStock { .. } | SkuBackInStock { .. } => self.watch_stock,
            StockChanged { old, new, .. } => {
                if !self.watch_stock {
                    return false;
                }
                if self.notify_every_stock_change {
                    return true;
                }
                match self.stock_low_threshold {
                    Some(t) => *old >= t && *new < t,
                    None => false,
                }
            }
            ShipsToLost { .. } | ShipsToRestored { .. } => self.watch_shipping,
            ShippingMethodAdded { .. } | ShippingMethodRemoved { .. } => self.watch_shipping,
            ShipFromChanged { .. } => self.watch_shipping,
            ShippingFeeChanged { old, new, .. } => {
                if !self.watch_shipping {
                    return false;
                }
                match (old, new) {
                    (Some(o), Some(n)) => (n - o).abs() > self.shipping_fee_threshold,
                    _ => true,
                }
            }
            DeliveryTimeChanged {
                old_max, new_max, old_min, new_min, ..
            } => {
                if !self.watch_shipping {
                    return false;
                }
                let o = old_max.or(*old_min).unwrap_or(0);
                let n = new_max.or(*new_min).unwrap_or(0);
                (n - o).abs() >= self.delivery_days_threshold.max(1)
            }
            PromotionChanged { .. } => self.watch_promotion,
            StoreChanged { .. } => self.watch_store,
            OrdersChanged { .. } => self.watch_orders,
        }
    }
}
