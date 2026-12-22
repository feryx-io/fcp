// The platform's own objects made, changed and deleted through their pages,
// and checked through the API afterwards (docs/DEEP_TESTING.md D7). As the
// platform administrator, whose they are.
import { generateKeyPairSync } from 'node:crypto'
import type { APIRequestContext } from '@playwright/test'
import { test, expect, admin, signIn, settled, type Page } from './fixtures'

/** A name no earlier run used. */
const unique = (prefix: string) => `${prefix}-${Date.now().toString(36)}`

/** Accept the browser's confirm() the next click raises. */
function acceptConfirm(page: Page) {
  page.once('dialog', (d) => void d.accept())
}

/** A table row by its text, found through the table's search if it has one. */
async function row(page: Page, text: string) {
  const search = page.getByPlaceholder(/search/i).first()
  if (await search.isVisible()) await search.fill(text)
  const found = page.getByRole('row').filter({ hasText: text })
  await expect(found).toHaveCount(1)
  return found
}

/** Everything in a list, read through the API. */
async function listed<T>(api: APIRequestContext, path: string): Promise<T[]> {
  const res = await api.get(`/api/v1${path}?limit=500`)
  expect(res.status(), await res.text()).toBe(200)
  return (await res.json()).data as T[]
}

test.beforeEach(async ({ page }) => {
  await signIn(page, admin())
})

test.afterEach(async ({ troubles }) => {
  expect(troubles, JSON.stringify(troubles, null, 2)).toEqual([])
})

type HeaderRule = {
  id: string
  name: string
  priority: number
  enabled: boolean
  direction: string
  message_type: string
  methods: string[]
  actions: { action_type: string; header_name: string; value: string | null; pattern: string | null }[]
}

test('a header rule is made, changed and deleted', async ({ page, api }) => {
  const name = unique('ui-hmr')
  await page.goto('/admin/header-rules')
  await settled(page)
  await page.getByRole('button', { name: 'New Rule' }).click()
  const dialog = page.getByRole('dialog')
  await dialog.locator('#hr-name').fill(name)
  await dialog.locator('#hr-priority').fill('250')
  await dialog.locator('#hr-direction').selectOption('Egress')
  await dialog.locator('#hr-type').selectOption('Request')
  await dialog.locator('#hr-methods').fill('invite, options')
  await dialog.getByLabel('Action 1 header').fill('X-UI-Test')
  await dialog.getByLabel('Action 1 value').fill('one')
  await dialog.getByRole('button', { name: 'Save' }).click()
  await expect(dialog).toBeHidden()
  const find = async () => (await listed<HeaderRule>(api, '/system/header-rules')).find((r) => r.name === name)
  await expect.poll(find).toBeTruthy()
  let made = (await find())!
  expect(made.priority).toBe(250)
  expect(made.direction).toBe('Egress')
  expect(made.message_type).toBe('Request')
  expect(made.methods).toEqual(['INVITE', 'OPTIONS'])
  expect(made.actions).toEqual([{ action_type: 'Add', header_name: 'X-UI-Test', value: 'one', pattern: null }])

  // A rewrite in place of the add, and the rule off.
  await (await row(page, name)).getByRole('button', { name: `Edit ${name}` }).click()
  const edit = page.getByRole('dialog')
  await expect(edit.locator('#hr-name')).toHaveValue(name)
  await edit.getByLabel('Action 1', { exact: true }).selectOption('Modify')
  await edit.getByLabel('Action 1 header').fill('From')
  await edit.getByLabel('Action 1 pattern').fill('^(.*)@old$')
  await edit.getByLabel('Action 1 value').fill('$1@new')
  await edit.locator('#hr-enabled').click()
  await edit.getByRole('button', { name: 'Save' }).click()
  await expect(edit).toBeHidden()
  await expect.poll(async () => (await (await api.get(`/api/v1/system/header-rules/${made.id}`)).json()).enabled).toBe(false)
  made = await (await api.get(`/api/v1/system/header-rules/${made.id}`)).json()
  expect(made.actions).toEqual([{ action_type: 'Modify', header_name: 'From', value: '$1@new', pattern: '^(.*)@old$' }])
  expect(made.priority).toBe(250)

  acceptConfirm(page)
  await (await row(page, name)).getByRole('button', { name: `Delete ${name}` }).click()
  await expect.poll(async () => (await api.get(`/api/v1/system/header-rules/${made.id}`)).status()).toBe(404)
  await expect(page.getByRole('row').filter({ hasText: name })).toHaveCount(0)
})

