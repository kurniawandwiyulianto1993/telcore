# AGENTS.md — Telcore Engineering & TDD Contract

Dokumen ini adalah kontrak wajib bagi setiap AI coding agent dan kontributor yang bekerja di repositori **Telcore** (`wardix/telcore`).

## 1. Sumber Kebenaran & Urutan Kerja
- Spesifikasi produk: `docs/PRD.md`.
- Roadmap implementasi: GitHub Issues `#1`–`#31` (urutan topologis ketat; jangan melompati prasyarat *Depends on*).
- Aturan kerja: **1 GitHub Issue = 1 branch (`feat/issue-<N>-<slug>`) = 1 Pull Request**.

## 2. Arsitektur Target
- **Backend (Rust Cargo Workspace)**:
  - `crates/core`: Pure domain logic (state machines, prorata, pajak, SLA timer, accounting invariants) — **bebas I/O**.
  - `crates/db`: SQLx PostgreSQL repositories, migrations, compile-time checked queries (`sqlx::query!`/`query_as!`/`query_scalar!`; query runtime wajib disertai komentar alasan tertulis jika query memang dinamis).
  - `crates/events`: Domain event schemas, Transactional Outbox, NATS JetStream publisher/consumer.
  - `bins/api-server`: Axum HTTP API, auth/RBAC middleware, `/healthz`, `/metrics`.
  - `bins/billing-worker`: Batch billing, PDF/notification dispatch, dunning engine.
  - `bins/network-worker`: Binary terisolasi untuk *management VLAN* (FreeRADIUS sync, RADIUS CoA / Disconnect RFC 5176, OLT adapters).
- **Frontend (`web/`)**: Vite + React SPA (termasuk Mobile PWA untuk teknisi lapangan).

## 3. Aturan Wajib TDD (Red → Green → Refactor)

Setiap pekerjaan fitur atau perbaikan bug **wajib** mengikuti siklus berikut tanpa pengecualian:

### Tahap 1 — RED (Tulis Test Terlebih Dahulu)
1. Baca issue target dan seluruh *Acceptance Criteria*-nya.
2. Tulis unit test dan/atau integration test yang memetakan 1-ke-1 ke setiap kriteria penerimaan.
3. Jalankan test (`cargo test ...` atau `just test`) dan **verifikasi test gagal dengan alasan yang tepat** (*assertion failure* atau perilaku belum terimplementasi, bukan sekadar typo).
4. Commit test lebih dulu dengan prefix `test: <ringkasan> (#<N>)`.

### Tahap 2 — GREEN (Implementasi Minimum)
1. Tulis implementasi paling bersih dan sederhana untuk membuat seluruh test hijau.
2. Jalankan seluruh suite relevan hingga 100% lulus.
3. Commit implementasi dengan prefix `feat: <ringkasan> (#<N>)` (atau `fix:`).

### Tahap 3 — REFACTOR & VERIFY
1. Rapikan duplikasi, penamaan, dan error handling tanpa mengubah perilaku test.
2. Jalankan **`just verify`** sebelum membuka atau memperbarui PR.

### Larangan Keras (Anti-Reward-Hacking)
- **DILARANG** menghapus, melemahkan, atau mengubah assertion test yang sudah ditulis di tahap RED hanya demi membuat build hijau (kecuali ada perubahan spesifikasi eksplisit dari maintainer).
- **DILARANG** menambahkan `#[ignore]` pada test untuk melewati kegagalan.
- **DILARANG** me-mock PostgreSQL atau NATS JetStream untuk menguji transaksi SQL, constraint unik, outbox atomik, atau idempotency webhook—gunakan database & NATS nyata.

## 4. Strategi Pengujian per Lapisan
- **Pure Domain Unit Tests (`crates/core`)**:
  - Wajib 100% deterministik tanpa I/O (injeksi clock/tanggal secara eksplisit).
  - Wajib menguji edge cases: tahun kabisat/bulan 28–31 hari untuk prorata, pembulatan PPN/DPP, seluruh transisi legal & ilegal *Subscription/CPE State Machine*, kalender jam kerja & *SLA Pause*, serta keseimbangan jurnal (`SUM(debit) == SUM(credit)`).
- **Integration Tests (`#[sqlx::test]` + NATS JetStream)**:
  - Gunakan `#[sqlx::test]` agar setiap test memakai database terisolasi dengan migrasi terbaru.
  - Uji rollback atomik Transactional Outbox, pencegahan alokasi ganda (IPAM & port ODP), idempotency webhook & billing run, serta sifat *append-only* pada `audit_logs`.
- **Frontend Tests (`web/` — Vitest + Testing Library)**:
  - Uji alur pengguna, validasi form, state loading/error, dan pembatasan kontrol UI berbasis permission RBAC (misal peran Auditor strictly read-only).

## 5. Domain Invariants Telcore (Tidak Boleh Dilanggar)
1. **Aritmetika Moneter Eksak**: Semua nominal uang, diskon, denda, dan pajak **wajib** memakai `rust_decimal::Decimal` dan PostgreSQL `NUMERIC(18,4)`. **Dilarang keras** menggunakan `f32` atau `f64` untuk kalkulasi finansial.
2. **Idempotency**: Semua operasi penerbitan invoice, mutasi saldo/deposit, webhook pembayaran, dan eksekusi perintah jaringan wajib memiliki `idempotency_key`.
3. **Immutability**: Invoice terbit tidak boleh di-`UPDATE`/`DELETE` nominalnya (koreksi wajib via Credit/Debit Note). `audit_logs` bersifat *append-only*.
4. **Keamanan Secret & Log**: Kredensial (RADIUS, BRAS/OLT, payment gateway) wajib terenkripsi AES-256-GCM di DB dan tidak boleh pernah muncul di `Debug`, `Display`, maupun log `tracing`.
5. **Isolasi Kegagalan AAA**: Kegagalan `api-server` atau `billing-worker` tidak boleh memutus autentikasi/sesi PPPoE aktif di FreeRADIUS/BRAS.
6. **Observability**: Gunakan `tracing` JSON terstruktur dengan korelasi `trace_id` / `request_id`.

## 6. Perintah Verifikasi Baku
Sebelum menyatakan tugas selesai, jalankan:
```bash
just verify
```
Perintah tersebut memvalidasi formatting, Clippy (`-D warnings`), larangan `#[ignore]` & float pada modul finansial, serta seluruh unit & integration tests.
