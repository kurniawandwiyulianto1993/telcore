# Telcore Operational Runbook

Panduan operasional produksi untuk tim SRE/DevOps/NOC yang mengelola stack `wardix/telcore`.

---

## 1. Bootstrap & Audit Awal (`telcore-ctl`)

### Membuat Akun `super_admin` Pertama (Idempoten)
```bash
DATABASE_URL="$DATABASE_URL" \
ADMIN_USERNAME="admin" \
ADMIN_EMAIL="admin@telcore.id" \
ADMIN_PASSWORD="ganti-password-panjang-dan-acak" \
telcore-ctl bootstrap-admin
```
Perintah ini aman dijalankan ulang; jika `username` atau `email` sudah ada, output berstatus `"already_exists"` tanpa mengubah password.

### Audit Kesehatan Database & Outbox
```bash
DATABASE_URL="$DATABASE_URL" telcore-ctl health-audit
```
Output JSON menampilkan status koneksi (`database_ok`), jumlah migrasi aktif (`applied_migrations`), serta jumlah `outbox_events` (`outbox_pending`, `outbox_dead_letter`, `outbox_published`).

---

## 2. Backup & Point-in-Time Recovery (PITR)

Telcore memisahkan database **ERP/BSS/OSS utama** (`postgres`) dan **FreeRADIUS** (`radius-postgres`). Lakukan backup terjadwal untuk keduanya secara independen.

### Backup Logis Harian
```bash
# Database utama Telcore
pg_dump --format=custom --no-owner "$DATABASE_URL" -f "telcore-main-$(date +%Y%m%d).dump"

# Database FreeRADIUS terisolasi
pg_dump --format=custom --no-owner "$RADIUS_DATABASE_URL" -f "telcore-radius-$(date +%Y%m%d).dump"
```

### Restore & PITR
1. Aktifkan `archive_mode = on`, `wal_level = replica`, dan `archive_command` ke object storage S3/MinIO untuk retensi base backup + WAL minimal 14 hari.
2. Untuk pemulihan ke titik waktu tertentu:
   - Hentikan sementara `api-server`, `billing-worker`, dan `network-worker` agar tidak ada penulisan baru.
   - Restore base backup ke direktori data PostgreSQL kosong.
   - Tambahkan `recovery.signal` dan set `recovery_target_time = 'YYYY-MM-DD HH:MM:SS+07'` pada `postgresql.conf`.
   - Nyalakan PostgreSQL, tunggu replay WAL selesai, verifikasi dengan `telcore-ctl health-audit`.
   - Nyalakan kembali layanan aplikasi secara berurutan: `api-server` -> `billing-worker` -> `network-worker`.

---

## 3. Rotasi Rahasia (`MASTER_KEY` & `JWT_SECRET`)

### Rotasi `MASTER_KEY` (Zero-Loss Re-Encryption)
`telcore-ctl rotate-master-key` mendekripsi dan mengenkripsi ulang seluruh 5 tabel terenkripsi (`encrypted_secrets`, `user_mfa_totp`, `user_mfa_recovery_codes`, `oidc_providers`, `webhook_subscriptions`) dalam **satu transaksi PostgreSQL atomik**:

1. Generate key 32-byte baru (64 karakter hex):
   ```bash
   openssl rand -hex 32
   ```
2. Hentikan sementara penulisan secret baru (atau masuk maintenance window singkat).
3. Jalankan rotasi atomik:
   ```bash
   DATABASE_URL="$DATABASE_URL" \
   OLD_MASTER_KEY="$OLD_KEY" \
   NEW_MASTER_KEY="$NEW_KEY" \
   telcore-ctl rotate-master-key
   ```
4. Perbarui `MASTER_KEY` di `.env.production` / secret manager dengan `$NEW_KEY`.
5. Restart `api-server` (dan worker bila menggunakan `MASTER_KEY`) lalu verifikasi log startup tanpa error dekripsi.
6. Hapus `$OLD_KEY` dari environment sementara.

