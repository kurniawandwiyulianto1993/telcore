# Arsitektur Telcore (ISP BSS / OSS / ERP)

Dokumen ini menjadi panduan arsitektur ringkas bagi kontributor yang bekerja pada monorepo `wardix/telcore`.

---

## 1. Peta Workspace & Bounded Context

Workspace Rust (`Cargo.toml`) dan frontend (`web/`) diorganisasikan dengan pemisahan tegas antara logika domain murni, persistensi database, messaging asinkron, HTTP/worker runtime, dan SPA frontend:

| Path | Peran | Catatan Utama |
| :--- | :--- | :--- |
| `crates/core` (`telcore-core`) | Logika domain murni, validasi, state machine, kalkulasi finansial/teknis | Tanpa I/O jaringan/DB. **Wajib** memakai `rust_decimal::Decimal` untuk nilai moneter & stok (`f32`/`f64` ditolak guardrail CI kecuali file GPS/Haversine). |
| `crates/db` (`telcore-db`) | Repository PostgreSQL (`sqlx`), migrasi (`migrations/`, 31 file SQL), dan pool FreeRADIUS (`radius_migrations/`) | Mendukung `SQLX_OFFLINE=true` via metadata `.sqlx/`. |
| `crates/events` (`telcore-events`) | Abstraksi NATS JetStream (`JetStreamBus`), subject naming, dan tracing/observability | Menjamin *at-least-once delivery* dengan `Nats-Msg-Id` deduplication. |
| `bins/api-server` | HTTP REST API (`axum` 0.8), middleware RBAC, OpenAPI 3.1 (`utoipa`), dan `outbox_dispatcher` | Router modular per domain di `bins/api-server/src/*.rs` dan binary utilitas `export_openapi`. |
| `bins/billing-worker` | Worker latar belakang untuk billing run, generate PDF invoice, delivery notifikasi, dan dunning | Konsumen event NATS JetStream & scheduler periodik. |
| `bins/network-worker` | Worker OSS untuk sinkronisasi FreeRADIUS, pengiriman RADIUS CoA/Disconnect (`coa_client.rs`), dan provisioning OLT | Mengisolasi operasi jaringan berlatensi tinggi dari jalur request HTTP. |
| `web/` | SPA operasional + PWA Teknisi & Portal Pelanggan (React 18, TypeScript, Vite, Vitest, Biome) | Modularisasi per domain di `web/src/features/<domain>/` dan tipe API hasil codegen di `web/src/api/schema.d.ts`. |

### Bounded Context di `crates/core` & `crates/db`

Kedua crate inti disusun paralel ke dalam 9 bounded context:

1. `accounting` — General Ledger double-entry, `JournalReferenceType` typed enum, AP/AR, aset tetap, dan laporan keuangan.
2. `billing` — Katalog paket, recurring billing run, proration, pajak/Coretax, billing adjustment, payment gateway/manual, deposit, PDF invoice, dan dunning.
3. `crm` — Data pelanggan, lokasi layanan, dokumen KYC, sales pipeline/lead, B2B/SLA/contract, dan Customer Self-Service Portal.
4. `field_service` — Work order PSB/gangguan, GPS check-in, Berita Acara Aktivasi (BAA), dan antrean offline dispatch.
5. `hr` — Data karyawan, payroll, dan integrasi beban gaji ke akuntansi.
6. `inventory` — Gudang, stok serial/non-serial (ONT/kabel), procurement (PO/GRN), mutasi stok, dan RMA.
7. `oss` — Topologi jaringan (POP -> OLT -> ODC -> ODP), IPAM, FreeRADIUS (`radcheck`/`radreply`/`radacct`), CoA, diagnostik OLT, carrier, dan monitoring/outage.
8. `platform` — Autentikasi JWT/refresh rotation, MFA/SSO, RBAC, multi-cabang (`branch`), multi-entitas legal (`enterprise`), approval workflow, public API key & outbound webhook, analitik KPI, outbox, audit log, dan secret management.
9. `ticketing` — Tiket gangguan/layanan, eskalasi SLA, Knowledge Base, dan CSAT.

---

## 2. Konvensi RBAC, Autentikasi & Branch Scope

Seluruh endpoint terproteksi di `bins/api-server/src/lib.rs` dibungkus dalam satu grup `protected_routes` dengan prinsip **fail-closed**:

