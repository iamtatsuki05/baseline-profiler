import { useMemo, useState } from 'preact/hooks'
import type { FunctionSummary } from '../types'
import { duration } from './duration'

export function rankFunctions(functions: FunctionSummary[]) {
  return [...functions].sort(
    (a, b) =>
      b.self_ns - a.self_ns ||
      b.inclusive_ns - a.inclusive_ns ||
      a.name.localeCompare(b.name) ||
      a.file.localeCompare(b.file) ||
      a.line - b.line,
  )
}

export function Hotspots({
  rows,
  selected,
  onSelect,
}: {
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
        <span class="pc-dim">{matches.length.toLocaleString('en-US')} functions · self time</span>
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
        <table aria-label="Whole-run hotspots">
          <thead>
            <tr>
              <th>Function</th>
              <th>Function entry</th>
              <th>Completed calls</th>
              <th>Self time</th>
              <th>Inclusive time</th>
            </tr>
          </thead>
          <tbody>
            {matches.slice(current * 500, (current + 1) * 500).map((f) => (
              <tr
                key={JSON.stringify([f.name, f.file, f.line])}
                class={selected === f ? 'pc-selected' : ''}
              >
                <td>
                  <button onClick={() => onSelect(f)} aria-label={`Hotspot ${f.name}`}>
                    {f.name}
                  </button>
                </td>
                <td>
                  <button onClick={() => onSelect(f)}>
                    {f.file === '<no line info>' ? 'No line info' : `${f.file}:${f.line}`}
                  </button>
                </td>
                <td>{f.recorded_count.toLocaleString('en-US')}</td>
                <td>{duration(f.self_ns)}</td>
                <td>{duration(f.inclusive_ns)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      <p class="pc-observation-note">
        Totals use recorded completed calls across the run. Self time excludes child calls.
        Inclusive times can overlap across calls and threads.
      </p>
    </>
  )
}
