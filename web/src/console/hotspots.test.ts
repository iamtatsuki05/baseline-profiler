import { expect, it } from 'vitest'
import { rankFunctions } from './hotspots'
import type { FunctionSummary } from '../types'

const f = (name: string, self_ns: number, inclusive_ns: number): FunctionSummary => ({
  name,
  self_ns,
  inclusive_ns,
  file: 'main.rs',
  line: 1,
  recorded_count: 2,
})
it('sorts whole-run summaries by self time and leaves the source array unchanged', () => {
  const rows = [f('inclusive', 5, 100), f('self', 10, 10), f('tie-b', 5, 50), f('tie-a', 5, 50)]
  const before = [...rows]
  expect(rankFunctions(rows).map((f) => f.name)).toEqual(['self', 'inclusive', 'tie-a', 'tie-b'])
  expect(rows).toEqual(before)
})
it('ranks a large function list without depending on retained timeline details', () => {
  const rows = Array.from({ length: 20_000 }, (_, i) => f('f' + i, i, i))
  const sorted = rankFunctions(rows)
  expect(sorted).toHaveLength(20_000)
  expect(sorted[0].name).toBe('f19999')
  expect(sorted.at(-1)?.name).toBe('f0')
})
