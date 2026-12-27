import { describe, expect, it } from 'vitest'
import { scatterScale } from './index'
import { compileRunFilter } from './run-values'
import { replayPrefix } from './qa'
import type { SavedRun } from '../types'
const matchesRun = (row: SavedRun, query: string) => compileRunFilter([row], query)(row)
const row: SavedRun = {
  id: 1,
  project: 'p',
  group: 'g',
  run: {
    name: 'window study',
    args: { lr: 0.0003, batch_size: 32, model: 'small model', enabled: false },
    metrics: { f1: 0.84 },
  },
}
describe('run filtering', () => {
  it('matches numeric CLI notation and combined comparisons', () => {
    expect(matchesRun(row, '--lr 3e-4 batch_size>=32 f1>0.8')).toBe(true)
    expect(matchesRun(row, 'batch_size>32')).toBe(false)
    expect(() => matchesRun(row, 'missing>=0')).toThrow('Unknown field')
  })
  it('keeps quoted strings together and preserves false values', () => {
    expect(matchesRun(row, '--model "small model" enabled=false')).toBe(true)
    expect(matchesRun(row, '"window study" model!="other model"')).toBe(true)
    expect(matchesRun(row, 'model="other model"')).toBe(false)
    expect(() => matchesRun(row, '--unknown 1')).toThrow('Unknown field')
  })
  it('matches unstructured text without interpreting it as a field', () => {
    expect(matchesRun(row, 'WINDOW study')).toBe(true)
    expect(matchesRun(row, 'unknown')).toBe(false)
  })
})
describe('saved QA replay', () => {
  const example = {
    id: 'q',
    question: 'Which?',
    context: '😀 alpha beta',
    gold: [[8, 12] as [number, number]],
    windows: [
      { start: 0, end: 7, answer_start: 2, answer_end: 7, score: 1 },
      { start: 8, end: 12, answer_start: 8, answer_end: 12, score: 2 },
      { start: 0, end: 12, answer_start: 2, answer_end: 7, score: 2 },
    ],
  }
  it('changes the answer only when a better recorded window is retained', () => {
    expect(replayPrefix(example, 1).answer).toBe('alpha')
    expect(replayPrefix(example, 2).answer).toBe('beta')
    expect(replayPrefix(example, 3).index).toBe(1)
  })
  it('counts Unicode code points, union coverage, and complete gold containment', () => {
    expect(replayPrefix(example, 1).covered.filter(Boolean)).toHaveLength(7)
    expect(replayPrefix(example, 1).annotation).toBe(false)
    expect(replayPrefix(example, 2).covered.filter(Boolean)).toHaveLength(11)
    expect(replayPrefix(example, 2).annotation).toBe(true)
    expect(replayPrefix(example, 3).covered.filter(Boolean)).toHaveLength(12)
  })
})

import { shareRows, observedEvent, isSample, eventDuration, sourceTargets } from './index'
import type { Profile, TraceEvent } from '../types'
const sample: TraceEvent = {
  id: 0,
  parent: null,
  name: 'helper',
  file: 'main.py',
  line: 2,
  start_ns: 10,
  duration_ns: 0,
  thread: 1,
  kind: 'sample',
  definition_file: 'lib/helper.py',
  definition_line: 4,
}
const mixed: Profile = {
  schema: 1,
  mode: 'sample',
  duration_ns: 100,
  events: [
    sample,
    { ...sample, id: 1, start_ns: 30 },
    { ...sample, id: 2, kind: 'span', complete: true, start_ns: 40, duration_ns: 20 },
  ],
  sources: { 'main.py': 'import helper\nhelper()', 'lib/helper.py': '\n\n\ndef helper(): pass' },
  series: [],
  dropped: 0,
}
describe('sample-aware navigation', () => {
  it('never claims duration or calls from sampled stack frames', () => {
    expect(isSample(mixed, sample)).toBe(true)
    expect(eventDuration(mixed, sample)).toBe('Not measured (sample)')
    expect(isSample(mixed, mixed.events[2]!)).toBe(false)
    expect(eventDuration(mixed, mixed.events[2]!)).toBe('20 ns')
    expect(eventDuration(mixed, { ...mixed.events[2]!, complete: false })).toBe('Incomplete span')
  })
  it('limits source jumps to the observation extent or complete captured spans', () => {
    expect(observedEvent(mixed, 9)).toBeUndefined()
    expect(observedEvent(mixed, 20)?.id).toBe(0)
    expect(observedEvent(mixed, 35)).toBeUndefined()
    expect(observedEvent(mixed, 50)?.id).toBe(2)
    expect(observedEvent(mixed, 90)).toBeUndefined()
  })
  it('links recorded call positions to actual captured imported definitions', () => {
    expect(sourceTargets(mixed, 'main.py', 2)[0]).toEqual({
      file: 'lib/helper.py',
      line: 4,
      name: 'helper',
    })
    expect(sourceTargets(mixed, 'main.py', 1)).toEqual([])
  })
})
describe('share scope', () => {
  const hidden = { ...row, id: 2 }
  it('shares only checked visible runs on Runs', () =>
    expect(shareRows('Runs', [row], [1, 2], hidden)).toEqual([row]))
  it('shares only the active inspected run on Profile', () =>
    expect(shareRows('Profile', [row], [1], hidden)).toEqual([hidden]))
  it('does not substitute an active hidden run for an empty selection', () =>
    expect(shareRows('Runs', [row], [2], hidden)).toEqual([]))
})

it('distinguishes typed argument categories and scales numeric settings', () => {
  const axis = scatterScale([true, false, 'false', 0, '0'])
  expect(new Set(axis.ticks.map(axis.position)).size).toBe(5)
  expect(axis.label(false)).not.toBe(axis.label('false'))
  expect(scatterScale([0, 100, 1]).position(1)).toBeCloseTo(136.8)
  expect(scatterScale([1, 1]).position(1)).toBe(470)
})

it('uses the first selected run as the base even when rows have a different order', () => {
  const second = { ...row, id: 2 }
  expect(shareRows('Runs', [row, second], [2, 9, 1])).toEqual([second, row])
})

it('derives the numeric axis extent without passing one argument per experiment', () => {
  const points = Array.from({ length: 180_000 }, (_, i) => i - 10)
  expect(scatterScale(points).ticks).toEqual([-10, 179_989])
})

it('jumps inside legacy measured intervals without claiming completeness', () => {
  const legacy = { ...mixed.events[2]!, complete: undefined }
  const profile = { ...mixed, mode: 'trace' as const, events: [legacy] }
  expect(observedEvent(profile, 50)?.id).toBe(legacy.id)
  expect(eventDuration(profile, legacy)).toBe('20 ns interval; completeness unknown')
  expect(
    observedEvent({ ...profile, events: [{ ...legacy, complete: false }] }, 50),
  ).toBeUndefined()
  expect(observedEvent({ ...profile, events: [{ ...legacy, kind: 'sample' }] }, 50)).toBeUndefined()
})
