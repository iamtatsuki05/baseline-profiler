import { open, caption, click, shot, save } from './capture-lib.mjs'
import { stat } from 'node:fs/promises'
const { browser, context, page, errors } = await open(true)
const video = page.video()
const scenes = []
const started = Date.now()
async function scene(chapter, text, hold = 7500) {
  await caption(page, chapter, text)
  scenes.push({ chapter, text, seconds: (Date.now() - started) / 1000 })
  await page.waitForTimeout(process.env.REHEARSE ? 50 : hold)
  await shot(page, `scene-${String(scenes.length).padStart(2, '0')}`)
}
try {
  await page.addStyleTag({
    content: 'body { zoom: .85; } #recording-caption { zoom: 1.1764705882; }',
  })
  await page.getByRole('heading', { name: 'Run comparison', exact: true }).waitFor()
  await scene(
    'Baseline Profiler',
    'A faster run can hide a smaller input. Inspect the evidence before accepting the gain.',
  )
  await page.getByRole('checkbox', { name: 'Select all_fixed', exact: true }).check()
  await page.getByRole('checkbox', { name: 'Select first_fixed', exact: true }).check()
  await click(page, page.getByRole('button', { name: /Compare selected/ }))
  await scene(
    '01 / Compare recorded runs',
    'This real CPU pilot keeps two questions, but the first-window variant processes fewer windows.',
    9000,
  )
  await click(page, page.getByRole('button', { name: 'Profile all_fixed', exact: true }))
  await scene(
    '02 / Follow measured execution',
    'Recorded stage spans connect the run to its captured implementation. These are pilot observations.',
  )
  await click(page, page.getByRole('button', { name: /QA/ }).first())
  await page.locator('#qa-example').selectOption('synthetic-late')
  await click(page, page.getByRole('button', { name: 'Focus annotated passages', exact: true }))
  await scene(
    '03 / Audit retained input',
    'This redistributable synthetic example places the annotated answer in a later window.',
    9000,
  )
  await scene(
    'Keep the first window',
    'The annotated answer is outside the retained input. A prediction still exists.',
    9000,
  )
  await click(page, page.getByRole('button', { name: /^Keep first 2 windows/ }))
  await scene(
    'Restore window two',
    'The replayed answer changes, while the annotated answer remains outside the retained input.',
    9000,
  )
  await click(page, page.getByRole('button', { name: /^Keep first 3 windows/ }))
  await scene(
    'Restore window three',
    'Mira Chen is now covered, and the replay reproduces the full-window prediction.',
    9000,
  )
  await page.locator('#recording-caption').evaluate((el) => el.remove())
  await shot(page, 'paper-qa-full')
  await click(page, page.getByText('Inspect 3 recorded window candidates', { exact: true }))
  await page.evaluate(() => window.scrollBy(0, 360))
  await scene(
    '04 / Inspect the recorded candidates',
    'Replay selects among frozen scores. It does not rerun inference or estimate intermediate latency.',
    9000,
  )
  await page
    .getByRole('button', { name: 'Open recorded source ↗', exact: true })
    .scrollIntoViewIfNeeded()
  await click(page, page.getByRole('button', { name: 'Open recorded source ↗', exact: true }))
  await scene(
    '05 / Link evidence to code',
    'Open the captured source at the recorded stage. Source and event remain linked.',
    9000,
  )
  await click(page, page.getByRole('button', { name: 'Agent JSON', exact: true }))
  await scene(
    '06 / Reuse the evidence',
    'The saved run exposes metrics, profile events, sources, and QA candidates as structured JSON.',
    9000,
  )
  await click(page, page.getByRole('button', { name: /QA/ }).first())
  await page.getByRole('button', { name: /^Keep first 3 windows/ }).click()
  await page.getByRole('button', { name: 'Focus annotated passages', exact: true }).click()
  await page.evaluate(() => window.scrollTo(0, 0))
  await scene(
    'Baseline Profiler',
    'Connect timing, input coverage, predictions, and code — before accepting a faster run.',
    7500,
  )
  await save('recording-scenes.json', {
    scenes,
    errors,
    duration_seconds: (Date.now() - started) / 1000,
  })
} finally {
  await context.close()
  await browser.close()
}
const raw = await video.path()
const bytes = (await stat(raw)).size
if (!bytes) throw new Error('Recorded video is empty')
const result = { raw, bytes, scenes: scenes.length, errors }
await save('recording-output.json', result)
console.log(JSON.stringify(result))
