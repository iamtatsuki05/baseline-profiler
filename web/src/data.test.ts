import { expect, it } from 'vitest'
import { asRows, parseEntries, parseLocalFile, parseFile } from './data'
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
it('checks measurement ranges on both decoded runs and JSON files', () => {
  const withMeasurements = (n: number) => ({
    ...record,
    metrics: { n },
    profile: {
      ...record.profile,
      series: [{ ...record.profile.series[0], points: [[1, n]] }],
    },
  })
  for (const n of [Number.MAX_SAFE_INTEGER, -Number.MAX_SAFE_INTEGER, 0.125]) {
    const run = withMeasurements(n)
    expect(parseEntries(run)).toEqual([run])
    expect(parseFile(JSON.stringify(run))).toEqual([run])
  }
  for (const n of [Number.MAX_SAFE_INTEGER + 1, Number.MIN_SAFE_INTEGER - 1]) {
    const { profile, metrics } = withMeasurements(n)
    for (const run of [
      { ...record, profile },
      { ...record, metrics },
    ]) {
      const row = { id: 1, project: 'p', group: 'g', run }
      expect(() => parseEntries(run)).toThrow()
      expect(() => parseEntries([row])).toThrow()
      expect(() => parseFile(JSON.stringify(run))).toThrow()
    }
  }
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

const continuousRecord = {
  name: 'continuous',
  args: {},
  metrics: { wall_time_s: 1 },
  profile: {
    schema: 1,
    mode: 'trace',
    collector: 'rust-llvm',
    duration_ns: 1_000_000_000,
    dropped: 204,
    sources: { 'main.rs': 'fn main() {}\nfn work() {}\nfn later() {}' },
    series: [],
    events: [
      {
        id: 9,
        parent: null,
        name: 'example::main',
        file: 'main.rs',
        line: 1,
        start_ns: 10,
        duration_ns: 100,
        thread: 1,
        kind: 'trace',
        complete: true,
      },
    ],
    summary: {
      total_calls: 103,
      incomplete_calls: 1,
      threads: 2,
      lost_transitions: 4,
      functions: [
        {
          name: 'example::main',
          file: 'main.rs',
          line: 1,
          recorded_count: 1,
          inclusive_ns: 100,
          self_ns: 2,
        },
        {
          name: 'example::work',
          file: 'main.rs',
          line: 2,
          recorded_count: 100,
          inclusive_ns: 8000,
          self_ns: 4000,
        },
        {
          name: 'example::later',
          file: 'main.rs',
          line: 3,
          recorded_count: 1,
          inclusive_ns: 300,
          self_ns: 200,
        },
      ],
    },
  },
}
it('preserves continuous summary totals even when timeline details are compacted', () => {
  expect(parseFile(JSON.stringify(continuousRecord))).toEqual([continuousRecord])
})
it('rejects unknown collectors and inconsistent summary counts', () => {
  for (const mutate of [
    (r: typeof continuousRecord) => {
      r.profile.collector = 'unknown-collector'
    },
    (r: typeof continuousRecord) => {
      r.profile.mode = 'sample'
    },
    (r: typeof continuousRecord) => {
      r.profile.summary.total_calls = 102
    },
    (r: typeof continuousRecord) => {
      r.profile.summary.incomplete_calls = 104
    },
    (r: typeof continuousRecord) => {
      r.profile.summary.functions[1].recorded_count = 101
    },
    (r: typeof continuousRecord) => {
      r.profile.summary.lost_transitions = 205
    },
    (r: typeof continuousRecord) => {
      r.profile.summary.functions[1].self_ns = 8001
    },
    (r: typeof continuousRecord) => {
      r.profile.summary.functions[1].line = 0
    },
    (r: typeof continuousRecord) => {
      r.profile.summary.functions[1].recorded_count = 0
    },
    (r: typeof continuousRecord) => {
      r.profile.summary.functions[1].inclusive_ns = Number.MAX_SAFE_INTEGER + 1
    },
    (r: typeof continuousRecord) => {
      r.profile.summary.functions[1].recorded_count = -1
    },
    (r: typeof continuousRecord) => {
      r.profile.events[0].duration_ns = r.profile.duration_ns
    },
    (r: typeof continuousRecord) => {
      r.profile.summary.functions[2] = { ...r.profile.summary.functions[0], recorded_count: 1 }
    },
  ]) {
    const r = structuredClone(continuousRecord)
    mutate(r)
    expect(() => parseFile(JSON.stringify(r))).toThrow()
  }
})
it('accepts a summary with no retained event and a run containing only incomplete calls', () => {
  const r = structuredClone(continuousRecord)
  r.profile.events = []
  r.profile.summary.functions = []
  r.profile.summary.total_calls = 2
  r.profile.summary.incomplete_calls = 2
  expect(parseFile(JSON.stringify(r))).toEqual([r])
})

it('accepts Python trace and SDK completed summaries', () => {
  for (const [collector, mode] of [
    ['python-sys.setprofile', 'trace'],
    ['python-sys.monitoring', 'trace'],
    ['python-explicit-spans', 'spans'],
    ['rust-instrumented', 'spans'],
    ['rust-explicit-spans', 'spans'],
  ]) {
    const r = structuredClone(continuousRecord)
    r.profile.collector = collector
    r.profile.mode = mode
    expect(parseFile(JSON.stringify(r))[0].profile?.summary?.total_calls).toBe(103)
  }
})
it('rejects non-trace modes for Python trace collector summaries', () => {
  for (const collector of ['python-sys.setprofile', 'python-sys.monitoring']) {
    for (const mode of ['sample', 'spans']) {
      const r = structuredClone(continuousRecord)
      r.profile.collector = collector
      r.profile.mode = mode
      expect(() => parseFile(JSON.stringify(r))).toThrow()
    }
  }
})
it('validates sample totals independently from completed durations', () => {
  const r = {
    ...continuousRecord,
    profile: {
      ...continuousRecord.profile,
      summary: undefined,
      mode: 'sample',
      collector: 'python-current-frames',
      sample_summary: {
        total_frames: 5,
        functions: [{ name: 'work', file: 'main.py', line: 1, recorded_count: 5 }],
      },
    },
  }
  expect(parseFile(JSON.stringify(r))[0].profile?.sample_summary?.total_frames).toBe(5)
  r.profile.sample_summary.total_frames = 6
  expect(() => parseFile(JSON.stringify(r))).toThrow()
})

it('opens full CLI exports and run collections without importing partial lists', () => {
  const rows = [{ id: 1, project: 'demo', group: 'g', run: record }]
  const envelope = { schema: 1, ok: true, data: rows }
  for (const data of [rows, { runs: rows }, envelope, { ...envelope, data: [record] }])
    expect(parseFile(JSON.stringify(data))).toEqual([record])
  for (const bad of [
    { ...envelope, ok: false },
    { ...envelope, schema: 2 },
    { ...envelope, error: {} },
    { ...envelope, data: { runs: rows, next_after: 1 } },
    { runs: rows, next_after: 1 },
    { runs: rows, name: 'ambiguous' },
    { runs: record },
  ])
    expect(() => parseFile(JSON.stringify(bad))).toThrow()
})

it('reads GPU observation without series and rejects invalid timestamps and reasons', () => {
  const value = structuredClone(record) as typeof record & {
    profile: { gpu_observation?: unknown }
  }
  value.profile.series = []
  value.profile.gpu_observation = { status: 'retrying', error_count: 2, reason: 'timeout' }
  const parsed = parseFile(JSON.stringify(value))
  expect(parsed[0]?.profile?.gpu_observation).toEqual(value.profile.gpu_observation)
  value.profile.gpu_observation = { status: 'available', error_count: 2, last_success_ns: 26 }
  expect(() => parseFile(JSON.stringify(value))).toThrow()
  value.profile.gpu_observation = { status: 'retrying', error_count: 1, reason: '/private/path' }
  expect(() => parseFile(JSON.stringify(value))).toThrow()
})

it('validates measured spans independently of observed frames in mixed captures', () => {
  const r = {
    ...continuousRecord,
    profile: {
      ...continuousRecord.profile,
      summary: undefined,
      mode: 'sample',
      collector: 'python-current-frames',
      sample_summary: { total_frames: 0, functions: [] },
      span_summary: {
        total_calls: 101,
        incomplete_calls: 1,
        threads: 1,
        lost_transitions: 0,
        functions: [
          {
            name: 'work',
            file: 'main.py',
            line: 1,
            recorded_count: 100,
            inclusive_ns: 1000,
            self_ns: 500,
          },
        ],
      },
      events: [
        {
          id: 1,
          parent: null,
          kind: 'span',
          complete: true,
          name: 'work',
          file: 'main.py',
          line: 1,
          start_ns: 0,
          duration_ns: 10,
          thread: 1,
        },
      ],
    },
  }
  expect(parseFile(JSON.stringify(r))[0].profile?.span_summary?.functions[0].recorded_count).toBe(
    100,
  )
  const mixed = {
    ...r,
    profile: {
      ...r.profile,
      sample_summary: {
        total_frames: 5,
        functions: [{ name: 'sampled', file: 'main.py', line: 1, recorded_count: 5 }],
      },
      events: [
        ...r.profile.events,
        { ...r.profile.events[0], id: 2, kind: 'sample', thread: 2, duration_ns: 0 },
      ],
    },
  }
  expect(parseFile(JSON.stringify(mixed))[0].profile?.sample_summary?.total_frames).toBe(5)
  for (const mutate of [
    () => {
      r.profile.collector = 'python-explicit-spans'
    },
    () => {
      r.profile.span_summary.total_calls = 100
    },
    () => {
      r.profile.span_summary.threads = 0
    },
    () => {
      r.profile.span_summary.functions[0].self_ns = 1001
    },
    () => {
      r.profile.span_summary.functions[0].line = 0
    },
    () => {
      r.profile.events[0].duration_ns = r.profile.duration_ns + 1
    },
    () => {
      r.profile.span_summary.incomplete_calls = 0
      r.profile.span_summary.total_calls = 100
      r.profile.events[0].complete = false
    },
  ]) {
    const before = JSON.stringify(r)
    mutate()
    expect(() => parseFile(JSON.stringify(r))).toThrow()
    Object.assign(r, JSON.parse(before))
  }
})

it('preserves saved row identity and metadata in local files and view data', () => {
  const rows = [7, 9].map((id) => ({
    id,
    project: 'Research',
    group: 'Trials',
    project_id: 3,
    group_id: 4,
    starred: true,
    run: record,
  }))
  for (const input of [rows, { runs: rows }, { schema: 1, ok: true, data: rows }]) {
    expect(asRows(parseEntries(input))).toEqual(rows)
    expect(asRows(parseLocalFile(JSON.stringify(input)))).toEqual(rows)
    expect(parseFile(JSON.stringify(input))).toEqual([record, record])
  }
})

it('reserves saved IDs before assigning unique IDs to raw runs and duplicate rows', () => {
  const first = {
    id: 1,
    project: 'First',
    group: 'A',
    starred: true,
    run: record,
  }
  const duplicate = {
    ...first,
    project: 'Second',
    run: { ...record, name: 'second' },
  }
  const last = { ...first, id: 2, project: 'Last' }
  const entries = [record, first, duplicate, last].flatMap((value) =>
    parseLocalFile(JSON.stringify(value)),
  )
  expect(asRows(entries)).toEqual([
    { id: 3, project: 'Local', group: 'Files', run: record },
    first,
    { ...duplicate, id: 4 },
    last,
  ])
})

it('preserves profile extension fields through import and local download round trips', () => {
  const extended = {
    ...record,
    profile: {
      ...record.profile,
      extension: { version: 2 },
      events: record.profile.events.map((e) => ({
        ...e,
        extension: { count: 3 },
      })),
      series: record.profile.series.map((s) => ({ ...s, extension: true })),
      sampling: { ...record.profile.sampling, extension: 'retained' },
    },
  }
  expect(parseFile(JSON.stringify(extended))).toEqual([extended])
  expect(asRows(parseLocalFile(JSON.stringify(extended)))[0].run).toEqual(extended)
})

it('rejects unknown top-level Run fields instead of sending them to the server', () => {
  const unknown = { ...record, private_token: 'synthetic-secret' }
  expect(() => parseFile(JSON.stringify(unknown))).toThrow()
  expect(() => parseLocalFile(JSON.stringify(unknown))).toThrow()
})

it('rejects zero event and definition lines as the CLI does', () => {
  for (const field of ['line', 'definition_line']) {
    const invalid = {
      ...record,
      profile: {
        ...record.profile,
        events: [{ ...record.profile.events[0], [field]: 0 }],
      },
    }
    expect(() => parseFile(JSON.stringify(invalid))).toThrow()
  }
})
