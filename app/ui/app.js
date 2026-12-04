const { invoke } = window.__TAURI__.core;

const $ = (id) => document.getElementById(id);
const esc = (s) => String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));

let allLinks = [];
let currentDetailId = null;

function toast(msg, ms = 3200) {
  const el = $("toast");
  el.textContent = msg;
  el.classList.remove("hidden");
  clearTimeout(toast._t);
  toast._t = setTimeout(() => el.classList.add("hidden"), ms);
}

async function api(method, path, body = null) {
  return invoke("api_request", { method, path, body });
}

function fmtTime(ms) {
  if (!ms) return "-";
  const d = new Date(ms);
  return d.toLocaleString("tr-TR", { day: "2-digit", month: "2-digit", hour: "2-digit", minute: "2-digit" });
}

function fmtMoney(v, cur = "USD") {
  if (v === null || v === undefined) return "-";
  const n = Number(v);
  if (cur === "USD") return `$${n.toFixed(2)}`;
  if (cur === "EUR") return `€${n.toFixed(2)}`;
  if (cur === "TRY") return `${n.toFixed(2)} ₺`;
  return `${n.toFixed(2)} ${cur}`;
}

// ---- Sekmeler
document.querySelectorAll(".tab").forEach((btn) => {
  btn.onclick = () => {
    document.querySelectorAll(".tab, .panel").forEach((e) => e.classList.remove("active"));
    btn.classList.add("active");
    $(`tab-${btn.dataset.tab}`).classList.add("active");
    if (btn.dataset.tab === "changes") loadChanges();
    if (btn.dataset.tab === "settings") loadSettings();
  };
});

document.querySelectorAll("[data-close]").forEach((btn) => {
  btn.onclick = () => $(btn.dataset.close).classList.add("hidden");
});

// ---- Durum ve Ürünler
async function refreshAll() {
  try {
    const [st, data] = await Promise.all([api("GET", "/api/status"), api("GET", "/api/links")]);
    renderStatus(st);
    allLinks = data.links || [];
    $("badge-links").textContent = allLinks.length;
    populateTagFilter();
    renderLinks();
  } catch (e) {
    $("status-line").textContent = "Sunucu bağlı değil — Ayarlar sekmesinden bağlanın";
  }
}

function renderStatus(st) {
  const parts = [];
  parts.push(st.ae_connected ? `AliExpress: ${st.ae_account || "Bağlı"}` : "AliExpress bağlı değil");
  parts.push(st.telegram_connected ? "Telegram: Aktif" : "Telegram bağlı değil");
  parts.push(`Hedef: ${st.ship_to}/${st.currency}`);
  if (st.last_cron_at) parts.push(`Son tarama: ${fmtTime(st.last_cron_at)}`);
  $("status-line").textContent = parts.join("  •  ");

  const box = $("ae-status-box");
  if (st.ae_connected) {
    box.innerHTML = `✅ Bağlı (${esc(st.ae_account || "Hesap")})${st.ae_last_error ? `<br>⚠️ ${esc(st.ae_last_error)}` : ""}`;
    $("btn-ae-disconnect").classList.remove("hidden");
  } else {
    box.textContent = st.ae_configured
      ? "Anahtarlar kayıtlı, henüz AliExpress hesabına giriş yapılmadı."
      : "App Key ve Secret girilmedi.";
    $("btn-ae-disconnect").classList.add("hidden");
  }
}

function populateTagFilter() {
  const sel = $("filter-tag");
  const cur = sel.value;
  const tags = [...new Set(allLinks.map((l) => l.tag).filter(Boolean))].sort();
  sel.innerHTML = `<option value="">Tüm etiketler</option>` + tags.map((t) => `<option value="${esc(t)}">${esc(t)}</option>`).join("");
  sel.value = cur;
}

