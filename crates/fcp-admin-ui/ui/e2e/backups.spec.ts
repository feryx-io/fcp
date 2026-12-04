// The Backups page (docs/SCHEDULED_BACKUPS.md B2, B3a): a platform
// administrator adds an SFTP destination, keeps the password made for it, asks for a test
// and a backup (which wait for fcp-backup: none runs under this test), edits
// it without its key, downloads a snapshot, and deletes it. The admin under test runs on a
// local master key with a recovery key (crates/fcp-admin/tests/ui.rs), so the key card asks
// for the key to be downloaded and names the recovery key.
import { test, expect, admin, tenantAdmin, signIn, settled, DEFAULT_TENANT } from './fixtures'

test.afterEach(async ({ troubles }) => {
  expect(troubles, JSON.stringify(troubles, null, 2)).toEqual([])
})

test('a platform administrator sets up an off-site destination', async ({ page, api }) => {
  await signIn(page, admin())
  await settled(page)
  const nav = page.getByRole('navigation', { name: 'Main navigation' })
  await nav.getByRole('link', { name: 'Backups' }).click()
  await expect(page).toHaveURL(/\/admin\/backups$/)
  await settled(page)
  await expect(page.getByRole('heading', { name: 'Backups' })).toBeVisible()
  await expect(page.getByRole('button', { name: 'Download your master key' })).toBeVisible()
  await expect(page.getByText('Not downloaded yet.', { exact: false })).toBeVisible()
  await expect(page.getByText(/age1/).first()).toBeVisible()
  await expect(page.getByText('None yet: nothing is backed up off this machine.')).toBeVisible()
  // No backup service runs under this test, so restores cannot be on.
  await expect(page.getByText('The backup service is not reachable from the admin')).toBeVisible()

  await page.getByRole('button', { name: 'Add a destination' }).click()
  const dialog = page.getByRole('dialog')
  await dialog.getByLabel('Name').fill('Off site')
  await dialog.getByLabel('Host').fill('backup.example.com')
  await dialog.getByLabel('User').fill('fcp')
  await dialog.getByLabel('Directory').fill('/srv/fcp')
  await dialog.getByLabel('Private key').fill('-----BEGIN OPENSSH PRIVATE KEY-----\nabc\n-----END OPENSSH PRIVATE KEY-----\n')
  await dialog.getByRole('button', { name: 'Save destination' }).click()

  // The password made for it, shown once.
  const kept = page.getByRole('dialog', { name: 'Keep the repository password' })
  await expect(kept).toBeVisible()
  await expect(kept.getByLabel('Repository password')).toHaveText(/^[0-9a-f]{64}$/)
  await kept.getByRole('button', { name: 'Copy and close' }).click()

  const row = page.getByRole('row', { name: /Off site/ })
  await expect(row).toContainText('sftp:fcp@backup.example.com:/srv/fcp')
  await expect(row).toContainText('Daily at 02:00 UTC')
  await expect(row).toContainText('Never run')

  // Asked for: waiting for the service.
  await page.getByRole('button', { name: 'Test Off site' }).click()
  await page.getByRole('button', { name: 'Back up Off site now' }).click()
  await settled(page)
  // Both asks are written by the time their buttons settle, but not always
  // by the time the list is read: wait for the second.
  await expect
    .poll(async () => {
      const runs = await (await api.get('/api/v1/system/backups/runs')).json()
      const list = runs.data ?? runs
      return list.map((r: { kind: string }) => r.kind).sort()
    })
    .toEqual(['backup', 'test'])
  await expect(page.getByRole('row', { name: /Test · test/ })).toContainText('Waiting')

  // Edited without its key: the key stays.
  await page.getByRole('button', { name: 'Edit Off site' }).click()
  await expect(dialog.getByLabel('Private key')).toHaveValue('')
  await dialog.getByLabel('Name').fill('Off site, Ohio')
  // Weekly by a cron expression, in place of the daily time.
  await dialog.getByLabel('Cron schedule (UTC, optional)').fill('30 3 * * 0')
  await expect(dialog.getByLabel('Daily at (UTC)')).toBeDisabled()
  await dialog.getByRole('button', { name: 'Save destination' }).click()
  await expect(dialog).toBeHidden()
  const after = await (await api.get('/api/v1/system/backups/destinations')).json()
  const dest = (after.data ?? after)[0]
  expect(dest.name).toBe('Off site, Ohio')
  expect(dest.target.has_private_key).toBe(true)
  expect(dest.schedule.cron).toBe('30 3 * * 0')
  expect(new Date(dest.schedule.next_at).getUTCDay()).toBe(0)
  const weekly = page.getByRole('row', { name: /Off site, Ohio sftp:/ })
  await expect(weekly).toContainText('30 3 * * 0')
  await expect(weekly).toContainText('Next ')

  // B3a: its snapshots, and one made a download. The backup service is not
  // run under this test, so its three answers are stood in for here.
  await page.route(/\/api\/v1\/system\/backups\/destinations\/[^/]+\/snapshots(\?|$)/, (r) => r.fulfill({
    json: { data: [{
      run: 'bkr-6c2a7f0e-1d2b-4c3a-9f00-000000000001', time: '2026-11-27T02:00:00Z', release: '0.25.672',
      kek_id: null, host: 'fcp-backup', database: 'aaaa', files: 'bbbb', volumes: ['fcp-certs', 'voicemail-data'],
    }], next_cursor: null, total: 1 },
  }))
  let asked: unknown = null
  await page.route('**/api/v1/system/backups/destinations/*/snapshots/*/download', (r) => {
    asked = r.request().postDataJSON()
    return r.fulfill({ status: 202, json: { id: 'dl.tok', state: 'building', size: null, error: null, file_url: null } })
  })
  await page.route('**/api/v1/system/backups/downloads/*', (r) => r.fulfill({
    json: { id: 'dl.tok', state: 'ready', size: 2048, error: null, file_url: '/backups/downloads/dl/tok' },
  }))
  await page.getByRole('button', { name: 'Snapshots in Off site, Ohio' }).click()
  const snaps = page.getByRole('dialog', { name: 'Snapshots in Off site, Ohio' })
  await expect(snaps.getByRole('row', { name: /0\.25\.672/ })).toContainText('database, fcp-certs, voicemail-data')
  await snaps.getByRole('button', { name: /Choose the snapshot/ }).click()
  await snaps.getByRole('button', { name: 'Make the download' }).click()
  await expect(snaps.getByRole('link', { name: 'save it' })).toHaveAttribute('href', '/backups/downloads/dl/tok')
  await expect(snaps).toContainText('2.0 KiB')
  // B3b: a volume's files are put back only with restores on.
  await expect(snaps.getByRole('button', { name: 'Put back voicemail-data' })).toBeDisabled()
  await expect(snaps.getByText('Restores are off')).toBeVisible()
  // B3c: the whole system, likewise.
  await expect(snaps.getByText('Restores of the whole system are off')).toBeVisible()
  await expect(snaps.getByRole('button', { name: 'Restore the system' })).toHaveCount(0)
  expect(asked).toEqual({})
  await snaps.getByRole('button', { name: 'Close' }).first().click()
  await expect(snaps).toBeHidden()

  // B4: a directory, and its check asked for.
  await page.getByRole('button', { name: 'Add a destination' }).click()
  await dialog.getByLabel('Name').fill('Share')
  await dialog.getByLabel('Where').click()
  await page.getByRole('option', { name: 'A directory (a share or a disk)' }).click()
  await dialog.getByLabel('Directory in the backup service').fill('/mnt/backups/fcp')
  await dialog.getByRole('button', { name: 'Save destination' }).click()
  await page.getByRole('dialog', { name: 'Keep the repository password' }).getByRole('button', { name: 'Copy and close' }).click()
  await expect(page.getByRole('row', { name: /Share/ })).toContainText('/mnt/backups/fcp')
  await page.getByRole('button', { name: 'Check Share' }).click()
  await expect(page.getByRole('row', { name: /Check · now/ })).toContainText('Waiting')
  page.once('dialog', (d) => d.accept())
  await page.getByRole('button', { name: 'Delete Share' }).click()
  await expect(page.getByRole('row', { name: /Share/ })).toHaveCount(0)

  page.once('dialog', (d) => d.accept())
  await page.getByRole('button', { name: 'Delete Off site, Ohio' }).click()
  await expect(page.getByText('None yet: nothing is backed up off this machine.')).toBeVisible()
})

