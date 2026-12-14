// System › Configuration (docs/CONFIGURATION_IN_DATABASE.md §4, C4): a
// platform administrator finds a key by search, sets a live key for a kind
// and sees its value and source, sets and removes a node's own value, sees
// a restart key's nodes before saving and the banner on every System page,
// drains and restarts a node, replaces a secret without ever seeing it,
// types a lifeline back, reverts a change from the history, downloads an
// export, checks and imports a document, and settles the conflict an
// import leaves. The harness (crates/fcp-admin/tests/ui.rs) keeps a serving
// registrar, `ui-reg-1`, whose beacon says `sip.tcp_bind` waits for its
// restart.
import { readFile } from 'node:fs/promises'
import { test, expect, admin, tenantAdmin, signIn, settled, type Page, type Trouble } from './fixtures'
import type { APIRequestContext } from '@playwright/test'

const withServices = !!process.env.FCP_UI_SERVICES

async function effective(api: APIRequestContext, kind: string, key: string) {
  const res = await api.get(`/api/v1/system/settings?service=${kind}`)
  expect(res.status()).toBe(200)
  const body = await res.json()
  return body.services[0].settings.find((s: { key: string }) => s.key === key)
}

async function openService(page: Page, label: string, section: string) {
  await page.getByRole('tab', { name: 'By service' }).click()
  await page.getByRole('list', { name: 'Services' }).getByRole('button', { name: label }).click()
  await page.getByRole('button', { name: `Section ${section}` }).click()
}

async function saveAll(page: Page) {
  await page.getByRole('button', { name: 'Review and save' }).click()
  const dialog = page.getByRole('dialog')
  await expect(dialog.getByText('Valid', { exact: true })).toBeVisible()
  return dialog
}

/** Only the answers a test meant to provoke. */
const expectOnly = (troubles: Trouble[], allowed: RegExp[]) =>
  expect(troubles.filter((t) => !allowed.some((a) => a.test(t.what))), JSON.stringify(troubles, null, 2)).toEqual([])

