import { expect, it } from 'vitest'
import { hotspotData } from './hotspot-data'
import { rankFunctions } from './hotspots'
import type { Profile, TraceEvent } from '../types'

const event: TraceEvent = {
  id: 1,
  parent: null,
  name: 'parent',
  file: 'main.rs',
  line: 1,
  thread: 1,
  start_ns: 10,
  duration_ns: 100,
}
const profile: Profile = {
  schema: 1,
  mode: 'trace',
  duration_ns: 200,
  dropped: 0,
  events: [event],
  sources: {},
  series: [],
}
it('subtracts clipped same-thread child interval unions and ignores sampled children', () => {
  const data = hotspotData(
    {
      ...profile,
      events: [
        event,
        { ...event, id: 2, name: 'child', parent: 1, start_ns: 0, duration_ns: 30 },
        { ...event, id: 3, name: 'child', parent: 1, start_ns: 20, duration_ns: 40 },
        { ...event, id: 4, name: 'child', parent: 1, start_ns: 90, duration_ns: 50 },
        { ...event, id: 5, name: 'parallel', parent: 1, thread: 2 },
        { ...event, id: 6, name: 'frame', parent: 1, kind: 'sample' },
      ],
    },
    'spans',
  )
  expect(data.retained).toBe(true)
  expect(data.selfAvailable).toBe(true)
  expect(data.rows.find((r) => r.name === 'parent')?.self_ns).toBe(30)
  expect(data.rows.some((r) => r.name === 'frame')).toBe(false)
})
it('keeps sampled counts and measured spans separate and groups by definition', () => {
  const data = {
    ...profile,
    mode: 'sample' as const,
    events: [
      event,
      { ...event, id: 2, kind: 'sample' as const },
      { ...event, id: 3, kind: 'span' as const, definition_file: 'lib.rs', definition_line: 4 },
      { ...event, id: 4, kind: 'span' as const, complete: false },
    ],
  }
  const samples = hotspotData(data, 'samples')
  expect(samples.rows).toEqual([
    { name: 'parent', file: 'main.rs', line: 1, recorded_count: 2, inclusive_ns: 0, self_ns: 0 },
  ])
  expect(samples.selfAvailable).toBe(false)
  const spans = hotspotData(data, 'spans')
  expect(spans.rows).toHaveLength(1)
  expect(spans.rows[0]).toMatchObject({
    file: 'lib.rs',
    line: 4,
    inclusive_ns: 100,
    recorded_count: 1,
  })
  expect(spans.selfAvailable).toBe(false)
})
it('does not count trace-kind events as explicit spans in mixed sample captures', () => {
  const mixed = {
    ...profile,
    mode: 'sample' as const,
    events: [
      { ...event, kind: 'trace' as const, complete: false },
      { ...event, id: 2, kind: 'span' as const },
    ],
  }
  expect(hotspotData(mixed, 'spans').rows[0]?.recorded_count).toBe(1)
  expect(hotspotData(mixed, 'spans').selfAvailable).toBe(true)
})
it('keeps self unavailable even for empty dropped/incomplete retained recordings', () => {
  expect(hotspotData({ ...profile, dropped: 1, events: [] }, 'spans').selfAvailable).toBe(false)
  const incomplete = hotspotData({ ...profile, events: [{ ...event, complete: false }] }, 'spans')
  expect(incomplete.rows).toEqual([])
  expect(incomplete.selfAvailable).toBe(false)
})
it('uses supplied whole-run summaries instead of retained detail', () => {
  const functions = [
    {
      name: 'summary',
      file: 'lib.rs',
      line: 2,
      recorded_count: 50,
      inclusive_ns: 500,
      self_ns: 400,
    },
  ]
  const summary = {
    functions,
    total_calls: 51,
    incomplete_calls: 1,
    threads: 1,
    lost_transitions: 0,
  }
  expect(hotspotData({ ...profile, dropped: 5, summary }, 'spans')).toEqual({
    rows: functions,
    retained: false,
    selfAvailable: true,
  })
  expect(hotspotData({ ...profile, mode: 'sample', span_summary: summary }, 'spans').rows).toBe(
    functions,
  )
  expect(
    hotspotData(
      {
        ...profile,
        mode: 'sample',
        sample_summary: {
          total_frames: 2,
          functions: [{ name: 'frame', file: 'f.py', line: 1, recorded_count: 2 }],
        },
      },
      'samples',
    ).rows[0]?.recorded_count,
  ).toBe(2)
})
it('aggregates many direct children without scanning all events for every parent', () => {
  const events = Array.from({ length: 20000 }, (_, id) => ({
    ...event,
    id,
    name: `f${id}`,
    parent: id ? 0 : null,
    start_ns: id,
    duration_ns: id ? 1 : 20000,
  }))
  const data = hotspotData({ ...profile, events, duration_ns: 20000 }, 'spans')
  expect(data.rows).toHaveLength(20000)
  expect(rankFunctions(data.rows)[0]).toMatchObject({ name: 'f0', self_ns: 1 })
})
