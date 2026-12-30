import assert from 'node:assert/strict'
import { lstat, readFile } from 'node:fs/promises'
import { chromium } from 'playwright'
import { preview } from 'vite'
import { parseFile } from '../src/data'
import squad from '../project/demo/squad/examples.json'

for (const file of ['report', 'api']) {
  const runs = parseFile(await readFile('project/' + file + '.json', 'utf8'))
  for (const run of runs) {
    assert.equal(run.profile?.dropped, 0)
    assert.equal(run.profile?.capture_finished_unix_ms, undefined)
    const path = file === 'report' ? 'python/examples/report.py' : 'python/examples/web_api.py'
    assert.deepEqual(run.profile.sources, { [path]: await readFile('../' + path, 'utf8') })
  }
}
const [rust] = parseFile(await readFile('project/rust.json', 'utf8'))
assert.equal(rust.metrics.total, 2080)
assert.deepEqual(rust.profile?.sources, {
  'src/main.rs': (await readFile('../examples/rust-tasks/src/main.rs', 'utf8')).replaceAll(
    '\r\n',
    '\n',
  ),
})
const remote = process.env.PROF_SITE_URL
if (!remote) {
  const offline = await readFile('../pages/baseline-profiler.html', 'utf8')
  for (const example of squad.examples) assert(!offline.includes(example.id))
  await assert.rejects(
    lstat('../pages/docs/.vite'),
    { code: 'ENOENT' },
    'The documentation bundle must exclude the Vite development cache.',
  )
}
const server = remote
  ? null
  : await preview({
      configFile: false,
      base: '/baseline-profiler/',
      build: { outDir: '../pages' },
      preview: { host: '127.0.0.1', port: 4387, open: false },
    })