test('a key is found, set for a kind and on a node, and removed', async ({ page, api, troubles }) => {
  test.skip(!withServices, 'needs the registrar the harness keeps (Redis)')
  await signIn(page, admin())
  await settled(page)
  const nav = page.getByRole('navigation', { name: 'Main navigation' })
  await expect(nav.getByRole('link', { name: 'System Settings' })).toHaveCount(0)
  await nav.getByRole('link', { name: 'Configuration' }).click()
  await expect(page).toHaveURL(/\/admin\/configuration/)
  await expect(page.getByRole('heading', { name: 'Configuration' })).toBeVisible()

  // Search across every key and description.
  await page.getByRole('textbox', { name: 'Search settings' }).fill('auth_block_secs')
  const results = page.getByLabel('Search results')
  await expect(results.getByText(/settings? match/)).toBeVisible()
  await expect(results.locator('[data-setting="sip.auth_block_secs"]').first()).toBeVisible()
  // What the store keeps outside it too, with why.
  await page.getByRole('textbox', { name: 'Search settings' }).fill('database_url')
  const kept = results.locator('[data-setting="storage.database_url"]').first()
  await expect(kept.getByText('bootstrap', { exact: true })).toBeVisible()
  await expect(kept.getByText(/^Read before the database is reached/)).toBeVisible()
  await page.getByRole('textbox', { name: 'Search settings' }).fill('')

  // A live key for every registrar.
  await openService(page, 'Registrars', 'sip')
  const block = page.locator('[data-setting="sip.auth_block_secs"]')
  await expect(block.getByTestId('effective-sip.auth_block_secs')).toContainText('900')
  await expect(block.getByTestId('effective-sip.auth_block_secs')).toContainText('from default')
  await expect(block.getByText('live', { exact: true })).toBeVisible()
  await block.getByRole('textbox', { name: 'sip.auth_block_secs' }).fill('1200')
  await expect(page.getByText('1 unsaved change')).toBeVisible()
  let dialog = await saveAll(page)
  await expect(dialog.getByRole('cell', { name: '1200' })).toBeVisible()
  await expect(dialog.getByText('Takes it live: ui-reg-1')).toBeVisible()
  await dialog.getByRole('button', { name: 'Save' }).click()
  await expect(page.getByRole('status').filter({ hasText: /Saved as change \d+/ })).toBeVisible()
  await expect(block.getByTestId('effective-sip.auth_block_secs')).toContainText('1200')
  await expect(block.getByTestId('effective-sip.auth_block_secs')).toContainText('from Registrars')
  expect((await effective(api, 'registrar', 'sip.auth_block_secs')).value).toBe(1200)

  // A node's own value, then removed: back to its kind's.
  await page.getByRole('button', { name: 'Section admission' }).click()
  const calls = page.locator('[data-setting="admission.max_concurrent_calls"]')
  await calls.getByRole('combobox', { name: 'Set admission.max_concurrent_calls on a node' }).click()
  await page.getByRole('option', { name: 'ui-reg-1' }).click()
  await calls.getByRole('textbox', { name: 'ui-reg-1 admission.max_concurrent_calls' }).fill('500')
  dialog = await saveAll(page)
  await expect(dialog.getByRole('cell', { name: /ui-reg-1/ })).toBeVisible()
  await dialog.getByRole('button', { name: 'Save' }).click()
  await expect(page.getByRole('status').filter({ hasText: /Saved as change/ })).toBeVisible()
  await expect.poll(async () => (await effective(api, 'registrar', 'admission.max_concurrent_calls')).nodes)
    .toEqual([{ node: 'ui-reg-1', value: 500, reference: null }])
  await calls.getByRole('button', { name: 'Remove ui-reg-1 admission.max_concurrent_calls' }).click()
  dialog = await saveAll(page)
  await expect(dialog.getByText('removed: back to the layer below')).toBeVisible()
  await dialog.getByRole('button', { name: 'Save' }).click()
  await expect.poll(async () => (await effective(api, 'registrar', 'admission.max_concurrent_calls')).nodes ?? [])
    .toEqual([])
  expect(troubles, JSON.stringify(troubles, null, 2)).toEqual([])
})

