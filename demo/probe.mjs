import { open, shot, save } from './capture-lib.mjs';
const { browser, context, page, errors } = await open();
await page.waitForTimeout(700);
console.log((await page.locator('body').innerText()).slice(0,15000));
await shot(page, 'rehearsal');
await save('rehearsal-errors.json',errors);
await context.close(); await browser.close();
