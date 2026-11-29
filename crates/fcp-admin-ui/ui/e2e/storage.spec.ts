// System › Storage (docs/STORAGE_MONITORING.md T4): a platform
// administrator sees the admin's own disk (it measures where it writes), the
// database's size and largest tables, and sets the levels back as they
// were; the dashboard shows the fullest disk. A tenant administrator sees
// their own storage by kind.
import { test, expect, admin, tenantAdmin, signIn, settled } from './fixtures'

test.afterEach(async ({ troubles }) => {
  expect(troubles, JSON.stringify(troubles, null, 2)).toEqual([])
})

test('a platform administrator sees disks, the database and the levels', async ({ page, api }) => {
  const before = await (await api.get('/api/v1/system/storage/levels')).json()
  await signIn(page, admin())
  await settled(page)
  await expect(page.getByRole('link', { name: /Storage .*% used/ })).toBeVisible({ timeout: 20_000 })
  const nav = page.getByRole('navigation', { name: 'Main navigation' })
  await nav.getByRole('link', { name: 'Storage' }).click()
  await expect(page).toHaveURL(/\/admin\/storage$/)
  await settled(page)
  await expect(page.getByRole('heading', { name: 'Storage' })).toBeVisible()

  // The admin's own disk, named by what it writes there.
  const disk = page.getByTestId('disk').first()
  await expect(disk).toContainText('% ')
  await expect(page.getByTestId('disk').filter({ hasText: 'prompts_dir' }).first()).toBeVisible()

  // The database and its tables.
  await expect(page.getByText(/as of/)).toBeVisible()
  await expect(page.getByRole('cell', { name: 'users', exact: true })).toBeVisible()

  // The levels: changed, saved, put back.
  await page.getByLabel('Warning at % used').fill('75')
  await page.getByRole('button', { name: 'Save levels' }).click()
  await expect(page.getByText('Saved.')).toBeVisible()
  const saved = await (await api.get('/api/v1/system/storage/levels')).json()
  expect(saved.warning_percent).toBe(75)
  const back = await api.put('/api/v1/system/storage/levels', { data: before })
  expect(back.status()).toBe(200)
})

test('a tenant administrator sees their own storage', async ({ page }) => {
  await signIn(page, tenantAdmin())
  await settled(page)
  await page.goto('/admin/storage')
  await settled(page)
  await expect(page.getByRole('heading', { name: 'Your storage' })).toBeVisible()
  await expect(page.getByRole('cell', { name: 'Call recordings' })).toBeVisible()
  await expect(page.getByText('Disks')).toHaveCount(0)
})
