## Ringkasan
Closes #<nomor-issue>

<!-- Jelaskan secara singkat perubahan yang diimplementasikan sesuai PRD & Acceptance Criteria -->

## Bukti Siklus TDD (Wajib)
- [ ] **RED**: Test ditulis lebih dulu dan terbukti gagal sebelum implementasi (commit `test: ...`)
- [ ] **GREEN**: Implementasi minimum membuat seluruh test hijau (commit `feat:` / `fix:`)
- [ ] **REFACTOR**: Kode dirapikan tanpa mengubah/melemahkan assertion test

## Verifikasi & Guardrails
- [ ] `just verify` lulus penuh (`fmt-check`, `lint`, `check-no-ignored-tests`, `check-no-float-money`, `test`, `test-web`)
- [ ] Tidak ada `f32`/`f64` pada kalkulasi moneter atau pajak (menggunakan `rust_decimal::Decimal`)
- [ ] Operasi mutasi/webhook/provisioning memiliki `idempotency_key` & teruji
- [ ] Tidak ada kredensial/secret plaintext di database maupun log `tracing`
