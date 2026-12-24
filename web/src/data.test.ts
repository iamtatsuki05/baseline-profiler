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
