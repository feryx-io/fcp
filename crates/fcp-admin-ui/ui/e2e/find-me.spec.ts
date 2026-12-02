// Find me on the user's own Calling page (docs/ENTERPRISE_CALLING.md §3.4,
// D8 finding 78): a person turns it on, adds a number and their own phones
// to a first step and an extension to a second, is told why voicemail and a
// short number will not do, reorders the steps, reads what will happen,
// saves, and finds it all again after a reload. Turned off at the end.
import { test, expect, person, signIn, settled } from './fixtures'

test.afterEach(async ({ troubles }) => {
  expect(troubles, JSON.stringify(troubles, null, 2)).toEqual([])
})

test('a person sets up find me on their Calling page', async ({ page }) => {
  await signIn(page, person())
  await settled(page)
  await page.goto('/user/calling')
  await settled(page)
  const findMe = page.getByTestId('find-me')
  await findMe.getByRole('switch', { name: 'Find Me' }).click()

  // Step 1: a number and the person's own phones.
  const one = findMe.getByRole('group', { name: 'Step 1' })
  const addOne = one.getByRole('textbox', { name: 'Add to step 1' })
  await addOne.fill('voicemail')
  await one.getByRole('button', { name: 'Add', exact: true }).click()
  await expect(one.getByText('not voicemail, a flow or a queue')).toBeVisible()
  await addOne.fill('555 1234 567')
  await addOne.press('Enter')
  await expect(one.getByText('international form')).toBeVisible()
  await addOne.fill('+1 (555) 123-4567')
  await addOne.press('Enter')
  await one.getByRole('button', { name: 'My phones' }).click()
  await expect(one.getByLabel('Step 1 rings')).toContainText('+15551234567')
  await expect(one.getByLabel('Step 1 rings')).toContainText('your phones')
  await one.getByRole('combobox', { name: 'Step 1 ring time' }).click()
  await page.getByRole('option', { name: '30 seconds' }).click()
  await one.getByRole('switch', { name: 'Step 1 asks to press 1' }).click()

  // Step 2: an extension; then moved first, and back.
  await findMe.getByRole('button', { name: 'Add step' }).click()
  const two = findMe.getByRole('group', { name: 'Step 2' })
  await two.getByRole('textbox', { name: 'Add to step 2' }).fill('2999')
  await two.getByRole('button', { name: 'Add', exact: true }).click()
  await findMe.getByRole('button', { name: 'Move step 2 up' }).click()
  await expect(findMe.getByRole('group', { name: 'Step 1' }).getByLabel('Step 1 rings')).toContainText('2999')
  await findMe.getByRole('button', { name: 'Move step 2 up' }).click()
  await expect(findMe.getByRole('group', { name: 'Step 1' }).getByLabel('Step 1 rings')).toContainText('+15551234567')

  await expect(findMe.getByTestId('find-me-summary')).toContainText(
    '+15551234567 and your phones ring for 30 seconds, whoever answers pressing 1 to take it, then 2999 rings for 20 seconds',
  )
  await page.getByRole('button', { name: 'Save Changes' }).click()
  await expect(page.getByText('Calling settings updated.')).toBeVisible()

  // Kept: what the page shows after a reload.
  await page.reload()
  await settled(page)
  const again = page.getByTestId('find-me')
  await expect(again.getByRole('switch', { name: 'Find Me' })).toBeChecked()
  await expect(again.getByLabel('Step 1 rings')).toContainText('+15551234567')
  await expect(again.getByLabel('Step 1 rings')).toContainText('your phones')
  await expect(again.getByRole('switch', { name: 'Step 1 asks to press 1' })).toBeChecked()
  await expect(again.getByLabel('Step 2 rings')).toContainText('2999')

  // Off again, for the next run.
  await again.getByRole('switch', { name: 'Find Me' }).click()
  await page.getByRole('button', { name: 'Save Changes' }).click()
  await expect(page.getByText('Calling settings updated.')).toBeVisible()
})
