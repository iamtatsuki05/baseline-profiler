import { expect, it } from 'vitest'
import type { Profile, TraceEvent } from '../types'
import { hasLineInfo, profileIndex, sourceIndex, timelineDetail } from './profile-index'

function event(id: number, parent: number | null, thread = 1): TraceEvent {
  return {
    id,
    parent,
    thread,
    name: 'call',
    file: 'main.rs',
    line: 3,
    start_ns: 0,
    duration_ns: 100,
    kind: 'span',
    complete: true,
  }
}
const profile = (events: TraceEvent[]): Profile => ({
  schema: 1,
  mode: 'spans',
  duration_ns: 100,
  events,
  series: [],
  sources: {},
  dropped: 0,
})
it('indexes 20,000 deep events in reverse order without traversing ancestors for every row', () => {
  const events = Array.from({ length: 20_000 }, (_, i) =>
    event(i, i === 0 ? null : i - 1),
  ).reverse()
  const result = profileIndex(profile(events))
  expect(result.depths.size).toBe(20_000)
  expect(result.depths.get(0)).toBe(0)
  expect(result.depths.get(19_999)).toBe(19_999)
  expect(result.total).toBe(20_001)
  expect(result.positions.get(19_999)).toBe(19_999)
})
it('allocates lanes once per thread using its deepest event', () => {
  const rows = [event(4, null, 9), event(2, null, 5), event(3, 2, 5), event(8, 3, 5)]
  const result = profileIndex(profile(rows))
  expect(result.threads).toEqual([5, 9])
  expect([...result.lanes]).toEqual([
    [5, 0],
    [9, 4],
  ])
  expect(result.total).toBe(6)
})
it('keeps chronological navigation, ranked intervals and sample observations distinct', () => {
  const a = { ...event(1, null), start_ns: 5, duration_ns: 3 }
  const b = { ...event(2, null), start_ns: 2, duration_ns: 20 }
  const c = { ...event(0, null), start_ns: 2, duration_ns: 0, kind: 'sample' as const }
  const result = profileIndex(profile([a, b, c]))
  expect(result.ranked.map((e) => e.id)).toEqual([2, 1, 0])
  expect(result.chronological.map((e) => e.id)).toEqual([0, 2, 1])
  expect(result.sampleFrames).toBe(1)
  expect(result.observations).toBe(1)
  expect(result.search.get(1)).toBe('call main.rs')
})
it('keeps unavailable line markers out of source links', () => {
  const missing = '<unavailable:0>//generated.py'
  expect(hasLineInfo(missing)).toBe(false)
  expect(hasLineInfo('<unavailable://abc>')).toBe(false)
  expect(hasLineInfo('<unavailable:0:generated.py>')).toBe(true)
  expect(
    sourceIndex([{ ...event(0, null), definition_file: missing, definition_line: 1 }]).size,
  ).toBe(0)
})

it('groups identical definition links without losing distinct names or targets', () => {
  const a = { ...event(0, null), definition_file: 'lib.rs', definition_line: 10 }
  const result = sourceIndex([
    a,
    { ...a, id: 1 },
    { ...a, id: 2, name: 'other' },
    { ...a, id: 3, definition_line: 20 },
  ])
  expect(result.get('main.rs')?.get(3)).toEqual([
    { file: 'lib.rs', line: 10, name: 'call' },
    { file: 'lib.rs', line: 10, name: 'other' },
    { file: 'lib.rs', line: 20, name: 'call' },
  ])
})

it('opens a captured Rust main ahead of runtime startup frames', () => {
  const startup = { ...event(0, null), start_ns: 25, duration_ns: 50 }
  const main = { ...event(1, 0), name: 'app::main', start_ns: 30, duration_ns: 25 }
  const trace = {
    ...profile([startup, main]),
    collector: 'rust-llvm',
    sources: { 'main.rs': 'fn main() {}' },
  }
  expect(profileIndex(trace).firstEvent).toBe(1)
  expect(profileIndex(trace).initialRange).toEqual([25, 75])
  expect(profileIndex(profile([startup, main])).initialRange).toEqual([0, 100])
  expect(profileIndex({ ...trace, sources: {} }).firstEvent).toBe(0)
  expect(profileIndex(profile([startup, main])).firstEvent).toBe(0)
})

it('distributes timeline detail across a long run, including startup and shutdown', () => {
  const events = Array.from({ length: 50_000 }, (_, id) => event(id, null))
  const shown = timelineDetail(events)
  expect(shown).toHaveLength(2000)
  expect(shown[0].id).toBe(0)
  expect(shown[1000].id).toBe(25_000)
  expect(shown.at(-1)?.id).toBe(49_999)
  expect(new Set(shown).size).toBe(2000)
})
