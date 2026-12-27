import { describe, expect, it } from 'vitest'
import { replayPrefix, replayTimeline } from './qa'

describe('QA prefix timeline', () => {
  const example = {
    id: 'unicode',
    question: 'Which span?',
    context: '😀ab😀ab終',
    gold: [
      [1, 5],
      [6, 7],
    ] as [number, number][],
    windows: [
      { start: 3, end: 6, answer_start: 3, answer_end: 6, score: -3 },
      { start: 0, end: 4, answer_start: 0, answer_end: 3, score: -2 },
      { start: 4, end: 7, answer_start: 6, answer_end: 7, score: -2 },
      { start: 1, end: 6, answer_start: 1, answer_end: 5, score: 0 },
      { start: 0, end: 7, answer_start: 0, answer_end: 3, score: 1 },
    ],
  }

  it('keeps first ties, compares answer text, and reproduces final span by offsets', () => {
    const timeline = replayTimeline(example)
    expect(timeline.states.map((s) => s.index)).toEqual([0, 1, 1, 3, 4])
    expect(timeline.states.map((s) => s.annotation)).toEqual([false, false, true, true, true])
    expect(timeline.changes).toEqual([4, 5])
    expect(timeline.firstGold).toBe(3)
    expect(timeline.firstFinal).toBe(2)
    expect(timeline.chars).toEqual(['😀', 'a', 'b', '😀', 'a', 'b', '終'])
    for (const [i, state] of timeline.states.entries()) {
      const prefix = replayPrefix(example, i + 1)
      expect(state.winner).toBe(prefix.winner)
      expect(state.index).toBe(prefix.index)
      expect(state.annotation).toBe(prefix.annotation)
    }
  })

  it('does not mistake overlapping union coverage for single-window gold containment', () => {
    const row = {
      ...example,
      gold: [[1, 5]] as [number, number][],
      windows: example.windows.slice(0, 2),
    }
    expect(replayPrefix(row, 2).covered).toEqual([true, true, true, true, true, true, false])
    expect(replayTimeline(row).firstGold).toBe(0)
  })

  it('retains only one code-point array, with constant-sized prefix states', () => {
    const timeline = replayTimeline(example)
    expect(timeline.states).toHaveLength(example.windows.length)
    for (const state of timeline.states) {
      expect(Object.keys(state).sort()).toEqual(['annotation', 'index', 'winner'])
    }
  })

  it('handles empty examples and absent annotations', () => {
    const timeline = replayTimeline({
      ...example,
      context: '',
      gold: [],
      windows: [],
    })
    expect(timeline).toEqual({
      chars: [],
      states: [],
      changes: [],
      firstGold: 0,
      firstFinal: 0,
    })
    expect(replayTimeline({ ...example, gold: [] }).firstGold).toBe(0)
  })
})
