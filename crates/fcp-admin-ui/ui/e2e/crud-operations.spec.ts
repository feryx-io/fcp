// More of each page's objects made, changed and ended through its form, and
// checked through the API afterwards (docs/DEEP_TESTING.md D7): account
// codes, least-cost routes, hoteling hosts, capture allows and phone
// templates. As a tenant administrator, but for least-cost routes, which
// price trunks: in an enterprise those are the platform administrator's.
import {
  test, expect, admin, tenantAdmin, signIn, settled, pickTenant, DEFAULT_TENANT, type Page,
} from './fixtures'
import type { APIRequestContext, APIResponse } from '@playwright/test'

/** A name no earlier run used. */
const unique = (prefix: string) => `${prefix}-${Date.now().toString(36)}`

/** `n` random digits. */
const digits = (n: number) => Array.from({ length: n }, () => Math.floor(Math.random() * 10)).join('')

/** Accept the browser's confirm() the next click raises. */
function acceptConfirm(page: Page) {
  page.once('dialog', (d) => void d.accept())
}

/** A DataTable row by its text, found through the table's search. */
async function row(page: Page, text: string) {
  const search = page.getByPlaceholder(/search/i).first()
  if (await search.isVisible()) await search.fill(text)
  const found = page.getByRole('row').filter({ hasText: text })
  await expect(found).toHaveCount(1)
  return found
}

/** A row's actions menu item. */
async function rowAction(page: Page, text: string, item: string) {
  const r = await row(page, text)
  await r.getByRole('button', { name: 'Actions' }).click()
  await page.getByRole('menuitem', { name: item, exact: true }).click()
}

/** Every item of a paged list (`{data, next_cursor}`). */
async function all(api: APIRequestContext, path: string) {
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  const items: Record<string, any>[] = []
  let cursor: string | null = null
  do {
    const sep = path.includes('?') ? '&' : '?'
    const res: APIResponse = await api.get(`${path}${cursor ? `${sep}cursor=${encodeURIComponent(cursor)}` : ''}`)
    expect(res.status(), `GET ${path}`).toBe(200)
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    const body: any = await res.json()
    if (Array.isArray(body)) return body
    items.push(...body.data)
    cursor = body.next_cursor ?? null
  } while (cursor)
  return items
}

/** The one item of a list whose `field` is `value`, or undefined. */
async function find(api: APIRequestContext, path: string, field: string, value: unknown) {
  return (await all(api, path)).find((i) => i[field] === value)
}

/** A device of the default tenant, made through the API. */
async function device(api: APIRequestContext, name: string, extra: Record<string, unknown> = {}) {
  const res = await api.post('/api/v1/devices', { data: { name, device_type: 'softphone', ...extra } })
  expect(res.status(), await res.text()).toBe(201)
  return res.json()
}

test.beforeEach(async ({ page }, info) => {
  await signIn(page, info.title.includes('least-cost') ? admin() : tenantAdmin())
})

test.afterEach(async ({ troubles }) => {
  expect(troubles, JSON.stringify(troubles, null, 2)).toEqual([])
})

