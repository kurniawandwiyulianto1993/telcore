# CLAUDE.md

Baca dan patuhi seluruh aturan teknis serta kontrak TDD pada **[AGENTS.md](AGENTS.md)** sebelum menulis atau mengubah kode apa pun di repositori ini.

## Ringkasan Cepat
- **Sumber spesifikasi**: `docs/PRD.md` dan GitHub Issues `#1`–`#31`.
- **Wajib TDD 2-Commit**: tulis test gagal dulu (`test: ...`), buktikan merah, lalu implementasi (`feat: ...`).
- **Dilarang**: melemahkan assertion test, memakai `#[ignore]`, memakai `f32`/`f64` untuk uang/pajak, atau me-mock DB pada test transaksi SQL.
- **Gerbang verifikasi wajib sebelum selesai**: jalankan `just verify`.
