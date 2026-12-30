import { useLayoutEffect, useState } from 'preact/hooks'
import { replayTimeline } from '../../src/console/qa'
import './reversals.css'

// Keep the two CC BY-SA examples in a separate, on-demand asset.
const { default: data } = await import('./squad/examples.json')
const cases = [...data.examples].reverse().map((example) => {
  const gold = example.gold.map(([a, b]): [number, number] => [a, b])
  const { chars, states } = replayTimeline({ ...example, gold })
  return { ...example, gold, chars, states }
})
type Case = (typeof cases)[number]

function Passage({ example, count }: { example: Case; count: number }) {
  const { winner } = example.states[count - 1]
  const ends = new Set([0, example.chars.length, winner.answer_start, winner.answer_end])
  const retained = example.windows.slice(0, count)
  for (const w of retained) {
    ends.add(w.start)
    ends.add(w.end)
  }
  for (const [a, b] of example.gold) {
    ends.add(a)
    ends.add(b)
  }
  const points = [...ends].sort((a, b) => a - b)
  return (
    <details class="rv-passage">
      <summary>
        Original passage <span>European Union law</span>
      </summary>
      <div class="rv-legend">
        <span class="rv-selected">Prediction</span> <span class="rv-reference">Reference</span> ·
        Dimmed text is outside the retained windows.
      </div>
      <p>
        {points.slice(1).map((end, i) => {
          const start = points[i]
          const read = retained.some((w) => w.start <= start && end <= w.end)
          const gold = example.gold.some(([a, b]) => a <= start && end <= b)
          const answer = winner.answer_start <= start && end <= winner.answer_end
          return (
            <span
              key={start}
              class={`${read ? 'rv-read' : ''} ${gold ? 'rv-reference' : ''} ${answer ? 'rv-selected' : ''}`}
            >
              {example.chars.slice(start, end).join('')}
            </span>
          )
        })}
      </p>
    </details>
  )
}