function renderLinks() {
  const q = $("search-input").value.trim().toLowerCase();
  const fs = $("filter-status").value;
  const ft = $("filter-tag").value;

  const list = allLinks.filter((l) => {
    if (q) {
      const hay = `${l.label || ""} ${l.title || ""} ${l.product_id} ${l.tag || ""}`.toLowerCase();
      if (!hay.includes(q)) return false;
    }
    if (ft && l.tag !== ft) return false;
    if (fs === "on_sale" && l.status !== "on_sale") return false;
    if (fs === "offline" && l.status !== "offline") return false;
    if (fs === "no_ship" && l.ships_to !== 0) return false;
    if (fs === "error" && !(l.error_count > 0)) return false;
    if (fs === "paused" && l.active !== 0) return false;
    return true;
  });

  const tb = $("links-tbody");
  $("links-empty").classList.toggle("hidden", list.length > 0);
  tb.innerHTML = list
    .map((l) => {
      const name = l.label || l.title || `Ürün ${l.product_id}`;
      const price =
        l.min_price == null
          ? "-"
          : l.max_price && Math.abs(l.max_price - l.min_price) > 0.01
            ? `${fmtMoney(l.min_price, l.currency)} – ${fmtMoney(l.max_price, l.currency)}`
            : fmtMoney(l.min_price, l.currency);

      const ship =
        l.ships_to === 0
          ? `<span class="pill pill-err">Gönderim yok</span>`
          : l.ships_to === 1
            ? `${l.ship_fee === 0 ? "Ücretsiz" : fmtMoney(l.ship_fee, l.currency)} · ${l.ship_min_days ?? "?"}-${l.ship_max_days ?? "?"} gün`
            : "-";

      let statusPill = `<span class="pill pill-muted">Bekliyor</span>`;
      if (!l.active) statusPill = `<span class="pill pill-muted">Duraklatıldı</span>`;
      else if (l.error_count > 0) statusPill = `<span class="pill pill-warn" title="${esc(l.last_error)}">Hata (${l.error_count})</span>`;
      else if (l.status === "offline") statusPill = `<span class="pill pill-err">Kaldırıldı</span>`;
      else if (l.status === "on_sale") statusPill = `<span class="pill pill-ok">Satışta</span>`;

      return `<tr>
        <td>
          <div class="prod-cell" onclick="openDetail(${l.id})">
            ${l.image ? `<img class="prod-thumb" src="${esc(l.image)}" />` : `<div class="prod-thumb"></div>`}
            <div>
              <div class="prod-title" title="${esc(l.title || name)}">${esc(name)}</div>
              <div class="prod-meta">${esc(l.product_id)}${l.tag ? ` · #${esc(l.tag)}` : ""}</div>
            </div>
          </div>
        </td>
        <td>${price}</td>
        <td>${l.total_stock ?? "-"} adet · ${l.sku_count ?? "-"} var.</td>
        <td>${ship}</td>
        <td>${statusPill}</td>
        <td class="muted">${fmtTime(l.last_checked_at)}</td>
        <td class="right">
          <button class="icon-btn" title="Şimdi kontrol et" onclick="checkOne(${l.id})">🔄</button>
          <button class="icon-btn" title="Kurallar" onclick="openRules(${l.id})">⚙️</button>
          <button class="icon-btn" title="${l.active ? "Duraklat" : "Devam ettir"}" onclick="toggleActive(${l.id}, ${!l.active})">${l.active ? "⏸️" : "▶️"}</button>
          <button class="icon-btn" title="Sil" onclick="deleteLink(${l.id})">🗑️</button>
        </td>
      </tr>`;
    })
    .join("");
}

$("search-input").oninput = renderLinks;
$("filter-status").onchange = renderLinks;
$("filter-tag").onchange = renderLinks;

// ---- Link Ekle
$("btn-add-open").onclick = () => $("modal-add").classList.remove("hidden");
$("btn-add-submit").onclick = async () => {
  const text = $("add-urls").value.trim();
  if (!text) return toast("En az bir AliExpress linki girin");
  const interval = Math.max(60, Number($("add-interval").value) || 60);
  const pct = Math.max(0, Number($("add-price-pct").value) || 0);
  try {
    const res = await api("POST", "/api/links", {
      text,
      label: $("add-label").value.trim() || null,
      tag: $("add-tag").value.trim() || null,
      rules: { interval_minutes: interval, price_threshold_pct: pct },
    });
    $("modal-add").classList.add("hidden");
    $("add-urls").value = "";
    toast(`${res.added.length} eklendi, ${res.duplicates} zaten vardı, ${res.errors.length} hata`);
    await refreshAll();
  } catch (e) {
    toast(String(e));
  }
};

window.checkOne = async (id) => {
  toast("Kontrol ediliyor…");
  try {
    const r = await api("POST", `/api/links/${id}/check`);
    toast(`Kontrol tamam: ${(r.changes || []).length} değişiklik`);
    await refreshAll();
    if (currentDetailId === id) openDetail(id);
  } catch (e) {
    toast(String(e));
  }
};

window.toggleActive = async (id, active) => {
  try {
    await api("PATCH", `/api/links/${id}`, { active });
    await refreshAll();
  } catch (e) {
    toast(String(e));
  }
};

window.deleteLink = async (id) => {
  if (!confirm("Bu link ve tüm geçmişi silinsin mi?")) return;
  try {
    await api("DELETE", `/api/links/${id}`);
    toast("Silindi");
    await refreshAll();
  } catch (e) {
    toast(String(e));
  }
};

$("btn-run-now").onclick = async () => {
  toast("Sırası gelen ürünler taranıyor…");
  try {
    const r = await api("POST", "/api/run");
    toast(`${r.checked} ürün kontrol edildi`);
    await refreshAll();
  } catch (e) {
    toast(String(e));
  }
};

// ---- Link Kuralları
window.openRules = (id) => {
  const l = allLinks.find((x) => x.id === id);
  if (!l) return;
  let r = {};
  try { r = JSON.parse(l.rules || "{}"); } catch {}
  $("rules-link-id").value = id;
  $("rules-title").textContent = `Kurallar — ${l.label || l.title || l.product_id}`;
  $("r-label").value = l.label || "";
  $("r-tag").value = l.tag || "";
  $("r-interval").value = Math.max(60, r.interval_minutes ?? 60);
  $("r-muted").checked = !!r.muted;
  $("r-w-price").checked = r.watch_price ?? true;
  $("r-price-pct").value = r.price_threshold_pct ?? 0;
  $("r-w-stock").checked = r.watch_stock ?? true;
  $("r-stock-low").value = r.stock_low_threshold ?? "";
  $("r-every-stock").checked = !!r.notify_every_stock_change;
  $("r-w-variants").checked = r.watch_variants ?? true;
  $("r-w-status").checked = r.watch_status ?? true;
  $("r-w-shipping").checked = r.watch_shipping ?? true;
  $("r-ship-fee").value = r.shipping_fee_threshold ?? 0;
  $("r-ship-days").value = r.delivery_days_threshold ?? 1;
  $("r-w-promo").checked = r.watch_promotion ?? true;
  $("r-w-store").checked = r.watch_store ?? true;
  $("r-w-title").checked = !!r.watch_title;
  $("r-w-orders").checked = !!r.watch_orders;
  $("modal-rules").classList.remove("hidden");
};

$("btn-rules-save").onclick = async () => {
  const id = Number($("rules-link-id").value);
  const low = $("r-stock-low").value.trim();
  const rules = {
    interval_minutes: Math.max(60, Number($("r-interval").value) || 60),
    muted: $("r-muted").checked,
    watch_price: $("r-w-price").checked,
    price_threshold_pct: Math.max(0, Number($("r-price-pct").value) || 0),
    watch_stock: $("r-w-stock").checked,
    stock_low_threshold: low === "" ? null : Number(low),
    notify_every_stock_change: $("r-every-stock").checked,
    watch_variants: $("r-w-variants").checked,
    watch_status: $("r-w-status").checked,
    watch_shipping: $("r-w-shipping").checked,
    shipping_fee_threshold: Math.max(0, Number($("r-ship-fee").value) || 0),
    delivery_days_threshold: Math.max(1, Number($("r-ship-days").value) || 1),
    watch_promotion: $("r-w-promo").checked,
    watch_store: $("r-w-store").checked,
    watch_title: $("r-w-title").checked,
    watch_orders: $("r-w-orders").checked,
  };
  try {
    await api("PATCH", `/api/links/${id}`, {
      label: $("r-label").value,
      tag: $("r-tag").value,
      rules,
    });
    $("modal-rules").classList.add("hidden");
    toast("Kurallar kaydedildi");
    await refreshAll();
  } catch (e) {
    toast(String(e));
  }
};

// ---- Ürün Detayı & Grafik
window.openDetail = async (id) => {
  currentDetailId = id;
  $("modal-detail").classList.remove("hidden");
  $("det-title").textContent = "Yükleniyor…";
  try {
    const d = await api("GET", `/api/links/${id}`);
    const l = d.link;
    const s = d.snapshot || {};
    const cur = s.currency || l.currency || "USD";
    $("det-title").textContent = l.label || s.title || l.title || l.product_id;
    $("det-sub").textContent = `ID: ${l.product_id} • Satıcı: ${s.store_name || "-"} • Sipariş: ${s.orders ?? "-"} • Puan: ${s.rating ?? "-"}`;
    $("det-check-now").onclick = () => checkOne(id);
    $("det-open-browser").onclick = () => invoke("open_product_window", { url: l.url });

    renderChart(d.points || [], cur);

    const skus = s.skus || [];
    $("det-skus").innerHTML = skus.length
      ? skus
          .map(
            (k) => `<tr>
          <td>${esc(k.name)}</td>
          <td>${fmtMoney(k.price, cur)}</td>
          <td>${fmtMoney(k.sale_price, cur)}</td>
          <td>${k.stock ?? "-"}</td>
          <td>${k.available ? `<span class="pill pill-ok">Var</span>` : `<span class="pill pill-err">Yok</span>`}</td>
        </tr>`
          )
          .join("")
      : `<tr><td colspan="5" class="muted">Henüz veri yok</td></tr>`;

    const ship = s.shipping || [];
    $("det-ship").innerHTML = ship.length
      ? ship
          .map(
            (o) => `<tr>
          <td>${esc(o.company)}</td>
          <td>${o.free ? "Ücretsiz" : fmtMoney(o.fee, cur)}</td>
          <td>${o.min_days ?? "?"}-${o.max_days ?? "?"} gün</td>
          <td>${esc(o.ship_from || "-")}</td>
        </tr>`
          )
          .join("")
      : `<tr><td colspan="4" class="muted">${s.ships_to === false ? "Hedef ülkeye gönderim yok" : "Veri yok"}</td></tr>`;

    $("det-changes").innerHTML = (d.changes || []).length
      ? d.changes
          .map(
            (c) => `<div class="chg-item ${c.important ? "important" : ""}">
          <span>${esc(c.message)}</span>
          <span class="muted">${fmtTime(c.created_at)}</span>
        </div>`
          )
          .join("")
      : `<div class="muted">Henüz değişiklik kaydedilmedi.</div>`;
  } catch (e) {
    toast(String(e));
  }
};

function renderChart(points, cur) {
  const wrap = $("det-chart-wrap");
  const valid = points.filter((p) => p.min_price != null);
  if (valid.length < 2) {
    wrap.innerHTML = `<div class="muted">Fiyat grafiği için en az 2 ölçüm gerekli.</div>`;
    return;
  }
  const w = 820, h = 110, pad = 12;
  const vals = valid.map((p) => p.min_price);
  const min = Math.min(...vals), max = Math.max(...vals);
  const span = max - min || 1;
  const pts = valid
    .map((p, i) => {
      const x = pad + (i / (valid.length - 1)) * (w - pad * 2);
      const y = h - pad - ((p.min_price - min) / span) * (h - pad * 2);
      return `${x.toFixed(1)},${y.toFixed(1)}`;
    })
    .join(" ");
  wrap.innerHTML = `
    <div class="row" style="justify-content:space-between;margin-bottom:4px">
      <span class="muted">Fiyat Geçmişi (${valid.length} nokta)</span>
      <span class="muted">En düşük: ${fmtMoney(min, cur)} · En yüksek: ${fmtMoney(max, cur)}</span>
    </div>
    <svg viewBox="0 0 ${w} ${h}" style="width:100%;height:110px">
      <polyline fill="none" stroke="#ff4747" stroke-width="2.5" points="${pts}" />
    </svg>`;
}

// ---- Değişiklik Akışı
async function loadChanges() {
  const imp = $("chg-important").checked ? "1" : "0";
  const cat = $("chg-category").value;
  try {
    const d = await api("GET", `/api/changes?limit=250&important=${imp}`);
    const rows = (d.changes || []).filter((c) => !cat || c.category === cat);
    $("changes-list").innerHTML = rows.length
      ? rows
          .map(
            (c) => `<div class="chg-item ${c.important ? "important" : ""}">
          <div>
            <div><b>${esc(c.label || c.title || c.product_id)}</b></div>
            <div>${esc(c.message)}</div>
          </div>
          <span class="muted">${fmtTime(c.created_at)}</span>
        </div>`
          )
          .join("")
      : `<div class="empty">Kayıtlı değişiklik yok.</div>`;
  } catch (e) {
    toast(String(e));
  }
}
$("chg-important").onchange = loadChanges;
$("chg-category").onchange = loadChanges;
$("btn-refresh-changes").onclick = loadChanges;

// ---- Excel (CSV) Dışa Aktarma
$("btn-export").onclick = async () => {
  const header = ["ProductID", "Etiket", "Baslik", "Durum", "MinFiyat", "MaxFiyat", "ParaBirimi", "Stok", "Gonderim", "KargoUcreti", "MinGun", "MaxGun", "SonKontrol", "Link"];
  const rows = allLinks.map((l) => [
    l.product_id, l.label || "", l.title || "", l.status || "",
    l.min_price ?? "", l.max_price ?? "", l.currency || "", l.total_stock ?? "",
    l.ships_to === 1 ? "Evet" : l.ships_to === 0 ? "Hayir" : "",
    l.ship_fee ?? "", l.ship_min_days ?? "", l.ship_max_days ?? "",
    fmtTime(l.last_checked_at), l.url,
  ]);
  const csv = [header, ...rows].map((r) => r.map((x) => `"${String(x).replace(/"/g, '""')}"`).join(";")).join("\r\n");
  try {
    const path = await invoke("export_csv", { filename: "aliexpress-takip.csv", content: csv });
    toast(`Kaydedildi: ${path}`);
  } catch (e) {
    toast(String(e));
  }
};

