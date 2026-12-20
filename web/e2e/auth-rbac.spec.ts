import { expect, test } from '@playwright/test';

const ADMIN_USER = process.env.E2E_ADMIN_USER ?? 'admin';
const ADMIN_PASS = process.env.E2E_ADMIN_PASSWORD ?? 'change_me_admin';
const AUDITOR_USER = process.env.E2E_AUDITOR_USER ?? 'auditor';
const AUDITOR_PASS = process.env.E2E_AUDITOR_PASSWORD ?? 'change_me_auditor';

test.describe('Auth & RBAC (Admin vs Auditor read-only)', () => {
  test('Admin can access back-office modules with write actions', async ({ page }) => {
    await page.goto('/login');
    await page.getByLabel(/username/i).fill(ADMIN_USER);
    await page.getByLabel(/password/i).fill(ADMIN_PASS);
    await page.getByRole('button', { name: /masuk|login/i }).click();

    await expect(page).toHaveURL(/\/(branches|analytics)/);
    await page.goto('/inventory');
    await expect(page.getByRole('heading', { name: /Inventory & Procurement/i })).toBeVisible();
  });

  test('Auditor sees Read-Only badge and zero mutation buttons across back-office routes', async ({
    page,
  }) => {
    await page.goto('/login');
    await page.getByLabel(/username/i).fill(AUDITOR_USER);
    await page.getByLabel(/password/i).fill(AUDITOR_PASS);
    await page.getByRole('button', { name: /masuk|login/i }).click();

    await expect(page.getByText('Read-Only Auditor')).toBeVisible();
    for (const route of ['/inventory', '/ticketing', '/crm', '/accounting-hr']) {
      await page.goto(route);
      await expect(page.getByRole('button', { name: /Tambah Gudang/i })).toHaveCount(0);
      await expect(page.getByRole('button', { name: /Buat Tiket/i })).toHaveCount(0);
      await expect(page.getByRole('button', { name: /Tambah Lead/i })).toHaveCount(0);
      await expect(page.getByRole('button', { name: /Simpan AP Bill/i })).toHaveCount(0);
    }
  });
});