type SiprecServer = { id: string; name: string; uri: string; enabled: boolean; priority: number }
type SiprecRule = {
  id: string
  name: string
  enabled: boolean
  caller_pattern: string | null
  callee_pattern: string | null
  trunk_names: string[] | null
  direction: string | null
}

test('a SIPREC recording server is made, changed and deleted', async ({ page, api }) => {
  const name = unique('ui-srs')
  await page.goto('/admin/siprec')
  await settled(page)
  await page.getByRole('button', { name: 'New Server' }).click()
  const dialog = page.getByRole('dialog')
  await dialog.locator('#srs-name').fill(name)
  await dialog.locator('#srs-priority').fill('7')
  await dialog.locator('#srs-uri').fill('sip:srs.example.com:5060')
  await dialog.getByRole('button', { name: 'Save' }).click()
  await expect(dialog).toBeHidden()
  const find = async () => (await listed<SiprecServer>(api, '/system/siprec/servers')).find((s) => s.name === name)
  await expect.poll(find).toBeTruthy()
  let made = (await find())!
  expect(made).toMatchObject({ uri: 'sip:srs.example.com:5060', priority: 7, enabled: true })

  await (await row(page, name)).getByRole('button', { name: `Edit server ${name}` }).click()
  const edit = page.getByRole('dialog')
  await expect(edit.locator('#srs-uri')).toHaveValue('sip:srs.example.com:5060')
  await edit.locator('#srs-uri').fill('sips:srs.example.com:5061')
  await edit.locator('#srs-enabled').click()
  await edit.getByRole('button', { name: 'Save' }).click()
  await expect(edit).toBeHidden()
  await expect.poll(async () => (await (await api.get(`/api/v1/system/siprec/servers/${made.id}`)).json()).uri).toBe('sips:srs.example.com:5061')
  made = await (await api.get(`/api/v1/system/siprec/servers/${made.id}`)).json()
  expect(made.enabled).toBe(false)
  expect(made.priority).toBe(7)

  acceptConfirm(page)
  await (await row(page, name)).getByRole('button', { name: `Delete server ${name}` }).click()
  await expect.poll(async () => (await api.get(`/api/v1/system/siprec/servers/${made.id}`)).status()).toBe(404)
})

test('a SIPREC recording rule is made, changed and deleted', async ({ page, api }) => {
  const name = unique('ui-srr')
  await page.goto('/admin/siprec')
  await settled(page)
  await page.getByRole('button', { name: 'New Rule' }).click()
  const dialog = page.getByRole('dialog')
  await dialog.locator('#srr-name').fill(name)
  await dialog.locator('#srr-caller').fill('^\\+4420')
  await dialog.locator('#srr-trunks').fill('ui-trunk-a, ui-trunk-b')
  await dialog.locator('#srr-direction').selectOption('inbound')
  await dialog.getByRole('button', { name: 'Save' }).click()
  await expect(dialog).toBeHidden()
  const find = async () => (await listed<SiprecRule>(api, '/system/siprec/rules')).find((r) => r.name === name)
  await expect.poll(find).toBeTruthy()
  let made = (await find())!
  expect(made).toMatchObject({
    enabled: true,
    caller_pattern: '^\\+4420',
    trunk_names: ['ui-trunk-a', 'ui-trunk-b'],
    direction: 'inbound',
  })
  expect(made.callee_pattern ?? null).toBeNull()

  // The caller filter moved to the callee, any trunk, either direction.
  await (await row(page, name)).getByRole('button', { name: `Edit rule ${name}` }).click()
  const edit = page.getByRole('dialog')
  await expect(edit.locator('#srr-trunks')).toHaveValue('ui-trunk-a, ui-trunk-b')
  await edit.locator('#srr-caller').fill('')
  await edit.locator('#srr-callee').fill('^1800')
  await edit.locator('#srr-trunks').fill('')
  await edit.locator('#srr-direction').selectOption('')
  await edit.getByRole('button', { name: 'Save' }).click()
  await expect(edit).toBeHidden()
  await expect.poll(async () => (await (await api.get(`/api/v1/system/siprec/rules/${made.id}`)).json()).callee_pattern).toBe('^1800')
  made = await (await api.get(`/api/v1/system/siprec/rules/${made.id}`)).json()
  expect(made.caller_pattern ?? null).toBeNull()
  expect(made.trunk_names ?? null).toBeNull()
  expect(made.direction ?? null).toBeNull()

  acceptConfirm(page)
  await (await row(page, name)).getByRole('button', { name: `Delete rule ${name}` }).click()
  await expect.poll(async () => (await api.get(`/api/v1/system/siprec/rules/${made.id}`)).status()).toBe(404)
})