### Rotasi `JWT_SECRET`
1. Generate secret acak baru (`openssl rand -base64 48`).
2. Perbarui `JWT_SECRET` pada secret manager dan `.env.production`.
3. Rolling restart `api-server`. Seluruh access token lama akan kedaluwarsa/ditolak; browser dengan `HttpOnly` refresh cookie (`telcore_refresh_token`) akan melakukan *silent refresh* otomatis untuk memperoleh access token baru.

---

## 4. Penanganan Backlog Outbox / NATS JetStream

### Gejala
- Alert `TelcoreOutboxBacklogHigh` atau `TelcoreOutboxDeadLetterDetected` aktif.
- `telcore-ctl health-audit` menunjukkan peningkatan `outbox_pending` atau `outbox_dead_letter`.

### Langkah Pemulihan
1. Verifikasi kesehatan NATS JetStream:
   ```bash
   curl -fsS http://127.0.0.1:8222/healthz
   ```
2. Periksa log `api-server` untuk error koneksi atau retry `outbox_dispatcher`.
3. Daftar event yang masuk DLQ (memerlukan izin `outbox:read`):
   ```bash
   curl -H "Authorization: Bearer $ADMIN_TOKEN" https://ops.example.com/api/v1/admin/outbox/dlq
   ```
4. Setelah akar masalah (mis. NATS restart / disk penuh) teratasi, jadwalkan ulang event DLQ (memerlukan izin `outbox:requeue`):
   ```bash
   curl -X POST -H "Authorization: Bearer $ADMIN_TOKEN" \
     https://ops.example.com/api/v1/admin/outbox/dlq/<EVENT_ID>/requeue
   ```
5. Pantau metrik hingga `outbox_pending` kembali turun ke `0`.

---

## 5. Failover & Pemulihan `network-worker` (FreeRADIUS / CoA)

1. Autentikasi PPPoE/Hotspot tetap berjalan selama database `radius-postgres` sehat, meskipun `postgres` ERP utama atau `api-server` sedang restart.
2. Jika alert `TelcoreRadiusSyncFailures` aktif:
   - Pastikan `RADIUS_DATABASE_URL` dapat dijangkau dari container/host `network-worker`.
   - Periksa status migrasi FreeRADIUS dan ruang disk `radius-postgres`.
   - Restart `network-worker` (`docker compose -f deploy/docker-compose.prod.yml restart network-worker`).
3. Karena event NATS JetStream memakai `Nats-Msg-Id` idempoten dan durable consumer, pesan sinkronisasi yang tertunda akan diproses ulang secara otomatis setelah `network-worker` pulih.

---

## 6. Konfigurasi Trusted Proxy & Public Rate Limit

`api-server` menggunakan alamat peer TCP (`ConnectInfo<SocketAddr>`) sebagai sumber IP utama untuk rate limiting endpoint publik (`/api/public/v1/*`, `/api/v1/portal/*`, `/api/v1/webhooks/payments`). Header `X-Forwarded-For` / `X-Real-IP` hanya dipercaya jika koneksi berasal dari CIDR dalam `TRUSTED_PROXIES`.

| Variabel Env | Default | Fungsi |
|---|---|---|
| `TRUSTED_PROXIES` | *(kosong)* | Daftar IP/CIDR reverse proxy tepercaya (dipisah koma, mis. `10.0.0.0/8,172.16.0.0/12,127.0.0.1/32`). |
| `TRUSTED_PROXY_COUNT` | `0` | Jumlah hop proxy tepercaya (dihitung dari kanan pada `X-Forwarded-For`). Jika `0`, parser memilih IP pertama dari kanan yang tidak termasuk `TRUSTED_PROXIES`. |
| `PUBLIC_RATE_LIMIT_MAX_REQUESTS` | `120` | Maksimum request per jendela waktu per IP klien. |
| `PUBLIC_RATE_LIMIT_WINDOW_SECS` | `60` | Durasi jendela rate limit (detik). |
| `PUBLIC_RATE_LIMIT_MAX_BUCKETS` | `10000` | Batas maksimum entri bucket di memori; entri kedaluwarsa otomatis dibersihkan (dan entri tertua di-evict jika kapasitas penuh). |

