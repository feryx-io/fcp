// The calling pages' objects made, changed and deleted through their forms,
// and checked through the API afterwards (docs/DEEP_TESTING.md D7). As a
// tenant administrator, who keeps these day to day.
import { randomUUID } from 'node:crypto'
import { test, expect, tenantAdmin, signIn, settled, type Page } from './fixtures'
import type { APIRequestContext, Locator } from '@playwright/test'

/** A name no earlier run used. */
const unique = (prefix: string) => `${prefix}-${Date.now().toString(36)}`

/** A four-digit number starting with 7, which no other spec dials. */
const seven = () => `7${Math.floor(Math.random() * 900 + 100)}`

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
  const items: Record<string, unknown>[] = []
  let cursor: string | null = null
  do {
    const sep = path.includes('?') ? '&' : '?'
    const res = await api.get(`${path}${cursor ? `${sep}cursor=${encodeURIComponent(cursor)}` : ''}`)
    expect(res.status(), `GET ${path}`).toBe(200)
    const body = await res.json()
    if (Array.isArray(body)) return body as Record<string, unknown>[]
    items.push(...body.data)
    cursor = body.next_cursor ?? null
  } while (cursor)
  return items
}

/** The one item of a list whose `field` is `value`, or undefined. */
async function find(api: APIRequestContext, path: string, field: string, value: string) {
  return (await all(api, path)).find((i) => i[field] === value)
}

/** Choose `option` in the radix Select that follows the label `label`. */
async function choose(scope: Locator, label: string, option: string) {
  const field = scope.locator('div').filter({ has: scope.page().getByText(label, { exact: true }) }).last()
  await field.getByRole('combobox').click()
  await scope.page().getByRole('option', { name: option, exact: true }).click()
}

test.beforeEach(async ({ page }) => {
  await signIn(page, tenantAdmin())
})

test.afterEach(async ({ troubles }) => {
  expect(troubles, JSON.stringify(troubles, null, 2)).toEqual([])
})

test('a group is made, changed and deleted', async ({ page, api }) => {
  const name = unique('ui-group')
  await page.goto('/admin/groups')
  await settled(page)
  await page.getByRole('button', { name: 'New Group' }).click()
  const dialog = page.getByRole('dialog')
  await dialog.locator('#g-name').fill(name)
  await dialog.locator('#g-description').fill('The help desk')
  await dialog.locator('#g-idp').fill('helpdesk')
  await dialog.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(dialog).toBeHidden()
  let made = await find(api, '/api/v1/groups', 'name', name)
  expect(made, 'the group is listed').toBeTruthy()
  expect(made!.description).toBe('The help desk')
  expect(made!.idp_group).toBe('helpdesk')
  expect(made!.role ?? null).toBeNull()

  // The row's buttons: members, edit, delete (icons without names).
  await page.getByRole('button', { name: `Edit ${name}`, exact: true }).click()
  const edit = page.getByRole('dialog')
  await expect(edit.locator('#g-name')).toHaveValue(name)
  await edit.locator('#g-role').selectOption('read_only')
  await edit.locator('#g-description').fill('')
  await edit.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(edit).toBeHidden()
  made = await (await api.get(`/api/v1/groups/${made!.id}`)).json()
  expect(made!.role).toBe('read_only')
  expect(made!.description ?? null).toBeNull()

  acceptConfirm(page)
  await page.getByRole('button', { name: `Delete ${name}`, exact: true }).click()
  await expect.poll(async () => find(api, '/api/v1/groups', 'name', name)).toBeUndefined()
})

test('a class of service is made, changed and deleted', async ({ page, api }) => {
  const name = unique('ui-class')
  await page.goto('/admin/classes-of-service')
  await settled(page)
  await page.getByRole('button', { name: 'New Class' }).click()
  const dialog = page.getByRole('dialog')
  await dialog.getByRole('textbox').first().fill(name)
  await dialog.getByLabel('National', { exact: true }).uncheck()
  await dialog.getByRole('spinbutton').fill('3')
  await dialog.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(dialog).toBeHidden()
  let made = await find(api, '/api/v1/classes-of-service', 'name', name)
  expect(made, 'the class is listed').toBeTruthy()
  expect(made!.allowed).toContain('toll_free')
  expect(made!.allowed).not.toContain('national')
  expect(made!.max_calls).toBe(3)
  expect(made!.caller_id).toBe('line')
  expect(made!.video).toBe(true)
  expect(made!.is_default).toBe(false)

  // The row's buttons: edit, delete (icons without names).
  await page.getByRole('button', { name: `Edit ${name}`, exact: true }).click()
  const edit = page.getByRole('dialog')
  await expect(edit.getByRole('textbox').first()).toHaveValue(name)
  await edit.getByLabel('International', { exact: true }).check()
  await edit.getByRole('spinbutton').fill('')
  await edit.locator('select').selectOption('withheld')
  await edit.getByRole('switch', { name: 'Video' }).click()
  await edit.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(edit).toBeHidden()
  made = await find(api, '/api/v1/classes-of-service', 'name', name)
  expect(made!.allowed).toContain('international')
  expect(made!.max_calls ?? null).toBeNull()
  expect(made!.caller_id).toBe('withheld')
  expect(made!.video).toBe(false)

  // Asked first (D7b: it went at a click).
  acceptConfirm(page)
  await page.getByRole('button', { name: `Delete ${name}`, exact: true }).click()
  await expect.poll(async () => find(api, '/api/v1/classes-of-service', 'name', name)).toBeUndefined()
})