type PushApp = {
  id: string
  provider: string
  team_id?: string
  key_id?: string
  topics?: string[]
  sandbox?: boolean
  endpoint?: string
  has_secret: boolean
}

// APNs: the API does not read the key, but a node signs with it, so a real
// P-256 PKCS#8 key made for the run.
test('a push app is made, changed and deleted', async ({ page, api }) => {
  const team = unique('UITEAM').toUpperCase()
  const key = generateKeyPairSync('ec', { namedCurve: 'P-256' }).privateKey.export({ type: 'pkcs8', format: 'pem' }) as string
  await page.goto('/admin/push-apps')
  await settled(page)
  await page.getByRole('button', { name: 'New App' }).click()
  const dialog = page.getByRole('dialog')
  await expect(dialog.locator('#pa-provider')).toHaveValue('apns')
  await dialog.locator('#pa-team').fill(team)
  await dialog.locator('#pa-key-id').fill('KEY1234567')
  await dialog.locator('#pa-topics').fill('com.example.ui.voip')
  await dialog.locator('#pa-secret').fill(key)
  await dialog.getByRole('button', { name: 'Save app' }).click()
  await expect(dialog).toBeHidden()
  const find = async () => (await listed<PushApp>(api, '/system/push-apps')).find((a) => a.team_id === team)
  await expect.poll(find).toBeTruthy()
  let made = (await find())!
  expect(made).toMatchObject({
    provider: 'apns',
    key_id: 'KEY1234567',
    topics: ['com.example.ui.voip'],
    sandbox: false,
    has_secret: true,
  })
  expect(JSON.stringify(made)).not.toContain('PRIVATE KEY')

  // Another topic and Apple's sandbox; the key left empty is kept.
  const label = `APNs ${team}`
  await (await row(page, label)).getByRole('button', { name: `Edit ${label}` }).click()
  const edit = page.getByRole('dialog')
  await expect(edit.locator('#pa-provider')).toBeDisabled()
  await expect(edit.locator('#pa-secret')).toHaveValue('')
  await edit.locator('#pa-topics').fill('com.example.ui.voip, com.example.ui2.voip')
  await edit.locator('#pa-sandbox').click()
  await edit.getByRole('button', { name: 'Save app' }).click()
  await expect(edit).toBeHidden()
  await expect.poll(async () => (await (await api.get(`/api/v1/system/push-apps/${made.id}`)).json()).sandbox).toBe(true)
  made = await (await api.get(`/api/v1/system/push-apps/${made.id}`)).json()
  expect(made.topics).toEqual(['com.example.ui.voip', 'com.example.ui2.voip'])
  expect(made.has_secret).toBe(true)

  acceptConfirm(page)
  await (await row(page, label)).getByRole('button', { name: `Delete ${label}` }).click()
  await expect.poll(async () => (await api.get(`/api/v1/system/push-apps/${made.id}`)).status()).toBe(404)
})
