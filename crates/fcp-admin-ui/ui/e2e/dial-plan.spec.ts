// Dial plan (docs/LOCATION_DIAL_PLANS.md L1): a platform administrator, in
// the default tenant, sets the tenant's operator and a location's own,
// with an outside prefix, and tries numbers: 0 from the location reaches
// its operator, 9 and a number goes out.
import { test, expect, admin, signIn, settled, pickTenant, DEFAULT_TENANT } from './fixtures'

test.afterEach(async ({ troubles }) => {
  expect(troubles, JSON.stringify(troubles, null, 2)).toEqual([])
})

test('a location gets its own operator and outside prefix', async ({ page, api }) => {
  const name = `Dial HQ ${Date.now()}`
  const made = await api.post('/api/v1/locations', {
    headers: { 'x-fcp-tenant-id': DEFAULT_TENANT },
    data: { name },
  })
  expect(made.status()).toBe(201)
  await signIn(page, admin())
  await settled(page)
  await pickTenant(page, api)
  await page.getByRole('navigation', { name: 'Main navigation' }).getByRole('link', { name: 'Dial Plan' }).click()
  await expect(page).toHaveURL(/\/admin\/dial-plan$/)
  await settled(page)
  await expect(page.getByRole('heading', { name: 'Dial plan' })).toBeVisible()

  await page.getByLabel('Operator', { exact: true }).fill('queue:reception')
  await page.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(page.getByText('Saved.')).toBeVisible()

  await page.getByLabel(`${name} operator`).fill('ext:100')
  await page.getByLabel(`${name} outside prefix`).fill('9')
  await page.getByRole('button', { name: `Save ${name}` }).click()
  await settled(page)

  await page.getByLabel('Dialed').fill('0')
  await page.getByLabel('From').click()
  await page.getByRole('option', { name }).click()
  await page.getByRole('button', { name: 'Try' }).click()
  await expect(page.getByRole('status').filter({ hasText: 'operator' })).toContainText('ext:100')

  await page.getByLabel('Dialed').fill('915125550100')
  await page.getByRole('button', { name: 'Try' }).click()
  await expect(page.getByRole('status').filter({ hasText: 'outside' })).toContainText('15125550100')

  // Put the tenant's operator back as it was: none.
  const back = await api.put('/api/v1/dial-plan', {
    headers: { 'x-fcp-tenant-id': DEFAULT_TENANT },
    data: { numbering: 'tenant' },
  })
  expect(back.status()).toBe(200)
})

test('numbering by location needs a site code everywhere, then dials across by it', async ({ page, api }) => {
  // A tenant of its own, so the default tenant's numbering is left alone.
  const made = await api.post('/api/v1/tenants', { data: { name: `Dial ${Date.now()}` } })
  expect(made.status(), await made.text()).toBe(201)
  const tenant = (await made.json()).id as string
  const headers = { 'x-fcp-tenant-id': tenant }
  const hq = await (await api.post('/api/v1/locations', { headers, data: { name: 'HQ' } })).json()
  await signIn(page, admin())
  await settled(page)
  await pickTenant(page, api, tenant)
  await page.getByRole('navigation', { name: 'Main navigation' }).getByRole('link', { name: 'Dial Plan' }).click()
  await settled(page)

  await page.getByLabel('Numbering').click()
  await page.getByRole('option', { name: 'By location, with site codes' }).click()
  await page.getByLabel('Site prefix').fill('8')
  await page.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(page.getByText(/HQ/).filter({ hasText: 'site code' })).toBeVisible()

  await page.getByLabel('HQ site code').fill('23')
  await page.getByRole('button', { name: 'Save HQ' }).click()
  await settled(page)
  await page.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(page.getByText('Saved.')).toBeVisible()

  await page.getByLabel('Dialed').fill('823101')
  await page.getByRole('button', { name: 'Try' }).click()
  await expect(page.getByText(/site code reaches HQ/)).toBeVisible()
  expect(hq.id).toBeTruthy()
})