// A tenant administrator's Backups (Q9): the schedule and their own lost
// files, never the destinations.
// B5: every tenant's sites and what their links last said, whichever tenant
// is picked. No site runs under this test, so the list is stood in for.
test("a platform administrator sees every tenant's sites' backups", async ({ page, api }) => {
  const listed = await (await api.get('/api/v1/tenants')).json()
  const other = (listed.data ?? listed).find((t: { id: string }) => t.id !== DEFAULT_TENANT)
  const site = (id: string, tenant: string, name: string, backups: unknown[]) => ({
    id, tenant_id: tenant, name, status: 'active', created_at: 0, updated_at: 0, versions: {}, nodes: [], backups,
  })
  await page.route('**/api/v1/cluster/sites', (r) => r.fulfill({ json: { available: true, sites: [
    site('site-00000000-0000-0000-0000-00000000000a', DEFAULT_TENANT, 'Head office', [{
      destination_id: 'bkd-00000000-0000-0000-0000-00000000000b', name: 'Basement NAS', kind: 'directory',
      enabled: true, scheduled: true, overdue: true, last_success_at: null, last_run_state: 'failed', last_run_at: null,
    }]),
    site('site-00000000-0000-0000-0000-00000000000c', other?.id ?? 'tenant-elsewhere', 'Warehouse', []),
  ] } }))
  await signIn(page, admin())
  await settled(page)
  await page.goto('/admin/backups')
  await settled(page)
  await expect(page.getByText('Each site backs itself up')).toBeVisible()
  const head = page.getByRole('row', { name: /Head office/ })
  await expect(head).toContainText('Basement NAS')
  await expect(head).toContainText('Overdue')
  const warehouse = page.getByRole('row', { name: /Warehouse/ })
  await expect(warehouse).toContainText('No backups set up')
  if (other) await expect(warehouse).toContainText(other.name)
})

test('a tenant administrator sees the schedule and their lost files', async ({ page }) => {
  await signIn(page, tenantAdmin())
  await settled(page)
  const nav = page.getByRole('navigation', { name: 'Main navigation' })
  await nav.getByRole('link', { name: 'Backups' }).click()
  await expect(page).toHaveURL(/\/admin\/backups$/)
  await settled(page)
  await expect(page.getByRole('heading', { name: 'Schedule' })).toBeVisible()
  await expect(page.getByText('No scheduled backups.')).toBeVisible()
  await expect(page.getByText('Nothing is missing.')).toBeVisible()
  await expect(page.getByText('Restores are not available right now')).toBeVisible()
  await expect(page.getByRole('button', { name: 'Add a destination' })).toHaveCount(0)
})
