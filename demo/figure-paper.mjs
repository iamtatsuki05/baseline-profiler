import { open, shot, save } from './capture-lib.mjs'
const { browser, context, page, errors } = await open()
await page.setViewportSize({ width: 1280, height: 900 })
await page.addStyleTag({ content: 'body { zoom:1.25; }' })
await page.getByRole('button', { name: /QA/ }).first().click()
await page.locator('#qa-example').selectOption('synthetic-late')
await page.getByRole('button', { name: 'Focus annotated passages', exact: true }).click()
await page.getByRole('button', { name: /^Keep first 3 windows/ }).click()
await page.waitForTimeout(500)
await page.locator('.qa-controls').scrollIntoViewIfNeeded()
await page.evaluate(() =>
  window.scrollBy(0, document.querySelector('.qa-controls').getBoundingClientRect().top - 20),
)
await shot(page, 'paper-qa-readable')
await save('figure-state.json', { text: await page.locator('body').innerText(), errors })
await context.close()
await browser.close()
