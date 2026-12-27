import { useEffect, useMemo, useRef, useState } from 'preact/hooks'
import type { Series } from '../types'
import { duration } from './duration'
import { pixelSeries, pointerSample, temporalPoints } from './system-series'

export function SystemChart({
  series,
  durationNs,
  color,
  onJump,
  format,
}: {
  series: Series
  durationNs: number
  color: string
  onJump: (time: number) => void
  format: (value: number) => string
}) {
  const svg = useRef<SVGSVGElement>(null)
  const [width, setWidth] = useState(650)
  const [selected, setSelected] = useState(() => Math.max(0, series.points.length - 1))
  const points = useMemo(() => temporalPoints(series.points), [series.points])
  const plot = useMemo(
    () => pixelSeries(points, durationNs, Math.min(width, points.length)),
    [points, durationNs, width],
  )
  const dense = points.length > Math.min(200, width)
  const axisFont = Math.min(20, (10 * 650) / width)
  const x = (time: number) => 30 + (time / (durationNs || 1)) * 650
  const y = (value: number) =>
    plot.min === plot.max ? 65 : 110 - ((value - plot.min) / (plot.max - plot.min)) * 90
  const path = useMemo(
    () =>
      (dense ? plot.indices : points.map((_, i) => i))
        .map((i) => {
          const [time, value] = points[i]!
          return `${x(time)},${y(value)}`
        })
        .join(' '),
    [points, plot, durationNs, dense],
  )
  const current = Math.min(selected, Math.max(0, points.length - 1))
  const point = points[current]
  const label = point
    ? `${current + 1} / ${points.length} · ${format(point[1])} ${series.unit} · ${duration(point[0])}`
    : ''
  useEffect(() => {
    const element = svg.current
    if (!element) return
    const observer = new ResizeObserver(([entry]) => {
      if (entry) setWidth(Math.max(1, Math.floor((entry.contentRect.width * 650) / 700)))
    })
    observer.observe(element)
    return () => observer.disconnect()
  }, [])
  const pointerIndex = (event: PointerEvent | MouseEvent) => {
    const rect = svg.current!.getBoundingClientRect()
    const px = ((event.clientX - rect.left) / rect.width) * 700
    const py = ((event.clientY - rect.top) / rect.height) * 135
    return pointerSample(
      points,
      plot,
      ((px - 30) / 650) * durationNs,
      plot.min + ((110 - py) / 90) * (plot.max - plot.min),
      durationNs,
    )
  }
  return (
    <section>
      <div class="pc-row">
        <h2>{series.name}</h2>
        <span class="pc-dim">{series.device}</span>
        <span class="pc-push pc-numeric">
          {points.length ? format(points[points.length - 1]![1]) : '—'} {series.unit}
        </span>
      </div>
      {points.length > 0 && (
        <p class="pc-dim" aria-label="Value range">
          {plot.min === plot.max
            ? `${format(plot.min)} ${series.unit}`
            : `${format(plot.min)} – ${format(plot.max)} ${series.unit}`}
        </p>
      )}
      {(series.point_limit_reached || (series.sampling_stride ?? 1) > 1) && (
        <span class="pc-badge">
          Compacted capture
          {(series.sampling_stride ?? 1) > 1 ? ` · stride ${series.sampling_stride}` : ''}
          {series.point_limit_reached ? ' · point limit reached' : ''}
        </span>
      )}
      <svg ref={svg} viewBox="0 0 700 135" role="group" aria-label={`${series.name} over time`}>
        <line x1="30" x2="680" y1="112" y2="112" class="pc-axis" />
        <polyline fill="none" stroke={color} stroke-width="2" points={path} />
        {!dense &&
          points.map(([time, value], i) => (
            <circle
              key={i}
              cx={x(time)}
              cy={y(value)}
              r="5"
              fill={color}
              role="button"
              tabindex={0}
              aria-label={`Jump to ${series.name} sample at ${duration(time)}`}
              onClick={() => onJump(time)}
              onKeyDown={(event) => {
                if (event.key === 'Enter' || event.key === ' ') {
                  event.preventDefault()
                  onJump(time)
                }
              }}
            >
              <title>
                {duration(time)} · {format(value)} {series.unit} · Click to inspect event
              </title>
            </circle>
          ))}
        {dense && point && (
          <>
            <circle cx={x(point[0])} cy={y(point[1])} r="5" fill={color} pointer-events="none" />
            <rect
              x="30"
              y="0"
              width="650"
              height="112"
              fill="transparent"
              class="pc-system-selector"
              role="slider"
              tabindex={0}
              aria-label={`${series.name} sample`}
              aria-valuemin={1}
              aria-valuemax={points.length}
              aria-valuenow={current + 1}
              aria-valuetext={`${label} (${format(point[0])} ns)`}
              onPointerMove={(event) => setSelected(pointerIndex(event))}
              onClick={(event) => {
                const i = pointerIndex(event)
                setSelected(i)
                event.currentTarget.focus()
                onJump(points[i]![0])
              }}
              onKeyDown={(event) => {
                let next = current
                if (event.key === 'ArrowRight' || event.key === 'ArrowUp') next++
                else if (event.key === 'ArrowLeft' || event.key === 'ArrowDown') next--
                else if (event.key === 'Home') next = 0
                else if (event.key === 'End') next = points.length - 1
                else if (event.key === 'Enter' || event.key === ' ') {
                  event.preventDefault()
                  onJump(point[0])
                  return
                } else return
                event.preventDefault()
                setSelected(Math.max(0, Math.min(points.length - 1, next)))
              }}
            >
              <title>{label} · Click or Enter to inspect event</title>
            </rect>
          </>
        )}
        <text x="30" y="130" style={{ fontSize: axisFont }}>
          0
        </text>
        <text x="680" y="130" text-anchor="end" style={{ fontSize: axisFont }}>
          {duration(durationNs)}
        </text>
      </svg>
      {dense && <p class="pc-dim">{label}</p>}
    </section>
  )
}
