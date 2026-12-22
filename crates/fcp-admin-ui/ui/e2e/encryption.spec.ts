// System › Encryption (docs/KEY_MANAGEMENT.md K4). The admin under test runs
// on a local master key with a recovery key (crates/fcp-admin/tests/ui.rs).
// A platform administrator sees the provider, the KEK and the recovery key,
// the ring with its recovery copies, and the admin's own KEK check. They
// rotate, re-encrypt and rewrap, each confirmed, and read each answer. A
// tenant administrator has no such page.
import { test, expect, admin, tenantAdmin, signIn, settled } from './fixtures'

test.afterEach(async ({ troubles }) => {
  expect(troubles, JSON.stringify(troubles, null, 2)).toEqual([])
})

const withServices = !!process.env.FCP_UI_SERVICES

test('a platform administrator reads the key ring, rotates, re-encrypts and rewraps', async ({ page, api }) => {
  const before = await (await api.get('/api/v1/system/encryption')).json()
  expect(before.provider).toBe('local')
  await signIn(page, admin())
  await settled(page)
  await page.getByRole('navigation', { name: 'Main navigation' }).getByRole('link', { name: 'Encryption', exact: true }).click()
  await expect(page).toHaveURL(/\/admin\/encryption$/)
  await settled(page)
  await expect(page.getByRole('heading', { name: 'Encryption', exact: true })).toBeVisible()

  // What seals the secrets, and the way back without it.
  await expect(page.getByText('Local master key')).toBeVisible()
  await expect(page.getByText(before.kek_id, { exact: true }).first()).toBeVisible()
  await expect(page.getByText(/^age1/)).toBeVisible()
  const active = page.getByTestId(`key-${before.active_key_id}`)
  await expect(active).toContainText('Active')
  await expect(active).toContainText('Yes')
  expect(before.sealed_columns.length).toBeGreaterThan(0)
  await expect(page.getByText(before.sealed_columns[0], { exact: true })).toBeVisible()

  // The admin's own KEK check, once its beacon has run one.
  if (withServices) {
    await expect(async () => {
      await page.getByRole('button', { name: 'Refresh' }).click()
      await expect(page.getByRole('row').filter({ hasText: 'ui-admin' })).toContainText('Answers', { timeout: 2_000 })
    }).toPass({ timeout: 60_000 })
  }

  // Rotate: confirmed, then a new active key, recoverable at once.
  const dialog = page.getByRole('dialog')
  await page.getByRole('button', { name: 'Rotate', exact: true }).click()
  await expect(dialog.getByRole('heading', { name: 'Rotate the data encryption key' })).toBeVisible()
  await dialog.getByRole('button', { name: 'Cancel' }).click()
  await expect(dialog).toHaveCount(0)
  expect((await (await api.get('/api/v1/system/encryption')).json()).active_key_id).toBe(before.active_key_id)
  await page.getByRole('button', { name: 'Rotate', exact: true }).click()
  await dialog.getByRole('button', { name: 'Rotate', exact: true }).click()
  await expect(dialog).toHaveCount(0)
  const rotated = await (await api.get('/api/v1/system/encryption')).json()
  expect(rotated.active_key_id).not.toBe(before.active_key_id)
  await expect(page.getByText(`The active key is now ${rotated.active_key_id}`)).toBeVisible()
  const fresh = page.getByTestId(`key-${rotated.active_key_id}`)
  await expect(fresh).toContainText('Active')
  await expect(fresh).toContainText('Yes')
  await expect(page.getByTestId(`key-${before.active_key_id}`)).not.toContainText('Active')

  // Re-encrypt: every sealed value onto the new key.
  await page.getByRole('button', { name: 'Re-encrypt', exact: true }).click()
  await dialog.getByRole('button', { name: 'Re-encrypt', exact: true }).click()
  await expect(page.getByText(/^Re-encrypted \d+ values; \d+ were already current\.$/)).toBeVisible()

  // Rewrap with no previous KEK set: nothing to move, nothing unreadable.
  await page.getByRole('button', { name: 'Dismiss' }).click()
  await page.getByRole('button', { name: 'Rewrap', exact: true }).click()
  await dialog.getByRole('button', { name: 'Rewrap', exact: true }).click()
  await expect(page.getByTestId('rewrap-outcome')).toHaveText(
    `Rewrapped 0; ${rotated.keys.length} already under this KEK.`,
  )
  await expect(page.getByTestId('keys-waiting')).toHaveCount(0)
})

test('a tenant administrator has no Encryption page', async ({ page }) => {
  await signIn(page, tenantAdmin())
  await settled(page)
  const nav = page.getByRole('navigation', { name: 'Main navigation' })
  await expect(nav.getByRole('link', { name: 'Storage' })).toBeVisible()
  await expect(nav.getByRole('link', { name: 'Encryption', exact: true })).toHaveCount(0)
  await page.goto('/admin/encryption')
  await settled(page)
  // The layout says so for every page a role may not read (D7a).
  await expect(page.getByText('You do not have access to this page.')).toBeVisible()
})
