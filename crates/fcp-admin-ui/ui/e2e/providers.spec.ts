// Cloud PSTN providers (docs/CLOUD_PSTN_PROVIDERS.md, P5), against the
// stand-in Twilio and Telnyx crates/fcp-admin/tests/ui.rs starts: a platform
// administrator adds the platform's Twilio account, connects it, offers it
// to the default tenant and imports the number it holds; in that tenant,
// buys a number with its price, releases it with the number typed back and
// detaches the imported one. A tenant administrator adds a Telnyx account
// of its own and removes it again.
import { test, expect, admin, tenantAdmin, signIn, settled, pickTenant, DEFAULT_TENANT } from './fixtures'

test.afterEach(async ({ troubles }) => {
  expect(troubles, JSON.stringify(troubles, null, 2)).toEqual([])
})

const twilio = () => {
  const [sid, token] = (process.env.FCP_UI_TWILIO ?? '').split(':')
  const [keySid, keySecret] = (process.env.FCP_UI_TWILIO_KEY ?? '').split(':')
  return { sid, token, keySid, keySecret }
}

async function openProviders(page: import('@playwright/test').Page) {
  await page.getByRole('navigation', { name: 'Main navigation' }).getByRole('link', { name: 'Providers', exact: true }).click()
  await expect(page).toHaveURL(/\/admin\/providers$/)
  await settled(page)
}

