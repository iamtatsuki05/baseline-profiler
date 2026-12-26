import { chromium } from 'playwright'
import { mkdtemp, readFile, rm } from 'node:fs/promises'
import { spawn, execFileSync } from 'node:child_process'
import { join, resolve } from 'node:path'
import { tmpdir } from 'node:os'
import { once } from 'node:events'
import { createInterface } from 'node:readline'
import assert from 'node:assert/strict'
const binary = resolve(
  process.env.PROF_BIN ??
    (process.platform === 'win32' ? '../target/debug/prof.exe' : '../target/debug/prof'),
)
const browser = await chromium.launch({ executablePath: process.env.CHROMIUM_PATH })
const temp = await mkdtemp(join(tmpdir(), 'prof-browser-'))
const proc = spawn(binary, ['serve', '--port', '0', '--data-dir', join(temp, 'workspace')], {
  stdio: ['ignore', 'ignore', 'pipe'],
})
const errors: string[] = []
const context = await browser.newContext()
const page = await context.newPage()
const button = (name: string) => page.getByRole('button', { name, exact: true }).first().click()
try {
  const [line] = await once(createInterface({ input: proc.stderr }), 'line', {
    signal: AbortSignal.timeout(15000),
  })
  const url = String(line).match(/http:\/\/127\.0\.0\.1:\d+/)?.[0]
  assert(url)
  page.setDefaultTimeout(6000)
  page.on('pageerror', (err) => errors.push(err.message))
  await page.goto(url + '/?demo')
  await page.getByRole('heading', { name: 'Run comparison' }).waitFor()
  await page.getByRole('button', { name: /QA/ }).first().click()
  await page.locator('#qa-example').selectOption('synthetic-late')
  for (const k of [1, 2, 3]) {
    const output = JSON.parse(
      execFileSync(
        binary,
        [
          'qa',
          'replay',
          '--input',
          '../research/qa/demo.json',
          '--run',
          'all_fixed',
          '--example',
          'synthetic-late',
          '--prefix',
          String(k),
          '--text',
          '--json',
        ],
        { encoding: 'utf8' },
      ),
    )
    await page.getByRole('button', { name: new RegExp('^Keep first ' + k + ' windows') }).click()
    const prediction = page.getByText('REPLAYED PREDICTION', { exact: true }).locator('..')
    assert.equal(await prediction.locator('strong').innerText(), output.answer)
    assert((await prediction.innerText()).includes('[' + output.span.join(', ') + ')'))
  }
  await page.goto(url)
  const key = (await readFile(join(temp, 'workspace', 'admin.key'), 'utf8')).trim()
  await page.locator('input[type=password]').fill(key)
  await button('Connect')
  for (const [kind, name] of [
    ['project', 'audit'],
    ['group', 'first'],
  ]) {
    await button('New ' + kind)
    await page.getByLabel('Name', { exact: true }).fill(name)
    await button('Save')
  }
  await button('Import')
  await page.getByLabel('Choose JSON').setInputFiles('../research/qa/demo.json')
  await page.waitForFunction(() => Boolean(document.querySelector('textarea')?.value))
  await button('Register')
  await page.getByLabel('Select all_fixed', { exact: true }).check()
  await page.getByRole('button', { name: /^Share \(/ }).click()
  await button('Create link')
  const link = await page.getByLabel('Share URL').inputValue()
  assert(link.startsWith(url + '/#share='))
  const reader = await browser.newPage()
  reader.setDefaultTimeout(6000)
  const data = reader.waitForResponse((r) => r.url() === url + '/api/v1/shared')
  await reader.goto(link)
  const snapshot = await (await data).json()
  assert.equal(snapshot.snapshot.runs.length, 1)
  const row = snapshot.snapshot.runs[0]
  assert.deepEqual(Object.keys(row).sort(), ['args', 'metrics', 'name'])
  assert.deepEqual(row.args, {})
  assert.equal(row.name, 'Run 1')
  await reader.getByText('Run 1', { exact: true }).waitFor()
  await button('Close')
  await button('Shared links')
  page.once('dialog', (d) => d.accept())
  await button('Revoke')
  await page.getByText('No active links.').waitFor()
  await reader.reload()
  await reader.getByText('This link is unavailable or expired.').waitFor()
  const offline = await browser.newContext({ offline: true })
  const local = await offline.newPage()
  local.setDefaultTimeout(6000)
  local.on('pageerror', (e) => errors.push(e.message))
  await local.goto(new URL('../offline/baseline-profiler.html', import.meta.url).href)
  await local.getByRole('button', { name: 'Scatter' }).click()
  await local.getByLabel('X argument or metric').selectOption('args.window_policy')
  const chart = local.getByRole('img', { name: /^args.window_policy versus / })
  assert.equal(await chart.locator('circle').count(), 4)
  await local.getByRole('button', { name: /QA/ }).first().click()
  await local.getByRole('button', { name: /^Keep first 3 windows/ }).click()
  assert.equal(
    await local
      .getByText('REPLAYED PREDICTION', { exact: true })
      .locator('..')
      .locator('strong')
      .innerText(),
    'Mira Chen',
  )
  const manifest = resolve('../crates/baseline-profiler/Cargo.toml')
  const output = execFileSync(
    'cargo',
    ['run', '--quiet', '--locked', '--manifest-path', manifest, '--example', 'report'],
    { cwd: temp, encoding: 'utf8' },
  )
  assert.equal(output.trim(), 'total=528')
  const input = join(temp, 'run.json')
  const explain = JSON.parse(
    execFileSync(binary, ['explain', '--input', input, '--event', '2', '--json'], {
      encoding: 'utf8',
    }),
  )
  assert.equal(explain.event.name, 'summarize')
  assert.equal(explain.parent_event.name, 'report')
  assert.equal(explain.source.callsite.captured, true)
  const hotspots = JSON.parse(
    execFileSync(binary, ['hotspots', '--input', input, '--json'], { encoding: 'utf8' }),
  )
  assert.equal(hotspots.mode, 'spans')
  assert.equal(hotspots.total_groups, 4)
  await local.locator('input[type=file]').setInputFiles(input)
  await local.getByRole('button', { name: 'Profile daily-report', exact: true }).click()
  await local.getByRole('button', { name: 'Event 2: summarize', exact: true }).click()
  await local.locator('.pc-source-active').filter({ hasText: 'run.span("summarize")' }).waitFor()
  await offline.close()
  assert.deepEqual(errors, [])
  console.log(
    'QA prefixes 1–3 match the CLI. Workspace creation, import, redaction and revocation passed.',
  )
} finally {
  if (proc.exitCode === null && proc.signalCode === null) {
    const done = once(proc, 'exit')
    proc.kill(process.platform === 'win32' ? 'SIGTERM' : 'SIGINT')
    await done
  }
  await browser.close()
  await rm(temp, { recursive: true, force: true })
}
