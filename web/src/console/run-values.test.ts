import { describe, expect, it } from 'vitest'
import { compileRunFilter, formatDelta, formatNumber, formatValue } from './run-values'
import type { SavedRun } from '../types'
function row(
  args: SavedRun['run']['args'],
  metrics: SavedRun['run']['metrics'] = { ms: 10 },
): SavedRun {
  return {
    id: 1,
    project: 'p',
    group: 'g',
    run: { name: 'Window STUDY a>b', args, metrics },
  }
}
describe('exact comparison display', () => {
  it('keeps tiny, adjacent and ordinary numeric values distinguishable', () => {
    for (const [a, b] of [
      [1e-5, 2e-5],
      [0.123451, 0.123452],
      [1, 1.0000000000000002],
      [Number.MIN_VALUE, 2 * Number.MIN_VALUE],
      [1e-10, -1e-10],
    ]) {
      expect(formatNumber(a)).not.toBe(formatNumber(b))
      expect(Number(formatNumber(a).replaceAll(',', ''))).toBe(a)
      expect(Number(formatNumber(b).replaceAll(',', ''))).toBe(b)
      expect(formatNumber(b - a)).not.toBe('0')
    }
    expect(formatNumber(1234)).toBe('1,234')
    expect(formatNumber(1.25)).toBe('1.25')
    expect(formatNumber(1e-5)).toBe('1e-5')
  })
  it('keeps nonzero deltas legible across scales', () => {
    expect(formatDelta(1e-5, 2e-5)).toBe('+1e-5 (100%)')
    expect(formatDelta(0.123451, 0.123452)).toMatch(/^\+1e-6 \(0\.00081/)
    expect(formatDelta(0, 0.1)).toBe('+0.1')
    expect(formatDelta(1, 1 + Number.EPSILON)).not.toContain('+0 ')
    expect(formatDelta(Number.MIN_VALUE, 1)).not.toContain('Infinity')
  })
  it('distinguishes string, numeric, boolean and absent arguments', () => {
    expect(new Set([1, '1', false, 'false', undefined, '—'].map(formatValue)).size).toBe(6)
  })
})
describe('typed dashboard search', () => {
  const rows = [
    row({
      chunk: 32,
      label: 'pool test',
      pool_size: 4,
      lr: 0.0003,
      enabled: false,
    }),
    row({ chunk: '32', label: 'other', pool_size: 8, enabled: 'false' }),
  ]
  it('matches CLI namespaces, aliases, quoted JSON and typed equality', () => {
    for (const query of [
      'args.chunk=32',
      'args.label="pool test"',
      '--pool-size 4',
      'args.lr=3e-4',
      'enabled=false',
      'metrics.ms>=10 WINDOW',
    ]) {
      expect(compileRunFilter(rows, query)(rows[0])).toBe(true)
    }
    expect(rows.filter(compileRunFilter(rows, 'args.chunk=32'))).toEqual([rows[0]])
    expect(rows.filter(compileRunFilter(rows, 'args.chunk="32"'))).toEqual([rows[1]])
    expect(rows.filter(compileRunFilter(rows, 'enabled="false"'))).toEqual([rows[1]])
    expect(rows.filter(compileRunFilter(rows, 'args.chunk!=32'))).toEqual([])
    expect(rows.filter(compileRunFilter(rows, 'lr!=1'))).toEqual([rows[0]])
  })
  it('retains free text and handles JSON escapes without splitting strings', () => {
    expect(rows.filter(compileRunFilter(rows, '"window study" "a>b"'))).toHaveLength(2)
    const quoted = row({ label: 'a "quote" \n next' })
    expect(
      compileRunFilter([quoted], 'args.label=' + JSON.stringify(quoted.run.args.label))(quoted),
    ).toBe(true)
  })
  it('reports unknown fields, malformed values and numeric ordering on strings', () => {
    for (const query of [
      'missing=1',
      'chunk=raw',
      'chunk==32',
      '--chunk',
      'chunk=null',
      'chunk=[]',
      'chunk=1e999',
      'chunk>"32"',
      'chunk="32',
    ])
      expect(() => compileRunFilter(rows, query)).toThrow()
    expect(() => rows.filter(compileRunFilter(rows, 'chunk>1'))).toThrow(
      'Ordering requires numbers',
    )
  })
  it('resolves ambiguity across all runs, even when each run has one field', () => {
    const collision = [row({ budget: 3 }), row({}, { budget: 1 })]
    expect(() => compileRunFilter(collision, 'budget<2')).toThrow('Ambiguous field')
    expect(collision.filter(compileRunFilter(collision, 'metrics.budget=1'))).toEqual([
      collision[1],
    ])
    const aliases = [row({ pool_size: 4, 'pool-size': 8 })]
    expect(() => compileRunFilter(aliases, '--pool-size 4')).not.toThrow()
    expect(() => compileRunFilter(aliases, 'pool-size=4')).toThrow('Ambiguous field')
    expect(compileRunFilter(aliases, 'args.pool_size=4')(aliases[0])).toBe(true)
    expect(compileRunFilter(aliases, 'args.pool-size=8')(aliases[0])).toBe(true)
  })
})
