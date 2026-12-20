import { expect, test } from '@playwright/test';

const PORTAL_USER = process.env.E2E_PORTAL_USER ?? 'portal_customer';
const PORTAL_PASS = process.env.E2E_PORTAL_PASSWORD ?? 'change_me_portal';

test.describe('Customer Self-Service Portal PWA', () => {
  test('logs in as customer and views isolated portal overview', async ({ page }) => {
    await page.goto('/login');
    await page.getByLabel(/username/i).fill(PORTAL_USER);
    await page.getByLabel(/password/i).fill(PORTAL_PASS);
    await page.getByRole('button', { name: /masuk|login/i }).click();

    await expect(page).toHaveURL(/\/portal/);
    await expect(page.getByRole('heading', { name: /Portal Pelanggan/i })).toBeVisible();
  });
});