// ---- Ayarlar
async function loadSettings() {
  const conn = await invoke("get_connection");
  $("cfg-url").value = conn.server_url || "";
  $("cfg-token").value = conn.app_token || "";
  try {
    const s = await api("GET", "/api/settings");
    $("set-ae-key").value = s.ae_app_key || "";
    $("set-ae-secret").value = s.ae_app_secret || "";
    $("set-tg-token").value = s.tg_bot_token || "";
    $("set-tg-chat").value = s.tg_chat_id || "";
    $("set-ship-to").value = s.ship_to || "US";
    $("set-currency").value = s.currency || "USD";
    $("set-sum-hour").value = s.summary_hour || "9";
    $("set-sum-on").checked = s.summary_enabled !== "0" && s.summary_enabled !== "false";
    $("set-q-start").value = s.quiet_start || "";
    $("set-q-end").value = s.quiet_end || "";
  } catch {}
}

$("btn-save-conn").onclick = async () => {
  await invoke("set_connection", { serverUrl: $("cfg-url").value, appToken: $("cfg-token").value });
  toast("Bağlantı kaydedildi");
  await refreshAll();
  await loadSettings();
};

$("btn-save-ae").onclick = async () => {
  try {
    await api("PUT", "/api/settings", { ae_app_key: $("set-ae-key").value, ae_app_secret: $("set-ae-secret").value });
    toast("AliExpress anahtarları kaydedildi");
    await refreshAll();
  } catch (e) { toast(String(e)); }
};

