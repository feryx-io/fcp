// The Feryx theme: feryx.io's charcoal, silver buttons and peach accent,
// picked per browser beside Light, Dark and System, always dark, and the
// other themes left as they were.
import { test, expect, admin, signIn, settled } from './fixtures'

test.afterEach(async ({ troubles }) => {
  expect(troubles, JSON.stringify(troubles, null, 2)).toEqual([])
})

test('Feryx is picked, kept across a reload and put back', async ({ page }) => {
  await signIn(page, admin())
  await settled(page)
  await page.goto('/admin/settings')
  await settled(page)
  const html = page.locator('html')

  const theme = page.getByRole('combobox', { name: 'Theme' })
  await theme.click()
  await page.getByRole('option', { name: 'Light' }).click()
  await expect(html).not.toHaveClass(/feryx/)
  const bg = () => page.evaluate(() => getComputedStyle(document.body).backgroundColor)
  await expect.poll(bg).toBe('rgb(255, 255, 255)')

  await theme.click()
  await page.getByRole('option', { name: 'Feryx' }).click()
  await expect(html).toHaveClass(/\bferyx\b/)
  await expect(html).toHaveClass(/\bdark\b/)
  const look = () =>
    page.evaluate(() => {
      const body = getComputedStyle(document.body)
      const primary = document.querySelector('.btn-primary')
      return {
        background: body.backgroundColor,
        color: body.color,
        font: body.fontFamily,
        button: primary ? getComputedStyle(primary).backgroundImage : null,
      }
    })
  await expect.poll(async () => (await look()).background).toBe('rgb(13, 14, 16)')
  let feryx = await look()
  expect(feryx.color).toBe('rgb(241, 242, 244)')
  expect(feryx.font).toContain('Inter Variable')
  if (feryx.button !== null) expect(feryx.button).toContain('linear-gradient')
  await page.screenshot({ path: 'test-results/feryx-settings.png', fullPage: true })

  // Kept across a reload, as the other choices are.
  await page.reload()
  await settled(page)
  await expect(html).toHaveClass(/\bferyx\b/)
  feryx = await look()
  expect(feryx.background).toBe('rgb(13, 14, 16)')

  // A list with its badges and buttons, as the eye sees it.
  await page.goto('/admin/users')
  await settled(page)
  await page.screenshot({ path: 'test-results/feryx-users.png', fullPage: true })
  await page.goto('/admin/settings')
  await settled(page)

  // Its emblem beside the name, the cube hidden.
  await expect(page.locator('aside img.feryx-only').first()).toBeVisible()
  await expect(page.locator('aside svg.not-feryx').first()).toBeHidden()

  // The sign-in page in Feryx, with its wordmark.
  const context = page.context()
  const signedOut = await context.browser()!.newContext({
    storageState: { cookies: [], origins: [{ origin: new URL(page.url()).origin, localStorage: [{ name: 'fcp-theme', value: JSON.stringify({ state: { theme: 'feryx' }, version: 0 }) }] }] },
  })
  const login = await signedOut.newPage()
  await login.goto(new URL('/login', page.url()).toString())
  await expect(login.getByRole('img', { name: 'Feryx' })).toBeVisible()
  await login.screenshot({ path: 'test-results/feryx-sign-in.png' })
  await signedOut.close()

  // Light again is Light as it was.
  await theme.click()
  await page.getByRole('option', { name: 'Light' }).click()
  await expect(html).not.toHaveClass(/feryx|dark/)
  await expect.poll(bg).toBe('rgb(255, 255, 255)')
})
