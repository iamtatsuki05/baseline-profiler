import { expect, it } from 'vitest'
import { parseFile } from './data'
const record = {
  name: 'mixed',
  args: {},
  metrics: { n: 1 },
  profile: {
    schema: 1,
    mode: 'sample',
    duration_ns: 25,
    collector: 'test',
    capture_finished_unix_ms: 42,
    dropped: 1,
    source_omissions: ['private.py'],
    series: [
      {
        name: 'CPU',
        unit: '%',
        device: 'host',
        points: [[1, 2]],
        sampling_interval_ns: 250000000,
        point_limit_reached: true,
      },
    ],
    sources: {},
    sampling: {
      interval_ns: 10,
      observations: 1,
      timestamps_ns: [10],
      gil_limited: true,
      semantics: 'samples',
    },
    events: [
      {
        id: 0,
        parent: null,
        thread: 1,
        file: 'a.py',
        line: 1,
        name: 'a',
        start_ns: 10,
        duration_ns: 0,
        kind: 'sample',
        complete: true,
      },
      {
        id: 1,
        parent: null,
        thread: 1,
        file: 'a.py',
        line: 2,
        name: 'b',
        start_ns: 10,
        duration_ns: 15,
        kind: 'span',
        complete: false,
      },
    ],
  },
}
it('preserves sampled observations, source omissions and incomplete spans on re-export', () => {
  expect(parseFile(JSON.stringify(record))).toEqual([record])
})
it('rejects a cyclic call tree', () => {
  const broken = JSON.stringify(record).replace('"parent":null', '"parent":0')
  expect(() => parseFile(broken)).toThrow()
})

const asyncRecord = {
  name: 'async',
  args: {},
  metrics: { wall_time_s: 0.0000001 },
  profile: {
    schema: 1,
    mode: 'spans',
    duration_ns: 100,
    dropped: 0,
    sources: { 'src/main.rs': 'async fn parent() {}' },
    series: [],
    tasks: [
      {
        id: 4,
        parent: null,
        name: 'parent',
        file: 'src/main.rs',
        line: 1,
        start_ns: 0,
        duration_ns: 40,
        busy_ns: 20,
        polls: 2,
        state: 'completed',
      },
      {
        id: 9,
        parent: 4,
        name: 'spawned',
        file: 'src/main.rs',
        line: 1,
        start_ns: 15,
        duration_ns: 80,
        busy_ns: 15,
        polls: 2,
        state: 'cancelled',
      },
      {
        id: 10,
        parent: null,
        name: 'panic',
        file: 'src/main.rs',
        line: 1,
        start_ns: 20,
        duration_ns: 10,
        busy_ns: 8,
        polls: 1,
        state: 'panicked',
      },
    ],
    events: [
      {
        id: 0,
        parent: null,
        task_id: 4,
        name: 'poll',
        file: 'src/main.rs',
        line: 1,
        thread: 1,
        start_ns: 2,
        duration_ns: 10,
        kind: 'span',
        complete: true,
      },
      {
        id: 1,
        parent: null,
        task_id: 9,
        name: 'poll',
        file: 'src/main.rs',
        line: 1,
        thread: 2,
        start_ns: 60,
        duration_ns: 15,
        kind: 'span',
        complete: true,
      },
    ],
  },
}
it('preserves task lifetimes, outcomes and event association in an exact JSON round trip', () => {
  expect(parseFile(JSON.stringify(asyncRecord))).toEqual([asyncRecord])
})
it('rejects duplicate, dangling and cyclic task identifiers', () => {
  for (const change of [
    (r: typeof asyncRecord) => {
      r.profile.tasks[1].id = 4
    },
    (r: typeof asyncRecord) => {
      r.profile.tasks[1].parent = 55
    },
    (r: typeof asyncRecord) => {
      r.profile.tasks[0].parent = 9
    },
    (r: typeof asyncRecord) => {
      r.profile.events[1].task_id = 55
    },
  ]) {
    const r = structuredClone(asyncRecord)
    change(r)
    expect(() => parseFile(JSON.stringify(r))).toThrow()
  }
  const withoutTasks = structuredClone(asyncRecord)
  delete (withoutTasks.profile as { tasks?: unknown }).tasks
  expect(() => parseFile(JSON.stringify(withoutTasks))).toThrow()
})
it('rejects impossible task times, counts, states and recorded event bounds', () => {
  for (const change of [
    (r: typeof asyncRecord) => {
      r.profile.tasks[0].busy_ns = 41
    },
    (r: typeof asyncRecord) => {
      r.profile.tasks[0].polls = 0
    },
    (r: typeof asyncRecord) => {
      r.profile.tasks[0].polls = -1
    },
    (r: typeof asyncRecord) => {
      r.profile.tasks[0].state = 'unknown'
    },
    (r: typeof asyncRecord) => {
      r.profile.tasks[0].line = 0
    },
    (r: typeof asyncRecord) => {
      r.profile.tasks[1].duration_ns = 100
    },
    (r: typeof asyncRecord) => {
      r.profile.events[1].start_ns = 10
    },
    (r: typeof asyncRecord) => {
      r.profile.events[1].duration_ns = 40
    },
  ]) {
    const r = structuredClone(asyncRecord)
    change(r)
    expect(() => parseFile(JSON.stringify(r))).toThrow()
  }
})
