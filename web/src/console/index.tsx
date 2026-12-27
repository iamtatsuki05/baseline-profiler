import { useEffect, useMemo, useRef, useState } from 'preact/hooks'
import type { SavedRun, Run } from '../types'
import { QaReplay } from './qa'
import { Inspector } from './inspector'
import { Parallel, Diff } from './run-comparison'
import { compileRunFilter, formatValue as value } from './run-values'
import { colors, download, Empty } from './ui'
import './console.css'

export { isSample, eventDuration, observedEvent, sourceTargets } from './inspector'
export { scatterScale } from './run-comparison'

type Page = 'Runs' | 'Profile' | 'System' | 'QA'

export function shareRows(page: Page, visible: SavedRun[], selected: number[], active?: SavedRun) {
  if (page !== 'Runs') return active ? [active] : []
  if (!selected.length) return []
  const byId = new Map(visible.map((row) => [row.id, row]))
  const ordered: SavedRun[] = []
  for (const id of selected) {
    const row = byId.get(id)
    if (row) ordered.push(row)
  }
  return ordered
}

export function Console({
  records,
  onShare,
  onImport,
  onStar,
  initialRun,
  initialPage,
  initialEvent,
  onLoadDetails,
  qaRunIds,
}: {
  records: SavedRun[]
  onLoadDetails?: (id: number) => Promise<SavedRun>
  qaRunIds?: number[]
  onShare?: (rows: SavedRun[]) => void
  onImport?: () => void
  onStar?: (record: SavedRun) => void
  initialPage?: Page
  initialRun?: number
  initialEvent?: number
}) {
  const [page, setPage] = useState<Page>(
    initialPage ?? (initialEvent === undefined ? 'Runs' : 'Profile'),
  )
  const [project, setProject] = useState('')
  const [activeId, setActiveId] = useState(initialRun ?? records[0]?.id)
  const [selected, setSelected] = useState<number[]>([])
  const [query, setQuery] = useState('')
  const [compare, setCompare] = useState(false)
  const [clone, setClone] = useState<Run | null>(null)
  const [eventId, setEventId] = useState(initialEvent)
  const projects = [...new Set(records.map((r) => r.project))]
  const scoped = useMemo(
    () => (project ? records.filter((r) => r.project === project) : records),
    [records, project],
  )
  const { rows, filterError } = useMemo(() => {
    try {
      return { rows: scoped.filter(compileRunFilter(scoped, query)), filterError: '' }
    } catch (error) {
      return { rows: [], filterError: error instanceof Error ? error.message : 'Invalid search.' }
    }
  }, [scoped, query])
  const summary = scoped.find((r) => r.id === activeId) ?? rows[0] ?? scoped[0]
  const [detail, setDetail] = useState<SavedRun>()
  const [detailError, setDetailError] = useState('')
  // Reuse the current request across tabs without keeping every opened profile alive.
  const details = useRef<{ id: number; request: Promise<SavedRun> } | null>(null)
  const active = summary && detail?.id === summary.id ? { ...summary, run: detail.run } : summary
  const detailReady = !onLoadDetails || detail?.id === summary?.id
  useEffect(() => {
    if (page === 'Runs' || !summary || !onLoadDetails) return
    let cancelled = false
    const id = summary.id
    setDetailError('')
    if (details.current?.id !== id) {
      setDetail(undefined)
      details.current = { id, request: onLoadDetails(id) }
    }
    const pending = details.current
    void pending.request
      .then((row) => {
        if (!cancelled) setDetail(row)
      })
      .catch((error: unknown) => {
        if (details.current === pending) details.current = null
        if (!cancelled)
          setDetailError(error instanceof Error ? error.message : 'Could not load run details')
      })
    return () => {
      cancelled = true
    }
  }, [summary?.id, page, onLoadDetails])
  const selectedIds = useMemo(() => new Set(selected), [selected])
  const selectedRows = useMemo(() => shareRows('Runs', rows, selected), [rows, selected])
  const shareSelection = page === 'Runs' ? selectedRows : shareRows(page, rows, selected, active)
  useEffect(() => {
    const visible = new Set(rows.map((row) => row.id))
    setSelected((ids) => ids.filter((id) => visible.has(id)))
  }, [rows])
  useEffect(() => {
    setCompare(false)
  }, [project, query])
  const metrics = [...new Set(rows.flatMap((r) => Object.keys(r.run.metrics)))]
  const rowColors = new Map(rows.map((r, i) => [r.id, colors[i % colors.length]]))
  const [axis, setAxis] = useState('')
  const sortAxis = metrics.includes(axis) ? axis : metrics[0]
  const sorted = [...rows].sort(
    (a, b) =>
      (b.run.metrics[sortAxis ?? ''] ?? -Infinity) - (a.run.metrics[sortAxis ?? ''] ?? -Infinity),
  )
  function open(row: SavedRun) {
    setActiveId(row.id)
    setEventId(undefined)
    setPage('Profile')
  }
  function toggle(id: number) {
    setSelected((prev) => (prev.includes(id) ? prev.filter((x) => x !== id) : [...prev, id]))
  }
  return (
    <div class="prof-console">
      <div class="pc-toolbar">
        <label class="pc-project">
          Project{' '}
          <select
            aria-label="Project"
            value={project}
            onChange={(e) => {
              setProject(e.currentTarget.value)
              setEventId(undefined)
              setQuery('')
            }}
          >
            <option value="">All projects</option>
            {projects.map((p) => (
              <option key={p}>{p}</option>
            ))}
          </select>
        </label>
        <nav class="pc-tabs" aria-label="Workspace">
          {(
            (active?.run.profile?.qa || (active && qaRunIds?.includes(active.id))
              ? ['Runs', 'Profile', 'System', 'QA']
              : ['Runs', 'Profile', 'System']) as Page[]
          ).map((p) => (
            <button
              key={p}
              aria-label={p}
              aria-current={page === p ? 'page' : undefined}
              onClick={() => setPage(p)}
            >
              {p === 'Runs' ? '▦' : p === 'Profile' ? '▤' : '◈'} <span>{p}</span>
            </button>
          ))}
        </nav>
        <div class="pc-toolbar-actions">
          {onImport && <button onClick={onImport}>＋ Import</button>}
          {onShare && (
            <button
              class="pc-primary"
              disabled={!shareSelection.length}
              onClick={() => onShare(shareSelection)}
            >
              Share {shareSelection.length ? `(${shareSelection.length})` : ''} ↗
            </button>
          )}
        </div>
      </div>
      <div class="pc-content">
        <header class="pc-heading">
          <div>
            <p class="pc-eyebrow">
              {active?.project ?? 'WORKSPACE'} <span>/</span>{' '}
              {page === 'Runs' ? 'EXPERIMENTS' : active?.group}
            </p>
            <h1>
              {page === 'Runs'
                ? 'Run comparison'
                : page === 'QA'
                  ? 'QA replay'
                  : page === 'System'
                    ? 'System metrics'
                    : 'Execution profile'}
            </h1>
            <p class="pc-subtitle">
              {page === 'Runs'
                ? 'Compare configurations. Find the difference that matters.'
                : page === 'QA'
                  ? 'Inspect saved windows, scores, and answer spans.'
                  : 'Measured events, captured source, and system signals in one place.'}
            </p>
          </div>
          {page !== 'Runs' && active && (
            <label class="pc-run-picker">
              Run
              <select
                aria-label="Active run"
                value={active.id}
                onChange={(e) => {
                  setActiveId(Number(e.currentTarget.value))
                  setEventId(undefined)
                }}
              >
                {scoped.map((r) => (
                  <option key={r.id} value={r.id}>
                    {r.run.name}
                  </option>
                ))}
              </select>
            </label>
          )}
        </header>
        {page === 'Runs' && (
          <>
            {rows.length > 0 && (
              <Parallel rows={rows} metrics={metrics} selected={selectedIds} onSelect={toggle} />
            )}
            <div class="pc-row pc-actions">
              <input
                type="search"
                aria-label="Search runs"
                placeholder="Search runs, --lr 3e-4, batch_size>=32…"
                value={query}
                onInput={(e) => setQuery(e.currentTarget.value)}
              />
              <span class="pc-dim">{rows.length} runs</span>
              <label class="pc-sort">
                Sort{' '}
                <select
                  aria-label="Sort metric"
                  value={sortAxis}
                  onChange={(e) => setAxis(e.currentTarget.value)}
                >
                  {metrics.map((m) => (
                    <option key={m}>{m}</option>
                  ))}
                </select>
              </label>
              <button
                disabled={selectedRows.length < 2}
                class="pc-primary"
                onClick={() => setCompare(!compare)}
              >
                {compare ? 'Close comparison' : 'Compare selected'}{' '}
                {selectedRows.length > 0 && `(${selectedRows.length})`}
              </button>
            </div>
            {filterError && <p role="alert">{filterError}</p>}
            {compare && selectedRows.length >= 2 && <Diff rows={selectedRows} />}
            <div class="pc-panel pc-table-scroll">
              <table class="pc-run-table">
                <thead>
                  <tr>
                    <th>
                      <input
                        type="checkbox"
                        aria-label="Select all visible runs"
                        checked={rows.length > 0 && selectedRows.length === rows.length}
                        onChange={(e) =>
                          setSelected(
                            e.currentTarget.checked
                              ? [...new Set([...selected, ...rows.map((r) => r.id)])]
                              : [],
                          )
                        }
                      />
                    </th>
                    <th>Run / configuration</th>
                    {metrics.slice(0, 4).map((m) => (
                      <th key={m}>{m}</th>
                    ))}
                    <th>Inspect</th>
                  </tr>
                </thead>
                <tbody>
                  {sorted.map((r) => (
                    <tr key={r.id} class={selectedIds.has(r.id) ? 'pc-selected' : ''}>
                      <td>
                        <input
                          type="checkbox"
                          aria-label={`Select ${r.run.name}`}
                          checked={selectedIds.has(r.id)}
                          onChange={() => toggle(r.id)}
                        />
                      </td>
                      <td>
                        <button class="pc-run-name" onClick={() => open(r)}>
                          <i style={{ background: rowColors.get(r.id) }} />
                          {r.run.name}
                        </button>
                        <small>
                          {Object.entries(r.run.args)
                            .slice(0, 3)
                            .map(([k, v]) => `${k}=${value(v)}`)
                            .join(' · ') || r.group}
                        </small>
                      </td>
                      {metrics.slice(0, 4).map((m) => (
                        <td key={m} class="pc-numeric">
                          {value(r.run.metrics[m])}
                        </td>
                      ))}
                      <td>
                        {onStar && (
                          <button
                            aria-label={`Star ${r.run.name}`}
                            aria-pressed={!!r.starred}
                            onClick={() => onStar(r)}
                          >
                            {r.starred ? '★' : '☆'}
                          </button>
                        )}
                        <button aria-label={`Profile ${r.run.name}`} onClick={() => open(r)}>
                          ↗
                        </button>
                        <button
                          aria-label={`Clone arguments ${r.run.name}`}
                          onClick={() => setClone(r.run)}
                        >
                          ⧉
                        </button>
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
              {!rows.length && <Empty>No runs match. Import a run JSON file to get started.</Empty>}
            </div>
            {clone && (
              <section class="pc-panel pc-clone">
                <div class="pc-row">
                  <h2>Clone arguments · {clone.name}</h2>
                  <button class="pc-push" onClick={() => setClone(null)} aria-label="Close clone">
                    ×
                  </button>
                </div>
                <p class="pc-dim">
                  An editable configuration for your next run. Measurements are not copied.
                </p>
                <textarea
                  aria-label="Cloned arguments"
                  value={JSON.stringify(clone.args, null, 2)}
                  onInput={(e) => {
                    try {
                      const args: unknown = JSON.parse(e.currentTarget.value)
                      if (args && typeof args === 'object' && !Array.isArray(args))
                        e.currentTarget.setCustomValidity('')
                      else e.currentTarget.setCustomValidity('Expected an argument object')
                    } catch {
                      e.currentTarget.setCustomValidity('Enter valid JSON')
                    }
                  }}
                />
                <button
                  onClick={(e) => {
                    const area = e.currentTarget.parentElement?.querySelector('textarea')
                    if (area?.reportValidity()) download('arguments.json', JSON.parse(area.value))
                  }}
                >
                  Download arguments
                </button>
              </section>
            )}
          </>
        )}
        {page !== 'Runs' && !detailReady && (
          <div role={detailError ? 'alert' : 'status'}>{detailError || 'Loading run details…'}</div>
        )}
        {detailReady &&
          (page === 'Profile' || page === 'System') &&
          (active ? (
            <Inspector
              key={active.id}
              run={active.run}
              initialEvent={eventId}
              initialView={
                page === 'System'
                  ? 'System'
                  : initialPage === 'Profile' && active.run.profile?.tasks?.length
                    ? 'Tasks'
                    : 'Timeline'
              }
            />
          ) : (
            <Empty>Select or import a run to inspect its profile.</Empty>
          ))}
        {detailReady &&
          page === 'QA' &&
          (active?.run.profile?.qa ? (
            <QaReplay
              run={active.run}
              onSource={(id) => {
                setEventId(id)
                setPage('Profile')
              }}
            />
          ) : (
            <Empty>This run has no saved QA replay. Choose a run containing profile.qa.</Empty>
          ))}
        <footer class="pc-footer">
          <span>
            <i class="pc-live-dot" /> Data from saved runs
          </span>
          <span>
            Baseline Profiler <span class="pc-dim">/</span> {records.length} records
          </span>
        </footer>
      </div>
    </div>
  )
}
