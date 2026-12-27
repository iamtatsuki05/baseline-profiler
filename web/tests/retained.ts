import assert from 'node:assert/strict'
import type { Page } from 'playwright'
import type { Profile, TraceEvent } from '../src/types'

export async function checkRetained(page: Page) {
  const open = async (profile: Profile) => {
    const name = 'fixture'
    await page.locator('input[type=file]').setInputFiles({
      name: 'retained.json',
      mimeType: 'application/json',
      buffer: Buffer.from(JSON.stringify({ name, args: {}, metrics: { elapsed: 1 }, profile })),
    })
    await page.getByRole('button', { name: 'Profile fixture', exact: true }).click()
  }
  const tab = (name: string) => page.getByRole('button', { name, exact: true }).last().click()
  const taskSource = page.locator('.pc-source-active').filter({ hasText: 'task source' })
  const event: TraceEvent = {
    id: 1,
    parent: null,
    name: 'caller',
    file: 'caller.rs',
    line: 1,
    thread: 1,
    start_ns: 10,
    duration_ns: 80,
    complete: true,
  }
  const base: Profile = {
    schema: 1,
    mode: 'trace',
    duration_ns: 100,
    dropped: 0,
    events: [event],
    sources: { 'caller.rs': 'caller source', 'task.rs': 'task source' },
    series: [],
  }
  const summary = {
    total_calls: 1,
    incomplete_calls: 0,
    threads: 1,
    lost_transitions: 0,
    functions: [
      {
        name: 'task',
        file: 'task.rs',
        line: 1,
        recorded_count: 1,
        inclusive_ns: 80,
        self_ns: 80,
      },
    ],
  }
  const mixed: Profile = {
    ...base,
    mode: 'sample',
    collector: 'python-current-frames',
    dropped: 1,
    events: [
      { ...event, kind: 'sample', name: 'frame', thread: 2, duration_ns: 0 },
      {
        ...event,
        id: 2,
        kind: 'span',
        name: 'measured',
        definition_file: 'task.rs',
        definition_line: 1,
      },
    ],
  }
  await open(mixed)
  await page.getByRole('button', { name: 'Hotspots', exact: true }).evaluate((button) => {
    // Exercise selection before the first animation frame can flush pending effects.
    const observer = new MutationObserver(() => {
      const select = document.querySelector<HTMLSelectElement>(
        'select[aria-label="Hotspot measurement"]',
      )
      if (!select) return
      observer.disconnect()
      select.value = 'spans'
      select.dispatchEvent(new Event('change', { bubbles: true }))
    })
    observer.observe(document.body, { subtree: true, childList: true })
    button.dispatchEvent(new MouseEvent('click', { bubbles: true }))
  })
  await page.getByRole('button', { name: 'Hotspot measured', exact: true }).waitFor()
  await taskSource.waitFor()
  const measurement = page.getByLabel('Hotspot measurement')
  await measurement.selectOption('samples')
  await page.locator('.pc-source-active').filter({ hasText: 'caller source' }).waitFor()
  assert.equal(await measurement.inputValue(), 'samples')
  await page.getByRole('button', { name: 'Hotspot frame', exact: true }).waitFor()
  assert.equal(await page.getByRole('columnheader', { name: 'Self time', exact: true }).count(), 0)
  await measurement.selectOption('spans')
  await page.getByRole('button', { name: 'Hotspot measured', exact: true }).waitFor()
  assert.equal(await page.getByLabel('Sort hotspots').inputValue(), 'inclusive')
  assert.equal(await page.getByRole('table').getByText('Unavailable', { exact: true }).count(), 1)
  assert(await page.getByRole('option', { name: 'Self time', exact: true }).isDisabled())
  await taskSource.waitFor()
  await page.getByText(/Retained events only/).waitFor()

  await open({
    ...base,
    mode: 'spans',
    collector: 'rust-instrumented',
    summary,
    tasks: [
      {
        id: 1,
        parent: null,
        name: 'task',
        file: 'task.rs',
        line: 1,
        start_ns: 0,
        duration_ns: 100,
        busy_ns: 80,
        polls: 1,
        state: 'completed',
      },
    ],
  })
  await tab('Hotspots')
  await taskSource.waitFor()
  await tab('Tasks')
  await taskSource.waitFor()
  await tab('Hotspots')
  await taskSource.waitFor()

  await open({
    ...base,
    events: [{ ...event, complete: undefined }],
    series: [{ name: 'CPU', device: 'host', unit: '%', points: [[50, 1]] }],
  })
  await tab('System')
  await tab('Jump to CPU sample at 50 ns')
  await page.locator('.pc-tabs [aria-current="page"]').filter({ hasText: 'Timeline' }).waitFor()
  await page
    .locator('.pc-event-detail')
    .getByText('80 ns interval; completeness unknown', { exact: true })
    .waitFor()

  await open({
    ...mixed,
    dropped: 12,
    span_summary: {
      ...summary,
      total_calls: 7,
      threads: 7,
      functions: [{ ...summary.functions[0], recorded_count: 7 }],
    },
  })
  const threads = page
    .locator('.pc-stats > div')
    .filter({ has: page.getByText('Threads', { exact: true }) })
  assert.match(await threads.locator('strong').innerText(), /^2\s/)
  await tab('Hotspots')
  assert.equal(await measurement.inputValue(), 'samples')
  await page.getByRole('button', { name: 'Hotspot frame', exact: true }).waitFor()
  await measurement.selectOption('spans')
  await page.getByRole('button', { name: 'Hotspot task', exact: true }).waitFor()
}