1. **Autentikasi JWT (`rbac::authenticate_middleware`)**:
   - Menolak request jika `JwtService` tidak terkonfigurasi (`503 Service Unavailable`) atau header `Authorization: Bearer <token>` hilang/tidak valid (`401 Unauthorized`).
   - Memverifikasi signature JWT, status sesi aktif di PostgreSQL (`AuthRepo`), lalu menyisipkan `AuthContext` ke request extension.
   - `AuthContext` memuat `user_id`, `session_id`, `username`, `roles`, `permissions`, `branch_ids`, dan flag `all_branches`.
2. **Otorisasi Granular (`rbac::require_permission`)**:
   - Setiap route terproteksi membungkus handler dengan `require_permission(handler, state, "<resource>:<action>")` (contoh: `branch:read`, `branch:write`, `customer:write`, `billing:run`, `platform:write`).
   - Kegagalan otorisasi mengembalikan `403 Forbidden` dan mencatat jejak ke `audit_logs` bersama `TraceId` (`X-Trace-Id`).
3. **Isolasi Multi-Cabang (Branch Scope)**:
   - Pengguna non-global (`all_branches == false`) hanya boleh mengakses sumber daya pada `branch_ids` miliknya.
   - Route berbasis cabang (misalnya `/api/v1/branches/{id}`) memvalidasi kesesuaian target `branch_id` terhadap `AuthContext`, sementara query daftar memfilter berdasarkan cakupan cabang pemanggil.
4. **Public & Machine-to-Machine Endpoints**:
   - Endpoint publik terbatas pada `/healthz`, `/metrics`, `/api/v1/auth/login`, `/api/v1/auth/refresh`, `/api/public/v1/openapi.json`, webhook terverifikasi HMAC, serta `/api/public/v1/status` yang diautentikasi melalui header `X-API-Key` per entitas legal.

---

## 3. Alur Transactional Outbox & NATS JetStream

Untuk mencegah inkonsistensi antara mutasi database dan pengiriman event antar-service (misalnya pembayaran lunas -> aktivasi ulang RADIUS -> jurnal akuntansi), Telcore menerapkan pola **Transactional Outbox**:

```text
HTTP Request
   │
   ▼
[PostgreSQL Transaction (BEGIN)]
   ├─ 1. Mutasi tabel domain (mis. invoices, payments, branches)
   ├─ 2. Insert audit_logs (dengan trace_id)
   └─ 3. Insert outbox_events (status = 'pending', aggregate_type, event_type, payload, trace_id)
[COMMIT]
   │
   ▼ (asinkron, polling via FOR UPDATE SKIP LOCKED)
outbox_dispatcher (bins/api-server/src/outbox_dispatcher.rs)
   │
   ├─ Publish ke NATS JetStream (stream: TELCORE_EVENTS, header Nats-Msg-Id = event.id)
   ├─ Sukses  ──► update status = 'published', published_at = NOW()
   └─ Gagal   ──► retry dengan exponential backoff; jika melewati max_attempts -> status = 'dead_letter' (DLQ)
   │
   ▼
Worker Subscribers (billing-worker, network-worker)
```

- **Idempotensi**: Setiap pesan membawa `Nats-Msg-Id` berbasis UUID event outbox sehingga duplikasi pengiriman tidak memicu efek ganda.
- **Dead-Letter Queue (DLQ)**: Operator dengan izin `outbox:read` dan `outbox:requeue` dapat memeriksa pesan gagal melalui `GET /api/v1/admin/outbox/dlq` dan menjadwalkan ulang lewat `POST /api/v1/admin/outbox/dlq/{id}/requeue`.

---

## 4. Isolasi Database FreeRADIUS

Traffic autentikasi PPPoE/Hotspot dan accounting (`radacct`) memiliki pola beban baca/tulis tinggi yang berbeda dari transaksi ERP/billing. Karena itu, database FreeRADIUS **diisolasi secara fisik maupun pool koneksi**:

- **Konfigurasi Terpisah (`crates/db/src/oss/radius.rs`)**:
  - `RADIUS_DATABASE_URL`: koneksi utama (write) ke database FreeRADIUS.
  - `RADIUS_READ_DATABASE_URL` (opsional): read replica untuk query `radacct`/diagnostik; otomatis fallback ke `RADIUS_DATABASE_URL` bila tidak diset.
  - `RADIUS_DATABASE_MAX_CONNECTIONS`: batas pool khusus RADIUS (default `10`).
