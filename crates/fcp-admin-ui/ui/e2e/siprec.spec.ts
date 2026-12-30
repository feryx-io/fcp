// A tenant's own recording servers (docs/SIPREC.md §2.3, §4.5): its
// administrator makes one with a digest account, sees it listed with its
// account but never its password, sees its state before any node has
// probed it, tests it, and sees the calls' sessions — each step checked
// through the API.
import { test, expect, tenantAdmin, signIn, settled } from './fixtures'

test.afterEach(async ({ troubles }) => {
  expect(troubles, JSON.stringify(troubles, null, 2)).toEqual([])
})

test('a tenant makes its own recording server, with an account, and tests it', async ({ page, api, troubles }) => {
  await signIn(page, tenantAdmin())
  await settled(page)
  const nav = page.getByRole('navigation', { name: 'Main navigation' })
  await nav.getByRole('link', { name: 'Recording Servers' }).click()
  await expect(page).toHaveURL(/\/admin\/recording-servers$/)
  await settled(page)
  await expect(page.getByRole('heading', { name: 'Recording Servers', exact: true })).toBeVisible()
  // Only the platform's page has rules or the offered switch.
  await expect(page.getByText('Selective recording rules')).toHaveCount(0)
  await expect(page.getByText('Recent sessions')).toBeVisible()

  const name = `ours-${Date.now().toString(36)}`
  await page.getByRole('button', { name: 'New Server' }).click()
  const dialog = page.getByRole('dialog')
  await expect(dialog.locator('#srs-offered')).toHaveCount(0)
  await dialog.locator('#srs-name').fill(name)
  await dialog.locator('#srs-uri').fill('sip:recorder.invalid')
  await dialog.locator('#srs-username').fill('fcp')
  await dialog.locator('#srs-password').fill('s3cret-pw')
  await dialog.getByRole('button', { name: 'Save' }).click()
  await expect(dialog).toBeHidden()
  await settled(page)

  const listed = await (await api.get('/api/v1/siprec/servers?limit=500')).json()
  const made = listed.data.find((s: { name: string }) => s.name === name)
  expect(made).toMatchObject({ uri: 'sip:recorder.invalid', username: 'fcp', has_password: true, offered: false })
  expect(JSON.stringify(listed)).not.toContain('s3cret-pw')

  const row = page.getByRole('row').filter({ hasText: name })
  await expect(row).toContainText('account fcp')
  await expect(page.getByTestId(`srs-state-${name}`)).toHaveText('not checked')

  // Editing without typing the password keeps it.
  await row.getByRole('button', { name: `Edit server ${name}` }).click()
  await expect(dialog.locator('#srs-password')).toHaveValue('')
  await dialog.locator('#srs-priority').fill('4')
  await dialog.getByRole('button', { name: 'Save' }).click()
  await expect(dialog).toBeHidden()
  await expect
    .poll(async () => (await (await api.get(`/api/v1/siprec/servers/${made.id}`)).json()).priority)
    .toBe(4)
  const kept = await (await api.get(`/api/v1/siprec/servers/${made.id}`)).json()
  expect(kept.has_password).toBe(true)

  // A test asks a call manager; this admin has none, and the row says so.
  await row.getByRole('button', { name: `Test server ${name}` }).click()
  await expect(page.getByTestId(`srs-tested-${name}`)).toContainText(/call manager/i)
  for (let i = troubles.length - 1; i >= 0; i--) {
    if (troubles[i].what.includes('/test answered 503') || troubles[i].what.includes('503')) troubles.splice(i, 1)
  }

  // The sessions are its tenant's: none here.
  await expect(page.getByText('No sessions yet.')).toBeVisible()

  page.once('dialog', (d) => void d.accept())
  await row.getByRole('button', { name: `Delete server ${name}` }).click()
  await expect.poll(async () => (await api.get(`/api/v1/siprec/servers/${made.id}`)).status()).toBe(404)
})
