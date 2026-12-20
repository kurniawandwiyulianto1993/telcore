import { expect, test } from '@playwright/test';

const ADMIN_USER = process.env.E2E_ADMIN_USER ?? 'admin';
const ADMIN_PASS = process.env.E2E_ADMIN_PASSWORD ?? 'change_me_admin';

test.describe('Order-to-Cash: Customer -> Subscription -> Invoice -> Payment', () => {
  test('navigates the full BSS billing workflow against real api-server', async ({ page }) => {
    await page.goto('/login');
    await page.getByLabel(/username/i).fill(ADMIN_USER);
    await page.getByLabel(/password/i).fill(ADMIN_PASS);
    await page.getByRole('button', { name: /masuk|login/i }).click();

    await page.goto('/customers');
    await expect(page.getByRole('heading', { name: /Pelanggan/i })).toBeVisible();

    await page.goto('/billing');
    await expect(page.getByRole('heading', { name: /Billing|Invoice/i })).toBeVisible();

    await page.goto('/payments');
    await expect(page.getByRole('heading', { name: /Pembayaran/i })).toBeVisible();

    await page.goto('/ar-aging');
    await expect(page.getByRole('heading', { name: /AR Aging|Jurnal/i })).toBeVisible();
  });
});