test("a platform administrator connects Twilio, offers it, and a tenant's numbers come and go", async ({ page, api }) => {
  page.on('dialog', (d) => d.accept())
  const tenant = await (await api.get(`/api/v1/tenants/${DEFAULT_TENANT}`)).json()
  await signIn(page, admin())
  await settled(page)
  await openProviders(page)
  await expect(page.getByRole('heading', { name: 'Providers', exact: true })).toBeVisible()

  // The platform's Twilio account, by a Standard API key (the dialog's
  // default): its credentials checked, never shown, the key named.
  await page.getByRole('button', { name: 'Add account' }).first().click()
  await page.locator('#pstn-name').fill('Platform Twilio')
  await page.locator('#pstn-sid').fill(twilio().sid)
  await page.locator('#pstn-key-sid').fill(twilio().keySid)
  await page.locator('#pstn-key-secret').fill(twilio().keySecret)
  await page.getByRole('button', { name: 'Save' }).click()
  const accounts = page.getByRole('table', { name: 'Platform accounts' })
  const row = accounts.getByRole('row').filter({ hasText: 'Platform Twilio' })
  await expect(row).toBeVisible()
  await expect(row).toContainText(`(key ${twilio().keySid})`)
  const listed = await (await api.get('/api/v1/system/pstn/accounts')).json()
  const account = listed.data.find((a: { name: string }) => a.name === 'Platform Twilio')
  expect(JSON.stringify(listed)).not.toContain(twilio().keySecret)

  // Connected in one step, then checked.
  await row.getByRole('button', { name: 'Connect', exact: true }).click()
  await expect(row.getByText('Connected')).toBeVisible()
  await row.getByRole('button', { name: 'Check Platform Twilio' }).click()
  await expect(page.getByRole('status').filter({ hasText: 'Platform Twilio works' })).toBeVisible()
  await expect(row.getByText('Working')).toBeVisible()

  // Connected and checked on the key; then its credentials changed to the
  // Auth Token, never shown either, and checked again.
  await row.getByRole('button', { name: 'Edit Platform Twilio' }).click()
  await page.getByRole('combobox', { name: 'Sign in with' }).click()
  await page.getByRole('option', { name: 'The Auth Token' }).click()
  await page.locator('#pstn-sid').fill(twilio().sid)
  await page.locator('#pstn-token').fill(twilio().token)
  await page.getByRole('button', { name: 'Save' }).click()
  await expect(row).not.toContainText('(key ')
  const relisted = await (await api.get('/api/v1/system/pstn/accounts')).json()
  expect(JSON.stringify(relisted)).not.toContain(twilio().token)
  await row.getByRole('button', { name: 'Check Platform Twilio' }).click()
  await expect(page.getByRole('status').filter({ hasText: 'Platform Twilio works (Stand-in)' })).toBeVisible()

  // Offered to the default tenant, for at most two numbers.
  await row.getByRole('button', { name: 'Tenants of Platform Twilio' }).click()
  await page.getByRole('combobox', { name: 'Tenant to offer' }).click()
  await page.getByRole('option', { name: tenant.name, exact: true }).click()
  await page.locator('#offer-max').fill('2')
  await page.getByRole('button', { name: 'Offer', exact: true }).click()
  await expect(page.getByRole('table', { name: 'Tenants offered' }).getByRole('row').filter({ hasText: tenant.name })).toContainText('2')
  await page.getByRole('button', { name: 'Close' }).first().click()

  // The number the account held before FCP knew it, imported into the tenant.
  await row.getByRole('button', { name: 'Numbers on Platform Twilio' }).click()
  const held = page.getByRole('table', { name: 'Numbers held' })
  await expect(held.getByRole('row').filter({ hasText: '+15125550650' })).toContainText('Not in FCP')
  await page.getByRole('checkbox', { name: 'Import +15125550650' }).check()
  await page.getByRole('combobox', { name: 'Into tenant' }).click()
  await page.getByRole('option', { name: tenant.name, exact: true }).click()
  await page.getByRole('button', { name: /^Import/ }).last().click()
  await expect(page.getByRole('status').filter({ hasText: 'Imported 1 number.' })).toBeVisible()
  await expect(held.getByRole('row').filter({ hasText: '+15125550650' })).toContainText('In FCP')
  await page.getByRole('button', { name: 'Close' }).first().click()

  // In the tenant: a number bought at the price shown.
  await pickTenant(page, api)
  await page.getByRole('navigation', { name: 'Main navigation' }).getByRole('link', { name: 'Phone Numbers', exact: true }).click()
  await settled(page)
  await page.getByRole('button', { name: 'Buy numbers' }).click()
  await page.locator('#buy-area-code').fill('512')
  await page.getByRole('button', { name: 'Search' }).click()
  const forSale = page.getByRole('table', { name: 'Numbers for sale' })
  await expect(forSale.getByRole('row').filter({ hasText: '+15125550601' })).toContainText('1.15')
  await page.getByRole('checkbox', { name: 'Buy +15125550601' }).check()
  await page.getByRole('button', { name: /^Buy 1/ }).click()
  await expect(page.getByRole('status').filter({ hasText: 'Bought 1 number.' })).toBeVisible()
  await page.getByRole('button', { name: 'Close' }).first().click()
  const bought = page.getByRole('row').filter({ hasText: '+15125550601' })
  await expect(bought).toContainText('Twilio')

  // Released, with the number typed back.
  await bought.getByRole('button', { name: 'Actions' }).click()
  await page.getByRole('menuitem', { name: 'Release to provider' }).click()
  const release = page.getByRole('button', { name: 'Release', exact: true })
  await expect(release).toBeDisabled()
  await page.locator('#release-confirm').fill('+1 512-555-0601')
  await release.click()
  await expect(page.getByRole('row').filter({ hasText: '+15125550601' })).toHaveCount(0)

  // The imported one detached: gone from FCP, still on the account.
  const imported = page.getByRole('row').filter({ hasText: '+15125550650' })
  await imported.getByRole('button', { name: 'Actions' }).click()
  await page.getByRole('menuitem', { name: 'Detach from FCP' }).click()
  await expect(page.getByRole('row').filter({ hasText: '+15125550650' })).toHaveCount(0)
  const kept = await (await api.get(`/api/v1/system/pstn/accounts/${account.id}/numbers`)).json()
  expect(kept.data.map((n: { phone_number: string }) => n.phone_number)).toContain('+15125550650')

  // The detached number is still on the provider's trunk, so the connection
  // cannot be taken away under it: the account stays (the database is the
  // suite's own).
  const refused = await api.delete(`/api/v1/system/pstn/accounts/${account.id}/connection`)
  expect(refused.status()).toBe(409)
  expect(JSON.stringify(await refused.json())).toContain('1 number is on this connection')
})

test('a tenant administrator adds a Telnyx account of its own', async ({ page }) => {
  page.on('dialog', (d) => d.accept())
  await signIn(page, tenantAdmin())
  await settled(page)
  await openProviders(page)
  await page.getByRole('button', { name: 'Add account' }).click()
  await page.getByRole('combobox', { name: 'Provider' }).click()
  await page.getByRole('option', { name: 'Telnyx' }).click()
  await page.locator('#pstn-name').fill('Our Telnyx')
  await page.locator('#pstn-api-key').fill(process.env.FCP_UI_TELNYX ?? '')
  await page.getByRole('button', { name: 'Save' }).click()
  const row = page.getByRole('table', { name: 'Your accounts' }).getByRole('row').filter({ hasText: 'Our Telnyx' })
  await expect(row).toContainText('Telnyx')
  await row.getByRole('button', { name: 'Connect', exact: true }).click()
  await expect(row.getByText('Connected')).toBeVisible()
  await row.getByRole('button', { name: "Disconnect Our Telnyx" }).click()
  await expect(row.getByRole('button', { name: 'Connect', exact: true })).toBeVisible()
  await row.getByRole('button', { name: 'Delete Our Telnyx' }).click()
  await expect(page.getByRole('table', { name: 'Your accounts' })).toHaveCount(0)
})