$("btn-ae-auth").onclick = async () => {
  try {
    const r = await api("GET", "/api/ae/authorize-url");
    await invoke("open_external", { url: r.url });
    toast("Tarayıcıda AliExpress girişini tamamlayın, sonra yenileyin");
  } catch (e) { toast(String(e)); }
};

$("btn-ae-disconnect").onclick = async () => {
  await api("POST", "/api/ae/disconnect");
  toast("Bağlantı kesildi");
  await refreshAll();
};

$("btn-tg-save").onclick = async () => {
  try {
    await api("PUT", "/api/settings", { tg_bot_token: $("set-tg-token").value, tg_chat_id: $("set-tg-chat").value });
    toast("Telegram ayarları kaydedildi");
    await refreshAll();
  } catch (e) { toast(String(e)); }
};

$("btn-tg-detect").onclick = async () => {
  try {
    await api("PUT", "/api/settings", { tg_bot_token: $("set-tg-token").value });
    const r = await api("POST", "/api/telegram/detect");
    $("set-tg-chat").value = r.chat_id;
    toast(`Bağlandı: ${r.name || r.chat_id}`);
    await refreshAll();
  } catch (e) { toast(String(e)); }
};

$("btn-tg-test").onclick = async () => {
  try { await api("POST", "/api/telegram/test"); toast("Test mesajı gönderildi"); } catch (e) { toast(String(e)); }
};