test('account codes are asked for, made, changed and deleted', async ({ page, api }) => {
  await page.goto('/admin/account-codes')
  await settled(page)

  // The policy: authorization codes for international, matter codes for
  // long distance.
  await page.getByRole('switch', { name: 'Ask for authorization codes' }).click()
  await page.locator('#fac-patterns').fill('011*')
  await page.locator('#fac-digits').fill('6')
  await page.getByRole('switch', { name: 'Ask for client matter codes' }).click()
  await page.locator('#cmc-patterns').fill('_1NXXNXXXXXX')
  await page.locator('#cmc-digits').fill('4')
  await page.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(page.getByText('Saved; it applies to the next call.')).toBeVisible()
  let policy = await (await api.get('/api/v1/account-codes/policy')).json()
  expect(policy.fac).toEqual({ enabled: true, required_for: ['011*'], digits: 6 })
  expect(policy.cmc).toEqual({ enabled: true, required_for: ['_1NXXNXXXXXX'], digits: 4 })

  // An authorization code: its digits never come back.
  const name = unique('ui-fac')
  await page.getByRole('button', { name: 'New Code' }).click()
  let dialog = page.getByRole('dialog')
  await dialog.locator('#fac-name').fill(name)
  await dialog.locator('#fac-code').fill(digits(6))
  await dialog.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(dialog).toBeHidden()
  let fac = await find(api, '/api/v1/account-codes/authorization-codes', 'name', name)
  expect(fac, 'the authorization code is listed').toBeTruthy()
  expect(fac!.enabled).toBe(true)
  expect(fac!.code).toBeUndefined()

  // Renamed and turned off, its digits kept.
  await page.getByRole('button', { name: `Edit ${name}`, exact: true }).click()
  dialog = page.getByRole('dialog')
  await expect(dialog.locator('#fac-code')).toHaveValue('')
  await dialog.locator('#fac-name').fill(`${name}-ops`)
  await dialog.locator('#fac-enabled').click()
  await dialog.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(dialog).toBeHidden()
  fac = await find(api, '/api/v1/account-codes/authorization-codes', 'id', fac!.id)
  expect(fac!.name).toBe(`${name}-ops`)
  expect(fac!.enabled).toBe(false)

  acceptConfirm(page)
  await page.getByRole('button', { name: `Delete ${name}-ops`, exact: true }).click()
  await expect.poll(async () => find(api, '/api/v1/account-codes/authorization-codes', 'id', fac!.id)).toBeUndefined()

  // A client matter code.
  const code = digits(4)
  await page.getByRole('button', { name: 'New Matter Code' }).click()
  dialog = page.getByRole('dialog')
  await dialog.locator('#cmc-code').fill(code)
  await dialog.locator('#cmc-description').fill('Acme v. Widget')
  await dialog.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(dialog).toBeHidden()
  let cmc = await find(api, '/api/v1/account-codes/matter-codes', 'code', code)
  expect(cmc, 'the matter code is listed').toBeTruthy()
  expect(cmc!.description).toBe('Acme v. Widget')

  await page.getByRole('button', { name: `Edit ${code}`, exact: true }).click()
  dialog = page.getByRole('dialog')
  await dialog.locator('#cmc-description').fill('Acme v. Widget, appeal')
  await dialog.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(dialog).toBeHidden()
  cmc = await find(api, '/api/v1/account-codes/matter-codes', 'id', cmc!.id)
  expect(cmc!.description).toBe('Acme v. Widget, appeal')

  acceptConfirm(page)
  await page.getByRole('button', { name: `Delete ${code}`, exact: true }).click()
  await expect.poll(async () => find(api, '/api/v1/account-codes/matter-codes', 'id', cmc!.id)).toBeUndefined()

  // Nothing asked for again.
  await page.getByRole('switch', { name: 'Ask for authorization codes' }).click()
  await page.getByRole('switch', { name: 'Ask for client matter codes' }).click()
  await page.getByRole('button', { name: 'Save', exact: true }).click()
  await expect.poll(async () => (await (await api.get('/api/v1/account-codes/policy')).json()).fac.enabled).toBe(false)
  policy = await (await api.get('/api/v1/account-codes/policy')).json()
  expect(policy.cmc.enabled).toBe(false)
})