- **Migrasi Terisolasi**:
  - Migrasi tabel FreeRADIUS (`radcheck`, `radreply`, `radusergroup`, `radacct`, dll.) berada di `crates/db/radius_migrations/` dan dijalankan terpisah melalui `RADIUS_MIGRATOR`, bukan digabung ke `crates/db/migrations/`.
- **Sinkronisasi & CoA**:
  - Perubahan status langganan/isolir dari BSS diproses `network-worker` untuk menyinkronkan profil kecepatan/isolir ke tabel FreeRADIUS dan mengirim paket RADIUS CoA/Disconnect ke NAS/BRAS melalui `coa_client.rs`.

---

## 5. Kontrak API Code-First (OpenAPI 3.1 & TypeScript Codegen)

Untuk mencegah *schema drift* antara struct serde Rust dan tipe TypeScript frontend:

1. **Source of Truth di Rust (`bins/api-server/src/openapi.rs`)**:
   - Struct request/response diberi `#[derive(utoipa::ToSchema)]` dan handler diberi `#[utoipa::path(...)]`.
   - `ApiDoc` menghasilkan spesifikasi **OpenAPI 3.1.0** lengkap dengan `BearerAuth`, `ApiKeyAuth`, dan definisi `webhooks` (`customer.activated`, `invoice.paid`), yang disajikan langsung pada `GET /api/public/v1/openapi.json`.
2. **Pipeline Codegen Frontend (`web/`)**:
   - `just openapi-sync` menjalankan binary `export_openapi` (tanpa memerlukan DB/NATS aktif) untuk menulis `web/openapi.json`, lalu menjalankan `npm run generate:api` (`openapi-typescript`) untuk menghasilkan `web/src/api/schema.d.ts`.
   - `web/src/api/client.ts` mengekspor tipe dari `components['schemas']` hasil codegen tersebut.
3. **Pencegahan Drift di CI**:
   - `rust-ci` memverifikasi bahwa `web/openapi.json` identik dengan output `utoipa` melalui unit test `openapi::tests::web_openapi_json_is_in_sync_with_utoipa`.
   - `web-ci` menjalankan `npm run check:api` untuk memastikan `web/src/api/schema.d.ts` selalu sinkron dengan `web/openapi.json`.

---

## 6. Panduan Menambah Modul / Fitur Baru

Ikuti urutan berikut saat menambahkan kapabilitas baru ke workspace:

1. **Domain Murni (`crates/core/src/<context>/`)**:
   - Definisikan tipe domain, aturan validasi, dan pure unit test.
   - Gunakan `rust_decimal::Decimal` untuk seluruh nilai uang/kuantitas/stok; hindari `f32`/`f64`.
2. **Persistensi & Migrasi (`crates/db/`)**:
   - Tambahkan migrasi SQL bernomor urut di `crates/db/migrations/` (atau `crates/db/radius_migrations/` jika khusus FreeRADIUS).
   - Implementasikan repository di `crates/db/src/<context>/` dan tulis *integration test* terhadap PostgreSQL riil (dilarang memakai `#[ignore]`).
   - Perbarui cache compile-time SQLx offline dengan `just sqlx-prepare`.
3. **API Handler & OpenAPI (`bins/api-server/src/`)**:
   - Tambahkan router modular di `bins/api-server/src/<modul>.rs` dan daftarkan di `build_router()` (`lib.rs`).
   - Pasang `require_permission(..., "<resource>:<action>")` pada setiap route terproteksi dan catat mutasi penting ke `audit_logs` serta `outbox_events` dalam transaksi yang sama.
   - Tambahkan `#[derive(ToSchema)]` dan `#[utoipa::path(...)]`, lalu daftarkan pada `ApiDoc` di `src/openapi.rs`.
4. **Sinkronisasi Kontrak & Frontend (`web/`)**:
   - Jalankan `just openapi-sync` untuk memperbarui `web/openapi.json` dan `web/src/api/schema.d.ts`.
   - Buat/perbarui modul domain di `web/src/features/<domain>/` (`types.ts`, `api.ts`, sub-komponen) dan jaga file halaman di `web/src/pages/` tetap ramping.
   - Tambahkan test Vitest + Testing Library di `web/src/__tests__/`.
5. **Gerbang Verifikasi Penuh**:
   - Jalankan `just verify` sebelum membuka PR (mencakup `fmt-check`, `clippy -D warnings`, `cargo audit`, guardrail `#[ignore]` & `float-money`, `SQLX_OFFLINE=true cargo check`, seluruh test Rust, serta Biome lint/format, `check:api`, `typecheck`, Vitest, dan Vite build).
