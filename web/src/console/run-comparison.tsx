import { useState } from 'preact/hooks'
import type { SavedRun, Scalar } from '../types'
import { formatDelta, formatNumber as number, formatValue as value } from './run-values'
import { colors, Empty } from './ui'

function boundsOf(values: number[]): [number, number] {
  let low = Infinity
  let high = -Infinity
  for (const value of values) {
    low = Math.min(low, value)
    high = Math.max(high, value)
  }
  return [low, high]
}

export function Parallel({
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
export function Diff({ rows }: { rows: SavedRun[] }) {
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
