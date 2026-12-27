const { chromium } = await import(
  process.env.PLAYWRIGHT_MODULE || '../web/node_modules/playwright/index.mjs'
)
import { mkdir, writeFile } from 'node:fs/promises'
import path from 'node:path'
export const root = path.resolve(import.meta.dirname, '..')
export const out = path.join(root, 'artifacts')
export async function open(record = false) {
  await mkdir(out, { recursive: true })
  const browser = await chromium.launch({
    headless: true,
    ...(process.env.CHROMIUM_PATH ? { executablePath: process.env.CHROMIUM_PATH } : {}),
  })
  const context = await browser.newContext({
    viewport: { width: 1920, height: 1080 },
    deviceScaleFactor: 1,
    reducedMotion: 'reduce',
    ...(record
      ? { recordVideo: { dir: path.join(out, 'raw'), size: { width: 1920, height: 1080 } } }
      : {}),
  })
  const page = await context.newPage()
  const errors = []
  page.on('pageerror', (e) => errors.push(String(e)))
  await page.goto(process.env.DEMO_URL || 'http://127.0.0.1:4173/?demo&run=1', {
    waitUntil: 'networkidle',
  })
  return { browser, context, page, errors }
}
export async function caption(page, chapter, text) {
  await page.evaluate(
    ({ chapter, text }) => {
      let el = document.getElementById('recording-caption')
      if (!el) {
        el = document.createElement('aside')
        el.id = 'recording-caption'
        el.style.cssText =
          'position:fixed;z-index:2147483647;bottom:0;left:0;right:0;box-sizing:border-box;height:116px;background:#0b1525f5;border-top:2px solid #42e4b4;color:white;padding:20px 52px;font-family:Arial,sans-serif;pointer-events:none;'
        document.body.append(el)
      }
      el.replaceChildren()
      const label = document.createElement('div')
      label.textContent = chapter.toUpperCase()
      label.style.cssText =
        'font-size:14px;font-weight:700;letter-spacing:2px;color:#6be9c8;margin-bottom:10px'
      const body = document.createElement('div')
      body.textContent = text
      body.style.cssText = 'font-size:26px;font-weight:500;line-height:1.3'
      el.append(label, body)
    },
    { chapter, text },
  )
}
export async function click(page, locator) {
  const box = await locator.boundingBox()
  if (!box) throw new Error('Target not visible')
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2, { steps: 18 })
  await page.waitForTimeout(350)
  await locator.click()
  await page.waitForTimeout(450)
}
export async function shot(page, name) {
  await page.screenshot({ path: path.join(out, name + '.png') })
}
export async function save(name, data) {
  await writeFile(path.join(out, name), JSON.stringify(data, null, 2) + '\n')
}
