import { useEffect, useMemo, useState } from 'preact/hooks'
import type { Run } from '../types'
import './qa.css'

type Span = [number, number]
type Window = {
  start: number
  end: number
  answer_start: number
  answer_end: number
  score: number
}
type Example = { id: string; question: string; context: string; gold: Span[]; windows: Window[] }

export function replayTimeline(example: Example) {
  const chars = Array.from(example.context)
  const states: { winner: Window; index: number; annotation: boolean }[] = []
  const changes: number[] = []
  let winner: Window | undefined
  let index = -1
  let answer = ''
  let annotation = false
  let firstGold = 0
  example.windows.forEach((window, i) => {
    if (!winner || window.score > winner.score) {
      const nextAnswer = chars.slice(window.answer_start, window.answer_end).join('')
      if (i > 0 && nextAnswer !== answer) changes.push(i + 1)
      winner = window
      index = i
      answer = nextAnswer
    }
    if (!annotation && example.gold.some(([a, b]) => window.start <= a && b <= window.end)) {
      annotation = true
      firstGold = i + 1
    }
    states.push({ winner, index, annotation })
  })
  const final = states.at(-1)?.winner
  const firstFinal =
    states.findIndex(
      (s) =>
        s.winner.answer_start === final?.answer_start && s.winner.answer_end === final?.answer_end,
    ) + 1
  return { chars, states, changes, firstGold, firstFinal }
}

function replayCoverage(length: number, windows: Window[]) {
  return Array.from({ length }, (_, i) => windows.some((w) => w.start <= i && i < w.end))
}

export function replayPrefix(example: Example, count: number) {
  const windows = example.windows.slice(0, count)
  let winner: Window | undefined
  let index = -1
  windows.forEach((window, i) => {
    if (!winner || window.score > winner.score) {
      winner = window
      index = i
    }
  })
  const chars = Array.from(example.context)
  const covered = replayCoverage(chars.length, windows)
  return {
    winner,
    index,
    covered,
    answer: winner ? chars.slice(winner.answer_start, winner.answer_end).join('') : '',
    annotation: example.gold.some(([start, end]) =>
      windows.some((w) => w.start <= start && end <= w.end),
    ),
  }
}