test('a restart key names its nodes, the banner says so, and a node is drained and restarted', async ({ page, troubles }) => {
  test.skip(!withServices, 'needs the registrar the harness keeps (Redis)')
  await signIn(page, admin())
  await page.goto('/admin/configuration')
  await settled(page)

  // The banner, on this System page and another.
  const banner = page.getByRole('alert', { name: 'Restart needed' })
  await expect(banner).toContainText('ui-reg-1')
  await expect(banner).toContainText('sip.tcp_bind')
  await page.getByRole('navigation', { name: 'Main navigation' }).getByRole('link', { name: 'Services' }).click()
  await expect(page.getByRole('alert', { name: 'Restart needed' })).toContainText('ui-reg-1')
  // Not on a page outside System.
  await page.getByRole('navigation', { name: 'Main navigation' }).getByRole('link', { name: 'Users' }).click()
  await expect(page.getByRole('heading', { name: 'Users' }).first()).toBeVisible()
  await expect(page.getByRole('alert', { name: 'Restart needed' })).toHaveCount(0)
  await page.goto('/admin/configuration')

  // A restart-only key: the save dialog names the node that needs one.
  await openService(page, 'Registrars', 'sip')
  const bind = page.locator('[data-setting="sip.tcp_bind"]')
  await expect(bind.getByText('restart (socket)', { exact: true })).toBeVisible()
  await bind.getByRole('textbox', { name: 'sip.tcp_bind' }).fill('0.0.0.0:5070')
  const dialog = await saveAll(page)
  await expect(dialog.getByText('Needs a restart to take it')).toBeVisible()
  await expect(dialog.getByText(/ui-reg-1.*sip\.tcp_bind/)).toBeVisible()
  await dialog.getByRole('button', { name: 'Save' }).click()
  await expect(page.getByRole('status').filter({ hasText: /needs a restart/ })).toBeVisible()

  // By node: what it applied, its drift and pins, and drain and restart.
  await page.getByRole('alert', { name: 'Restart needed' }).getByRole('link', { name: 'ui-reg-1' }).click()
  await expect(page.getByRole('tab', { name: 'By node' })).toHaveAttribute('aria-selected', 'true')
  await expect(page.getByText('fetched from the admin')).toBeVisible()
  await expect(page.getByText('behind', { exact: true }).first()).toBeVisible()
  await expect(page.locator('code', { hasText: 'registrar.digest_uri_check' }).first()).toBeVisible()
  await expect(page.getByText('Remove them from the node')).toBeVisible()
  await expect(page.locator('[data-setting="sip.udp_bind"]').getByText('pinned', { exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'Drain and restart' }).click()
  let ask = page.getByRole('dialog')
  await ask.getByRole('button', { name: 'Drain and restart' }).click()
  await expect(ask.getByText(/Asked: ui-reg-1/)).toBeVisible()
  await ask.getByRole('button', { name: 'Done' }).click()
  // Asked again while it (never) comes back: one node of a kind at a time.
  await page.getByRole('button', { name: 'Drain and restart' }).click()
  ask = page.getByRole('dialog')
  await ask.getByRole('button', { name: 'Drain and restart' }).click()
  await expect(ask.getByRole('alert')).toContainText('is restarting')
  await ask.getByRole('button', { name: 'Cancel' }).click()
  expectOnly(troubles, [/POST \/api\/v1\/system\/settings\/nodes\/ui-reg-1\/restart answered 409/])
})

test('a secret is replaced unseen and a lifeline is typed back', async ({ page, api, troubles }) => {
  await signIn(page, admin())
  await page.goto('/admin/configuration?kind=admin')
  await settled(page)
  await page.getByRole('button', { name: 'Section api' }).click()
  const token = page.locator('[data-setting="api.auth_token"]')
  await expect(token.getByText('lifeline', { exact: true })).toBeVisible()
  await expect(token.getByText('secret', { exact: true })).toBeVisible()
  for (const secret of ['ui-config-token-one-0123456789abcdef', 'ui-config-token-two-0123456789abcdef']) {
    await token.getByRole('button', { name: 'Replace api.auth_token' }).click()
    const input = token.getByLabel('api.auth_token', { exact: true })
    await expect(input).toHaveAttribute('type', 'password')
    await input.fill(secret)
    const dialog = await saveAll(page)
    await expect(dialog.getByText('replaced (hidden)')).toBeVisible()
    const save = dialog.getByRole('button', { name: 'Save' })
    await expect(save).toBeDisabled()
    await dialog.getByLabel('Type api.auth_token back').fill(secret)
    await expect(save).toBeEnabled()
    await save.click()
    await expect(page.getByRole('status').filter({ hasText: /Saved as change/ })).toBeVisible()
    await expect(token.getByTestId('effective-api.auth_token')).toContainText('set')
    expect(await page.content()).not.toContain(secret)
  }
  const kept = await effective(api, 'admin', 'api.auth_token')
  expect(kept.set).toBe(true)
  expect(kept.value ?? null).toBeNull()
  // The history says it changed, never what to.
  await page.getByRole('tab', { name: 'History' }).click()
  await expect(page.getByRole('list', { name: 'Changes' })).toContainText('api.auth_token')
  expect(await page.content()).not.toContain('ui-config-token')
  expect(troubles, JSON.stringify(troubles, null, 2)).toEqual([])
})

test('a change is reverted from the history', async ({ page, api, troubles }) => {
  test.skip(!withServices, 'follows the first test')
  await signIn(page, admin())
  await page.goto('/admin/configuration?tab=history')
  await settled(page)
  const change = page.getByRole('list', { name: 'Changes' }).getByRole('listitem')
    .filter({ hasText: 'sip.auth_block_secs' }).first()
  await change.getByRole('button', { name: /^Change \d+/ }).click()
  await expect(change.getByRole('cell', { name: '1200' })).toBeVisible()
  await change.getByRole('button', { name: /Revert change/ }).click()
  const dialog = page.getByRole('dialog')
  await dialog.getByRole('button', { name: 'Revert' }).click()
  await expect(dialog).toHaveCount(0)
  await expect.poll(async () => (await effective(api, 'registrar', 'sip.auth_block_secs')).set).toBe(false)
  await expect(page.getByRole('list', { name: 'Changes' }).getByText(/reverts \d+/).first()).toBeVisible()
  expect(troubles, JSON.stringify(troubles, null, 2)).toEqual([])
})

test('the configuration is exported, a document checked and imported, and a conflict settled', async ({ page, api, troubles }) => {
  await signIn(page, admin())
  await page.goto('/admin/configuration?tab=import')
  await settled(page)

  // Export.
  const [download] = await Promise.all([
    page.waitForEvent('download'),
    page.getByRole('button', { name: 'Download' }).click(),
  ])
  expect(download.suggestedFilename()).toBe('fcp-settings.toml')
  const text = await readFile(await download.path(), 'utf8')
  expect(text).toContain('[export]')
  expect(text).not.toContain('ui-config-token')

  // A refused document says why.
  const toml = page.getByRole('textbox', { name: 'TOML' })
  await toml.fill('[service.registrar.sip]\nmax_auth_failures_per_source = "many"\n')
  await page.getByRole('button', { name: 'Check' }).click()
  await expect(page.getByRole('alert').filter({ hasText: 'max_auth_failures_per_source' })).toBeVisible()

  // Checked dry, then imported.
  await toml.fill('[service.registrar.sip]\nmax_auth_failures_per_source = 33\n')
  await page.getByRole('button', { name: 'Check' }).click()
  const result = page.getByLabel('Import result')
  await expect(result).toContainText('It would write: 1')
  await expect(result.getByRole('cell', { name: 'sip.max_auth_failures_per_source' })).toBeVisible()
  expect((await effective(api, 'registrar', 'sip.max_auth_failures_per_source')).set).toBe(false)
  await page.getByRole('button', { name: 'Import' }).click()
  await expect(result).toContainText('Written: 1')
  expect((await effective(api, 'registrar', 'sip.max_auth_failures_per_source')).value).toBe(33)

  // A registrar's file that disagrees: a conflict, settled from the page.
  await page.getByRole('combobox', { name: 'What it is' }).click()
  await page.getByRole('option', { name: 'A Registrars file' }).click()
  await toml.fill('[sip]\nmax_auth_failures_per_source = 40\n')
  await page.getByRole('button', { name: 'Check' }).click()
  await expect(result).toContainText('conflicts: 1')
  await page.getByRole('button', { name: 'Import' }).click()
  await expect(result).toContainText('conflicts: 1')
  const conflict = page.getByRole('list', { name: 'Conflicts' }).locator('[data-conflict="sip.max_auth_failures_per_source"]')
  await expect(conflict).toContainText('33')
  await expect(conflict).toContainText('40')
  await conflict.locator('li').filter({ hasText: '40' }).getByRole('button', { name: 'Use this' }).click()
  await expect(conflict).toHaveCount(0)
  expect((await effective(api, 'registrar', 'sip.max_auth_failures_per_source')).value).toBe(40)
  expectOnly(troubles, [/POST \/api\/v1\/system\/settings\/import answered 400/])
})

test("a tenant's administrator has no Configuration", async ({ page, troubles }) => {
  await signIn(page, tenantAdmin())
  await settled(page)
  const nav = page.getByRole('navigation', { name: 'Main navigation' })
  await expect(nav.getByRole('link', { name: 'Configuration' })).toHaveCount(0)
  await expect(page.getByRole('alert', { name: 'Restart needed' })).toHaveCount(0)
  expect(troubles, JSON.stringify(troubles, null, 2)).toEqual([])
})
