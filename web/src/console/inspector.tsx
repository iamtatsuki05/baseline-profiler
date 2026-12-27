import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'preact/hooks'
import type { Run, Profile, TraceEvent, AsyncTask, FunctionSummary } from '../types'
import { duration } from './duration'
import { SystemChart } from './system-chart'
import { Tasks } from './tasks'
import { Hotspots, rankFunctions, type HotspotSort } from './hotspots'
import { hotspotData, type HotspotKind } from './hotspot-data'
import { profileIndex, sourceIndex, timelineDetail } from './profile-index'
import { formatNumber as number } from './run-values'
import { colors, download, Empty } from './ui'

type View = 'Timeline' | 'Hotspots' | 'Calls' | 'Tasks' | 'System' | 'Agent JSON'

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
      event.complete !== false &&
      start <= time &&
      start + event.duration_ns >= time &&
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
function jsonPreview(run: Run) {
  const limit = 128 * 1024
  let remaining = limit
  const tooLarge = Symbol()
  try {
    // Stop during traversal so a large recording never needs a full preview string.
    const text = JSON.stringify(
      run,
      (key, value: unknown) => {
        remaining -= key.length + (typeof value === 'string' ? value.length : 1)
        if (remaining < 0 || (Array.isArray(value) && value.length > remaining)) throw tooLarge
        return value
      },
      2,
    )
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

export function Inspector({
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
  useLayoutEffect(() => {
    setView(initialView)
    if ((view === 'Hotspots' || view === 'Tasks') && view !== initialView && event) choose(event)
  }, [initialView])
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
  const focus = (e: TraceEvent) => {
    choose(e)
    setView('Timeline')
    const measured = !isSample(profile, e) && e.complete !== false
    const measuredDuration = measured ? e.duration_ns : 0
    const pad = measured ? Math.max(e.duration_ns * 0.1, 1) : Math.max(profile.duration_ns / 40, 1)
    setZoom([
      Math.max(0, e.start_ns - pad),
      Math.max(1, Math.min(profile.duration_ns, e.start_ns + measuredDuration + pad)),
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
            {profile.summary?.threads ?? threads.length} {profile.span_summary && 'retained · '}
            <small>
              {profile.summary
                ? profile.summary.lost_transitions
                  ? `${number(profile.summary.lost_transitions)} transitions lost`
                  : 'No transitions lost'
                : profile.dropped
                  ? `${profile.dropped} dropped`
                  : 'No events dropped'}
              {profile.span_summary &&
                (profile.span_summary.threads !== threads.length ||
                  profile.span_summary.lost_transitions > 0) && (
                  <>
                    {' · '}
                    {number(profile.span_summary.threads)} measured-span threads
                    {' · '}
                    {number(profile.span_summary.lost_transitions)} span transitions lost
                  </>
                )}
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
                  if (
                    (view === 'Hotspots' || view === 'Tasks') &&
                    v !== 'Hotspots' &&
                    v !== 'Tasks' &&
                    event
                  )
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
          {' · '}Last reading{' '}
          {gpu.last_success_ns === undefined ? '—' : duration(gpu.last_success_ns)}
          {' · '}
          {gpu.error_count} failed {gpu.error_count === 1 ? 'query' : 'queries'}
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