$("btn-save-general").onclick = async () => {
  try {
    await api("PUT", "/api/settings", {
      ship_to: $("set-ship-to").value.toUpperCase() || "US",
      currency: $("set-currency").value.toUpperCase() || "USD",
      summary_hour: $("set-sum-hour").value || "9",
      summary_enabled: $("set-sum-on").checked ? "1" : "0",
      quiet_start: $("set-q-start").value,
      quiet_end: $("set-q-end").value,
    });
    toast("Genel ayarlar kaydedildi");
    await refreshAll();
  } catch (e) { toast(String(e)); }
};

$("btn-send-summary").onclick = async () => {
  try { await api("POST", "/api/summary/send"); toast("Günlük özet Telegram'a gönderildi"); } catch (e) { toast(String(e)); }
};

// ---- Otomatik Güncelleme
async function checkUpdates(manual = false) {
  try {
    const u = await invoke("check_update");
    if (u.available) {
      const btn = $("btn-update");
      btn.textContent = `⬆️ Güncelle (v${u.version})`;
      btn.classList.remove("hidden");
      btn.onclick = async () => {
        if (!confirm(`Yeni sürüm (v${u.version}) indirilsin ve kurulsun mu?\n\n${u.body || ""}`)) return;
        toast("Güncelleme indiriliyor…");
        await invoke("install_update");
      };
      if (manual) $("update-msg").textContent = `Yeni sürüm mevcut: v${u.version}`;
    } else if (manual) {
      $("update-msg").textContent = `Uygulama güncel (v${u.current_version}).`;
    }
  } catch (e) {
    if (manual) $("update-msg").textContent = String(e);
  }
}

$("btn-check-update").onclick = () => checkUpdates(true);

// ---- Başlangıç
(async () => {
  $("app-ver").textContent = "v" + (await invoke("app_version"));
  const conn = await invoke("get_connection");
  if (!conn.server_url || !conn.app_token) {
    document.querySelector('[data-tab="settings"]').click();
  } else {
    await refreshAll();
  }
  checkUpdates(false);
  setInterval(refreshAll, 60000);
})();
