import { chromium } from 'playwright'
import { mkdtemp, readFile, rm } from 'node:fs/promises'
import { spawn } from 'node:child_process'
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
const temp = await mkdtemp(join(tmpdir(), 'prof-workspace-'))
const proc = spawn(
  binary,
  ['serve', '--port', '0', '--max-profile-mib', '20', '--data-dir', join(temp, 'workspace')],
  {
    stdio: ['ignore', 'ignore', 'pipe'],
  },
)
try {
  const [line] = await once(createInterface({ input: proc.stderr }), 'line', {
    signal: AbortSignal.timeout(15000),
  })
  const url = String(line).match(/http:\/\/127\.0\.0\.1:\d+/)?.[0]
  assert(url)
  const key = (await readFile(join(temp, 'workspace', 'admin.key'), 'utf8')).trim()
  const api = async (path: string, body: unknown) => {
    const response = await fetch(url + '/api/v2/' + path, {
      method: 'POST',
      headers: { Authorization: 'Bearer ' + key, 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
    })
    assert.equal(response.status, 201)
    return response.json()
  }
  const p = await api('projects', { name: 'paged' })
  const g = await api(`projects/${p.id}/groups`, { name: 'first' })
  const p2 = await api('projects', { name: 'other' })
  const g2 = await api(`projects/${p2.id}/groups`, { name: 'second' })
  const fixture = JSON.parse(await readFile('../research/qa/demo.json', 'utf8'))
  const template = (Array.isArray(fixture) ? fixture : [fixture])[0]
  const runs = Array.from({ length: 55 }, (_, i) => ({ ...template, name: `run-${i + 1}` }))
  await api('runs', { project_id: p.id, group_id: g.id, runs })
  await api('runs', {
    project_id: p2.id,
    group_id: g2.id,
    runs: [{ ...template, name: 'other-run' }],
  })
  const context = await browser.newContext()
  const page = await context.newPage()
  page.setDefaultTimeout(10000)
  const errors: string[] = []
  const details: string[] = []
  const summaries: unknown[] = []
  page.on('pageerror', (e) => errors.push(e.message))
  page.on('request', (r) => {
    if (r.method() === 'GET' && /\/api\/v2\/runs\/\d+$/.test(r.url())) details.push(r.url())
  })
  page.on('response', async (r) => {
    if (r.url().includes('page_size=')) summaries.push(await r.json())
  })
  await page.goto(url)
  await page.locator('input[type=password]').fill(key)
  await page.getByRole('button', { name: 'Connect', exact: true }).click()
  await page.getByText('50 of 55 runs loaded.', { exact: false }).waitFor()
  assert.equal(details.length, 0)
  assert.equal(await page.locator('.pc-run-table tbody tr').count(), 50)
  assert(summaries.length > 0)
  const summary = summaries[0] as { runs: { run: Record<string, unknown> }[] }
  assert(!('profile' in summary.runs[0]!.run))
  assert(!('context' in summary.runs[0]!.run))
  assert(!('evidence' in summary.runs[0]!.run))
  await page.getByLabel('Select run-1', { exact: true }).check()
  await page.getByLabel('Select run-2', { exact: true }).check()
  await page.getByRole('button', { name: /^Compare selected/ }).click()
  await page.getByRole('button', { name: 'Load more runs', exact: true }).click()
  await page.getByText('55 of 55 runs loaded.', { exact: false }).waitFor()
  assert.equal(await page.getByLabel('Select run-1', { exact: true }).isChecked(), true)
  assert.equal(await page.getByRole('button', { name: /^Close comparison/ }).count(), 1)
  await page.getByLabel('Star run-55', { exact: true }).click()
  await page.waitForFunction(
    () =>
      document.querySelector('[aria-label="Star run-55"]')?.getAttribute('aria-pressed') === 'true',
  )
  assert.equal(await page.getByLabel('Select run-1', { exact: true }).isChecked(), true)
  assert.equal(await page.locator('.pc-run-table tbody tr').count(), 55)
  await page.getByRole('button', { name: /^Share \(2\)/ }).click()
  await page.getByRole('button', { name: 'Close', exact: true }).click()
  await page.getByLabel('Search runs').fill('run-55')
  assert.equal(await page.locator('.pc-run-table tbody tr').count(), 1)
  await page.getByLabel('Search runs').fill('')
  await page
    .getByRole('navigation', { name: 'Workspace', exact: true })
    .getByRole('button', { name: /QA/ })
    .click()
  await page.locator('#qa-example').waitFor()
  assert.equal(details.length, 1)
  await page
    .getByRole('navigation', { name: 'Workspace', exact: true })
    .getByRole('button', { name: /System/ })
    .click()
  await page.getByRole('heading', { name: 'System metrics', exact: true }).waitFor()
  assert.equal(details.length, 1)
  await page.getByLabel('Group', { exact: true }).selectOption(String(g.id))
  await page.getByText('50 of 55 runs loaded.', { exact: false }).waitFor()
  await page
    .getByRole('navigation', { name: 'Workspace', exact: true })
    .getByRole('button', { name: /System/ })
    .click()
  await page.locator('.pc-content [role=status]').waitFor({ state: 'hidden' })
  assert.equal(details.length, 2)

  let release!: () => void
  const delayed = new Promise<void>((resolve) => {
    release = resolve
  })
  await page.route(`**/api/v2/runs/2`, async (route) => {
    const response = await route.fetch()
    await delayed
    await route.fulfill({ response })
  })
  await page.getByLabel('Active run', { exact: true }).selectOption('2')
  await page.getByRole('status').filter({ hasText: 'Loading run details' }).waitFor()
  await page.getByLabel('Active run', { exact: true }).selectOption('3')
  await page.locator('.pc-content [role=status]').waitFor({ state: 'hidden' })
  const late = page.waitForResponse((r) => r.url().endsWith('/api/v2/runs/2'))
  release()
  await late
  await page.evaluate(
    () =>
      new Promise<void>((done) => requestAnimationFrame(() => requestAnimationFrame(() => done()))),
  )
  assert.equal(await page.getByLabel('Active run', { exact: true }).inputValue(), '3')
  assert.equal(await page.locator('.pc-content [role=status]').count(), 0)
  const projectDelay = new Promise<void>((resolve) => {
    release = resolve
  })
  await page.route(`**/api/v2/runs/4`, async (route) => {
    const response = await route.fetch()
    await projectDelay
    await route.fulfill({ response })
  })
  await page.getByLabel('Active run', { exact: true }).selectOption('4')
  await page.getByRole('status').filter({ hasText: 'Loading run details' }).waitFor()
  await page.getByLabel('Workspace project').selectOption(String(p2.id))
  await page.getByText('1 of 1 runs loaded.', { exact: false }).waitFor()
  release()
  await page.getByLabel('Profile other-run', { exact: true }).click()
  await page.locator('.pc-content [role=status]').waitFor({ state: 'hidden' })
  assert.equal(await page.getByLabel('Active run', { exact: true }).inputValue(), '56')
  assert.equal(await page.getByLabel('Workspace project').inputValue(), String(p2.id))
  assert.equal(errors.length, 0, errors.join('\n'))
  await context.close()

  const readerKey = await api('keys', { name: 'reader', project_id: p.id, scopes: ['read'] })
  const reader = await browser.newPage()
  await reader.goto(url)
  await reader.locator('input[type=password]').fill(readerKey.token)
  await reader.getByRole('button', { name: 'Connect', exact: true }).click()
  await reader.getByText('50 of 55 runs loaded.', { exact: false }).waitFor()
  assert.equal(
    await reader
      .getByRole('navigation', { name: 'Workspace', exact: true })
      .getByRole('button', { name: /QA/ })
      .count(),
    0,
  )
  assert.equal(await reader.getByLabel('Star run-1', { exact: true }).count(), 0)
  await reader.getByLabel('Profile run-1', { exact: true }).click()
  await reader.getByText('No profile was saved with this run.', { exact: false }).waitFor()
  const failures: string[] = []
  const checkImport = async (
    name: string,
    check: (page: import('playwright').Page) => Promise<void>,
  ) => {
    const tab = await browser.newPage()
    tab.setDefaultTimeout(10000)
    tab.on('pageerror', (e) => errors.push(e.message))
    try {
      await tab.goto(url)
      await tab.locator('input[type=password]').fill(key)
      await tab.getByRole('button', { name: 'Connect', exact: true }).click()
      await tab.getByLabel('Select run-1', { exact: true }).waitFor()
      await tab.getByRole('button', { name: '＋ Import', exact: true }).click()
      await check(tab)
    } catch (error) {
      failures.push(name + ': ' + String(error))
    } finally {
      await tab.close()
    }
  }
  await checkImport('new summaries beyond page 50', async (tab) => {
    const detailRequests: string[] = []
    tab.on('request', (r) => {
      if (/\/api\/v2\/runs\/\d+$/.test(r.url())) detailRequests.push(r.url())
    })
    await tab
      .getByLabel('Run JSON')
      .fill(JSON.stringify({ ...template, name: 'imported-after-55' }))
    await tab.getByRole('button', { name: 'Register', exact: true }).click()
    await tab.getByRole('dialog').waitFor({ state: 'detached' })
    assert.equal(
      await tab.getByLabel('Select imported-after-55', { exact: true }).count(),
      1,
      'new import must be visible without loading old pages',
    )
    assert.equal(await tab.getByLabel('Group', { exact: true }).inputValue(), '0')
    assert.equal(await tab.locator('.pc-run-table tbody tr').count(), 51)
    await tab.getByRole('button', { name: 'Load more runs', exact: true }).click()
    await tab.getByText('56 of 56 runs loaded.', { exact: false }).waitFor()
    assert.equal(
      await tab
        .locator('.pc-run-table tbody tr')
        .last()
        .getByRole('checkbox')
        .getAttribute('aria-label'),
      'Select imported-after-55',
    )
    assert.equal(await tab.getByLabel('Select imported-after-55', { exact: true }).count(), 1)
    assert.equal(detailRequests.length, 0)
  })
  await checkImport('latest file and paste win', async (tab) => {
    await tab.evaluate(() => {
      const original = File.prototype.text
      const state = window as unknown as {
        releaseRead: () => void
        readStarted: boolean
      }
      File.prototype.text = function () {
        if (this.name !== 'slow.json') return original.call(this)
        state.readStarted = true
        return new Promise<string>((resolve) => {
          state.releaseRead = () => {
            void original.call(this).then(resolve)
          }
        })
      }
    })
    const file = (name: string) => ({
      name,
      mimeType: 'application/json',
      buffer: Buffer.from(JSON.stringify({ ...template, name })),
    })
    await tab.getByLabel('Choose JSON').setInputFiles(file('slow.json'))
    await tab.waitForFunction(() => (window as unknown as { readStarted: boolean }).readStarted)
    await tab.getByLabel('Choose JSON').setInputFiles(file('latest.json'))
    await tab.waitForFunction(() =>
      document.querySelector('textarea')?.value.includes('latest.json'),
    )
    await tab.evaluate(() => (window as unknown as { releaseRead: () => void }).releaseRead())
    await tab.evaluate(
      () =>
        new Promise<void>((done) =>
          requestAnimationFrame(() => requestAnimationFrame(() => done())),
        ),
    )
    assert.equal(JSON.parse(await tab.getByLabel('Run JSON').inputValue()).name, 'latest.json')
    await tab.getByLabel('Choose JSON').setInputFiles(file('slow.json'))
    await tab.getByLabel('Run JSON').fill(JSON.stringify({ ...template, name: 'manual-paste' }))
    await tab.evaluate(() => (window as unknown as { releaseRead: () => void }).releaseRead())
    await tab.evaluate(
      () =>
        new Promise<void>((done) =>
          requestAnimationFrame(() => requestAnimationFrame(() => done())),
        ),
    )
    assert.equal(JSON.parse(await tab.getByLabel('Run JSON').inputValue()).name, 'manual-paste')
    await tab.getByRole('button', { name: 'Register', exact: true }).click()
    await tab.getByRole('dialog').waitFor({ state: 'detached' })
    assert.equal(await tab.getByLabel('Select manual-paste', { exact: true }).count(), 1)
  })
  await checkImport('large files are deferred and accepted by configured server', async (tab) => {
    await tab.evaluate(() => {
      const original = File.prototype.text
      const state = window as unknown as { fileReads: number }
      state.fileReads = 0
      File.prototype.text = function () {
        state.fileReads++
        return original.call(this)
      }
    })
    const large = {
      ...template,
      name: 'large-configured',
      profile: {
        ...template.profile,
        sources: { 'large.py': 'x'.repeat(17 * 1024 * 1024) },
      },
    }
    await tab.getByLabel('Choose JSON').setInputFiles({
      name: 'large.json',
      mimeType: 'application/json',
      buffer: Buffer.from(JSON.stringify(large)),
    })
    assert.equal(await tab.getByLabel('Run JSON').inputValue(), '')
    assert.equal(
      await tab.evaluate(() => (window as unknown as { fileReads: number }).fileReads),
      0,
    )
    assert.equal(
      await tab.getByRole('alert').count(),
      0,
      'configured large profiles must not hit a fixed 16 MiB client limit',
    )
    await tab.getByRole('button', { name: 'Register', exact: true }).click()
    await tab.getByRole('dialog').waitFor({ state: 'detached' })
    assert.equal(await tab.getByLabel('Select large-configured', { exact: true }).count(), 1)
  })
  await checkImport('file read errors and closing discard pending reads', async (tab) => {
    await tab.evaluate(() => {
      const original = File.prototype.text
      const state = window as unknown as { rejectRead: () => void }
      File.prototype.text = function () {
        if (this.name === 'broken.json') return Promise.reject(Error('Cannot read selected file'))
        if (this.name === 'stale.json')
          return new Promise<string>((_, reject) => {
            state.rejectRead = () => reject(Error('Stale read error'))
          })
        return original.call(this)
      }
    })
    const file = (name: string) => ({
      name,
      mimeType: 'application/json',
      buffer: Buffer.from(JSON.stringify({ ...template, name })),
    })
    await tab.getByLabel('Choose JSON').setInputFiles(file('broken.json'))
    await tab.getByRole('alert').filter({ hasText: 'Cannot read selected file' }).waitFor()
    await tab.getByLabel('Choose JSON').setInputFiles(file('stale.json'))
    await tab.getByRole('button', { name: 'Close', exact: true }).click()
    await tab.getByRole('button', { name: '＋ Import', exact: true }).click()
    await tab.getByLabel('Run JSON').fill(JSON.stringify({ ...template, name: 'reopened-paste' }))
    await tab.evaluate(() => (window as unknown as { rejectRead: () => void }).rejectRead())
    await tab.evaluate(
      () =>
        new Promise<void>((done) =>
          requestAnimationFrame(() => requestAnimationFrame(() => done())),
        ),
    )
    assert.equal(await tab.getByRole('alert').count(), 0)
    assert.equal(JSON.parse(await tab.getByLabel('Run JSON').inputValue()).name, 'reopened-paste')
  })
  await checkImport('server profile and request limits', async (tab) => {
    let submitted = 0
    tab.on('request', (request) => {
      if (request.method() === 'POST' && request.url().endsWith('/api/v2/runs')) submitted++
    })
    const profile = {
      ...template,
      name: 'oversized-profile',
      profile: { ...template.profile, sources: { 'large.py': 'x'.repeat(20 * 1024 * 1024) } },
    }
    await tab.getByLabel('Choose JSON').setInputFiles({
      name: 'profile-limit.json',
      mimeType: 'application/json',
      buffer: Buffer.from(JSON.stringify(profile)),
    })
    await tab.getByRole('button', { name: 'Register', exact: true }).click()
    await tab.getByRole('alert').filter({ hasText: 'Profile exceeds the server limit' }).waitFor()
    const batch = ['oversized-batch-a', 'oversized-batch-b'].map((name) => ({
      ...template,
      name,
      profile: { ...template.profile, sources: { 'large.py': 'x'.repeat(11 * 1024 * 1024) } },
    }))
    await tab.getByLabel('Choose JSON').setInputFiles({
      name: 'request-limit.json',
      mimeType: 'application/json',
      buffer: Buffer.from(JSON.stringify(batch)),
    })
    await tab.getByRole('button', { name: 'Register', exact: true }).click()
    await tab
      .getByRole('alert')
      .filter({ hasText: 'File exceeds the server request limit' })
      .waitFor()
    assert.equal(submitted, 0)
    await tab
      .getByLabel('Run JSON')
      .fill(JSON.stringify({ ...template, name: 'paste-after-rejection' }))
    await tab.getByRole('button', { name: 'Register', exact: true }).click()
    await tab.getByRole('dialog').waitFor({ state: 'detached' })
    assert.equal(await tab.getByLabel('Select paste-after-rejection', { exact: true }).count(), 1)
  })
  const target = await api(`projects/${p.id}/groups`, { name: 'import-destination' })
  await api('runs', {
    project_id: p.id,
    group_id: target.id,
    runs: [{ ...template, name: 'destination-existing' }],
  })
  await checkImport('explicit destination stays scoped', async (tab) => {
    await tab.getByRole('button', { name: 'Close', exact: true }).click()
    await tab.getByLabel('Group', { exact: true }).selectOption(String(g.id))
    await tab.getByRole('button', { name: '＋ Import', exact: true }).click()
    await tab.getByRole('dialog').getByRole('combobox').selectOption(String(target.id))
    await tab.getByLabel('Run JSON').fill(JSON.stringify({ ...template, name: 'destination-new' }))
    await tab.getByRole('button', { name: 'Register', exact: true }).click()
    await tab.getByRole('dialog').waitFor({ state: 'detached' })
    assert.equal(await tab.getByLabel('Group', { exact: true }).inputValue(), String(target.id))
    assert.equal(await tab.getByLabel('Select destination-new', { exact: true }).count(), 1)
    assert.equal(await tab.getByLabel('Select destination-existing', { exact: true }).count(), 1)
    assert.equal(await tab.locator('.pc-run-table tbody tr').count(), 2)
    await tab.getByRole('button', { name: '＋ Import', exact: true }).click()
    assert.equal(
      await tab.getByRole('dialog').getByRole('combobox').inputValue(),
      String(target.id),
    )
  })
  for (const switchGroup of [false, true]) {
    await checkImport('saved import survives refresh failure: ' + switchGroup, async (tab) => {
      if (switchGroup) {
        await tab.getByRole('button', { name: 'Close', exact: true }).click()
        await tab.getByLabel('Group', { exact: true }).selectOption(String(g.id))
        await tab.getByRole('button', { name: '＋ Import', exact: true }).click()
        await tab.getByRole('dialog').getByRole('combobox').selectOption(String(target.id))
      }
      let submitted = 0
      const name = '保存済み-refresh-failure-' + switchGroup
      await tab.route('**/api/v2/**', async (route) => {
        const request = route.request()
        if (request.method() === 'POST' && request.url().endsWith('/runs')) {
          submitted++
          const body = request.postDataJSON()
          assert.equal(body.project_id, p.id)
          assert.equal(body.group_id, switchGroup ? target.id : g.id)
          assert.equal(body.runs[0].name, name)
          const response = await route.fetch()
          assert.equal(response.status(), 201)
          await route.fulfill({ response })
        } else if (submitted && request.method() === 'GET') {
          await route.fulfill({ status: 503, json: { error: 'Refresh unavailable' } })
        } else {
          await route.continue()
        }
      })
      await tab.getByLabel('Run JSON').fill(JSON.stringify({ ...template, name }))
      await tab.getByRole('button', { name: 'Register', exact: true }).click()
      await tab.getByRole('alert').filter({ hasText: 'Request failed (503)' }).waitFor()
      assert.equal(
        await tab.getByRole('dialog').count(),
        0,
        'committed import must close even when refresh fails',
      )
      assert.match(await tab.getByRole('alert').innerText(), /saved/i)
      assert.match(await tab.getByRole('alert').innerText(), /reload/i)
      assert.match(await tab.getByRole('alert').innerText(), /paged/)
      assert.match(
        await tab.getByRole('alert').innerText(),
        switchGroup ? /import-destination/ : /first/,
      )
      assert.equal(await tab.getByRole('button', { name: 'Register', exact: true }).count(), 0)
      assert.equal(submitted, 1)
      assert.equal(await tab.getByLabel('Workspace project').inputValue(), String(p.id))
      assert.equal(
        await tab.getByLabel('Group', { exact: true }).inputValue(),
        switchGroup ? String(g.id) : '0',
      )
    })
  }
  await checkImport('resume complete pages around concurrent imports', async (tab) => {
    await tab.getByRole('button', { name: 'Close', exact: true }).click()
    await tab.getByLabel('Workspace project').selectOption(String(p2.id))
    await tab.getByText('1 of 1 runs loaded.', { exact: false }).waitFor()
    assert.equal(await tab.getByRole('button', { name: 'Load more runs', exact: true }).count(), 0)
    await api('runs', {
      project_id: p2.id,
      group_id: g2.id,
      runs: [{ ...template, name: 'external-before-import' }],
    })
    await tab.getByRole('button', { name: '＋ Import', exact: true }).click()
    await tab
      .getByLabel('Run JSON')
      .fill(JSON.stringify({ ...template, name: 'own-after-external' }))
    await tab.getByRole('button', { name: 'Register', exact: true }).click()
    await tab.getByRole('dialog').waitFor({ state: 'detached' })
    await tab.getByText('2 of 3 runs loaded.', { exact: false }).waitFor()
    assert.equal(
      await tab.getByRole('button', { name: 'Load more runs', exact: true }).count(),
      1,
      'a complete old page must resume before the external run',
    )
    await tab.getByRole('button', { name: 'Load more runs', exact: true }).click()
    await tab.getByText('3 of 3 runs loaded.', { exact: false }).waitFor()
    assert.equal(await tab.getByLabel('Select external-before-import', { exact: true }).count(), 1)
    assert.equal(await tab.getByLabel('Select own-after-external', { exact: true }).count(), 1)
    await tab.route('**/api/v2/runs', async (route) => {
      const response = await route.fetch()
      await api('runs', {
        project_id: p2.id,
        group_id: g2.id,
        runs: [{ ...template, name: 'external-after-import' }],
      })
      await route.fulfill({ response })
    })
    await tab.getByRole('button', { name: '＋ Import', exact: true }).click()
    await tab
      .getByLabel('Run JSON')
      .fill(JSON.stringify({ ...template, name: 'own-before-external' }))
    await tab.getByRole('button', { name: 'Register', exact: true }).click()
    await tab.getByRole('dialog').waitFor({ state: 'detached' })
    await tab.getByText('4 of 5 runs loaded.', { exact: false }).waitFor()
    await tab.getByRole('button', { name: 'Load more runs', exact: true }).click()
    await tab.getByText('5 of 5 runs loaded.', { exact: false }).waitFor()
    assert.equal(await tab.getByLabel('Select external-after-import', { exact: true }).count(), 1)
    assert.equal(await tab.getByLabel('Select own-before-external', { exact: true }).count(), 1)
  })
  const empty = await api(`projects/${p2.id}/groups`, { name: 'empty-before-concurrent-import' })
  await checkImport('resume from an empty scoped page', async (tab) => {
    await tab.getByRole('button', { name: 'Close', exact: true }).click()
    await tab.getByLabel('Workspace project').selectOption(String(p2.id))
    await tab.getByLabel('Group', { exact: true }).selectOption(String(empty.id))
    await tab.getByRole('heading', { name: 'Import recorded runs', exact: true }).waitFor()
    await api('runs', {
      project_id: p2.id,
      group_id: empty.id,
      runs: [{ ...template, name: 'external-in-empty-group' }],
    })
    await tab.getByRole('button', { name: 'Import', exact: true }).click()
    await tab
      .getByLabel('Run JSON')
      .fill(JSON.stringify({ ...template, name: 'own-in-empty-group' }))
    await tab.getByRole('button', { name: 'Register', exact: true }).click()
    await tab.getByRole('dialog').waitFor({ state: 'detached' })
    await tab.getByText('1 of 2 runs loaded.', { exact: false }).waitFor()
    assert.equal(
      await tab.getByRole('button', { name: 'Load more runs', exact: true }).count(),
      1,
      'an empty old page must resume from its first summary',
    )
    await tab.getByRole('button', { name: 'Load more runs', exact: true }).click()
    await tab.getByText('2 of 2 runs loaded.', { exact: false }).waitFor()
    assert.equal(await tab.getByLabel('Select external-in-empty-group', { exact: true }).count(), 1)
    assert.equal(await tab.getByLabel('Select own-in-empty-group', { exact: true }).count(), 1)
    assert.equal(await tab.locator('.pc-run-table tbody tr').count(), 2)
  })
  assert.deepEqual(failures, [])
  assert.equal(errors.length, 0, errors.join('\n'))
  console.log(
    'workspace: 55 summaries, lazy details, cached tabs, comparison/star/share/filter, project race, scoped reader, paginated imports, file races, configured sizes, and destination scope passed',
  )
} finally {
  await browser.close()
  proc.kill()
  await once(proc, 'exit').catch(() => {})
  await rm(temp, { recursive: true, force: true })
}
