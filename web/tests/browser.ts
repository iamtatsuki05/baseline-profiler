import { chromium } from 'playwright'
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { spawn, execFileSync } from 'node:child_process'
import { join, resolve } from 'node:path'
import { tmpdir } from 'node:os'
import { once } from 'node:events'
import { createInterface } from 'node:readline'
import assert from 'node:assert/strict'
import { checkRetained } from './retained'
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
  const importRaces: string[] = []
  for (const outcome of ['success', 'failure', 'latest failure']) {
    const race = await browser.newPage({ offline: true })
    race.setDefaultTimeout(6000)
    race.on('pageerror', (error) => errors.push(error.message))
    try {
      await race.goto(new URL('../offline/baseline-profiler.html', import.meta.url).href)
      await race.getByLabel('Select all_fixed', { exact: true }).waitFor()
      await race.evaluate(() => {
        const original = File.prototype.text
        File.prototype.text = function () {
          if (this.name !== 'slow.json') return original.call(this)
          return new Promise<string>((resolve) => {
            Object.assign(window, { finishImport: resolve })
          })
        }
      })
      const input = race.locator('input[type=file]')
      const record = (name: string) => JSON.stringify({ name, args: {}, metrics: { duration: 2 } })
      await input.setInputFiles({
        name: 'slow.json',
        mimeType: 'application/json',
        buffer: Buffer.from(record('slow')),
      })
      await race.waitForFunction(() => 'finishImport' in window)
      await input.setInputFiles({
        name: 'fast.json',
        mimeType: 'application/json',
        buffer: Buffer.from(record('fast')),
      })
      const selected = race.getByLabel('Select fast', { exact: true })
      await selected.check()
      if (outcome === 'latest failure') {
        await input.setInputFiles({
          name: 'bad.json',
          mimeType: 'application/json',
          buffer: Buffer.from('invalid'),
        })
        await race.getByRole('alert').waitFor()
      }
      await race.evaluate(
        async (data) => {
          ;(window as unknown as { finishImport: (data: string) => void }).finishImport(data)
          await new Promise<void>((resolve) => {
            requestAnimationFrame(() =>
              requestAnimationFrame(() => requestAnimationFrame(() => resolve())),
            )
          })
        },
        outcome === 'failure' ? 'invalid' : record('slow'),
      )
      if ((await selected.count()) !== 1 || !(await selected.isChecked()))
        importRaces.push(outcome + ': latest selection lost')
      if ((await race.getByRole('alert').count()) !== Number(outcome === 'latest failure'))
        importRaces.push(outcome + ': latest error overwritten')
    } finally {
      await race.close()
    }
  }
  assert.deepEqual(importRaces, [])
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
  for (const size of [24, 300_000]) {
    const run = {
      name: `payload-${size}`,
      args: {},
      metrics: { calls: 1 },
      profile: {
        schema: 1,
        mode: 'trace',
        duration_ns: 10,
        events: [],
        dropped: 0,
        series: [],
        sources: { 'sample.py': 'x'.repeat(size) },
      },
    }
    await local.locator('input[type=file]').setInputFiles({
      name: 'payload.json',
      mimeType: 'application/json',
      buffer: Buffer.from(JSON.stringify(run)),
    })
    await local.getByRole('button', { name: 'Profile ' + run.name, exact: true }).click()
    await local.getByRole('button', { name: 'Agent JSON', exact: true }).click()
    const preview = local.locator('.pc-json pre')
    if (size === 24) {
      assert.deepEqual(JSON.parse(await preview.innerText()), run)
    } else {
      assert.equal(await preview.count(), 0, 'large payload must stay out of the rendered document')
      const file = local.waitForEvent('download')
      await local.getByRole('button', { name: 'Download JSON', exact: true }).click()
      const download = await file
      const destination = join(temp, 'large.json')
      await download.saveAs(destination)
      assert.deepEqual(JSON.parse(await readFile(destination, 'utf8')), run)
    }
  }
  const precise = join(temp, 'precise.json')
  await writeFile(
    precise,
    JSON.stringify([
      { name: 'trial-a', args: { lr: 1e-5, flag: false }, metrics: { delay: 0.123451 } },
      { name: 'trial-b', args: { lr: 2e-5, flag: 'false' }, metrics: { delay: 0.123452 } },
    ]),
  )
  await local.locator('input[type=file]').setInputFiles(precise)
  await local.getByLabel('Select trial-a', { exact: true }).waitFor()
  await local.getByLabel('Select all visible runs').check()
  await local.getByRole('button', { name: /Compare selected/ }).click()
  const diff = await local.locator('.pc-diff').innerText()
  for (const text of ['1e-5', '2e-5', '+1e-5 (100%)', '"false"', '0.123451', '0.123452', '+1e-6']) {
    assert(diff.includes(text), diff)
  }
  await local.getByLabel('Select all visible runs').uncheck()
  await local.getByLabel('Select trial-b', { exact: true }).check()
  await local.getByLabel('Select trial-a', { exact: true }).check()
  await local.getByText('Relative to trial-b', { exact: true }).waitFor()
  assert((await local.locator('.pc-diff').innerText()).includes('-1e-5 (-50%)'))
  for (const [filter, result] of [
    ['args.flag=false', 'trial-a'],
    ['args.flag="false"', 'trial-b'],
  ] as const) {
    await local.getByLabel('Search runs').fill(filter)
    await local.getByLabel(`Select ${result}`, { exact: true }).waitFor()
    const other = result === 'trial-a' ? 'trial-b' : 'trial-a'
    await local.getByLabel(`Select ${other}`, { exact: true }).waitFor({ state: 'detached' })
    const cli = JSON.parse(
      execFileSync(
        binary,
        [
          'compare',
          '--input',
          precise,
          '--x',
          'args.lr',
          '--y',
          'metrics.delay',
          '--where',
          filter,
          '--json',
        ],
        { encoding: 'utf8' },
      ),
    )
    assert.deepEqual(
      cli.points.map((point: { name: string }) => point.name),
      [result],
    )
  }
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
  const summary = local.getByRole('button', { name: 'Event 2: summarize', exact: true })
  const fits = await summary.evaluate((el) => {
    const start = el.getBoundingClientRect().left
    const next = el.parentElement!.querySelector('[aria-label="Event 3: output"]')!
    return el.getBoundingClientRect().width <= next.getBoundingClientRect().left - start + 1
  })
  assert(fits)
  await local.getByRole('button', { name: 'Calls', exact: true }).click()
  await local.getByRole('button', { name: 'Jump to summarize', exact: true }).click()
  await summary.click()
  await local.locator('.pc-source-active').filter({ hasText: 'run.span("summarize")' }).waitFor()
  const asyncManifest = resolve('../examples/rust-tasks/Cargo.toml')
  const total = execFileSync(
    'cargo',
    ['run', '--locked', '--quiet', '--manifest-path', asyncManifest],
    { cwd: temp, encoding: 'utf8' },
  )
  assert.equal(total.trim(), 'total=2080')
  const tasksFile = join(temp, 'tasks.json')
  const tasks = JSON.parse(
    execFileSync(binary, ['tasks', '--input', tasksFile, '--json'], { encoding: 'utf8' }),
  )
  assert.equal(tasks.total_tasks, 5)
  const left = tasks.tasks.find((task: { name: string }) => task.name === 'left')
  assert.equal(left.parent, 0)
  assert.equal(left.state, 'completed')
  assert(left.polls >= 1)
  assert.equal(left.duration_ns, left.outside_poll_ns + left.busy_ns)
  await local.locator('input[type=file]').setInputFiles(tasksFile)
  await local.getByRole('button', { name: 'Profile async-report', exact: true }).click()
  await local.getByRole('button', { name: 'Tasks', exact: true }).click()
  const table = local.getByRole('table', { name: 'Recorded async tasks' })
  assert.equal(await table.locator('tbody tr').count(), 5)
  await local
    .getByRole('button', { name: 'Jump to first poll of task ' + left.id, exact: true })
    .click()
  await local.locator('.pc-source-active').filter({ hasText: 'track_task("left"' }).waitFor()
  await local.getByRole('button', { name: 'Open task ' + left.id, exact: true }).click()
  await table.waitFor()
  await writeFile(
    join(temp, 'supervisor.py'),
    "import subprocess, sys\nsubprocess.run([sys.executable, 'worker.py'], check=True)\n",
  )
  await writeFile(join(temp, 'worker.py'), 'def worker_job(): return 7\nworker_job()\n')
  const python = process.platform === 'win32' ? 'python' : 'python3'
  const processes = join(temp, 'processes.json')
  execFileSync(
    binary,
    ['--trace', 'run', '--no-system', '--output', processes, '--', python, '-m', 'supervisor'],
    { cwd: temp },
  )
  await local.locator('input[type=file]').setInputFiles(processes)
  await local.getByRole('button', { name: /^Profile supervisor \[pid \d+\]$/ }).waitFor()
  await local.getByRole('button', { name: /^Profile worker\.py \[pid \d+\]$/ }).click()
  await local.getByRole('button', { name: 'Calls', exact: true }).click()
  await local.getByRole('button', { name: 'worker_job', exact: true }).click()
  await local.locator('dt:has-text("Definition") + dd button').click()
  await local.locator('.pc-source-active').filter({ hasText: 'def worker_job()' }).waitFor()
  await writeFile(
    join(temp, 'loop.py'),
    'def process():\n    return 3\nfor _ in range(25001): process()\n',
  )
  execFileSync(
    binary,
    ['--trace', 'python', '--no-system', '--max-events', '8', '--output', 'loop.json', 'loop.py'],
    { cwd: temp },
  )
  const loop = join(temp, 'loop.json')
  const whole = JSON.parse(
    execFileSync(binary, ['hotspots', '--input', loop, '--json'], { encoding: 'utf8' }),
  )
  assert.equal(whole.aggregation_source, 'summary')
  assert.equal(
    whole.rows.find((row: { name: string }) => row.name === 'process').recorded_count,
    25001,
  )
  await local.locator('input[type=file]').setInputFiles(loop)
  await local.getByRole('button', { name: 'Profile loop.py', exact: true }).click()
  await local.getByRole('button', { name: 'Hotspots', exact: true }).click()
  const processRow = local.getByRole('row').filter({ hasText: 'process' })
  await processRow.getByText('25,001').waitFor()
  await local.getByRole('button', { name: 'Hotspot process', exact: true }).click()
  await local.locator('.pc-source-active').filter({ hasText: 'def process():' }).waitFor()
  for (const sort of ['self', 'inclusive', 'count']) {
    const expected = JSON.parse(
      execFileSync(binary, ['hotspots', '--input', loop, '--sort', sort], { encoding: 'utf8' }),
    )
    await local.getByLabel('Sort hotspots').selectOption(sort)
    const names = await local
      .getByRole('table', { name: 'Whole-run hotspots' })
      .locator('tbody tr td:first-child button')
      .allTextContents()
    assert.deepEqual(
      names,
      expected.rows.map((r: { name: string }) => r.name),
    )
  }
  await writeFile(
    join(temp, 'wrapped.py'),
    'from baseline_profiler import profile\n@profile\ndef handle(): return 7\nfor _ in range(100): handle()\n',
  )
  execFileSync(
    binary,
    [
      'python',
      '--no-system',
      '--interval-ms',
      '60000',
      '--max-events',
      '2',
      '--output',
      'wrapped.json',
      'wrapped.py',
    ],
    { cwd: temp },
  )
  const mixed = join(temp, 'wrapped.json')
  const mixedHotspots = JSON.parse(
    execFileSync(binary, ['hotspots', '--input', mixed], { encoding: 'utf8' }),
  )
  assert.equal(mixedHotspots.aggregation_source, 'span_summary')
  assert.equal(mixedHotspots.rows[0].recorded_count, 100)
  await local.locator('input[type=file]').setInputFiles(mixed)
  await local.getByRole('button', { name: 'Profile wrapped.py', exact: true }).click()
  await local.getByRole('button', { name: 'Hotspots', exact: true }).click()
  const measurement = local.getByLabel('Hotspot measurement')
  assert.equal(await measurement.inputValue(), 'spans')
  await local
    .getByRole('row')
    .filter({ hasText: 'handle' })
    .getByText('100', { exact: true })
    .waitFor()
  await measurement.selectOption('samples')
  await local.getByText('Select a function to view its source.', { exact: true }).waitFor()
  assert.equal(await local.locator('.pc-event-detail h2').count(), 0)
  assert.equal(await local.getByRole('button', { name: 'Hotspot handle' }).count(), 0)
  await measurement.selectOption('spans')
  await local.getByRole('button', { name: 'Hotspot handle', exact: true }).click()
  await local.locator('.pc-source-active').filter({ hasText: '@profile' }).waitFor()
  await local.getByRole('button', { name: 'Samples', exact: true }).click()
  await local.getByRole('button', { name: 'Jump to handle', exact: true }).last().click()
  const selectedDetail = await local.locator('.pc-event-detail').innerText()
  const selectedRange = await local.locator('.pc-timeline-tools .pc-dim').innerText()
  const workspaceTabs = local.getByRole('navigation', { name: 'Workspace', exact: true })
  await workspaceTabs.getByRole('button', { name: 'System', exact: true }).click()
  await local.locator('.pc-system').waitFor()
  await workspaceTabs.getByRole('button', { name: 'Profile', exact: true }).click()
  assert.equal(await local.locator('.pc-event-detail').innerText(), selectedDetail)
  assert.equal(await local.locator('.pc-timeline-tools .pc-dim').innerText(), selectedRange)
  const compacted = JSON.parse(await readFile(mixed, 'utf8'))
  compacted.name = 'compacted-spans'
  compacted.profile.span_summary.threads = 3
  compacted.profile.span_summary.lost_transitions = 2
  compacted.profile.dropped = Math.max(compacted.profile.dropped, 2)
  await local.locator('input[type=file]').setInputFiles({
    name: 'compacted.json',
    mimeType: 'application/json',
    buffer: Buffer.from(JSON.stringify(compacted)),
  })
  await local.getByRole('button', { name: 'Profile compacted-spans', exact: true }).click()
  assert((await local.locator('.pc-stats').innerText()).includes('3 measured-span threads'))
  assert((await local.locator('.pc-stats').innerText()).includes('2 span transitions lost'))
  const longName = 'parser::' + 'nested_type::'.repeat(60) + 'render'
  const denseFile = join(temp, 'system.json')
  const points = Array.from({ length: 50_000 }, (_, i) => [i * 100, i === 25000 ? 99 : 1])
  await writeFile(
    denseFile,
    JSON.stringify({
      name: 'long-run',
      args: {},
      metrics: { elapsed: 5 },
      profile: {
        schema: 1,
        mode: 'trace',
        duration_ns: 5_000_000,
        dropped: 0,
        sources: {},
        events: [
          {
            id: 1,
            name: 'spike',
            file: 'worker.rs',
            line: 2,
            thread: 1,
            parent: null,
            start_ns: 2500000,
            duration_ns: 500,
            complete: true,
          },
        ],
        gpu_observation: {
          status: 'retrying',
          reason: 'timeout',
          last_success_ns: 4999900,
          error_count: 2,
        },
        series: [
          {
            name: 'Utilization',
            device: 'gpu:0',
            unit: '%',
            points,
            sampling_stride: 2,
            point_limit_reached: true,
          },
        ],
      },
    }),
  )
  await local.locator('input[type=file]').setInputFiles(denseFile)
  await local.getByLabel('Select long-run', { exact: true }).waitFor()
  const workspace = local.getByRole('navigation', { name: 'Workspace', exact: true })
  await workspace.getByRole('button', { name: /System/ }).click()
  const cursor = local.getByRole('slider', { name: 'Utilization sample' })
  await cursor.waitFor()
  await local.getByRole('status').filter({ hasText: 'GPU · retrying (timeout)' }).waitFor()
  assert((await local.locator('.pc-gpu-health').innerText()).includes('2 failed queries'))
  assert.equal(await local.locator('.pc-system circle').count(), 1)
  await local.getByText(/stride 2/).waitFor()
  await cursor.press('End')
  assert.equal(await cursor.getAttribute('aria-valuenow'), '50000')
  await cursor.press('ArrowLeft')
  assert.equal(await cursor.getAttribute('aria-valuenow'), '49999')
  await cursor.press('Home')
  assert.equal(await cursor.getAttribute('aria-valuenow'), '1')
  const graph = local.locator('.pc-system svg')
  await local.waitForFunction(() => {
    const graph = document.querySelector('.pc-system svg')!
    return graph.querySelector('polyline')!.points.length <= graph.getBoundingClientRect().width * 4
  })
  await cursor.scrollIntoViewIfNeeded()
  const bounds = await graph.boundingBox()
  assert(bounds)
  const spike = {
    x: bounds.x + (bounds.width * 355) / 700,
    y: bounds.y + (bounds.height * 20) / 135,
  }
  await local.mouse.move(spike.x, spike.y)
  await local.waitForFunction(
    () => document.querySelector('[role=slider]')?.getAttribute('aria-valuenow') === '25001',
  )
  await cursor.press('Enter')
  await local.getByRole('button', { name: 'Event 1: spike', exact: true }).waitFor()
  const large = JSON.parse(await readFile(loop, 'utf8'))
  large.name = 'long-symbols'
  large.profile.summary.functions[0].name = longName
  const largeInput = join(temp, 'long-symbols.json')
  await writeFile(largeInput, JSON.stringify(large))
  await local.locator('input[type=file]').setInputFiles(largeInput)
  await local.getByRole('button', { name: 'Profile long-symbols', exact: true }).click()
  await local.getByRole('button', { name: 'Hotspots', exact: true }).click()
  const longButton = local.getByRole('button', { name: 'Hotspot ' + longName, exact: true })
  assert.equal(await longButton.getAttribute('title'), longName)
  const fitsTable = await longButton.evaluate((button) => {
    const pane = button.closest('.pc-table-scroll')!
    return button.clientWidth < button.scrollWidth && pane.scrollWidth <= pane.clientWidth
  })
  assert(fitsTable)
  const projects = ['invoices', 'orders'].map((project, i) => ({
    id: 7 + i * 2,
    project,
    group: 'workers',
    starred: true,
    run: {
      name: project,
      metrics: { ms: 1 },
      args: {},
      profile: {
        schema: 1,
        mode: 'trace',
        duration_ns: 5,
        dropped: 0,
        events: [
          {
            id: 1,
            parent: null,
            name: project,
            file: 'api.py',
            line: 1,
            start_ns: 0,
            duration_ns: 5,
            thread: 1,
          },
        ],
        sources: { 'api.py': project + ' source' },
        series: [],
      },
    },
  }))
  await local.locator('input[type=file]').setInputFiles({
    name: 'projects.json',
    mimeType: 'application/json',
    buffer: Buffer.from(JSON.stringify(projects)),
  })
  await local.getByRole('button', { name: 'Profile orders', exact: true }).click()
  const activeRun = local.getByLabel('Active run', { exact: true })
  assert.equal(await activeRun.inputValue(), '9')
  await local.getByLabel('Project', { exact: true }).selectOption('invoices')
  await local.locator('.pc-source-active').filter({ hasText: 'invoices source' }).waitFor()
  assert.equal(await activeRun.inputValue(), '7')
  assert.equal(await activeRun.locator('option').count(), 1)
  await checkRetained(local)
  await offline.close()
  assert.deepEqual(errors, [])
  console.log(
    'QA prefixes 1–3 match the CLI. Workspaces, sharing, Rust spans and async tasks passed.',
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