test('a least-cost route is made, changed and deleted', async ({ page, api }) => {
  // A trunk of the tenant's own for the route to price.
  const trunkName = unique('ui-lcr-trunk')
  const made = await api.post('/api/v1/trunks', { data: { name: trunkName, hosts: ['192.0.2.20:5060'] } })
  expect(made.status(), await made.text()).toBe(201)
  const trunk = await made.json()
  const prefix = `+44${digits(6)}`

  await page.goto('/admin/lcr')
  await settled(page)
  await pickTenant(page, api)
  await expect(page.getByTestId('tenant-badge')).toBeVisible()
  await page.getByRole('button', { name: 'Add Route' }).click()
  const dialog = page.getByRole('dialog')
  await dialog.locator('#prefix').fill(prefix)
  await dialog.getByRole('combobox').click()
  await page.getByRole('option', { name: trunkName, exact: true }).click()
  await dialog.locator('#cost_per_minute').fill('0.0125')
  await dialog.locator('#priority').fill('50')
  await dialog.locator('#description').fill('UK via carrier A')
  await dialog.getByRole('button', { name: 'Add Route' }).click()
  await expect(dialog).toBeHidden()
  let route = await find(api, '/api/v1/lcr-routes', 'trunk_id', trunk.id)
  expect(route, 'the route is listed').toBeTruthy()
  expect(route!.prefix).toBe(prefix)
  expect(Number(route!.cost_per_minute)).toBeCloseTo(0.0125, 6)
  expect(route!.priority).toBe(50)
  expect(route!.description).toBe('UK via carrier A')
  expect(route!.enabled).toBe(true)

  await rowAction(page, prefix, 'Edit')
  const edit = page.getByRole('dialog')
  await edit.locator('#cost_per_minute').fill('0.009')
  await edit.getByRole('switch').click()
  await edit.getByRole('button', { name: 'Save Changes' }).click()
  await expect(edit).toBeHidden()
  route = await find(api, '/api/v1/lcr-routes', 'id', route!.id)
  expect(Number(route!.cost_per_minute)).toBeCloseTo(0.009, 6)
  expect(route!.enabled).toBe(false)

  await rowAction(page, prefix, 'Delete')
  await page.getByRole('dialog').getByRole('button', { name: 'Delete', exact: true }).click()
  await expect.poll(async () => find(api, '/api/v1/lcr-routes', 'id', route!.id)).toBeUndefined()

  expect((await api.delete(`/api/v1/trunks/${trunk.id}`)).status()).toBeLessThan(300)
})

// A session starts only at a host phone (*88), and no route makes one: an
// administrator's part is marking hosts on the Devices page and seeing who
// is logged in.
// Pat on the front desk phone, seeded by crates/fcp-admin/tests/ui.rs (a
// session starts only with *88 at a phone).
test('a hoteling session is ended by an administrator', async ({ page, api }) => {
  await page.goto('/admin/hoteling')
  await settled(page)
  const session = page.getByRole('row').filter({ hasText: 'ui-hotel-desk' })
  await expect(session).toContainText('pat')
  await expect(session).toContainText('Logged in')
  await session.getByRole('button', { name: 'End' }).click()
  await expect(page.getByText('Nobody is logged in on a host phone.')).toBeVisible()
  const ended = (await all(api, '/api/v1/hoteling/sessions?all=true')).find((s) => s.device_name === 'ui-hotel-desk')
  expect(ended, 'the session is kept').toBeTruthy()
  expect(ended!.active).toBe(false)
  expect(ended!.ended_by).toBe('admin')
  await page.locator('#h-all').click()
  await expect(page.getByRole('row').filter({ hasText: 'ui-hotel-desk' })).toContainText('Ended by an admin')
})

