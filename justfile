# Telcore developer & AI agent task runner
set shell := ["bash", "-euo", "pipefail", "-c"]

# Tampilkan daftar perintah
default:
    @just --list

# Jalankan layanan lokal (PostgreSQL & NATS JetStream)
up:
    docker compose up -d

# Hentikan layanan lokal
down:
    docker compose down

# Cek formatting Rust
fmt-check:
    cargo fmt --all -- --check

# Format kode Rust
fmt:
    cargo fmt --all

# Jalankan Clippy ketat (zero warnings)
lint:
    cargo clippy --workspace --all-targets -- -D warnings

# Audit kerentanan dependensi Rust (RustSec)
audit:
    cargo audit

# Audit lisensi, advisory, bans, dan sumber crate (cargo-deny)
deny:
    cargo deny check

# Verifikasi kompilasi SQLx offline tanpa koneksi PostgreSQL
check-sqlx-offline:
    SQLX_OFFLINE=true cargo check --workspace --all-targets

# Generate ulang metadata offline SQLx (.sqlx/) menggunakan PostgreSQL aktif
sqlx-prepare:
    cargo sqlx prepare --workspace -- --all-targets

# Jalankan pure unit tests (cepat, tanpa DB/NATS).
# Seluruh test di crates/db adalah #[sqlx::test] berbasis PostgreSQL dan dijalankan via `just test`.
test-unit:
    cargo test --lib -p telcore-core -p telcore-events -p api-server -p billing-worker -p network-worker

# Jalankan seluruh Rust tests (unit + integration)
test:
    cargo test --workspace

# Ekspor spesifikasi OpenAPI 3.1 dari Rust (utoipa) & regenerate tipe TypeScript web/
openapi-sync:
    SQLX_OFFLINE=true cargo run --quiet -p api-server --bin export_openapi > web/openapi.json
    cd web && npm run generate:api

# Jalankan frontend quality gates (OpenAPI sync, Biome lint/format, TypeScript, Vitest, Vite build)
test-web:
    if [ -f web/package.json ]; then (cd web && npm run check:api && npm run lint && npm run format:check && npm run typecheck && npm test -- --run && npm run build); else echo "web/ belum diinisialisasi, dilewati."; fi

# Guardrail: tolak #[ignore] baru pada test Rust
check-no-ignored-tests:
    @if grep -rn --include="*.rs" -E '#\[ignore(\(|\])' crates bins 2>/dev/null; then \
        echo "ERROR: Ditemukan #[ignore] pada test. Jangan melewati test yang gagal."; \
        exit 1; \
    fi

# Guardrail: tolak f32/f64 pada seluruh modul uang/stok di crates/core & crates/db
# Pengecualian eksplisit hanya untuk file koordinat GPS/Haversine non-moneter.
check-no-float-money:
    @if grep -rn --include="*.rs" \
        --exclude="crm_pipeline.rs" \
        --exclude="work_orders.rs" \
        --exclude="dispatch_offline.rs" \
        -E '\b(f32|f64)\b' crates/core/src crates/db/src 2>/dev/null; then \
        echo "ERROR: Ditemukan f32/f64 di crates/core/src atau crates/db/src. Gunakan rust_decimal::Decimal untuk nilai moneter/stok."; \
        exit 1; \
    fi

# Jalankan E2E browser tests menggunakan Playwright melawan api-server + PostgreSQL riil
test-e2e:
    cd web && npm run test:e2e

# Gerbang verifikasi penuh (wajib hijau sebelum PR / selesai issue)
verify: fmt-check lint audit deny check-no-ignored-tests check-no-float-money check-sqlx-offline test test-web
    @echo "ALL CHECKS PASSED"
