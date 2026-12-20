# Telcore E2E Playwright Tests

Suite ini menguji 3 alur kritis secara end-to-end melawan `api-server` + PostgreSQL riil:

1. `auth-rbac.spec.ts` — Login & verifikasi RBAC (Admin vs Auditor read-only).
2. `order-to-cash.spec.ts` — Siklus Pelanggan -> Langganan -> Invoice -> Payment.
3. `customer-portal.spec.ts` — Login & tampilan Portal Pelanggan (overview, invoice, tiket).

## Prasyarat Menjalankan Secara Lokal
1. Jalankan PostgreSQL & migrasi serta `api-server` (`http://127.0.0.1:8080`).
2. Jalankan frontend (`npm run preview -- --port 4173` atau Vite dev server).
3. Ekspor kredensial uji:
   - `E2E_BASE_URL` (default: `http://127.0.0.1:4173`)
   - `E2E_ADMIN_USER` & `E2E_ADMIN_PASSWORD`
   - `E2E_AUDITOR_USER` & `E2E_AUDITOR_PASSWORD`
   - `E2E_PORTAL_USER` & `E2E_PORTAL_PASSWORD`
4. Install browser sekali: `npx playwright install chromium`
5. Jalankan: `just test-e2e`
