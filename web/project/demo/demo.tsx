import { render } from 'preact'
import { Console } from '../../src/console'
import { asRows, parseRuns } from '../../src/data'
import report from '../report.json'
import api from '../api.json'
import rust from '../rust.json'
import qa from '../../../research/qa/demo.json'
import '../../src/base.css'
import './demo.css'

const params = new URLSearchParams(location.search)
const sample = params.get('sample') ?? 'batch'
const examples = [
  ['batch', 'Batch job', report],
  ['api', 'Web API', api],
  ['qa', 'Question answering', qa],
  ['rust', 'Rust tasks', rust],
] as const
const selected = examples.find(([key]) => key === sample)
const event = Number(params.get('event') ?? 3)
const trace = report.profile.events.find((e) => e.id === event)
const replay =
  sample === 'reversal'
    ? await import('./reversals').then(
        ({ Reversals }) => <Reversals params={params} />,
        () => (
          <p role="alert">
            Recording unavailable. <a href="?sample=reversal">Retry</a>
          </p>
        ),
      )
    : null

function Demo() {
  return (
    <>
      <nav class="samples" aria-label="Recorded examples">
        <a class="home" href="../">
          <img width="24" height="24" src="../mark.svg" alt="" />
          Baseline Profiler
        </a>
        {examples.map(([key, name]) => (
          <a key={key} href={'?sample=' + key} aria-current={key === sample ? 'page' : undefined}>
            {name}
          </a>
        ))}
        <a href="?sample=reversal" aria-current={sample === 'reversal' ? 'page' : undefined}>
          Answer reversals
        </a>
        <a href="../baseline-profiler.html" download>
          Offline viewer ↓
        </a>
      </nav>
      {replay ??
        (selected && (sample !== 'batch' || trace) ? (
          <Console
            records={asRows(parseRuns(selected[2]), selected[1], 'Example')}
            initialEvent={sample === 'batch' ? event : undefined}
            initialPage={sample === 'qa' ? 'QA' : sample === 'rust' ? 'Profile' : undefined}
          />
        ) : (
          <p>
            Recording unavailable. <a href="./">Open the batch example</a>
          </p>
        ))}
    </>
  )
}
render(<Demo />, document.querySelector('#app')!)
