import { useMemo, useState } from 'preact/hooks'
import type { FunctionSummary } from '../types'
import { duration } from './duration'
import { hasLineInfo } from './profile-index'

export type HotspotSort = 'self' | 'inclusive' | 'count'
export function rankFunctions(
  functions: FunctionSummary[],
  sampled = false,
  sort: HotspotSort = sampled ? 'count' : 'self',
) {
  const field =
    sort === 'self' ? 'self_ns' : sort === 'inclusive' ? 'inclusive_ns' : 'recorded_count'
  // Match Rust's Unicode scalar ordering without allocating arrays on ties.
  const compare = (a: string, b: string) => {
    let i = 0
    while (i < a.length && i < b.length) {
      const left = a.codePointAt(i)!
      const right = b.codePointAt(i)!
      if (left !== right) return left - right
      i += left > 0xffff ? 2 : 1
    }
    return a.length - b.length
  }
  return [...functions].sort(
    (a, b) =>
      b[field] - a[field] || compare(a.name, b.name) || compare(a.file, b.file) || a.line - b.line,
  )
}

export function Hotspots({
  rows,
  selected,
  onSelect,
  sampled = false,
  sort,
  onSort,
  selfAvailable = true,
  retained = false,
}: {
  selfAvailable?: boolean
  retained?: boolean
  sampled?: boolean
  sort: HotspotSort
  onSort: (sort: HotspotSort) => void
  rows: FunctionSummary[]
  selected: FunctionSummary | undefined
  onSelect: (row: FunctionSummary) => void
}) {
  const [query, setQuery] = useState('')
  const [page, setPage] = useState(0)
  const matches = useMemo(() => {
    const needle = query.toLowerCase()
    return needle ? rows.filter((f) => `${f.name} ${f.file}`.toLowerCase().includes(needle)) : rows
  }, [rows, query])
  const current = Math.min(page, Math.max(0, Math.ceil(matches.length / 500) - 1))
  return (
    <>
      <div class="pc-row pc-timeline-tools">
        <input
          aria-label="Search hotspots"
          placeholder="Find a function or file…"
          value={query}
          onInput={(e) => {
            setQuery(e.currentTarget.value)
            setPage(0)
          }}
        />
        <span class="pc-dim">
          {matches.length.toLocaleString('en-US')} functions ·{' '}
          {sampled ? 'observations' : sort === 'count' ? 'completed calls' : `${sort} time`}
        </span>
        {!sampled && (
          <select
            aria-label="Sort hotspots"
            value={sort}
            onChange={(e) => onSort(e.currentTarget.value as HotspotSort)}
          >
            <option value="self" disabled={!selfAvailable}>
              Self time
            </option>
            <option value="inclusive">Inclusive time</option>
            <option value="count">Completed calls</option>
          </select>
        )}
        {matches.length > 500 && (
          <>
            <button onClick={() => setPage(current - 1)} disabled={current === 0}>
              Previous functions
            </button>
            <span>
              {current + 1} / {Math.ceil(matches.length / 500)}
            </span>
            <button
              onClick={() => setPage(current + 1)}
              disabled={(current + 1) * 500 >= matches.length}
            >
              Next functions
            </button>
          </>
        )}
      </div>
      <div class="pc-table-scroll pc-call-table">
        <table aria-label={retained ? 'Retained hotspots' : 'Whole-run hotspots'}>
          <thead>
            <tr>
              <th>Function</th>
              <th>Function entry</th>
              <th>{sampled ? 'Observed frames' : 'Completed calls'}</th>
              {!sampled && (
                <>
                  <th>Self time</th>
                  <th>Inclusive time</th>
                </>
              )}
            </tr>
          </thead>
          <tbody>
            {matches.slice(current * 500, (current + 1) * 500).map((f) => (
              <tr
                key={JSON.stringify([f.name, f.file, f.line])}
                class={selected === f ? 'pc-selected' : ''}
              >
                <td>
                  <button
                    title={f.name}
                    onClick={() => onSelect(f)}
                    aria-label={`Hotspot ${f.name}`}
                  >
                    {f.name}
                  </button>
                </td>
                <td>
                  <button title={f.file} onClick={() => onSelect(f)}>
                    {hasLineInfo(f.file) ? `${f.file}:${f.line}` : 'No line info'}
                  </button>
                </td>
                <td>{f.recorded_count.toLocaleString('en-US')}</td>
                {!sampled && (
                  <>
                    <td>{selfAvailable ? duration(f.self_ns) : 'Unavailable'}</td>
                    <td>{duration(f.inclusive_ns)}</td>
                  </>
                )}
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      <p class="pc-observation-note">
        {retained && 'Retained events only; omitted events are not reconstructed. '}
        {!sampled &&
          !selfAvailable &&
          'Self time unavailable because measured intervals are incomplete or events were dropped. '}
        {sampled
          ? 'Observed stack frames. These counts do not measure calls or duration.'
          : 'Totals use recorded calls excluding explicitly incomplete intervals. Self time excludes child calls. Inclusive times can overlap across calls and threads.'}
      </p>
    </>
  )
}
