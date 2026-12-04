# AliExpress Takip — Kurulum ve Kullanım Rehberi

Bu proje **tamamen Rust** ile yazılmış üç parçadan oluşur:
- `core/` — Ortak veri modelleri, fiyat/stok/kargo karşılaştırma motoru ve link kuralları.
- `worker/` — Cloudflare üzerinde 7/24 ücretsiz çalışan sunucu ve zamanlayıcı (D1 veritabanı ile).
- `app/` — Windows masaüstü uygulaması (Tauri 2 + Rust, tek tıkla kurulan `.exe` ve otomatik güncelleyici).

---

## Adım 1: AliExpress Open Platform Başvurusu (En önce bunu yapın)
1. [open.aliexpress.com](https://open.aliexpress.com) adresine girip AliExpress hesabınızla giriş yapın.
2. **Dropshipping** kategorisinde bir uygulama oluşturun (ücretsizdir).
3. Onay gelince size **App Key** ve **App Secret** verilecek.
4. Uygulama ayarlarındaki **Callback URL / Redirect URI** kısmına sunucunuzun adresini ekleyin:
   `https://SUNUCU_ADRESINIZ.workers.dev/oauth/callback`

---

## Adım 2: Telegram Botu Açma (1 dakika)
1. Telegram'da `@BotFather` aratıp sohbet başlatın.
2. `/newbot` yazın, botunuza bir isim ve kullanıcı adı verin.
3. Size verilen **Bot Token**'ı kopyalayın.
4. Kendi botunuzu Telegram'da açıp `/start` yazın (uygulamada "Sohbeti Otomatik Bul" buna bakacak).

---

## Adım 3: Ücretsiz Cloudflare Sunucusu Kurma
1. [dash.cloudflare.com](https://dash.cloudflare.com) adresinden ücretsiz hesap açın (kredi kartı gerekmez).
2. Bilgisayarınıza Node.js kurun, ardından terminalde `worker/` klasörüne girip:
   ```powershell
   npx wrangler login
   npx wrangler d1 create aliexpress-takip
   ```
3. Çıkan `database_id` değerini `worker/wrangler.toml` içindeki `DEĞİŞTİRİLECEK_D1_ID` yerine yazın.
4. Veritabanı tablolarını oluşturun ve uygulamanın sunucuya bağlanacağı gizli şifreyi (`APP_TOKEN`) belirleyin:
   ```powershell
   npx wrangler d1 migrations apply aliexpress-takip --remote
   npx wrangler secret put APP_TOKEN
   npx wrangler deploy
   ```
5. Çıkan `https://aliexpress-takip.xxx.workers.dev` adresini kaydedin.

---

## Adım 4: Otomatik Güncelleme ve GitHub
1. GitHub'da ücretsiz bir **gizli (Private)** depo açın ve bu klasörü yükleyin.
2. Güncelleme imzalama anahtarı üretin:
   ```powershell
   cargo tauri signer generate -w ~/.tauri/aliexpress-takip.key
   ```
3. Çıkan **Public Key**'i `app/src-tauri/tauri.conf.json` içindeki `pubkey` alanına, `KULLANICI` kısmını da kendi GitHub kullanıcı adınıza göre güncelleyin.
4. GitHub deponuzun **Settings → Secrets and variables → Actions** bölümüne şu gizli anahtarları ekleyin:
   - `TAURI_SIGNING_PRIVATE_KEY` (üretilen `.key` dosyasının içeriği)
   - `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` (belirlediğiniz şifre)
   - `CLOUDFLARE_API_TOKEN` ve `CLOUDFLARE_ACCOUNT_ID` (sunucunun da otomatik güncellenmesi için)
5. Bundan sonra her `v0.1.1` gibi bir sürüm etiketi (`git tag v0.1.1 && git push --tags`) atıldığında GitHub otomatik yeni `.exe` kurulum dosyası üretir ve Windows uygulamanız açılışta *"⬆️ Güncelleme var"* uyarısı verir.

---

## İlk Çalıştırma (Yerel .exe Üretimi)
Kendi bilgisayarınızda hemen kurulum `.exe` dosyası üretmek için `app/` klasöründe:
```powershell
cargo tauri build
```
Üretilen kurulum dosyası `target/release/bundle/nsis/` klasöründe olacaktır.