test('a device is made a hoteling host and stops being one', async ({ page, api }) => {
  const name = unique('ui-host')
  const dev = await device(api, name, { device_type: 'desk_phone' })

  await page.goto('/admin/devices')
  await settled(page)
  await rowAction(page, name, 'Edit')
  let edit = page.getByRole('dialog')
  await edit.locator('#e-hoteling_host').click()
  await edit.getByRole('button', { name: 'Save Changes' }).click()
  await expect(edit).toBeHidden()
  expect((await find(api, '/api/v1/devices', 'id', dev.id))!.hoteling_host).toBe(true)
  await expect((await row(page, name)).getByText('Host', { exact: true })).toBeVisible()

  // Nobody has logged in on it.
  const sessions = await all(api, '/api/v1/hoteling/sessions?all=true')
  expect(sessions.filter((s) => s.device_id === dev.id)).toEqual([])

  await page.goto('/admin/devices')
  await settled(page)
  await rowAction(page, name, 'Edit')
  edit = page.getByRole('dialog')
  await edit.locator('#e-hoteling_host').click()
  await edit.getByRole('button', { name: 'Save Changes' }).click()
  await expect(edit).toBeHidden()
  expect((await find(api, '/api/v1/devices', 'id', dev.id))!.hoteling_host).toBe(false)

  expect((await api.delete(`/api/v1/devices/${dev.id}`)).status()).toBeLessThan(300)
})

test('an app and its owner are allowed to capture, then the allows end', async ({ page, api }) => {
  // Captures are off unless the tenant turns them on.
  const on = await api.put(`/api/v1/tenants/${DEFAULT_TENANT}`, { data: { diagnostics: { capture_allowed: true } } })
  expect(on.status(), await on.text()).toBe(200)
  try {
    const username = unique('ui-cap')
    const user = await api.post('/api/v1/users', { data: { username, password: 'Passw0rd!x-ui' } })
    expect(user.status(), await user.text()).toBe(201)
    const owner = await user.json()
    const name = unique('ui-cap-app')
    const dev = await device(api, name, { owner_user_id: owner.id })

    await page.goto('/admin/devices')
    await settled(page)
    await rowAction(page, name, 'Captures')
    const dialog = page.getByRole('dialog', { name: `Captures: ${name}` })
    await expect(dialog.getByText('Nobody: this app may not capture.')).toBeVisible()

    // The app, for a day.
    await dialog.locator('#capture-days').click()
    await page.getByRole('option', { name: '1 day', exact: true }).click()
    await dialog.locator('#capture-reason').fill('One-way audio from home')
    await dialog.getByRole('button', { name: 'Allow this app' }).click()
    await expect.poll(async () => (await find(api, '/api/v1/captures/allows', 'device_id', dev.id))?.active).toBe(true)
    const app = await find(api, '/api/v1/captures/allows', 'device_id', dev.id)
    expect(app!.kind).toBe('device')
    expect(app!.reason).toBe('One-way audio from home')
    const left = new Date(app!.until).getTime() - Date.now()
    expect(left).toBeGreaterThan(23 * 3_600_000)
    expect(left).toBeLessThan(25 * 3_600_000)

    // Its owner, on every app, for the default week.
    await dialog.getByRole('button', { name: `Allow ${username} on every app` }).click()
    await expect.poll(async () => (await find(api, '/api/v1/captures/allows', 'user_id', owner.id))?.active).toBe(true)
    const person = await find(api, '/api/v1/captures/allows', 'user_id', owner.id)
    expect(person!.kind).toBe('user')
    expect(person!.username).toBe(username)
    await expect(dialog.getByRole('button', { name: 'End', exact: true })).toHaveCount(2)

    // Both ended.
    await dialog.getByRole('button', { name: 'End', exact: true }).first().click()
    await expect(dialog.getByRole('button', { name: 'End', exact: true })).toHaveCount(1)
    await dialog.getByRole('button', { name: 'End', exact: true }).click()
    await expect(dialog.getByText('Nobody: this app may not capture.')).toBeVisible()
    await expect.poll(async () => find(api, '/api/v1/captures/allows', 'id', app!.id)).toBeUndefined()
    await expect.poll(async () => find(api, '/api/v1/captures/allows', 'id', person!.id)).toBeUndefined()

    expect((await api.delete(`/api/v1/devices/${dev.id}`)).status()).toBeLessThan(300)
  } finally {
    await api.put(`/api/v1/tenants/${DEFAULT_TENANT}`, { data: { diagnostics: { capture_allowed: false } } })
  }
})

