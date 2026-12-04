//! AliExpress Takip — Windows masaüstü uygulaması (Tauri 2 + Rust).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::sync::Mutex;

use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_opener::OpenerExt;
use tauri_plugin_updater::UpdaterExt;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ConnectionConfig {
    pub server_url: String,
    pub app_token: String,
}

struct AppState {
    config: Mutex<ConnectionConfig>,
    http: Client,
    config_path: PathBuf,
}

fn load_config(path: &PathBuf) -> ConnectionConfig {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_config(path: &PathBuf, cfg: &ConnectionConfig) -> Result<(), String> {
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
    }
    let data = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    std::fs::write(path, data).map_err(|e| e.to_string())
}

#[tauri::command]
fn get_connection(state: State<AppState>) -> ConnectionConfig {
    state.config.lock().unwrap().clone()
}

#[tauri::command]
fn set_connection(state: State<AppState>, server_url: String, app_token: String) -> Result<(), String> {
    let cfg = ConnectionConfig {
        server_url: server_url.trim().trim_end_matches('/').to_string(),
        app_token: app_token.trim().to_string(),
    };
    save_config(&state.config_path, &cfg)?;
    *state.config.lock().unwrap() = cfg;
    Ok(())
}

/// Sunucu API'sine yetkili istek atar.
#[tauri::command]
async fn api_request(
    state: State<'_, AppState>,
    method: String,
    path: String,
    body: Option<Value>,
) -> Result<Value, String> {
    let cfg = state.config.lock().unwrap().clone();
    if cfg.server_url.is_empty() || cfg.app_token.is_empty() {
        return Err("Sunucu adresi veya erişim anahtarı ayarlanmamış".into());
    }
    let url = format!("{}{}", cfg.server_url, path);
    let m = reqwest::Method::from_bytes(method.to_ascii_uppercase().as_bytes())
        .map_err(|e| format!("Geçersiz metod: {e}"))?;

    let mut req = state.http.request(m, &url).bearer_auth(&cfg.app_token);
    if let Some(b) = body {
        req = req.json(&b);
    }

    let resp = req.send().await.map_err(|e| format!("Sunucuya bağlanılamadı: {e}"))?;
    let status = resp.status();
    let text = resp.text().await.map_err(|e| format!("Yanıt okunamadı: {e}"))?;
    let val: Value = serde_json::from_str(&text).unwrap_or_else(|_| Value::String(text.clone()));

    if !status.is_success() {
        let msg = val
            .get("error")
            .and_then(|e| e.as_str())
            .map(String::from)
            .unwrap_or_else(|| format!("Sunucu hatası ({status})"));
        return Err(msg);
    }
    Ok(val)
}

/// Tarayıcıda dış link açar (AliExpress ürün sayfası veya OAuth yetkilendirme).
#[tauri::command]
fn open_external(app: AppHandle, url: String) -> Result<(), String> {
    app.opener().open_url(url, None::<&str>).map_err(|e| e.to_string())
}

/// Yedek yol: Bilgisayar açıkken gömülü pencerede AliExpress sayfasını açar (giriş / captcha / görsel kontrol için).
#[tauri::command]
async fn open_product_window(app: AppHandle, url: String) -> Result<(), String> {
    let label = "ae-browser";
    if let Some(w) = app.get_webview_window(label) {
        let _ = w.eval(&format!("window.location.href = {};", serde_json::to_string(&url).unwrap()));
        let _ = w.set_focus();
        return Ok(());
    }
    let parsed: tauri::Url = url.parse().map_err(|e| format!("Geçersiz URL: {e}"))?;
    tauri::WebviewWindowBuilder::new(&app, label, tauri::WebviewUrl::External(parsed))
        .title("AliExpress Tarayıcı (Yedek)")
        .inner_size(1100.0, 760.0)
        .build()
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// CSV dosyası olarak dışa aktarım kaydeder (Masaüstü veya İndirilenler).
#[tauri::command]
fn export_csv(filename: String, content: String) -> Result<String, String> {
    let dir = dirs::download_dir()
        .or_else(dirs::desktop_dir)
        .ok_or("İndirilenler klasörü bulunamadı")?;
    let clean: String = filename
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' { c } else { '_' })
        .collect();
    let path = dir.join(clean);
    // Excel'in Türkçe karakterleri doğru açması için UTF-8 BOM ekle
    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend_from_slice(content.as_bytes());
    std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
    Ok(path.to_string_lossy().into_owned())
}

#[derive(Debug, Clone, Serialize)]
pub struct UpdateInfo {
    pub available: bool,
    pub version: Option<String>,
    pub body: Option<String>,
    pub current_version: String,
}

#[tauri::command]
async fn check_update(app: AppHandle) -> Result<UpdateInfo, String> {
    let current = app.package_info().version.to_string();
    let updater = app.updater().map_err(|e| e.to_string())?;
    match updater.check().await.map_err(|e| format!("Güncelleme kontrolü başarısız: {e}"))? {
        Some(u) => Ok(UpdateInfo {
            available: true,
            version: Some(u.version.clone()),
            body: u.body.clone(),
            current_version: current,
        }),
        None => Ok(UpdateInfo {
            available: false,
            version: None,
            body: None,
            current_version: current,
        }),
    }
}

#[tauri::command]
async fn install_update(app: AppHandle) -> Result<(), String> {
    let updater = app.updater().map_err(|e| e.to_string())?;
    let Some(u) = updater.check().await.map_err(|e| e.to_string())? else {
        return Ok(());
    };
    u.download_and_install(|_, _| {}, || {})
        .await
        .map_err(|e| format!("Güncelleme kurulamadı: {e}"))?;
    app.restart();
}

#[tauri::command]
fn app_version(app: AppHandle) -> String {
    app.package_info().version.to_string()
}

fn main() {
    let cfg_path = dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("aliexpress-takip")
        .join("config.json");
    let cfg = load_config(&cfg_path);
    let http = Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .expect("reqwest client");

    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(AppState {
            config: Mutex::new(cfg),
            http,
            config_path: cfg_path,
        })
        .invoke_handler(tauri::generate_handler![
            get_connection,
            set_connection,
            api_request,
            open_external,
            open_product_window,
            export_csv,
            check_update,
            install_update,
            app_version,
        ])
        .run(tauri::generate_context!())
        .expect("Tauri uygulaması başlatılamadı");
}
