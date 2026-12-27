import { duration } from './duration'
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'preact/hooks'
import type {
  SavedRun,
  Run,
  Profile,
  TraceEvent,
  Scalar,
  AsyncTask,
  FunctionSummary,
} from '../types'
import { QaReplay } from './qa'
import { SystemChart } from './system-chart'
import { Tasks } from './tasks'
import { Hotspots, rankFunctions, type HotspotSort } from './hotspots'
import { hotspotData, type HotspotKind } from './hotspot-data'
import { profileIndex, sourceIndex, timelineDetail } from './profile-index'
import { compileRunFilter, formatDelta, formatNumber as number, formatValue as value } from './run-values'
import './console.css'

type Page = 'Runs' | 'Profile' | 'System' | 'QA'
type View = 'Timeline' | 'Hotspots' | 'Calls' | 'Tasks' | 'System' | 'Agent JSON'
const colors = ['#c2f87a', '#71cafa', '#b29aff', '#ffa36f', '#f1cc71']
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
export function isSample(profile: Profile, event: TraceEvent) {
  return event.kind === 'sample' || (event.kind === undefined && profile.mode === 'sample')
}
export function eventDuration(profile: Profile, event: TraceEvent) {
  return isSample(profile, event)
    ? 'Not measured (sample)'
    : event.complete === false
      ? 'Incomplete span'
      : event.complete === undefined
        ? `${duration(event.duration_ns)} interval; completeness unknown`
        : duration(event.duration_ns)
}
export function observedEvent(profile: Profile, time: number): TraceEvent | undefined {
  let containing: TraceEvent | undefined
  let exact: TraceEvent | undefined
  let nearest: TraceEvent | undefined
  let first = Infinity
  let last = -Infinity
  for (const event of profile.events) {
    const start = event.start_ns
    if (start === time && !exact) exact = event
    if (isSample(profile, event)) {
      first = Math.min(first, start)
      last = Math.max(last, start)
      if (!nearest || Math.abs(start - time) < Math.abs(nearest.start_ns - time)) nearest = event
    } else if (
      event.complete !== false && start <= time && start + event.duration_ns >= time &&
      (!containing || event.duration_ns < containing.duration_ns)
    ) {
      containing = event
    }
  }
  if (containing || exact) return containing ?? exact
  return profile.mode === 'sample' && first <= time && time <= last ? nearest : undefined
}
export function sourceTargets(profile: Profile, file: string, line: number) {
  return sourceIndex(profile.events).get(file)?.get(line) ?? []
}
function download(name: string, data: unknown) {
  const url = URL.createObjectURL(
    new Blob([JSON.stringify(data, null, 2)], { type: 'application/json' }),
  )
  const a = document.createElement('a')
  a.href = url
  a.download = name
  a.click()
  URL.revokeObjectURL(url)
}
function jsonPreview(run: Run) {
  const limit = 128 * 1024
  let remaining = limit
  const tooLarge = Symbol()
  try {
    // Stop during traversal so a large recording never needs a full preview string.
    const text = JSON.stringify(run, (key, value: unknown) => {
      remaining -= key.length + (typeof value === 'string' ? value.length : 1)
      if (remaining < 0 || (Array.isArray(value) && value.length > remaining)) throw tooLarge
      return value
    }, 2)
    if (text.length <= limit) return text
  } catch (error) {
    if (error !== tooLarge) throw error
  }
}

function AgentJson({ run }: { run: Run }) {
  const preview = useMemo(() => jsonPreview(run), [run])
  return (
    <div class="pc-json">
      <div class="pc-row">
        <p class="pc-dim">
          {preview ? 'Run JSON' : 'Too large to preview'}. Downloads include captured sources.
        </p>
        <button onClick={() => download(`${run.name}.json`, run)}>Download JSON</button>
      </div>
      {preview && <pre>{preview}</pre>}
    </div>
  )
}

