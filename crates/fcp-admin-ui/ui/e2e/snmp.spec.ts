// System › SNMP (docs/SNMP.md §3, N6), against the stand-in manager
// crates/fcp-admin/tests/ui.rs starts and the alarms it seeds: a platform
// administrator sees the active alarms on the dashboard and the page,
// acknowledges one with a note and takes it back, adds a v2c destination
// with a filter, sends it a test trap (ui.rs checks the manager took it),
// edits it to v3 without retyping the community, reads the recent traps,
// the catalog, the engines and the thresholds, and removes the destination.
import { test, expect, admin, signIn, settled } from './fixtures'

test.afterEach(async ({ troubles }) => {
  expect(troubles, JSON.stringify(troubles, null, 2)).toEqual([])
})

const manager = () => {
  const [host, port, community] = (process.env.FCP_UI_SNMP ?? '').split(':')
  return { host, port, community }
}

async function openSnmp(page: import('@playwright/test').Page) {
  await page.getByRole('navigation', { name: 'Main navigation' }).getByRole('link', { name: 'SNMP', exact: true }).click()
  await expect(page).toHaveURL(/\/admin\/snmp/)
  await settled(page)
}

test('a platform administrator works the alarms and a destination', async ({ page, api }) => {
  page.on('dialog', (d) => d.accept())
  await signIn(page, admin())
  await settled(page)

  // The dashboard counts what is raised.
  const tile = page.getByRole('link').filter({ hasText: 'Active alarms' })
  await expect(tile).toContainText('1 critical')
  await expect(tile).toContainText('1 major')
  await expect(tile).toContainText('2 not acknowledged')

  await openSnmp(page)
  await expect(page.getByRole('heading', { name: 'SNMP', exact: true })).toBeVisible()

  // Acknowledged with a note, then taken back.
  const active = page.getByRole('table', { name: 'Active alarms' })
  const trunk = active.getByRole('row').filter({ hasText: 'Trunk ui-carrier is down' })
  await expect(trunk).toContainText('critical')
  await trunk.getByRole('button', { name: 'Acknowledge fcpTrunkDown/ui-carrier@sbc-1' }).click()
  await page.locator('#ack-note').fill('carrier ticket 4471')
  await page.getByRole('dialog').getByRole('button', { name: 'Acknowledge', exact: true }).click()
  await expect(page.getByRole('status').filter({ hasText: 'Acknowledged.' })).toBeVisible()
  await expect(trunk).toContainText('carrier ticket 4471')
  const listed = await (await api.get('/api/v1/system/snmp/alarms')).json()
  const row = listed.data.find((a: { alarm_id: string }) => a.alarm_id === 'fcpTrunkDown/ui-carrier@sbc-1')
  expect(row.acknowledged_note).toBe('carrier ticket 4471')
  await trunk.getByRole('button', { name: 'Take the acknowledgement of fcpTrunkDown/ui-carrier@sbc-1 away' }).click()
  await expect(page.getByRole('status').filter({ hasText: 'No longer acknowledged.' })).toBeVisible()
  await expect(trunk.getByRole('button', { name: /^Acknowledge/ })).toBeVisible()

  // The history has them too.
  await page.getByRole('switch', { name: 'Show the alarm history' }).click()
  await expect(page.getByRole('table', { name: 'Alarm history' }).getByRole('row').filter({ hasText: 'The SIP certificate ends in 10 days' })).toBeVisible()

  // A v2c destination with a filter, and its test trap.
  await page.getByRole('tab', { name: 'Destinations' }).click()
  await page.getByRole('button', { name: 'Add destination' }).click()
  await page.locator('#snmp-name').fill('UI NOC')
  await page.locator('#snmp-host').fill(manager().host)
  await page.locator('#snmp-port').fill(manager().port)
  await page.getByRole('combobox', { name: 'Version' }).click()
  await page.getByRole('option', { name: 'SNMPv2c' }).click()
  await page.locator('#snmp-community').fill(manager().community)
  await page.getByRole('combobox', { name: 'Least severity' }).click()
  await page.getByRole('option', { name: 'warning', exact: true }).click()
  await page.locator('#snmp-include').fill('call.*')
  await page.getByRole('switch', { name: 'Also what happens at sites' }).click()
  await page.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(page.getByRole('status').filter({ hasText: 'Saved UI NOC.' })).toBeVisible()
  const destinations = page.getByRole('table', { name: 'Destinations' })
  const noc = destinations.getByRole('row').filter({ hasText: 'UI NOC' })
  await expect(noc).toContainText('≥ warning')
  await expect(noc).toContainText('+call.*')
  await expect(noc).toContainText('with sites')
  const kept = await (await api.get('/api/v1/system/snmp/destinations')).json()
  expect(JSON.stringify(kept)).not.toContain(manager().community)

  await noc.getByRole('button', { name: 'Send a test trap to UI NOC' }).click()
  await expect(page.getByRole('status').filter({ hasText: 'Test trap to UI NOC: sent' })).toBeVisible()

  // A filter that names nothing is refused, and says why.
  await noc.getByRole('button', { name: 'Edit UI NOC' }).click()
  await page.locator('#snmp-include').fill('nothing.at_all')
  await page.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(page.getByRole('alert')).toContainText('names no event type')
  await page.locator('#snmp-include').fill('call.*')

  // To v3 and back to the list, its secrets never shown.
  await page.getByRole('combobox', { name: 'Version' }).click()
  await page.getByRole('option', { name: 'SNMPv3' }).click()
  await page.locator('#snmp-user').fill('noc')
  await page.locator('#snmp-auth-password').fill('noc-auth-pass')
  await page.locator('#snmp-privacy-password').fill('noc-priv-pass')
  await page.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(noc).toContainText('v3 noc (sha256, aes128)')
  const edited = await (await api.get('/api/v1/system/snmp/destinations')).json()
  expect(JSON.stringify(edited)).not.toContain('noc-auth-pass')

  // What it was sent.
  await noc.getByRole('button', { name: 'Traps sent to UI NOC' }).click()
  await expect(page.getByRole('dialog').getByRole('table', { name: 'Traps sent' })).toBeVisible()
  await page.keyboard.press('Escape')

  // The recent traps across destinations.
  await page.getByRole('tab', { name: 'Recent traps' }).click()
  await expect(page.getByRole('table', { name: 'Recent traps' }).getByRole('row').filter({ hasText: 'trunk.health_changed' })).toBeVisible()

  // The catalog, searched.
  await page.getByRole('tab', { name: 'Catalog' }).click()
  await page.getByRole('textbox', { name: 'Search the catalog' }).fill('fcpTrunkDown')
  await expect(page.getByRole('table', { name: 'Traps' }).getByRole('row').filter({ hasText: 'fcpTrunkDown' }).first()).toBeVisible()
  await page.getByRole('combobox', { name: 'Show' }).click()
  await page.getByRole('option', { name: 'Events' }).click()
  await page.getByRole('textbox', { name: 'Search the catalog' }).fill('call.ended')
  await expect(page.getByRole('table', { name: 'Events' }).getByRole('row').filter({ hasText: 'call.ended' })).toContainText('Not sent')

  // Engines, when the harness has a Redis for the services.
  await page.getByRole('tab', { name: 'Engines' }).click()
  await expect(page.getByRole('table', { name: 'Engines' })).toBeVisible()
  if (process.env.FCP_UI_SERVICES) {
    await expect(page.getByRole('table', { name: 'Engines' }).getByRole('row').nth(1)).toContainText(/[0-9a-f]{10,}/)
  }

  // Thresholds, read from the admin's settings.
  await page.getByRole('tab', { name: 'Thresholds' }).click()
  await expect(page.getByRole('table', { name: 'Thresholds' }).getByRole('row').filter({ hasText: 'alarms.redis_memory_percent' })).toBeVisible()
  await expect(page.getByRole('link', { name: 'Edit in Configuration' })).toHaveAttribute('href', /configuration\?tab=services&kind=admin/)

  // Removed.
  await page.getByRole('tab', { name: 'Destinations' }).click()
  await destinations.getByRole('row').filter({ hasText: 'UI NOC' }).getByRole('button', { name: 'Remove UI NOC' }).click()
  await expect(page.getByRole('status').filter({ hasText: 'Removed UI NOC.' })).toBeVisible()
  await expect(destinations.getByRole('row').filter({ hasText: 'UI NOC' })).toHaveCount(0)
})
