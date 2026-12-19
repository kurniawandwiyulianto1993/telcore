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

# Jalankan pure unit tests (cepat, tanpa DB/NATS)
test-unit:
    cargo test --workspace --lib

# Jalankan seluruh Rust tests (unit + integration)
test:
    cargo test --workspace

# Jalankan frontend tests jika folder web/ sudah ada
test-web:
    if [ -f web/package.json ]; then (cd web && npm test -- --run); else echo "web/ belum diinisialisasi, dilewati."; fi

# Guardrail: tolak #[ignore] baru pada test Rust
check-no-ignored-tests:
    @if grep -rn --include="*.rs" -E '#\[ignore(\(|\])' crates bins 2>/dev/null; then         echo "ERROR: Ditemukan #[ignore] pada test. Jangan melewati test yang gagal.";         exit 1;     fi

# Guardrail: tolak f32/f64 pada modul billing & accounting
check-no-float-money:
    @if grep -rn --include="*.rs" -E '\b(f32|f64)\b' crates/core/src/billing crates/core/src/accounting 2>/dev/null; then         echo "ERROR: Ditemukan f32/f64 di modul billing/accounting. Gunakan rust_decimal::Decimal.";         exit 1;     fi

# Gerbang verifikasi penuh (wajib hijau sebelum PR / selesai issue)
verify: fmt-check lint check-no-ignored-tests check-no-float-money test test-web
    @echo "ALL CHECKS PASSED"
