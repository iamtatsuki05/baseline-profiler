import { expect, it } from 'vitest'
import type { Series } from '../types'
import { nearestSample, pixelSeries, pointerSample, temporalPoints } from './system-series'

it('bounds a 100,000-point trace by pixel width and retains first, last, and extrema', () => {
  const points: Series['points'] = Array.from({ length: 100_000 }, (_, i) => [i, 4])
  points[50_010]![1] = 1000
  points[50_011]![1] = -1000
  const before = points.map((p) => [...p])
  for (const width of [1, 57, 650]) {
    const result = pixelSeries(points, 100_000, width)
    expect(result.indices.length).toBeLessThanOrEqual(width * 4)
    expect(result.indices[0]).toBe(0)
    expect(result.indices.at(-1)).toBe(99_999)
    expect(result.indices).toContain(50_010)
    expect(result.indices).toContain(50_011)
    expect(result.indices).toEqual([...result.indices].sort((a, b) => a - b))
    expect(result.min).toBe(-1000)
    expect(result.max).toBe(1000)
  }
  expect(points).toEqual(before)
})

it('keeps extrema from every occupied pixel with irregular sample intervals', () => {
  const points: Series['points'] = [
    [0, 0],
    [0.1, 5],
    [0.2, -3],
    [0.3, 1],
    [90, 3],
    [91, -2],
    [92, 10],
    [100, 1],
  ]
  expect(pixelSeries(points, 100, 10).indices).toEqual([0, 1, 2, 3, 4, 5, 6, 7])
  expect(nearestSample(points, 89)).toBe(4)
  expect(nearestSample(points, -1)).toBe(0)
  expect(nearestSample(points, 101)).toBe(7)
})

it('selects every original point, including omitted points and spikes in crowded pixels', () => {
  const points: Series['points'] = Array.from({ length: 100_000 }, (_, i) => [i * i, i % 100])
  points[50_000]![1] = 10_000
  const total = points.at(-1)![0]
  const result = pixelSeries(points, total, 200)
  for (let i = 0; i < points.length; i++) {
    const [time, value] = points[i]!
    if (pointerSample(points, result, time, value, total) !== i)
      throw new Error(`Sample ${i} is unreachable`)
  }
  expect(pointerSample(points, result, points[50_000]![0] + 1, 10_000, total)).toBe(50_000)
})

it('finds nearest time for empty pixels and flat values', () => {
  const points: Series['points'] = [
    [0, 2],
    [1, 2],
    [2, 2],
    [1000, 2],
  ]
  const plot = pixelSeries(points, 1000, 10)
  expect(pointerSample(points, plot, 1.1, 2, 1000)).toBe(1)
  expect(pointerSample(points, plot, 600, 2, 1000)).toBe(3)
  expect(pointerSample(points, plot, 0, -50, 1000)).toBe(0)
})

it('handles empty, singleton, zero duration, repeated times and unsorted input without mutation', () => {
  expect(pixelSeries([], 0, 0).indices).toEqual([])
  expect(pixelSeries([[0, 0]], 0, 0).indices).toEqual([0])
  const input: Series['points'] = [
    [10, 1],
    [0, 5],
    [0, 3],
  ]
  const points = temporalPoints(input)
  expect(points).toEqual([
    [0, 5],
    [0, 3],
    [10, 1],
  ])
  expect(input).toEqual([
    [10, 1],
    [0, 5],
    [0, 3],
  ])
  const plot = pixelSeries(points, 10, 1)
  expect(pointerSample(points, plot, 0, 3, 10)).toBe(1)
  expect(temporalPoints(points)).toBe(points)
})

it('selects peaks on either side of a fractional pixel boundary', () => {
  const points: Series['points'] = [
    [49.99, 1],
    [50, 99],
    [50.01, 1],
  ]
  const plot = pixelSeries(points, 100, 100)
  expect(pointerSample(points, plot, 49.99999, 99, 100)).toBe(1)
  expect(pointerSample(points, plot, 50.00001, 99, 100)).toBe(1)
  expect(pointerSample(points, plot, 49.99999, 1, 100)).toBe(0)
  expect(pointerSample(points, plot, 50.00001, 1, 100)).toBe(2)
})

it.each([
  [0.01, 0.02],
  [1e-12, 2e-12],
  [10000, 10001],
  [-20, -10],
  [-0.01, 0.02],
])('uses the observed range %s to %s without imposing zero or one', (min, max) => {
  const points: Series['points'] = [
    [0, min],
    [3, max],
  ]
  const plot = pixelSeries(points, 4, 3)
  expect(plot.min).toBe(min)
  expect(plot.max).toBe(max)
  expect(pointerSample(points, plot, 3, max, 4)).toBe(1)
})

it.each([0, 1e-12, -100, 10000])('keeps constant %s as an exact observed range', (value) => {
  const points: Series['points'] = [
    [0, value],
    [3, value],
  ]
  const plot = pixelSeries(points, 4, 3)
  expect(plot.min).toBe(value)
  expect(plot.max).toBe(value)
  expect(pointerSample(points, plot, 3, value, 4)).toBe(1)
})

it('keeps a finite empty range', () => {
  const plot = pixelSeries([], 0, 0)
  expect(plot.min).toBe(0)
  expect(plot.max).toBe(1)
})
