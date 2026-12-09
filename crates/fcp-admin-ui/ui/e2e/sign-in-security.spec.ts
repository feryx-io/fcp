// System › Sign-in security (docs/SIGN_IN_SECURITY.md S3): a platform
// administrator changes the limits, adds and removes an allow rule, lifts a
// blocked SIP source (stood in: no SIP node runs under this test), and
// unlocks an account the stored web lockout locked. The limits are put back
// at the end, so no other spec meets them.
import { test, expect, admin, signIn, settled, DEFAULT_TENANT } from './fixtures'

test.afterEach(async ({ troubles }) => {
  expect(troubles, JSON.stringify(troubles, null, 2)).toEqual([])
})

test('a platform administrator keeps sign-in security', async ({ page, api }) => {
  const before = await (await api.get('/api/v1/system/sign-in-security')).json()
  await signIn(page, admin())
  await settled(page)
  const nav = page.getByRole('navigation', { name: 'Main navigation' })
  await nav.getByRole('link', { name: 'Sign-in security' }).click()
  await expect(page).toHaveURL(/\/admin\/sign-in-security$/)
  await settled(page)
  await expect(page.getByRole('heading', { name: 'Sign-in security' })).toBeVisible()

  // The limits: two failed web sign-ins lock an account; ten SIP failures.
  await page.getByLabel('SIP failures').fill('10')
  await page.getByLabel('Web sign-in failures').fill('2')
  // A source that comes back: denied after its fourth block, for two days.
  await page.getByLabel('Deny after this many blocks').fill('4')
  await page.getByLabel('Denied for (days)').fill('2')
  // A source challenged 40 times in five minutes that never signs in.
  await page.getByLabel('Unanswered challenges').fill('40')
  await page.getByLabel('Within (minutes)').fill('5')
  await page.getByRole('button', { name: 'Save limits' }).click()
  await expect(page.getByText(/^Saved\. Every node/)).toBeVisible()
  const saved = await (await api.get('/api/v1/system/sign-in-security')).json()
  expect(saved.sip.max_failures).toBe(10)
  expect(saved.web.max_failed_attempts).toBe(2)
  expect(saved.sip.deny_after_blocks).toBe(4)
  expect(saved.sip.deny_secs).toBe(2 * 86400)
  expect(saved.sip.escalate).toBe(true)
  expect(saved.sip.max_unanswered).toBe(40)
  expect(saved.sip.unanswered_window_secs).toBe(300)

  // An allow rule for an office's NAT, and gone again.
  await page.getByLabel('Address or network', { exact: true }).fill('203.0.113.0/24')
  await page.getByLabel('Note', { exact: true }).fill('HQ NAT')
  await page.getByRole('button', { name: 'Add rule' }).click()
  const rule = page.getByRole('row', { name: /203\.0\.113\.0\/24/ })
  await expect(rule).toContainText('allow')
  await expect(rule).toContainText('HQ NAT')
  // Edited in place: a new note and an expiry, then the expiry cleared
  // again (for ever) — the same rule each time.
  await page.getByRole('button', { name: 'Edit the rule for 203.0.113.0/24' }).click()
  await expect(page.getByLabel('Address or network', { exact: true })).toHaveValue('203.0.113.0/24')
  await expect(page.getByLabel('Note', { exact: true })).toHaveValue('HQ NAT')
  await page.getByLabel('Note', { exact: true }).fill('HQ NAT, second line')
  await page.getByLabel('Expires (empty: never)', { exact: true }).fill('2031-01-02T03:04')
  await page.getByRole('button', { name: 'Save rule' }).click()
  await expect(rule).toContainText('HQ NAT, second line')
  await expect(rule).not.toContainText('Never')
  await page.getByRole('button', { name: 'Edit the rule for 203.0.113.0/24' }).click()
  await page.getByLabel('Expires (empty: never)', { exact: true }).fill('')
  await page.getByRole('button', { name: 'Save rule' }).click()
  await expect(rule).toContainText('Never')
  await expect(page.getByRole('button', { name: 'Add rule' })).toBeVisible()
  const listed = await (await api.get('/api/v1/system/sign-in-security/rules')).json()
  expect(listed.data.filter((r: { network: string }) => r.network === '203.0.113.0/24')).toHaveLength(1)
  await page.getByRole('button', { name: 'Remove the rule for 203.0.113.0/24' }).click()
  await expect(rule).toBeHidden()

  // A blocked source, with the usernames it tried, lifted.
  let lifted = ''
  await page.route('**/api/v1/system/sign-in-security/blocked**', (r) => {
    if (r.request().method() === 'DELETE') {
      lifted = decodeURIComponent(r.request().url().split('/').pop() ?? '')
      return r.fulfill({ status: 204 })
    }
    return r.fulfill({ json: { data: lifted ? [] : [{
      id: 'sipblk-1', source: '198.51.100.7', node: 'cm-docker-01', site_id: null, failures: 10,
      usernames: ['admin', '100'], realm: 'fcp.local', blocked_at: '2026-11-28T20:00:00Z',
      until: '2026-11-28T20:15:00Z', secs_left: 600, unblocked_at: null, unblocked_by: null,
      repeat: 2, reason: 'unanswered', rule: null,
    }], next_cursor: null } })
  })
  await page.reload()
  await settled(page)
  const blocked = page.getByRole('row', { name: /198\.51\.100\.7/ })
  await expect(blocked).toContainText('admin, 100')
  await expect(blocked).toContainText('10 min')
  await expect(blocked).toContainText('repeat 2')
  await expect(blocked).toContainText('10 unanswered')

  // A rule made from the block's row: its source in the form, denied.
  await page.getByRole('button', { name: 'Create a rule for 198.51.100.7' }).click()
  await expect(page.getByLabel('Address or network', { exact: true })).toHaveValue('198.51.100.7')
  await expect(page.getByLabel('Note', { exact: true })).toHaveValue(/From a block on cm-docker-01 \(tried admin, 100\)/)
  await page.getByRole('button', { name: 'Add rule' }).click()
  const denied = page.getByRole('row', { name: /198\.51\.100\.7\/32/ })
  await expect(denied).toContainText('deny')
  await page.getByRole('button', { name: 'Remove the rule for 198.51.100.7/32' }).click()
  await expect(denied).toBeHidden()
  await page.getByRole('button', { name: 'Unblock 198.51.100.7' }).click()
  await expect.poll(() => lifted).toBe('198.51.100.7')
  await expect(page.getByText('No source is blocked.')).toBeVisible()

  // An account locked by two wrong passwords, unlocked here.
  const made = await api.post('/api/v1/users', {
    headers: { 'x-fcp-tenant-id': DEFAULT_TENANT },
    data: { username: 'lockedout', password: 'Locked-out-2026!' },
  })
  expect(made.status()).toBe(201)
  for (let i = 0; i < 2; i++) {
    const wrong = await page.request.post('/api/v1/auth/login', {
      data: { username: 'lockedout', password: 'not-the-password-1!' },
    })
    expect(wrong.status()).toBe(401)
  }
  await page.reload()
  await settled(page)
  // Where the failures came from: this browser's address.
  const locked = page.getByRole('table', { name: 'Locked accounts' }).getByRole('row', { name: /lockedout/ })
  await expect(locked).toBeVisible()
  await expect(locked).toContainText(/127\.0\.0\.1|::1/)
  // Kept in the lockout history, counted once, with the address.
  const history = page.getByRole('table', { name: 'Lockouts by account or address' }).getByRole('row', { name: /lockedout/ })
  await expect(history).toContainText('Account')
  await expect(history).toContainText(/127\.0\.0\.1|::1/)
  await page.getByRole('button', { name: 'Unlock lockedout' }).click()
  await expect(page.getByText('No account is locked.')).toBeVisible()

  // Every lockout, ten a page, lifted by the administrator.
  await page.getByRole('combobox', { name: 'Show' }).click()
  await page.getByRole('option', { name: 'Every lockout' }).click()
  await page.getByRole('combobox', { name: 'Every lockout: rows per page' }).click()
  await page.getByRole('option', { name: '10', exact: true }).click()
  await page.getByLabel('Search by name or address').fill('lockedout')
  const row = page.getByRole('table', { name: 'Every lockout' }).getByRole('row', { name: /lockedout/ })
  await expect(row).toContainText(/Lifted by/)
  await expect(page.getByText(/^Page 1 of 1 · 1 in all$/)).toBeVisible()

  // The limits as they were.
  const back = await api.put('/api/v1/system/sign-in-security', { data: before })
  expect(back.status()).toBe(200)
})