export function Reversals({ params }: { params: URLSearchParams }) {
  const [question, setQuestion] = useState(params.get('question') ?? '4268')
  const [count, setCount] = useState(Number(params.get('k') ?? 1))
  const [playing, setPlaying] = useState(false)
  const example = cases.find((c) => String(c.number) === question)
  useLayoutEffect(() => {
    if (!example || !example.states[count - 1]) return
    const url = new URL(location.href)
    url.searchParams.set('question', question)
    url.searchParams.set('k', String(count))
    if (url.href !== location.href) history.replaceState(null, '', url)
    if (!playing) return
    const timer = window.setTimeout(() => {
      setCount(count + 1)
      if (count + 1 === example.windows.length) setPlaying(false)
    }, 2000)
    return () => window.clearTimeout(timer)
  }, [example, question, count, playing])

  if (!example || !example.states[count - 1]) {
    return (
      <main class="rv">
        <p role="alert">
          No recorded answer at this step. <a href="?sample=reversal">Restart replay</a>
        </p>
      </main>
    )
  }
  const { chars, states, windows, gold } = example
  const { index, annotation } = states[count - 1]
  const winner = windows[index]
  const previous = states[count - 2]?.winner
  const references = [...new Set(gold.map(([a, b]) => chars.slice(a, b).join('')))]
  const percent = (n: number) => (100 * n) / chars.length + '%'
  function move(k: number) {
    setPlaying(false)
    setCount(k)
  }
  return (
    <main class="rv">
      <header>
        <div class="rv-tools">
          <span class="rv-kicker">SQuAD v1.1 · DistilBERT</span>
          <div role="group" aria-label="Recorded question" class="rv-switch">
            {cases.map((c) => (
              <button
                key={c.id}
                aria-pressed={example.id === c.id}
                onClick={() => {
                  setQuestion(String(c.number))
                  move(1)
                }}
              >
                Q{c.number} · {c.number === 4268 ? 'Year' : 'Span'}
              </button>
            ))}
          </div>
        </div>
        <h1>{example.question}</h1>
      </header>
      <section class="rv-board" aria-label="Window replay">
        <div class="rv-toolbar">
          <span>Windows kept</span>
          <div role="group" aria-label="Window count" class="rv-switch">
            {windows.map((_, i) => (
              <button
                key={i}
                aria-pressed={count === i + 1}
                aria-label={i === 0 ? 'Keep first window' : `Keep first ${i + 1} windows`}
                onClick={() => move(i + 1)}
              >
                {i + 1}
              </button>
            ))}
          </div>
          <input
            aria-label="Retained windows"
            type="range"
            min="1"
            max={windows.length}
            value={count}
            onInput={(e) => move(Number(e.currentTarget.value))}
          />
          <button
            class="rv-play"
            aria-label={playing ? 'Pause replay' : 'Play replay'}
            onClick={() => {
              if (!playing && count === windows.length) setCount(1)
              setPlaying(!playing)
            }}
          >
            {playing ? 'Ⅱ Pause' : '▶ Replay'}
          </button>
        </div>
        <div class="rv-summary">
          <div role="status" aria-label="Selected answer" aria-live="polite">
            <div class="rv-line">
              <span class="rv-kicker">Prediction</span>
              <b class={winner.exact_match ? 'rv-ok' : 'rv-miss'}>
                {winner.exact_match ? 'Correct' : 'Incorrect'}
              </b>
            </div>
            <strong class="rv-answer" data-long={winner.answer_end - winner.answer_start > 12}>
              {chars.slice(winner.answer_start, winner.answer_end).join('')}
            </strong>
            <span class="rv-meta">
              Window {index + 1} · [{winner.answer_start}, {winner.answer_end})
            </span>
          </div>
          <div>
            <div class="rv-line">
              <span class="rv-kicker">
                Reference {references.length > 1 ? 'answers' : 'answer'}
              </span>
            </div>
            <strong class="rv-answer" data-long={references.join('').length > 12}>
              {references.map((r) => (
                <span key={r}>{r}</span>
              ))}
            </strong>
            <span class="rv-meta">{annotation ? 'In retained text' : 'Outside retained text'}</span>
          </div>
        </div>
        <div class="rv-grid">
          <div class="rv-row rv-head">
            <span>Window</span>
            <span>Position in passage</span>
            <span>Candidate</span>
            <span>Score</span>
          </div>
          {windows.map((w, i) => (
            <button
              key={i}
              class="rv-row"
              aria-label={`Replay through window ${i + 1}, candidate ${chars.slice(w.answer_start, w.answer_end).join('')}, score ${w.score.toFixed(4)}`}
              aria-pressed={count === i + 1}
              data-used={i < count}
              data-winner={index === i}
              onClick={() => move(i + 1)}
            >
              <span>
                0{i + 1}
                {index === i && <span aria-hidden="true"> ◀</span>}
              </span>
              <span class="rv-track" title={`[${w.start}, ${w.end})`}>
                <span style={{ left: percent(w.start), width: percent(w.end - w.start) }} />
                <i
                  style={{
                    left: percent(w.answer_start),
                    width: percent(w.answer_end - w.answer_start),
                  }}
                />
              </span>
              <span title={chars.slice(w.answer_start, w.answer_end).join('')}>
                {chars.slice(w.answer_start, w.answer_end).join('')}
              </span>
              <span>{w.score.toFixed(4)}</span>
            </button>
          ))}
        </div>
        <div class="rv-note">
          <span>
            Window {index + 1} wins
            {previous && previous !== winner
              ? ` by ${(winner.score - previous.score).toFixed(2)} points`
              : ''}
            .
          </span>{' '}
          {!annotation
            ? 'The first window ends before the reference answer.'
            : winner.exact_match
              ? 'The prediction matches a reference answer.'
              : example.number === 4268
                ? 'Both years were already in window 2. The new candidate displaces 2003.'
                : 'The answer grows from 9 to 94 characters, past both references.'}
        </div>
      </section>
      <Passage key={question} example={example} count={count} />
      <footer>
        <p>
          Recorded scores · SQuAD exact match ·{' '}
          <a href="https://github.com/iamtatsuki05/baseline-profiler/blob/main/research/qa/RESULTS.md">
            Study
          </a>{' '}
          ·{' '}
          <a href="https://github.com/iamtatsuki05/baseline-profiler/blob/main/research/qa/evaluate.py#L66-L71">
            Selection code
          </a>
        </p>
        <p>
          <a href="https://rajpurkar.github.io/SQuAD-explorer/">SQuAD v1.1</a> by Rajpurkar et al. ·{' '}
          <a href="https://en.wikipedia.org/wiki/European_Union_law">Wikipedia contributors</a> ·{' '}
          <a href="https://creativecommons.org/licenses/by-sa/4.0/">CC BY-SA 4.0</a> ·{' '}
          <a href="https://github.com/iamtatsuki05/baseline-profiler/tree/main/web/project/demo/squad">
            Data credits
          </a>
        </p>
      </footer>
    </main>
  )
}
