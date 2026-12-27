import { chromium } from 'playwright'
import { mkdtemp, readFile, rm } from 'node:fs/promises'
import { spawn } from 'node:child_process'
import { join, resolve } from 'node:path'
import { tmpdir } from 'node:os'
import { once } from 'node:events'
import { createInterface } from 'node:readline'
import assert from 'node:assert/strict'

const binary = resolve(process.env.PROF_BIN ?? '../target/debug/prof')
const browser = await chromium.launch({ executablePath: process.env.CHROMIUM_PATH })
const temp = await mkdtemp(join(tmpdir(), 'prof-workspace-'))
const proc = spawn(binary, ['serve', '--port', '0', '--data-dir', join(temp, 'workspace')], {
  stdio: ['ignore', 'ignore', 'pipe'],
})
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
  await api('runs', { project_id: p2.id, group_id: g2.id, runs: [{ ...template, name: 'other-run' }] })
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
  await page.waitForFunction(() => document.querySelector('[aria-label="Star run-55"]')?.getAttribute('aria-pressed') === 'true')
  assert.equal(await page.getByLabel('Select run-1', { exact: true }).isChecked(), true)
  assert.equal(await page.locator('.pc-run-table tbody tr').count(), 55)
  await page.getByRole('button', { name: /^Share \(2\)/ }).click()
  await page.getByRole('button', { name: 'Close', exact: true }).click()
  await page.getByLabel('Search runs').fill('run-55')
  assert.equal(await page.locator('.pc-run-table tbody tr').count(), 1)
  await page.getByLabel('Search runs').fill('')
  await page.getByRole('navigation', { name: 'Workspace', exact: true }).getByRole('button', { name: /QA/ }).click()
  await page.locator('#qa-example').waitFor()
  assert.equal(details.length, 1)
  await page.getByRole('navigation', { name: 'Workspace', exact: true }).getByRole('button', { name: /System/ }).click()
  await page.getByRole('heading', { name: 'System metrics', exact: true }).waitFor()
  assert.equal(details.length, 1)
  await page.getByLabel('Group', { exact: true }).selectOption(String(g.id))
  await page.getByText('50 of 55 runs loaded.', { exact: false }).waitFor()
  await page.getByRole('navigation', { name: 'Workspace', exact: true }).getByRole('button', { name: /System/ }).click()
  await page.locator('.pc-content [role=status]').waitFor({ state: 'hidden' })
  assert.equal(details.length, 2)

  let release!: () => void
  const delayed = new Promise<void>((resolve) => { release = resolve })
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
  await page.evaluate(() => new Promise<void>((done) => requestAnimationFrame(() => requestAnimationFrame(() => done()))))
  assert.equal(await page.getByLabel('Active run', { exact: true }).inputValue(), '3')
  assert.equal(await page.locator('.pc-content [role=status]').count(), 0)
  const projectDelay = new Promise<void>((resolve) => { release = resolve })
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
  assert.equal(await reader.getByRole('navigation', { name: 'Workspace', exact: true }).getByRole('button', { name: /QA/ }).count(), 0)
  assert.equal(await reader.getByLabel('Star run-1', { exact: true }).count(), 0)
  await reader.getByLabel('Profile run-1', { exact: true }).click()
  await reader.getByText('No profile was saved with this run.', { exact: false }).waitFor()
  console.log('workspace: 55 summaries, lazy details, cached tabs, comparison/star/share/filter, project race, and scoped reader passed')
} finally {
  await browser.close()
  proc.kill()
  await once(proc, 'exit').catch(() => {})
  await rm(temp, { recursive: true, force: true })
}