test('a phone template is made, changed and deleted', async ({ page, api }) => {
  const name = unique('ui-template')
  await page.goto('/admin/templates')
  await settled(page)
  await page.getByRole('button', { name: 'New template' }).click()
  const dialog = page.getByRole('dialog')
  await dialog.locator('#t-name').fill(name)
  await dialog.getByRole('combobox').click()
  await page.getByRole('option', { name: 'snom', exact: true }).click()
  await dialog.locator('#t-pattern').fill('D7*')
  await dialog.locator('#t-desc').fill('The front desk')
  await dialog.locator('#t-body').fill('user_name1: {{ sip_username }}\n')
  // The body rendered with sample values before it is kept.
  await dialog.getByRole('button', { name: 'Try with sample values' }).click()
  await expect(dialog.getByText('With sample values', { exact: true })).toBeVisible()
  await dialog.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(dialog).toBeHidden()
  let made = await find(api, '/api/v1/config-templates', 'name', name)
  expect(made, 'the template is listed').toBeTruthy()
  expect(made!.vendor).toBe('snom')
  expect(made!.model_pattern).toBe('D7*')
  expect(made!.description).toBe('The front desk')
  expect(made!.template_body).toContain('{{ sip_username }}')

  // Any model, and another description.
  await (await row(page, name)).getByRole('button', { name: 'Edit', exact: true }).click()
  const edit = page.getByRole('dialog')
  await expect(edit.locator('#t-pattern')).toHaveValue('D7*')
  await edit.locator('#t-pattern').fill('')
  await edit.locator('#t-desc').fill('Every Snom')
  await edit.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(edit).toBeHidden()
  made = await find(api, '/api/v1/config-templates', 'id', made!.id)
  expect(made!.model_pattern ?? null).toBeNull()
  expect(made!.description).toBe('Every Snom')

  acceptConfirm(page)
  await (await row(page, name)).getByRole('button', { name: 'Delete', exact: true }).click()
  await expect.poll(async () => find(api, '/api/v1/config-templates', 'id', made!.id)).toBeUndefined()
})

test("a platform starter is copied to edit, then restored", async ({ page, api }) => {
  // The starters are the platform's templates (docs/PHONE_MODELS.md §3.4):
  // a tenant reads them, copies one to change it, and deletes the copy to
  // have the platform's again.
  const listed = await all(api, '/api/v1/config-templates')
  const names = listed.map((t) => t.name)
  const starter = listed.find(
    (t) => t.platform && t.builtin && names.filter((n) => n === t.name).length === 1,
  )
  expect(starter, 'a starter this tenant has not copied').toBeTruthy()

  await page.goto('/admin/templates')
  await settled(page)
  const platformRow = await row(page, starter!.name)
  await expect(platformRow).toContainText('Platform')
  await expect(platformRow.getByRole('button', { name: 'Edit', exact: true })).toHaveCount(0)
  await platformRow.getByRole('button', { name: 'Copy to edit', exact: true }).click()
  await expect
    .poll(async () => (await all(api, '/api/v1/config-templates')).find((t) => t.overrides === starter!.id)?.name)
    .toBe(starter!.name)
  const copy = (await all(api, '/api/v1/config-templates')).find((t) => t.overrides === starter!.id)!
  expect(copy.template_body).toBe(starter!.template_body)
  const copied = await row(page, starter!.name)
  await expect(copied).toContainText('Platform, copied')

  acceptConfirm(page)
  await copied.getByRole('button', { name: 'Restore', exact: true }).click()
  await expect.poll(async () => find(api, '/api/v1/config-templates', 'id', copy.id)).toBeUndefined()
  await expect(await row(page, starter!.name)).toContainText('Platform')
  await expect(await row(page, starter!.name)).not.toContainText('copied')
})
