import { expect, it } from 'vitest'
import { taskRows, firstTaskEvents } from './tasks'
import type { AsyncTask, TraceEvent } from '../types'

const task = (id: number, parent: number | null): AsyncTask => ({
  id,
  parent,
  name: 'work',
  file: 'main.rs',
  line: 1,
  start_ns: 0,
  duration_ns: 10,
  busy_ns: 2,
  polls: 1,
  state: 'completed',
})
it('orders children beneath their parents even when input IDs and order differ', () => {
  expect(
    taskRows([task(3, 2), task(2, null), task(5, null), task(9, 2)]).map((r) => [
      r.task.id,
      r.depth,
    ]),
  ).toEqual([
    [2, 0],
    [3, 1],
    [9, 1],
    [5, 0],
  ])
})
it('handles a deeply nested task graph without recursive traversal', () => {
  const tasks = Array.from({ length: 20_000 }, (_, i) => task(i, i === 0 ? null : i - 1))
  const rows = taskRows(tasks)
  expect(rows).toHaveLength(20_000)
  expect(rows.at(-1)?.depth).toBe(19_999)
})
it('finds the earliest event for each task using its timestamp with an ID tie-break', () => {
  const event = (id: number, task_id: number | undefined, start_ns: number): TraceEvent => ({
    id,
    task_id,
    start_ns,
    parent: null,
    name: 'poll',
    file: 'main.rs',
    line: 1,
    duration_ns: 1,
    thread: 1,
    kind: 'span',
    complete: true,
  })
  const events = [
    event(7, 4, 2),
    event(9, 4, 1),
    event(8, 4, 1),
    event(0, undefined, 0),
    event(3, 10, 3),
  ]
  const first = firstTaskEvents(events)
  expect(first.get(4)?.id).toBe(8)
  expect(first.get(10)?.id).toBe(3)
  expect(first.size).toBe(2)
})