export function QaReplay({ run, onSource }: { run: Run; onSource: (eventId: number) => void }) {
  const examples = run.profile?.qa?.examples ?? []
  const [selected, setSelected] = useState('')
  const example = examples.find((e) => e.id === selected) ?? examples[0]
  const [prefix, setPrefix] = useState(1)
  const [playing, setPlaying] = useState(false)
  const [annotationsOnly, setAnnotationsOnly] = useState(false)
  const [stage, setStage] = useState('')
  const count = example ? Math.min(prefix, example.windows.length) : 0
  useEffect(() => {
    setPlaying(false)
    setPrefix(1)
  }, [run, example?.id])
  useEffect(() => {
    if (!playing || !example) return
    const timer = window.setInterval(
      () =>
        setPrefix((k) => {
          if (k >= example.windows.length) {
            setPlaying(false)
            return k
          }
          return k + 1
        }),
      1200,
    )
    return () => window.clearInterval(timer)
  }, [playing, example])
  const timeline = useMemo(() => (example ? replayTimeline(example) : undefined), [example])
  const covered = useMemo(
    () =>
      example && timeline
        ? replayCoverage(timeline.chars.length, example.windows.slice(0, count))
        : [],
    [example, timeline, count],
  )
  if (!example || !example.windows.length || !timeline)
    return (
      <section class="qa-empty">
        <span class="qa-eyebrow">INPUT AUDIT</span>
        <h2>No QA candidates recorded</h2>
        <p>
          Import a run with profile.qa.examples to inspect input coverage and replay its recorded
          window candidates.
        </p>
      </section>
    )
  const { chars, states, firstGold, firstFinal, changes } = timeline
  const state = states[count - 1]
  const answer = chars.slice(state.winner.answer_start, state.winner.answer_end).join('')
  const coveredCount = covered.filter(Boolean).length
  const boundaries = new Set([0, chars.length])
  for (const [a, b] of example.gold) {
    boundaries.add(a)
    boundaries.add(b)
    boundaries.add(Math.max(0, a - 90))
    boundaries.add(Math.min(chars.length, b + 90))
  }
  example.windows.forEach((w) => {
    boundaries.add(w.start)
    boundaries.add(w.end)
  })
  if (state.winner) {
    boundaries.add(state.winner.answer_start)
    boundaries.add(state.winner.answer_end)
  }
  const sorted = [...boundaries].sort((a, b) => a - b)
  const stages = run.profile?.events.filter((e) => !!run.profile?.sources[e.file]) ?? []
  const selectedStage = stages.find((e) => String(e.id) === stage) ?? stages[0]
  const move = (k: number) => {
    setPlaying(false)
    setPrefix(k)
  }
  return (
    <section class="qa-replay" aria-label="QA input coverage replay">
      <header class="qa-heading">
        <div>
          <span class="qa-eyebrow">INPUT AUDIT / FIXED-SCORE REPLAY</span>
          <h2>When does the answer change?</h2>
          <p>Restore windows. Follow the answer back to the text.</p>
        </div>
        <span class="qa-recorded">Recorded candidates</span>
      </header>
      <div class="qa-question">
        <label for="qa-example">
          Question <span>{examples.length} recorded</span>
        </label>
        <select
          id="qa-example"
          value={example.id}
          onChange={(e) => setSelected(e.currentTarget.value)}
        >
          {examples.map((e) => (
            <option key={e.id} value={e.id}>
              {e.id} · {e.question}
            </option>
          ))}
        </select>
        <h3>{example.question}</h3>
        <div class="qa-run">
          Selected run <strong>{run.name}</strong>
        </div>
      </div>
      <div class="qa-controls">
        <div class="qa-control-top">
          <div>
            <span class="qa-eyebrow">KEEP THE FIRST</span>
            <strong class="qa-k">
              {count}
              <small> / {example.windows.length} windows</small>
            </strong>
          </div>
          <button
            class="qa-play"
            aria-label={playing ? 'Pause window replay' : 'Play window replay'}
            onClick={() => {
              if (count === example.windows.length) setPrefix(1)
              setPlaying(!playing)
            }}
          >
            {playing ? 'Ⅱ Pause' : '▶ Play replay'}
          </button>
        </div>
        <input
          aria-label="Retained window count"
          type="range"
          min="1"
          max={example.windows.length}
          value={count}
          onInput={(e) => move(Number(e.currentTarget.value))}
        />
        <div class="qa-steps">
          {example.windows.map((_, i) => (
            <button
              key={i}
              aria-label={`Keep first ${i + 1} windows${i + 1 === firstGold ? ', first annotation covered' : ''}${changes.includes(i + 1) ? ', answer changes' : ''}`}
              aria-pressed={count === i + 1}
              class={`${i < count ? 'qa-retained' : ''} ${changes.includes(i + 1) ? 'qa-change' : ''}`}
              onClick={() => move(i + 1)}
            >
              {i + 1}
              <i />
            </button>
          ))}
        </div>
        <div class="qa-milestones">
          <button disabled={!firstGold} onClick={() => move(firstGold)}>
            <i class="qa-gold-dot" />
            Annotation first covered <b>{firstGold ? `K = ${firstGold}` : 'never'}</b>
          </button>
          <button onClick={() => move(firstFinal)}>
            Final span first reproduced <b>K = {firstFinal}</b>
          </button>
          <span>
            {changes.length} answer {changes.length === 1 ? 'change' : 'changes'}
          </span>
        </div>
      </div>
      <div class="qa-outcomes" aria-live="polite">
        <div>
          <span class="qa-eyebrow">ANNOTATED ANSWER</span>
          <strong>
            {example.gold.map(([a, b]) => chars.slice(a, b).join('')).join(' / ') ||
              'No annotation'}
          </strong>
          <span class={state.annotation ? 'qa-good' : 'qa-warning'}>
            {state.annotation
              ? 'Contained in a retained window'
              : 'Not contained in a retained window'}
          </span>
        </div>
        <div>
          <span class="qa-eyebrow">REPLAYED PREDICTION</span>
          <strong>{answer || 'Empty prediction'}</strong>
          <span>
            Window {state.index + 1} · score {state.winner?.score.toFixed(4)} · [
            {state.winner?.answer_start}, {state.winner?.answer_end})
          </span>
        </div>
        <div>
          <span class="qa-eyebrow">INPUT COVERAGE</span>
          <strong>
            {Math.round((coveredCount / Math.max(chars.length, 1)) * 100)}
            <small>%</small>
          </strong>
          <span>
            {coveredCount} / {chars.length} code points
          </span>
        </div>
      </div>
      <div class="qa-text-head">
        <h3>Original context</h3>
        <button aria-pressed={annotationsOnly} onClick={() => setAnnotationsOnly(!annotationsOnly)}>
          {annotationsOnly ? 'Show all context' : 'Focus annotated passages'}
        </button>
      </div>
      <div class="qa-legend">
        <span>
          <i class="qa-legend-covered" />
          Retained input
        </span>
        <span>
          <i class="qa-legend-gold" />
          Annotation
        </span>
        <span>
          <i class="qa-legend-prediction" />
          Prediction
        </span>
        <span class="qa-dim">Muted text is outside retained windows</span>
      </div>
      <div class="qa-context">
        {sorted.slice(0, -1).map((a, i) => {
          const b = sorted[i + 1]
          const gold = example.gold.some(([g, h]) => g <= a && b <= h)
          const prediction =
            !!state.winner && state.winner.answer_start <= a && b <= state.winner.answer_end
          const near = example.gold.some(([g, h]) => a < h + 90 && b > g - 90)
          if (annotationsOnly && !near) {
            const previousNear =
              i === 0 || example.gold.some(([g, h]) => sorted[i - 1] < h + 90 && a > g - 90)
            return previousNear ? (
              <span key={a} class="qa-elision">
                {' '}
                …{' '}
              </span>
            ) : null
          }
          return (
            <span
              key={a}
              class={`${covered[a] ? 'qa-covered' : 'qa-uncovered'} ${gold ? 'qa-gold' : ''} ${prediction ? 'qa-prediction' : ''}`}
              title={`[${a}, ${b})${gold ? ' · annotation' : ''}${prediction ? ' · prediction' : ''}`}
            >
              {chars.slice(a, b).join('')}
            </span>
          )
        })}
      </div>
      <details class="qa-candidates">
        <summary>Inspect {example.windows.length} recorded window candidates</summary>
        <div class="qa-table-scroll">
          <table>
            <thead>
              <tr>
                <th>Window</th>
                <th>Input span</th>
                <th>Candidate</th>
                <th>Score</th>
                <th>State</th>
              </tr>
            </thead>
            <tbody>
              {example.windows.map((w, i) => (
                <tr key={i} class={i === state.index ? 'qa-winner-row' : ''}>
                  <td>{i + 1}</td>
                  <td>
                    [{w.start}, {w.end})
                  </td>
                  <td>
                    {chars.slice(w.answer_start, w.answer_end).join('')}{' '}
                    <small>
                      [{w.answer_start}, {w.answer_end})
                    </small>
                  </td>
                  <td>{w.score.toFixed(4)}</td>
                  <td>{i >= count ? 'Excluded' : i === state.index ? 'Winner' : 'Retained'}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </details>
      <footer class="qa-footer">
        <p>
          <strong>Replay, not inference.</strong> Scores are frozen. Ties keep the earliest recorded
          window. Changing K does not measure latency or rerun the model. All spans use half-open
          Unicode code-point offsets.
        </p>
        {selectedStage && (
          <div class="qa-source">
            <select
              aria-label="Recorded source stage"
              value={String(selectedStage.id)}
              onChange={(e) => setStage(e.currentTarget.value)}
            >
              {stages.map((e) => (
                <option value={e.id} key={e.id}>
                  {e.name}
                </option>
              ))}
            </select>
            <button onClick={() => onSource(selectedStage.id)}>Open recorded source ↗</button>
          </div>
        )}
      </footer>
    </section>
  )
}
