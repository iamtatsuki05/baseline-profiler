import { render } from 'preact'
import { useState } from 'preact/hooks'
import report from './report.json'

const { events, sources } = report.profile
const start = events[0].start_ns
const elapsed = events[0].duration_ns
const ms = (ns: number) => (ns / 1e6).toFixed(2) + ' ms'
function Trace() {
  const [focus, setFocus] = useState(3)
  const event = events[focus]
  const source = sources['python/examples/report.py'].split('\n')
  const line = event.line
  const from = Math.max(0, Math.min(source.length - 5, line - 3))
  const depths: number[] = []
  return (
    <div class="record">
      <div class="meta">
        <span class="file">
          <svg
            width="16"
            height="17"
            fill="none"
            stroke="#a8b6af"
            stroke-width="1.3"
            viewBox="0 0 16 18"
            aria-hidden="true"
          >
            <path d="M2 1h7l5 5v11H2z M9 1v5h5 M5 10h6 M5 13h6" />
          </svg>{' '}
          report.py
        </span>
        <span class="clock">{ms(elapsed)}</span>
        <a href={'./demo/?event=' + event.id} aria-label="Open selected call in viewer">
          Open ↗
        </a>
      </div>
      <div class="graph">
        <div class="ruler">
          {[0, 50, 100, 150, 200, 250].map((t) => (
            <span key={t} style={{ left: (100 * t * 1e6) / elapsed + '%' }}>
              {t}
              {t === 250 ? ' ms' : ''}
            </span>
          ))}
        </div>
        <div class="bars" aria-label="Recorded Python calls">
          {events.map((e) => {
            const depth = e.parent === null ? 0 : depths[e.parent] + 1
            depths.push(depth)
            if (e.duration_ns / elapsed < 0.02) return null
            const label = e.name === '<module>' ? 'report.py' : e.name
            const name = label + ' · ' + ms(e.duration_ns)
            return (
              <button
                title={name}
                aria-label={name}
                aria-pressed={focus === e.id}
                key={e.id}
                onClick={() => setFocus(e.id)}
                style={{
                  left: (100 * (e.start_ns - start)) / elapsed + '%',
                  width: (100 * e.duration_ns) / elapsed + '%',
                  top: depth * 33 + 'px',
                }}
                data-depth={depth}
              >
                {label}
              </button>
            )
          })}
        </div>
      </div>
      <div aria-live="polite" class="source">
        <div class="source-title">
          <b>{event.name}</b>
          <span>{ms(event.duration_ns)}</span>
          <span>report.py:{line}</span>
        </div>
        <pre>
          {source.slice(from, from + 5).map((s, i) => (
            <div key={i} class={from + i + 1 === line ? 'active' : ''}>
              <small>{from + i + 1}</small>
              {s
                .split(/\b(def|return|for|in|import|if)\b/g)
                .map((part, k) => (k % 2 ? <strong key={k}>{part}</strong> : part))}
              {'\n'}
            </div>
          ))}
        </pre>
      </div>
    </div>
  )
}
render(<Trace />, document.querySelector('#trace')!)
const commands = document.querySelector('#commands')!
const tip = document.querySelector('#tip')!
const samples: Record<string, string[]> = {
  build: [commands.textContent!, tip.textContent!],
  trace: [
    'prof --trace python --output run.json python/examples/report.py\nprof view --input run.json',
    'Open the private URL printed by prof. Stop the viewer with Ctrl+C.',
  ],
  rust: [
    'prof cargo run --release\nprof view --input prof-run.json',
    'Run in a Cargo project. Check the Rust guide for supported toolchains.',
  ],
  agent: [
    'prof hotspots --input run.json --limit 5 --json\nprof calls --input run.json --json\nprof explain --input run.json --event 3 --json',
    'Use the Python recording. Replace 3 with an ID from prof calls.',
  ],
}
const buttons = document.querySelectorAll<HTMLButtonElement>('[data-example]')
const copy = document.querySelector('#copy')!
for (const b of buttons)
  b.onclick = () => {
    for (const item of buttons) item.setAttribute('aria-pressed', String(b === item))
    const [text, hint] = samples[b.dataset.example!]
    commands.textContent = text
    tip.textContent = hint
    copy.textContent = 'Copy'
  }
let timer: number
copy.addEventListener('click', async () => {
  try {
    await navigator.clipboard.writeText(commands.textContent!)
    copy.textContent = 'Copied'
  } catch {
    copy.textContent = 'Select manually'
  }
  clearTimeout(timer)
  timer = window.setTimeout(() => {
    copy.textContent = 'Copy'
  }, 2000)
})