const base = remote ?? server!.resolvedUrls!.local[0]
const browser = await chromium.launch({ executablePath: process.env.CHROMIUM_PATH })
try {
  const page = await browser.newPage({ viewport: { width: 1380, height: 900 } })
  page.setDefaultTimeout(10000)
  const errors: string[] = []
  page.on('pageerror', (e) => errors.push(e.message))
  page.on('console', (m) => {
    if (m.type() === 'error') errors.push(m.text())
  })
  page.on('response', (res) => {
    if (res.status() >= 400) errors.push(res.status() + ' ' + res.url())
  })
  await page.goto(base)
  const tracks = page.locator('video track[kind="captions"]')
  const languages = await tracks.evaluateAll((elements) =>
    elements.map((el) => {
      const { track } = el as HTMLTrackElement
      track.mode = 'hidden'
      return track.language
    }),
  )
  assert.deepEqual(languages, ['en', 'ja'])
  await page.waitForFunction(() =>
    Array.from(document.querySelectorAll<HTMLTrackElement>('video track')).every(
      (el) => (el.track.cues?.length ?? 0) > 0,
    ),
  )
  const call = page.getByRole('button', { name: /^compress ·/ })
  await call.waitFor()
  if (process.argv.includes('--preview')) {
    assert(!remote)
    await page.setViewportSize({ width: 1200, height: 630 })
    await page.addStyleTag({
      content: `.top{height:90px;border:0} nav, .actions, .hint,.examples,.guide,.walkthrough,footer,.meta a{display:none}.hero{padding:14px 0 0}.intro{padding:0}.intro p{max-width:410px}.brand{font-size:25px}.eyebrow{font-size:13px}.wrap{width:90%}`,
    })
    await page.evaluate(() => document.fonts.ready)
    await page.screenshot({ path: 'project/public/preview.png' })
    await page.reload()
  }
  await call.click()
  assert.match(await page.locator('.source .active').innerText(), /return compress\(data\)/)
  await page.getByRole('link', { name: 'Open selected call in viewer' }).click()
  await page.locator('.pc-source-active').filter({ hasText: 'return compress(data)' }).waitFor()
  assert.equal(await page.evaluate(() => scrollY), 0)
  await page.getByRole('link', { name: 'Web API' }).click()
  await page
    .getByText('JSON · compact', { exact: true })
    .filter({ visible: true })
    .first()
    .waitFor()
  await page.getByRole('button', { name: 'Scatter', exact: true }).click()
  await page.getByLabel('X argument or metric').selectOption('args.compact')
  await page.getByLabel('Y metric').selectOption('response_bytes')
  assert.equal(
    await page.locator('svg[aria-label="args.compact versus response_bytes"] circle').count(),
    2,
  )
  await page.getByRole('link', { name: 'Rust tasks' }).click()
  const tasks = page.getByRole('table', { name: 'Recorded async tasks' })
  await tasks.waitFor()
  assert.equal(await tasks.locator('tbody tr').count(), 5)
  await page.getByRole('button', { name: 'Jump to first poll of task 1', exact: true }).click()
  await page.locator('.pc-source-active').filter({ hasText: 'track_task("left"' }).waitFor()
  await page.getByRole('link', { name: 'Question answering' }).click()
  await page.locator('#qa-example').selectOption('synthetic-late')
  await page.getByRole('button', { name: /^Keep first 3 windows/ }).click()
  await page
    .getByText('REPLAYED PREDICTION', { exact: true })
    .locator('..')
    .getByText('Mira Chen')
    .waitFor()
  // Only the reversal view needs the two licensed passages.
  const dataRequests = () =>
    page.evaluate(
      () =>
        performance
          .getEntriesByType('resource')
          .filter((r) => /assets\/examples-.*\.js/.test(r.name)).length,
    )
  assert.equal(await dataRequests(), 0)
  await page.getByRole('link', { name: 'Answer reversals' }).click()
  const prediction = page.getByRole('status', { name: 'Selected answer' })
  const extent = page.getByRole('slider', { name: 'Retained windows' })
  await page.getByRole('heading', { name: /Which year/ }).waitFor()
  assert.equal(await dataRequests(), 1)
  for (const example of squad.examples) {
    await page.getByRole('button', { name: new RegExp('Q' + example.number) }).click()
    await page.getByRole('heading', { name: example.question }).waitFor()
    const chars = Array.from(example.context)
    assert.equal(await extent.inputValue(), '1')
    for (const [index, window] of example.windows.entries()) {
      if (index > 0) await extent.press('ArrowRight')
      const answer = chars.slice(window.answer_start, window.answer_end).join('')
      await prediction.getByText(answer, { exact: true }).waitFor()
      await prediction.getByText(index === 1 ? 'Correct' : 'Incorrect', { exact: true }).waitFor()
      assert.equal(await extent.inputValue(), String(index + 1))
      const selected = page.locator('.rv-grid button[data-winner="true"]')
      assert.equal(await selected.count(), 1)
      assert((await selected.innerText()).includes(window.score.toFixed(4)))
    }
    await page.reload()
    assert.equal(await extent.inputValue(), '3')
    await page.getByRole('button', { name: 'Keep first 2 windows' }).click()
    await prediction.getByText('Correct', { exact: true }).waitFor()
    await page.setViewportSize({ width: 320, height: 812 })
    assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth))
  }
  await page.getByRole('button', { name: 'Keep first window' }).click()
  await page.getByRole('button', { name: 'Play replay' }).click()
  await page.waitForFunction(
    () => document.querySelector<HTMLInputElement>('input[type=range]')?.value === '3',
  )
  await page.locator('summary').click()
  await page.locator('.rv-selected').filter({ hasText: '2009' }).waitFor()
  await page.locator('.rv-reference').filter({ hasText: '2003' }).waitFor()
  await prediction.getByText('Incorrect', { exact: true }).waitFor()
  await page.getByRole('link', { name: 'Question answering' }).click()
  await page.locator('#qa-example').waitFor()
  await page.setViewportSize({ width: 320, height: 812 })
  assert(await page.evaluate(() => document.body.scrollWidth <= innerWidth))
  await page.getByRole('link', { name: 'Baseline Profiler' }).click()
  const examples = page.getByRole('group', { name: 'Example commands' })
  await examples.getByRole('button', { name: 'Rust', exact: true }).click()
  assert.match(await page.locator('#commands').innerText(), /prof cargo run --release/)
  await examples.getByRole('button', { name: 'Python', exact: true }).click()
  assert.match(await page.locator('#commands').innerText(), /prof --trace python/)
  await page.getByRole('button', { name: 'Agent', exact: true }).click()
  assert.match(await page.locator('#commands').innerText(), /prof explain/)
  assert(await page.evaluate(() => document.body.scrollWidth <= innerWidth))
  await page.setViewportSize({ width: 375, height: 812 })
  await page.goto(base + 'docs/quickstart.ja.html')
  await page.getByRole('heading', { name: '最初の実行記録を開く' }).waitFor()
  await page.locator('[data-bs-target="#toc-collapse"]').click()
  await page.locator('#toc-collapse').getByText('アプリをビルドする', { exact: true }).waitFor()
  assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth))
  await page.goto(base + 'docs/performance.html')
  const hosts = page.getByRole('columnheader', { name: 'Hosts', exact: true })
  const gpuTimings = page.getByRole('table').filter({
    has: page.getByRole('columnheader', { name: 'Traced', exact: true }),
  })
  for (const width of [375, 800]) {
    await page.setViewportSize({ width, height: 812 })
    assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth))
    assert(
      await gpuTimings.evaluate((table) => table.scrollWidth <= table.clientWidth),
      `GPU overhead should be visible without scrolling at ${width}px`,
    )
    const lines = await hosts.evaluate((cell) => {
      const text = document.createRange()
      text.selectNodeContents(cell)
      return text.getClientRects().length
    })
    assert.equal(lines, 1, `Hosts should stay on one line at ${width}px`)
  }
  await page.setViewportSize({ width: 1280, height: 900 })
  await page.emulateMedia({ colorScheme: 'light' })
  await page.goto(base + 'docs/agent.html')
  const example = page.locator('[role="main"] pre').first()
  assert.match(await example.innerText(), /args\.quality=80/)
  assert(await example.evaluate((el) => el.scrollWidth <= el.clientWidth + 1))
  await page.goto(base + 'docs/quickstart.html')
  const theme = page.locator('#theme-menu')
  const choose = async (mode: string) => {
    await theme.click()
    await page.locator(`[data-bs-theme-value="${mode}"]`).click()
  }
  const palette = () =>
    page.evaluate(() => {
      const body = getComputedStyle(document.body)
      const code = getComputedStyle(document.querySelector('pre code')!)
      return [body.backgroundColor, body.color, code.backgroundColor, code.color]
    })
  const light = await palette()
  await choose('dark')
  await page.waitForFunction(() => document.documentElement.dataset.bsTheme === 'dark')
  await page.reload()
  assert.equal(await page.locator('html').getAttribute('data-bs-theme'), 'dark')
  const dark = await palette()
  assert(
    dark.every((color, i) => color !== light[i]),
    'Both page and code colors must switch',
  )
  await choose('light')
  assert.deepEqual(await palette(), light)
  await choose('auto')
  await page.emulateMedia({ colorScheme: 'dark' })
  await page.waitForFunction(() => document.documentElement.dataset.bsTheme === 'dark')
  assert.deepEqual(await palette(), dark)
  assert.deepEqual(errors, [])
  console.log(
    'Project page passed: source links, API axes, QA replay, answer reversals, mobile navigation and documentation themes.',
  )
} finally {
  await browser.close()
  server?.httpServer.close()
}
