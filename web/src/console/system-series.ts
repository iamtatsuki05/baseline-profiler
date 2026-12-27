import type { Series } from '../types'

export function temporalPoints(points: Series['points']): Series['points'] {
  return points.some((point, i) => i > 0 && point[0] < points[i - 1]![0])
    ? [...points].sort((a, b) => a[0] - b[0])
    : points
}

export function nearestSample(points: Series['points'], time: number): number {
  let low = 0
  let high = points.length
  while (low < high) {
    const mid = (low + high) >>> 1
    if (points[mid]![0] < time) low = mid + 1
    else high = mid
  }
  if (low === points.length) return Math.max(0, low - 1)
  return low > 0 && time - points[low - 1]![0] <= points[low]![0] - time ? low - 1 : low
}

export function pixelSeries(points: Series['points'], duration: number, width: number) {
  const columns = Math.max(1, Math.floor(width))
  const buckets: number[][] = Array.from({ length: columns }, () => [])
  let min = points[0]?.[1] ?? 0
  let max = points[0]?.[1] ?? 1
  points.forEach(([time, value], i) => {
    const column = Math.max(
      0,
      Math.min(columns - 1, Math.floor((time / (duration || 1)) * columns)),
    )
    buckets[column]!.push(i)
    min = Math.min(min, value)
    max = Math.max(max, value)
  })
  const indices: number[] = []
  for (const bucket of buckets) {
    if (!bucket.length) continue
    let low = bucket[0]!
    let high = low
    for (const index of bucket) {
      if (points[index]![1] < points[low]![1]) low = index
      if (points[index]![1] > points[high]![1]) high = index
    }
    indices.push(
      ...[...new Set([bucket[0]!, low, high, bucket[bucket.length - 1]!])].sort((a, b) => a - b),
    )
    // A value index resolves crowded pixels without scanning all samples on pointer movement.
    bucket.sort((a, b) => points[a]![1] - points[b]![1] || a - b)
  }
  return { indices, buckets, min, max }
}

export function pointerSample(
  points: Series['points'],
  plot: ReturnType<typeof pixelSeries>,
  time: number,
  value: number,
  duration: number,
) {
  if (!points.length) return 0
  const { buckets, min, max } = plot
  const column = Math.max(
    0,
    Math.min(buckets.length - 1, Math.floor((time / (duration || 1)) * buckets.length)),
  )
  const distance = (index: number) => {
    const [t, v] = points[index]!
    return (
      (((t - time) / (duration || 1)) * 650) ** 2 + (((v - value) / (max - min || 1)) * 90) ** 2
    )
  }
  let best = nearestSample(points, time)
  let closest = distance(best)
  // Pointer coordinates lose subpixel precision. A peak exactly on the
  // edge of a column can land in either neighbor, especially after resize.
  for (let c = column - 1; c <= column + 1; c++) {
    const bucket = buckets[c]
    if (!bucket?.length) continue
    const candidate = inColumn(points, bucket, time, value)
    const d = distance(candidate)
    if (d < closest) {
      best = candidate
      closest = d
    }
  }
  return best
}

function inColumn(points: Series['points'], bucket: number[], time: number, value: number) {
  let low = 0
  let high = bucket.length
  while (low < high) {
    const mid = (low + high) >>> 1
    if (points[bucket[mid]!]![1] < value) low = mid + 1
    else high = mid
  }
  const upper = bucket[Math.min(low, bucket.length - 1)]!
  const lower = bucket[Math.max(0, low - 1)]!
  const targetValue =
    Math.abs(points[lower]![1] - value) <= Math.abs(points[upper]![1] - value)
      ? points[lower]![1]
      : points[upper]![1]
  // Equal values remain ordered by time, preserving temporal selection on flat stretches.
  low = 0
  high = bucket.length
  while (low < high) {
    const mid = (low + high) >>> 1
    const point = points[bucket[mid]!]!
    if (point[1] < targetValue || (point[1] === targetValue && point[0] < time)) low = mid + 1
    else high = mid
  }
  const candidates = [bucket[low], bucket[low - 1]].filter(
    (i): i is number => i !== undefined && points[i]![1] === targetValue,
  )
  return candidates.reduce(
    (best, i) => (Math.abs(points[i]![0] - time) < Math.abs(points[best]![0] - time) ? i : best),
    candidates[0]!,
  )
}