### Catatan Upgrade (#115 / #116)
`TRUSTED_PROXIES` **wajib diisi sebelum men-deploy versi yang memuat #115 di belakang Nginx**. Jika dibiarkan kosong, seluruh klien akan terlihat sebagai satu IP (proxy) dan berbagi satu bucket rate limit default (120 request/menit), sehingga pengguna sah dan payment gateway dapat menerima `429`.

### Rekomendasi Deployment Nginx
- **Docker Compose (`deploy/docker-compose.prod.yml`)**: network `telcore_net` menggunakan subnet tetap `172.28.0.0/24`. Atur:
  ```env
  TRUSTED_PROXIES=172.28.0.0/24
  TRUSTED_PROXY_COUNT=1
  PUBLIC_RATE_LIMIT_MAX_BUCKETS=10000
  ```
- **systemd (`/etc/telcore/api-server.env`) dengan Nginx di host yang sama**:
  ```env
  TRUSTED_PROXIES=127.0.0.1/32,::1/128
  TRUSTED_PROXY_COUNT=1
  PUBLIC_RATE_LIMIT_MAX_BUCKETS=10000
  ```
- **Single edge Nginx (`deploy/nginx/default.conf`)**: gunakan `proxy_set_header X-Forwarded-For $remote_addr;` dan atur `TRUSTED_PROXIES` ke subnet/IP proxy dengan `TRUSTED_PROXY_COUNT=1`.
- **Nginx di belakang CDN/Load Balancer tepercaya**: gunakan `$proxy_add_x_forwarded_for`, masukkan seluruh subnet LB/CDN dan Nginx ke `TRUSTED_PROXIES`, lalu set `TRUSTED_PROXY_COUNT` sesuai jumlah hop tepercaya.
- Header `x-api-key` yang belum tervalidasi tidak membuat bucket terpisah agar penyerang tidak dapat melewati rate limit atau membanjiri memori dengan key acak.

---

## 7. Kebijakan Update Dependensi

| Jalur | Frekuensi | Cakupan | Mekanisme |
|---|---|---|---|
| Minor & patch (`cargo`, `npm`, `github-actions`) | Mingguan | Dependensi Rust, frontend `web/`, dan GitHub Actions | Dependabot PR terkelompok (`.github/dependabot.yml`) |
| Major (`cargo`, `npm`) | Bulanan (tanggal 1, 02:00 UTC) | Versi major baru yang di-ignore Dependabot | Workflow terjadwal `.github/workflows/dependency-review.yml` membuat/memperbarui satu issue `[DEPS] Ringkasan update dependensi major (cargo & npm)` |
| Audit keamanan & lisensi | Setiap PR & push ke `main` | RustSec advisory, lisensi, sumber crate | `cargo audit` dan `cargo deny check` pada `.github/workflows/ci.yml` |

### Alur Tinjauan Update Major
1. Tinjau issue `[DEPS] Ringkasan update dependensi major (cargo & npm)` setiap awal bulan (atau picu manual lewat *Actions → Monthly Major Dependency Review → Run workflow*).
2. Prioritaskan paket yang memiliki catatan keamanan, maintenance, atau memengaruhi keamanan/runtime inti (mis. `jsonwebtoken`, `axum`, `sqlx`, `react`, `vite`, `vitest`).
3. Kerjakan upgrade major dalam PR terpisah per paket/keluarga paket dan pastikan seluruh gerbang CI (`ci.yml`) serta `just verify` hijau sebelum merge.