function Empty({ children }: { children: string }) {
  return <div class="pc-empty">{children}</div>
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
              key={`${active.id}-${page}`}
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

function boundsOf(values: number[]): [number, number] {
  let low = Infinity
  let high = -Infinity
  for (const value of values) {
    low = Math.min(low, value)
    high = Math.max(high, value)
  }
  return [low, high]
}

function Parallel({
  rows,
  metrics,
  selected,
  onSelect,
}: {
  rows: SavedRun[]
  metrics: string[]
  selected: ReadonlySet<number>
  onSelect: (id: number) => void
}) {
  const axes = metrics.slice(0, 5)
  const [hidden, setHidden] = useState<number[]>([])
  const [mode, setMode] = useState<'Parallel' | 'Scatter'>('Parallel')
  const choices = [
    ...metrics.map((m) => 'metrics.' + m),
    ...new Set(rows.flatMap((r) => Object.keys(r.run.args).map((a) => 'args.' + a))),
  ]
  const [selectedX, setXMetric] = useState('')
  const [selectedY, setYMetric] = useState('')
  const xMetric = choices.includes(selectedX) ? selectedX : choices[0]
  const yMetric = metrics.includes(selectedY) ? selectedY : (metrics[1] ?? metrics[0])
  const width = 900,
    height = 190
  const x = (i: number) => 60 + i * (780 / Math.max(1, axes.length - 1))
  const bounds = axes.map((m) => {
    const vals = rows.map((r) => r.run.metrics[m]).filter((v): v is number => typeof v === 'number')
    return boundsOf(vals)
  })
  const y = (v: number, i: number) => {
    const [lo = 0, hi = 1] = bounds[i] ?? []
    return 155 - ((v - lo) / (hi - lo || 1)) * 105
  }
  return (
    <section class="pc-panel pc-chart">
      <div class="pc-row">
        <h2>Performance landscape</h2>
        <div class="pc-tabs pc-push" aria-label="Chart mode">
          {(['Parallel', 'Scatter'] as const).map((m) => (
            <button
              key={m}
              aria-current={mode === m ? 'page' : undefined}
              onClick={() => setMode(m)}
            >
              {m}
            </button>
          ))}
        </div>
      </div>
      {mode === 'Scatter' ? (
        <>
          <div class="pc-row pc-scatter-axes">
            <label>
              X{' '}
              <select
                aria-label="X argument or metric"
                value={xMetric}
                onChange={(e) => setXMetric(e.currentTarget.value)}
              >
                {choices.map((m) => (
                  <option key={m}>{m}</option>
                ))}
              </select>
            </label>
            <label>
              Y{' '}
              <select
                aria-label="Y metric"
                value={yMetric}
                onChange={(e) => setYMetric(e.currentTarget.value)}
              >
                {metrics.map((m) => (
                  <option key={m}>{m}</option>
                ))}
              </select>
            </label>
          </div>
          <Scatter
            rows={rows}
            hidden={hidden}
            xMetric={xMetric}
            yMetric={yMetric}
            selected={selected}
            onSelect={onSelect}
          />
        </>
      ) : axes.length ? (
        <svg
          viewBox={`0 0 ${width} ${height}`}
          role="img"
          aria-label="Parallel coordinates of recorded metrics"
        >
          {axes.map((m, i) => (
            <g key={m}>
              <line x1={x(i)} x2={x(i)} y1="30" y2="160" class="pc-axis" />
              <text x={x(i)} y="18" text-anchor="middle">
                {m}
              </text>
              <text x={x(i)} y="177" text-anchor="middle">
                {number(bounds[i]?.[0] ?? 0)}
              </text>
              <text x={x(i)} y="34" text-anchor="middle">
                {number(bounds[i]?.[1] ?? 0)}
              </text>
            </g>
          ))}
          {rows.map((r, i) => {
            if (hidden.includes(r.id)) return null
            const points = axes.map((m, j) =>
              typeof r.run.metrics[m] === 'number' ? `${x(j)},${y(r.run.metrics[m]!, j)}` : null,
            )
            return (
              <g
                key={r.id}
                class="pc-chart-run"
                role="button"
                tabindex={0}
                aria-label={`Select ${r.run.name} in chart`}
                onClick={() => onSelect(r.id)}
                onKeyDown={(e) => {
                  if (e.key === 'Enter' || e.key === ' ') {
                    e.preventDefault()
                    onSelect(r.id)
                  }
                }}
                style={{
                  color: colors[i % colors.length],
                  opacity: selected.size && !selected.has(r.id) ? 0.25 : 1,
                }}
              >
                <title>{r.run.name}</title>
                {points.every(Boolean) && (
                  <polyline
                    points={points.join(' ')}
                    fill="none"
                    stroke="currentColor"
                    stroke-width={selected.has(r.id) ? 3 : 1.8}
                  />
                )}{' '}
                {axes.map(
                  (m, j) =>
                    typeof r.run.metrics[m] === 'number' && (
                      <circle
                        key={m}
                        cx={x(j)}
                        cy={y(r.run.metrics[m]!, j)}
                        r="4"
                        fill="currentColor"
                      />
                    ),
                )}
              </g>
            )
          })}
        </svg>
      ) : (
        <Empty>No numeric metrics recorded.</Empty>
      )}
      <div class="pc-legend">
        {rows.map((r, i) => (
          <button
            key={r.id}
            aria-pressed={!hidden.includes(r.id)}
            onClick={() =>
              setHidden(
                hidden.includes(r.id) ? hidden.filter((id) => id !== r.id) : [...hidden, r.id],
              )
            }
          >
            <i style={{ background: colors[i % colors.length] }} />
            {r.run.name}
          </button>
        ))}
      </div>
    </section>
  )
}
export function scatterScale(values: Scalar[]) {
  const numeric = values.every((v) => typeof v === 'number')
  const categories = numeric ? [] : [...new Set(values)]
  const [lo, hi] = numeric ? boundsOf(values) : [0, categories.length - 1]
  const index = new Map(categories.map((v, i) => [v, i]))
  const position = (v: Scalar) =>
    lo === hi ? 470 : 130 + (680 * ((numeric ? Number(v) : index.get(v)!) - lo)) / (hi - lo)
  const ticks = numeric
    ? [...new Set([lo, hi])]
    : categories.filter((_, i) => i % Math.ceil(categories.length / 6) === 0)
  const label = (v: Scalar) => (numeric ? number(Number(v)) : JSON.stringify(v))
  return { position, ticks, label }
}

function Scatter({
  rows,
  hidden,
  xMetric,
  yMetric,
  selected,
  onSelect,
}: {
  rows: SavedRun[]
  hidden: number[]
  xMetric: string
  yMetric: string
  selected: ReadonlySet<number>
  onSelect: (id: number) => void
}) {
  const palette = new Map(rows.map((r, i) => [r.id, colors[i % colors.length]]))
  const xs = (r: SavedRun) =>
    xMetric.startsWith('args.') ? r.run.args[xMetric.slice(5)] : r.run.metrics[xMetric.slice(8)]
  const valid = rows.filter(
    (r) =>
      !hidden.includes(r.id) && xs(r) !== undefined && typeof r.run.metrics[yMetric] === 'number',
  )
  if (!valid.length) return <Empty>No runs have both selected values.</Empty>
  const x = scatterScale(valid.map(xs))
  const ys = valid.map((r) => r.run.metrics[yMetric])
  const [ymin, ymax] = boundsOf(ys)
  return (
    <svg viewBox="0 0 900 190" role="img" aria-label={`${xMetric} versus ${yMetric}`}>
      <line class="pc-axis" x1="85" x2="875" y1="155" y2="155" />
      <line class="pc-axis" x1="85" x2="85" y1="20" y2="155" />
      {x.ticks.map((tick) => (
        <text key={JSON.stringify(tick)} x={x.position(tick)} y="178" text-anchor="middle">
          <title>{x.label(tick)}</title>
          {x.label(tick).length > 13 ? x.label(tick).slice(0, 12) + '…' : x.label(tick)}
        </text>
      ))}
      <text x="5" y={ymax === ymin ? 92 : 34}>
        {number(ymax)}
      </text>
      {ymax !== ymin && (
        <text x="5" y="150">
          {number(ymin)}
        </text>
      )}
      {valid.map((r) => (
        <circle
          key={r.id}
          cx={x.position(xs(r))}
          cy={ymax === ymin ? 88 : 145 - ((r.run.metrics[yMetric] - ymin) / (ymax - ymin)) * 115}
          r={selected.has(r.id) ? 8 : 6}
          fill={palette.get(r.id)}
          stroke={selected.has(r.id) ? 'white' : 'none'}
          role="button"
          tabindex={0}
          aria-label={`Select ${r.run.name} in scatter`}
          onClick={() => onSelect(r.id)}
          onKeyDown={(e) => {
            if (e.key === 'Enter' || e.key === ' ') {
              e.preventDefault()
              onSelect(r.id)
            }
          }}
        >
          <title>
            {r.run.name}: {xMetric}={x.label(xs(r))}, {yMetric}={r.run.metrics[yMetric]}
          </title>
        </circle>
      ))}
    </svg>
  )
}
function Diff({ rows }: { rows: SavedRun[] }) {
  const keys = [
    ...new Set(
      rows.flatMap((r) => [
        ...Object.keys(r.run.args).map((k) => `args.${k}`),
        ...Object.keys(r.run.metrics).map((k) => `metrics.${k}`),
      ]),
    ),
  ]
  const get = (r: SavedRun, k: string) =>
    k.startsWith('args.') ? r.run.args[k.slice(5)] : r.run.metrics[k.slice(8)]
  return (
    <section class="pc-panel pc-diff">
      <div class="pc-row">
        <h2>What changed</h2>
        <span class="pc-dim">Relative to {rows[0]?.run.name}</span>
      </div>
      <div class="pc-table-scroll">
        <table>
          <thead>
            <tr>
              <th>Argument / metric</th>
              {rows.map((r) => (
                <th key={r.id}>{r.run.name}</th>
              ))}
            </tr>
          </thead>
          <tbody>
            {keys.map((k) => (
              <tr key={k}>
                <td>{k}</td>
                {rows.map((r, i) => {
                  const v = get(r, k),
                    base = rows[0] ? get(rows[0], k) : undefined
                  return (
                    <td key={r.id} class={i > 0 && v !== base ? 'pc-changed' : ''}>
                      {value(v)}
                      {i > 0 && typeof v === 'number' && typeof base === 'number' && v !== base && (
                        <small>{formatDelta(base, v)}</small>
                      )}
                    </td>
                  )
                })}
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </section>
  )
}

function Inspector({
  run,
  initialEvent,
  initialView = 'Timeline',
}: {
  run: Run
  initialEvent?: number
  initialView?: View
}) {
  const profile = run.profile
  const derived = useMemo(() => (profile ? profileIndex(profile) : undefined), [profile])
  const [view, setView] = useState<View>(initialView)
  const [hotspotKind, setHotspotKind] = useState<HotspotKind>(
    profile?.mode === 'sample' &&
      ((profile.sample_summary?.total_frames ?? derived?.sampleFrames ?? 0) > 0 ||
        !profile.span_summary)
      ? 'samples'
      : 'spans',
  )
  const [hotspotSort, setHotspotSort] = useState<HotspotSort>('self')
  const [hotspotsOpened, setHotspotsOpened] = useState(initialView === 'Hotspots')
  const sampledHotspots = hotspotKind === 'samples'
  const hotspot = useMemo(
    () => (profile && hotspotsOpened ? hotspotData(profile, hotspotKind) : undefined),
    [profile, hotspotsOpened, hotspotKind],
  )
  const effectiveSort = sampledHotspots
    ? 'count'
    : hotspotSort === 'self' && !hotspot?.selfAvailable
      ? 'inclusive'
      : hotspotSort
  const functions = useMemo(
    () => rankFunctions(hotspot?.rows ?? [], sampledHotspots, effectiveSort),
    [hotspot, sampledHotspots, effectiveSort],
  )
  const [selectedFunction, setSelectedFunction] = useState<FunctionSummary>()
  const [selected, setSelected] = useState(initialEvent ?? derived?.firstEvent)
  const [zoom, setZoom] = useState<[number, number]>(derived?.initialRange ?? [0, 1])
  const [search, setSearch] = useState('')
  const event = selected === undefined ? undefined : derived?.byId.get(selected)
  const [file, setFile] = useState(event?.file ?? derived?.sourceFiles[0] ?? '')
  const [line, setLine] = useState(event?.line ?? 1)
  const [history, setHistory] = useState([
    { file: event?.file ?? derived?.sourceFiles[0] ?? '', line: event?.line ?? 1 },
  ])
  const [historyIndex, setHistoryIndex] = useState(0)
  const [jumpMessage, setJumpMessage] = useState('')
  const [selectedTask, setSelectedTask] = useState<number | undefined>(profile?.tasks?.[0]?.id)
  function navigateSource(nextFile: string, nextLine: number) {
    if (nextFile === file && nextLine === line) return
    setHistory([...history.slice(0, historyIndex + 1), { file: nextFile, line: nextLine }])
    setHistoryIndex(historyIndex + 1)
    setFile(nextFile)
    setLine(nextLine)
  }
  function chooseFunction(f: FunctionSummary) {
    setSelectedFunction(f)
    navigateSource(f.file, f.line)
  }
  useLayoutEffect(() => {
    if (view === 'Hotspots' && !selectedFunction && functions[0]) chooseFunction(functions[0])
  }, [view, selectedFunction, functions])
  function historyStep(delta: number) {
    const next = history[historyIndex + delta]
    if (next) {
      setHistoryIndex(historyIndex + delta)
      setFile(next.file)
      setLine(next.line)
    }
  }
  const sourceRef = useRef<HTMLDivElement>(null)
  useEffect(() => {
    const pane = sourceRef.current
    const target = pane?.querySelector('.pc-source-active')
    if (pane && target) {
      const offset = target.getBoundingClientRect().top - pane.getBoundingClientRect().top
      pane.scrollTop += offset - pane.clientHeight / 2
    }
  }, [file, line])
  function choose(e: TraceEvent) {
    setSelected(e.id)
    setSelectedTask(e.task_id)
    navigateSource(e.file, e.line)
  }
  const sorted = useMemo(() => {
    if (!derived) return []
    const needle = search.toLowerCase()
    return needle
      ? derived.ranked.filter((e) => derived.search.get(e.id)!.includes(needle))
      : derived.ranked
  }, [derived, search])
  const visibleEvents = useMemo(
    () =>
      profile
        ? profile.events.filter(
            (e) =>
              e.start_ns + (isSample(profile, e) || e.complete === false ? 0 : e.duration_ns) >=
                zoom[0] && e.start_ns <= zoom[1],
          )
        : [],
    [profile, zoom],
  )
  const visibleIds = useMemo(() => new Set(visibleEvents.map((e) => e.id)), [visibleEvents])
  const sourceLines = useMemo(() => profile?.sources[file]?.split('\n'), [profile?.sources, file])
  if (!profile || !derived)
    return (
      <section class="pc-panel">
        <Empty>
          No profile was saved with this run. Capture a trace, sample, or spans profile to inspect
          execution.
        </Empty>
        <h2>Recorded metrics</h2>
        <div class="pc-stats">
          {Object.entries(run.metrics).map(([k, v]) => (
            <div key={k}>
              <span>{k}</span>
              <strong>{number(v)}</strong>
            </div>
          ))}
        </div>
      </section>
    )
  const task = selectedTask === undefined ? undefined : derived.tasks.get(selectedTask)
  const sampled = profile.mode === 'sample'
  const native = profile.collector === 'rust-llvm'
  const position = (e: TraceEvent) =>
    native && e.file === '<no line info>' ? 'No line info' : `${e.file}:${e.line}`
  const { chronological, byId, threads, lanes, total, sampleFrames } = derived
  const retainedSpans = profile.events.length - sampleFrames
  const eventIndex = selected === undefined ? -1 : (derived.positions.get(selected) ?? -1)
  const timelineEvents = timelineDetail(visibleEvents)
  if (event && visibleIds.has(event.id) && !timelineEvents.includes(event))
    timelineEvents.push(event)
  function focus(e: TraceEvent) {
    choose(e)
    setView('Timeline')
    const measuredDuration = isSample(profile!, e) || e.complete === false ? 0 : e.duration_ns
    const pad =
      isSample(profile!, e) || e.complete === false
        ? Math.max(profile!.duration_ns / 40, 1)
        : Math.max(e.duration_ns * 0.1, 1)
    setZoom([
      Math.max(0, e.start_ns - pad),
      Math.max(1, Math.min(profile!.duration_ns, e.start_ns + measuredDuration + pad)),
    ])
  }
  return (
    <>
      <div class="pc-stats">
        <div>
          <span>Duration</span>
          <strong>{duration(profile.duration_ns)}</strong>
        </div>
        <div>
          <span>
            {profile.summary ? 'Total calls' : sampled ? 'Stack observations' : 'Captured events'}
          </span>
          <strong>
            {number(
              profile.summary
                ? profile.summary.total_calls
                : sampled
                  ? (profile.sampling?.observations ?? derived.observations)
                  : profile.events.length,
            )}{' '}
            <small>
              {profile.summary
                ? `${number(profile.summary.total_calls - profile.summary.incomplete_calls)} completed · ${number(profile.summary.incomplete_calls)} incomplete`
                : sampled
                  ? `${number(sampleFrames)} retained frames; ${number(retainedSpans)} retained spans${
                      profile.span_summary && profile.span_summary.total_calls > retainedSpans
                        ? ` / ${number(profile.span_summary.total_calls)} total spans`
                        : ''
                    }`
                  : profile.mode}
            </small>
          </strong>
        </div>
        <div>
          <span>Threads</span>
          <strong>
            {profile.summary?.threads ?? threads.length}{' '}
            <small>
              {profile.summary
                ? profile.summary.lost_transitions
                  ? `${number(profile.summary.lost_transitions)} transitions lost`
                  : 'No transitions lost'
                : profile.dropped
                  ? `${profile.dropped} dropped`
                  : 'No events dropped'}
            </small>
          </strong>
        </div>
      </div>
      <p class="pc-observation-note">
        {profile.summary
          ? `${number(profile.events.length)} calls on the timeline · Hotspots includes all completed calls`
          : sampled
            ? 'Sampled observations, not calls or measured function durations. Gaps between samples are unobserved; source positions are only those captured at each observation.'
            : native
              ? 'Native Rust calls · locations mark function entry'
              : 'Recorded spans show observed boundaries. Missing events or source bodies are not reconstructed.'}
      </p>
      {profile.sampling && (
        <p class="pc-observation-note">
          Interval {duration(profile.sampling.interval_ns)} · {profile.sampling.observations}{' '}
          observations ·{' '}
          {profile.sampling.gil_limited
            ? 'GIL-limited sampler'
            : 'Sampler reports no GIL limitation'}
          . {profile.sampling.semantics}
        </p>
      )}
      {sampled && !profile.sampling && (
        <p class="pc-observation-note">
          Sampling interval and sampler limitations were not recorded. Observation count is derived
          from distinct captured timestamps.
        </p>
      )}
      <section class="pc-panel pc-inspector">
        <div class="pc-row pc-inspect-head">
          <nav class="pc-tabs" aria-label="Profile views">
            {(
              [
                'Timeline',
                'Hotspots',
                'Calls',
                ...(profile.tasks?.length ? ['Tasks'] : []),
                'System',
                'Agent JSON',
              ] as View[]
            ).map((v) => (
              <button
                key={v}
                aria-current={view === v ? 'page' : undefined}
                onClick={() => {
                  setView(v)
                  if ((view === 'Hotspots' || view === 'Tasks') && v !== 'Hotspots' && v !== 'Tasks' && event)
                    choose(event)
                  if (v === 'Hotspots') {
                    setHotspotsOpened(true)
                    const f = selectedFunction ?? functions[0]
                    if (f) chooseFunction(f)
                  }
                  if (v === 'Tasks') {
                    const task =
                      (selectedTask === undefined ? undefined : derived.tasks.get(selectedTask)) ??
                      profile.tasks?.[0]
                    if (task) {
                      setSelectedTask(task.id)
                      navigateSource(task.file, task.line)
                    }
                  }
                }}
              >
                {v === 'Calls' && sampled ? 'Samples' : v}
              </button>
            ))}
          </nav>
          <span class="pc-badge pc-push">{profile.mode.toUpperCase()}</span>
        </div>
        {view === 'Timeline' && (
          <>
            <div class="pc-row pc-timeline-tools">
              <span class="pc-dim">
                {duration(zoom[0], zoom[1] - zoom[0])} – {duration(zoom[1], zoom[1] - zoom[0])}
              </span>
              <button
                class="pc-push"
                onClick={() => {
                  const center = event
                    ? event.start_ns + event.duration_ns / 2
                    : (zoom[0] + zoom[1]) / 2
                  const span = Math.max(1, (zoom[1] - zoom[0]) / 2)
                  const start = Math.max(0, Math.min(profile.duration_ns - span, center - span / 2))
                  setZoom([start, start + span])
                }}
              >
                Zoom in
              </button>
              <button onClick={() => setZoom([0, profile.duration_ns || 1])}>Reset zoom</button>
            </div>
            <div class="pc-timeline-scroll">
              {visibleEvents.length > 2000 && (
                <p class="pc-dim">
                  Showing 2,000 events across this range plus the selection. Zoom in for more
                  detail.
                </p>
              )}
              <div class="pc-timeline" style={{ height: Math.max(130, total * 30 + 35) }}>
                {[0, 1, 2, 3, 4].map((t) => (
                  <div class="pc-time-grid" key={t} style={{ left: `${t * 25}%` }}>
                    <span>
                      {duration(zoom[0] + ((zoom[1] - zoom[0]) * t) / 4, (zoom[1] - zoom[0]) / 4)}
                    </span>
                  </div>
                ))}
                {threads.map((t) => (
                  <span class="pc-thread" key={t} style={{ top: 24 + (lanes.get(t) ?? 0) * 30 }}>
                    Thread {t}
                  </span>
                ))}
                {timelineEvents.map((e) => {
                  const start = Math.max(e.start_ns, zoom[0]),
                    end = Math.min(e.start_ns + e.duration_ns, zoom[1])
                  return (
                    <button
                      key={e.id}
                      class={`pc-span ${isSample(profile, e) || e.complete === false ? 'pc-sample' : ''} ${selected === e.id ? 'pc-span-selected' : ''}`}
                      style={{
                        left: `${((start - zoom[0]) / (zoom[1] - zoom[0])) * 100}%`,
                        width:
                          isSample(profile, e) || e.complete === false
                            ? '7px'
                            : `${((end - start) / (zoom[1] - zoom[0])) * 100}%`,
                        top: 49 + ((lanes.get(e.thread) ?? 0) + derived.depths.get(e.id)!) * 30,
                        background: colors[derived.depths.get(e.id)! % colors.length],
                      }}
                      title={`${e.name} · ${isSample(profile, e) ? 'observed at ' + duration(e.start_ns) : eventDuration(profile, e)} · ${position(e)}`}
                      aria-label={`Event ${e.id}: ${e.name}`}
                      onClick={() => choose(e)}
                      onDblClick={() => focus(e)}
                    >
                      {e.name}
                      <span>{isSample(profile, e) ? 'sample' : eventDuration(profile, e)}</span>
                    </button>
                  )
                })}
              </div>
            </div>
          </>
        )}
        {view === 'Hotspots' && (
          <>
            {sampled && (
              <div class="pc-row pc-timeline-tools">
                <select
                  aria-label="Hotspot measurement"
                  value={hotspotKind}
                  onChange={(e) => {
                    setHotspotKind(e.currentTarget.value as HotspotKind)
                    setSelectedFunction(undefined)
                  }}
                >
                  <option value="samples">
                    Observed frames ({profile.sample_summary?.total_frames ?? sampleFrames})
                  </option>
                  <option value="spans">
                    Measured spans (
                    {profile.span_summary
                      ? profile.span_summary.total_calls - profile.span_summary.incomplete_calls
                      : retainedSpans}{' '}
                    {profile.span_summary ? 'completed' : 'retained'})
                  </option>
                </select>
              </div>
            )}
            <Hotspots
              sampled={sampledHotspots}
              sort={effectiveSort}
              selfAvailable={hotspot?.selfAvailable ?? false}
              retained={hotspot?.retained ?? false}
              onSort={setHotspotSort}
              rows={functions}
              selected={selectedFunction}
              onSelect={chooseFunction}
            />
          </>
        )}
        {view === 'Calls' && (
          <>
            <div class="pc-row pc-timeline-tools">
              <input
                aria-label="Search calls"
                placeholder="Find a function or file…"
                value={search}
                onInput={(e) => setSearch(e.currentTarget.value)}
              />
              <span class="pc-dim">
                {sorted.length}{' '}
                {sampled
                  ? 'recorded frames / spans · chronological order'
                  : 'recorded events · inclusive time'}
                {sorted.length > 500 ? ' · Showing top 500; search to narrow results.' : ''}
              </span>
            </div>
            <div class="pc-table-scroll pc-call-table">
              <table>
                <thead>
                  <tr>
                    <th>Function</th>
                    <th>
                      {sampled ? 'Observed position' : native ? 'Function entry' : 'Call site'}
                    </th>
                    <th>{sampled ? 'Observation / span' : 'Duration'}</th>
                    <th>Thread</th>
                    <th>Timeline</th>
                  </tr>
                </thead>
                <tbody>
                  {sorted.slice(0, 500).map((e) => (
                    <tr key={e.id} class={selected === e.id ? 'pc-selected' : ''}>
                      <td>
                        <button title={e.name} onClick={() => choose(e)}>
                          {e.name}
                        </button>
                      </td>
                      <td>
                        <button title={position(e)} onClick={() => choose(e)}>
                          {position(e)}
                        </button>
                      </td>
                      <td>
                        {isSample(profile, e)
                          ? `Sample at ${duration(e.start_ns)}`
                          : eventDuration(profile, e)}
                      </td>
                      <td>{e.thread}</td>
                      <td>
                        <button aria-label={`Jump to ${e.name}`} onClick={() => focus(e)}>
                          Jump ↗
                        </button>
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </>
        )}
        {view === 'Tasks' && (
          <Tasks
            profile={profile}
            selected={selectedTask}
            onEvent={focus}
            onSelect={(task: AsyncTask) => {
              setSelectedTask(task.id)
              navigateSource(task.file, task.line)
            }}
          />
        )}
        {view === 'System' && (
          <System
            profile={profile}
            onJump={(time) => {
              const observed = observedEvent(profile, time)
              if (observed) {
                setJumpMessage(
                  isSample(profile, observed)
                    ? `Nearest recorded observation at ${duration(observed.start_ns)}. No position is inferred between samples.`
                    : '',
                )
                focus(observed)
              } else
                setJumpMessage(
                  'No recorded event covers this time. No source position is inferred.',
                )
            }}
          />
        )}
        {jumpMessage && (
          <p class="pc-observation-note" role="status">
            {jumpMessage}
          </p>
        )}
        {view === 'Agent JSON' && <AgentJson run={run} />}
      </section>
      {view !== 'Agent JSON' && (
        <div class="pc-detail-grid">
          <section class="pc-panel pc-event-detail">
            <div class="pc-row">
              <span class="pc-eyebrow">
                {view === 'Hotspots'
                  ? hotspot?.retained
                    ? 'RETAINED FUNCTION'
                    : 'WHOLE-RUN FUNCTION'
                  : view === 'Tasks'
                    ? 'SELECTED TASK'
                    : 'SELECTED EVENT'}
              </span>
              {view === 'Hotspots' ? null : view === 'Tasks' && task ? (
                <span class="pc-badge pc-push">#{task.id}</span>
              ) : (
                event && <span class="pc-badge pc-push">#{event.id}</span>
              )}
            </div>
            {view === 'Hotspots' ? (
              selectedFunction ? (
                <>
                  <h2>{selectedFunction.name}</h2>
                  <dl>
                    <dt>{sampledHotspots ? 'Observed frames' : 'Completed calls'}</dt>
                    <dd>{number(selectedFunction.recorded_count)}</dd>
                    {!sampledHotspots && (
                      <>
                        <dt>Self time</dt>
                        <dd>
                          {hotspot?.selfAvailable
                            ? duration(selectedFunction.self_ns)
                            : 'Unavailable'}
                        </dd>
                        <dt>Inclusive time</dt>
                        <dd>{duration(selectedFunction.inclusive_ns)}</dd>
                      </>
                    )}
                    <dt>Function entry</dt>
                    <dd>
                      <button
                        onClick={() => navigateSource(selectedFunction.file, selectedFunction.line)}
                      >
                        {selectedFunction.file === '<no line info>'
                          ? 'No line info'
                          : `${selectedFunction.file}:${selectedFunction.line}`}
                      </button>
                    </dd>
                  </dl>
                </>
              ) : (
                <Empty>Select a function to view its source.</Empty>
              )
            ) : view === 'Tasks' && task ? (
              <>
                <h2>{task.name}</h2>
                <dl>
                  <dt>State</dt>
                  <dd>{task.state}</dd>
                  <dt>Start</dt>
                  <dd>{duration(task.start_ns)}</dd>
                  <dt>Elapsed</dt>
                  <dd>{duration(task.duration_ns)}</dd>
                  <dt>In polls</dt>
                  <dd>{duration(task.busy_ns)}</dd>
                  <dt>Outside polls</dt>
                  <dd>{duration(task.duration_ns - task.busy_ns)}</dd>
                  <dt>Polls</dt>
                  <dd>{task.polls}</dd>
                  <dt>Source</dt>
                  <dd>
                    <button onClick={() => navigateSource(task.file, task.line)}>
                      {task.file}:{task.line}
                    </button>
                  </dd>
                  <dt>Parent</dt>
                  <dd>{task.parent === null ? '—' : `#${task.parent}`}</dd>
                </dl>
              </>
            ) : event ? (
              <>
                <h2>{event.name}</h2>
                <dl>
                  <dt>{isSample(profile, event) ? 'Observation' : 'Interval'}</dt>
                  <dd>{eventDuration(profile, event)}</dd>
                  <dt>Start</dt>
                  <dd>{duration(event.start_ns)}</dd>
                  <dt>Thread</dt>
                  <dd>{event.thread}</dd>
                  {event.task_id !== undefined && (
                    <>
                      <dt>Task</dt>
                      <dd>
                        <button
                          aria-label={`Open task ${event.task_id}`}
                          onClick={() => {
                            setSelectedTask(event.task_id)
                            setView('Tasks')
                            const t = derived.tasks.get(event.task_id!)
                            if (t) navigateSource(t.file, t.line)
                          }}
                        >
                          #{event.task_id} ↗
                        </button>
                      </dd>
                    </>
                  )}
                  <dt>{native ? 'Function entry' : 'Call site'}</dt>
                  <dd>
                    <button
                      onClick={() => {
                        navigateSource(event.file, event.line)
                      }}
                    >
                      {position(event)}
                    </button>
                  </dd>
                  {event.definition_file && (
                    <>
                      <dt>Definition</dt>
                      <dd>
                        <button
                          onClick={() => {
                            navigateSource(event.definition_file!, event.definition_line ?? 1)
                          }}
                        >
                          {event.definition_file}:{event.definition_line}
                        </button>
                      </dd>
                    </>
                  )}
                  {event.parent !== null && byId.get(event.parent) && (
                    <>
                      <dt>Parent</dt>
                      <dd>
                        <button onClick={() => choose(byId.get(event.parent!)!)}>
                          {byId.get(event.parent)?.name} ↑
                        </button>
                      </dd>
                    </>
                  )}
                </dl>
                <div class="pc-event-navigation">
                  <button
                    disabled={eventIndex <= 0}
                    onClick={() => choose(chronological[eventIndex - 1]!)}
                  >
                    Previous {sampled ? 'sample' : 'event'}
                  </button>
                  <button
                    disabled={eventIndex < 0 || eventIndex >= chronological.length - 1}
                    onClick={() => choose(chronological[eventIndex + 1]!)}
                  >
                    Next {sampled ? 'sample' : 'event'}
                  </button>
                </div>
              </>
            ) : (
              <Empty>Select an event to view its source.</Empty>
            )}
          </section>
          <section class="pc-panel pc-source-panel">
            <div class="pc-row pc-source-head">
              <h2>Source</h2>
              <button
                aria-label="Source back"
                disabled={historyIndex === 0}
                onClick={() => historyStep(-1)}
              >
                ←
              </button>
              <button
                aria-label="Source forward"
                disabled={historyIndex >= history.length - 1}
                onClick={() => historyStep(1)}
              >
                →
              </button>
              <select
                aria-label="Source file"
                value={file}
                onChange={(e) => {
                  navigateSource(e.currentTarget.value, 1)
                }}
              >
                {[...new Set([file, ...derived.sourceFiles])].filter(Boolean).map((f) => (
                  <option key={f}>{f}</option>
                ))}
              </select>
              {file !== '<no line info>' && <span class="pc-badge">L{line}</span>}
            </div>
            <div class="pc-source" ref={sourceRef}>
              {sourceLines !== undefined ? (
                sourceLines.map((text, i) => (
                  <div key={i} class={line === i + 1 ? 'pc-source-active' : ''}>
                    <span>{i + 1}</span>
                    <code>{text || ' '}</code>
                    {(derived.sources.get(file)?.get(i + 1) ?? []).map((target, j) => (
                      <button
                        key={j}
                        class="pc-source-link"
                        onClick={() => navigateSource(target.file, target.line)}
                        title={`${target.file}:${target.line}`}
                      >
                        ↗ {target.name}
                      </button>
                    ))}
                  </div>
                ))
              ) : (
                <Empty>Source body was not captured for this file.</Empty>
              )}
            </div>
          </section>
        </div>
      )}
    </>
  )
}
function System({ profile, onJump }: { profile: Profile; onJump: (time: number) => void }) {
  const gpu = profile.gpu_observation
  return (
    <div class="pc-system">
      {gpu && (
        <p class="pc-dim pc-gpu-health" role="status">
          GPU · {gpu.status}
          {gpu.reason ? ` (${gpu.reason.replaceAll('_', ' ')})` : ''}
          {' · '}Last reading {gpu.last_success_ns === undefined ? '—' : duration(gpu.last_success_ns)}
          {' · '}{gpu.error_count} failed {gpu.error_count === 1 ? 'query' : 'queries'}
        </p>
      )}
      {!profile.series.length && <Empty>No system samples were captured.</Empty>}
      {profile.series.map((series, index) => (
        <SystemChart
          key={index}
          series={series}
          durationNs={profile.duration_ns}
          color={colors[index % colors.length]!}
          onJump={onJump}
          format={number}
        />
      ))}
    </div>
  )
}
