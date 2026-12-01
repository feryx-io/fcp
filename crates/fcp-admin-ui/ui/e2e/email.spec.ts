// System › Email (docs/VOICEMAIL_PIN_AND_EMAIL.md §2.5–2.6, E1–E2): a
// platform administrator keeps the platform's relay, its password never
// shown, tries one that is not there and sees the attempt in Sent mail; a
// tenant administrator sets the tenant's own relay and goes back to the
// platform's. Both are removed at the end.
import { test, expect, admin, tenantAdmin, signIn, settled } from './fixtures'

test.afterEach(async ({ troubles }) => {
  expect(troubles, JSON.stringify(troubles, null, 2)).toEqual([])
})

test('a platform administrator keeps the platform relay', async ({ page, api }) => {
  await signIn(page, admin())
  await settled(page)
  await page.getByRole('navigation', { name: 'Main navigation' }).getByRole('link', { name: 'Email', exact: true }).click()
  await expect(page).toHaveURL(/\/admin\/email$/)
  await settled(page)
  await expect(page.getByRole('heading', { name: 'Email', exact: true })).toBeVisible()

  await page.locator('#platform-relay-host').fill('127.0.0.1')
  await page.locator('#platform-relay-port').fill('1')
  await page.locator('#platform-relay-username').fill('mailer')
  await page.locator('#platform-relay-password').fill('e2e-relay-secret')
  await page.locator('#platform-relay-from').fill('phones@example.com')
  await page.locator('#platform-relay-from-name').fill('Example Phones')
  await page.getByRole('button', { name: 'Save relay' }).first().click()
  await expect(page.getByRole('status').filter({ hasText: 'Saved.' })).toBeVisible()

  const saved = await (await api.get('/api/v1/system/email/relay')).json()
  expect(saved.relay.host).toBe('127.0.0.1')
  expect(saved.relay.has_password).toBe(true)
  expect(JSON.stringify(saved)).not.toContain('e2e-relay-secret')
  await expect(page.locator('#platform-relay-password')).toHaveAttribute('placeholder', /Kept/)

  // Nothing listens on port 1: the test says it was not sent, and why.
  await page.locator('#platform-relay-test-to').fill('ops@example.com')
  await page.getByRole('button', { name: 'Send test email' }).first().click()
  await expect(page.getByRole('status').filter({ hasText: 'Not sent:' })).toBeVisible({ timeout: 30_000 })

  // Kept in Sent mail, failed, with why; the failures alone when asked.
  const sent = page.getByRole('table', { name: 'Sent mail' })
  await expect(sent.getByRole('row').filter({ hasText: 'ops@example.com' }).first()).toContainText('Failed')
  await page.getByRole('combobox', { name: 'Status' }).click()
  await page.getByRole('option', { name: 'Failed' }).click()
  await settled(page)
  await expect(sent.getByRole('row').nth(1)).toContainText('Failed')
  const listed = await (await api.get('/api/v1/system/email/deliveries?status=failed&kind=test')).json()
  expect(listed.total).toBeGreaterThan(0)

  await page.getByRole('button', { name: 'Remove' }).click()
  await expect(page.getByText('Not set', { exact: true })).toBeVisible()
  const gone = await (await api.get('/api/v1/system/email/relay')).json()
  expect(gone.relay).toBeNull()
})

test("a tenant administrator sets the tenant's own relay", async ({ page, api }) => {
  await signIn(page, tenantAdmin())
  await settled(page)
  await page.getByRole('navigation', { name: 'Main navigation' }).getByRole('link', { name: 'Email', exact: true }).click()
  await settled(page)
  // The platform's card is a platform administrator's.
  await expect(page.getByText('Platform relay')).toHaveCount(0)
  await page.getByRole('button', { name: 'Use our own relay' }).click()
  await page.locator('#tenant-relay-host').fill('smtp.example.org')
  await page.locator('#tenant-relay-from').fill('voicemail@example.org')
  await page.getByRole('button', { name: 'Save relay' }).click()
  await expect(page.getByRole('status').filter({ hasText: 'Saved.' })).toBeVisible()
  await expect(page.getByText("Platform's relay")).toHaveCount(0)

  await page.getByRole('button', { name: "Use the platform's" }).click()
  await settled(page)
  await expect(page.getByRole('button', { name: 'Use our own relay' })).toBeVisible()
  const back = await (await api.get('/api/v1/email/relay')).json()
  expect(back.relay).toBeNull()
})