test('an extension is made, changed and deleted', async ({ page, api }) => {
  const number = seven()
  // A user the suite seeds (crates/fcp-admin/tests/ui.rs).
  const pat = await (await api.get('/api/v1/users/pat')).json()
  await page.goto('/admin/extensions')
  await settled(page)
  await page.getByRole('button', { name: 'Add Extension' }).click()
  const dialog = page.getByRole('dialog')
  await dialog.locator('#c-number').fill(number)
  await dialog.locator('#c-description').fill('Front desk')
  await choose(dialog, 'Target Type *', 'User')
  await dialog.getByPlaceholder('Search by username or name...').fill('pat')
  await dialog
    .locator('li')
    .filter({ has: page.locator('span.font-medium').getByText('pat', { exact: true }) })
    .click()
  await dialog.getByRole('button', { name: 'Create Extension' }).click()
  await expect(dialog).toBeHidden()
  let made = await (await api.get(`/api/v1/extensions/${number}`)).json()
  expect(made.description).toBe('Front desk')
  expect(made.target).toEqual({ type: 'user', id: pat.id })

  // To a service instead, with a new description.
  const service = `svc-${randomUUID()}`
  await rowAction(page, number, 'Edit')
  const edit = page.getByRole('dialog')
  await edit.locator('#e-description').fill('Reception')
  await choose(edit, 'Target Type', 'Service')
  await edit.getByPlaceholder('Service ID').fill(service)
  await edit.getByRole('button', { name: 'Save Changes' }).click()
  await expect(edit).toBeHidden()
  made = await (await api.get(`/api/v1/extensions/${number}`)).json()
  expect(made.description).toBe('Reception')
  expect(made.target).toEqual({ type: 'service', id: service })

  acceptConfirm(page)
  await rowAction(page, number, 'Delete')
  await expect.poll(async () => (await api.get(`/api/v1/extensions/${number}`)).status()).toBe(404)
})

test('a hunt group is made, changed and deleted', async ({ page, api }) => {
  const name = unique('ui-hunt')
  const number = seven()
  await page.goto('/admin/call-groups')
  await settled(page)
  await page.getByRole('button', { name: 'New Hunt Group' }).click()
  const dialog = page.getByRole('dialog')
  await dialog.locator('#hg-extension').fill(number)
  await dialog.locator('#hg-name').fill(name)
  await dialog.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(dialog).toBeHidden()
  let made = await find(api, '/api/v1/hunt-groups', 'name', name)
  expect(made, 'the hunt group is listed').toBeTruthy()
  expect(made!.extension).toBe(number)
  expect(made!.strategy).toBe('simultaneous')
  expect(made!.members).toEqual([])
  expect(made!.enabled).toBe(true)

  await page.getByRole('button', { name: `Edit ${name}`, exact: true }).click()
  const edit = page.getByRole('dialog')
  await edit.locator('#hg-members').fill('1001, 1002')
  await edit.locator('#hg-strategy').selectOption('round_robin')
  await edit.locator('#hg-ring').fill('15')
  await edit.locator('#hg-no-answer').fill('voicemail:5000')
  await edit.getByRole('switch', { name: 'Skip busy members' }).click()
  await edit.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(edit).toBeHidden()
  made = await (await api.get(`/api/v1/hunt-groups/${made!.id}`)).json()
  expect(made!.members).toEqual(['1001', '1002'])
  expect(made!.strategy).toBe('round_robin')
  expect(made!.ring_timeout_secs).toBe(15)
  expect(made!.no_answer_destination).toBe('voicemail:5000')
  expect(made!.skip_busy).toBe(true)

  acceptConfirm(page)
  await page.getByRole('button', { name: `Delete ${name}`, exact: true }).click()
  await expect.poll(async () => find(api, '/api/v1/hunt-groups', 'name', name)).toBeUndefined()
})

test('a pickup group is made, changed and deleted', async ({ page, api }) => {
  const name = unique('ui-pickup')
  // An extension is in one pickup group at most: ones no other run used.
  const [a, b] = [seven(), seven()]
  const members = a === b ? [a] : [a, b]
  await page.goto('/admin/call-groups')
  await settled(page)
  await page.getByRole('button', { name: 'New Pickup Group' }).click()
  const dialog = page.getByRole('dialog')
  await dialog.locator('#pg-name').fill(name)
  await dialog.locator('#pg-members').fill(members.join(', '))
  await dialog.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(dialog).toBeHidden()
  let made = await find(api, '/api/v1/pickup-groups', 'name', name)
  expect(made, 'the pickup group is listed').toBeTruthy()
  expect(made!.members).toEqual(members)

  await page.getByRole('button', { name: `Edit ${name}`, exact: true }).click()
  const edit = page.getByRole('dialog')
  await edit.locator('#pg-name').fill(`${name}-floor2`)
  await edit.locator('#pg-members').fill(a)
  await edit.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(edit).toBeHidden()
  made = await (await api.get(`/api/v1/pickup-groups/${made!.id}`)).json()
  expect(made!.name).toBe(`${name}-floor2`)
  expect(made!.members).toEqual([a])

  acceptConfirm(page)
  await page.getByRole('button', { name: `Delete ${name}-floor2`, exact: true }).click()
  await expect.poll(async () => find(api, '/api/v1/pickup-groups', 'name', `${name}-floor2`)).toBeUndefined()
})
