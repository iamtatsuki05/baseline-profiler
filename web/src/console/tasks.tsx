import { duration } from './duration'
import { useMemo, useState } from 'preact/hooks'
import type { AsyncTask, Profile, TraceEvent } from '../types'

export function taskRows(tasks: AsyncTask[]) {
  const children = new Map<number | null, AsyncTask[]>()
  for (const task of tasks) {
    const group = children.get(task.parent)
    if (group) group.push(task)
    else children.set(task.parent, [task])
  }
  const ordered: { task: AsyncTask; depth: number }[] = []
  const stack = (children.get(null) ?? []).map((task) => ({ task, depth: 0 })).reverse()
  while (stack.length) {
    const row = stack.pop()!
    ordered.push(row)
    const group = children.get(row.task.id) ?? []
    for (let i = group.length - 1; i >= 0; i--) stack.push({ task: group[i], depth: row.depth + 1 })
  }
  return ordered
}

export function firstTaskEvents(events: TraceEvent[]) {
  const first = new Map<number, TraceEvent>()
  for (const event of events) {
    if (event.task_id === undefined) continue
    const before = first.get(event.task_id)
    if (
      !before ||
      event.start_ns < before.start_ns ||
      (event.start_ns === before.start_ns && event.id < before.id)
    )
      first.set(event.task_id, event)
  }
  return first
}

export function Tasks({
  profile,
  selected,
  onSelect,
  onEvent,
}: {
  profile: Profile
  selected: number | undefined
  onSelect: (task: AsyncTask) => void
  onEvent: (event: TraceEvent) => void
}) {
  const [query, setQuery] = useState('')
  const [page, setPage] = useState(0)
  const rows = useMemo(() => taskRows(profile.tasks ?? []), [profile.tasks])
  const events = useMemo(() => firstTaskEvents(profile.events), [profile.events])
  const matches = useMemo(
    () =>
      rows.filter(({ task }) =>
        `${task.id} ${task.name} ${task.file} ${task.state}`
          .toLowerCase()
          .includes(query.toLowerCase()),
      ),
    [rows, query],
  )
  const current = Math.min(page, Math.max(0, Math.ceil(matches.length / 500) - 1))
  return (
    <>
      <div class="pc-row pc-timeline-tools">
        <input
          aria-label="Search tasks"
          placeholder="Find a task or file…"
          value={query}
          onInput={(e) => {
            setQuery(e.currentTarget.value)
            setPage(0)
          }}
        />
        <span class="pc-dim">
          {matches.length.toLocaleString('en-US')} {profile.task_summary ? 'retained' : 'tasks'}
        </span>
        {profile.task_summary && (
          <span class="pc-dim">
            {profile.task_summary.total_tasks.toLocaleString('en-US')} total ·{' '}
            {profile.task_summary.completed.toLocaleString('en-US')} completed ·{' '}
            {profile.task_summary.cancelled.toLocaleString('en-US')} cancelled ·{' '}
            {profile.task_summary.panicked.toLocaleString('en-US')} panicked
          </span>
        )}
        {matches.length > 500 && (
          <>
            <button onClick={() => setPage(current - 1)} disabled={current === 0}>
              Previous tasks
            </button>
            <span>
              {current + 1} / {Math.ceil(matches.length / 500)}
            </span>
            <button
              onClick={() => setPage(current + 1)}
              disabled={(current + 1) * 500 >= matches.length}
            >
              Next tasks
            </button>
          </>
        )}
      </div>
      <div class="pc-table-scroll pc-task-table">
        <table aria-label="Recorded async tasks">
          <thead>
            <tr>
              <th>Task</th>
              <th>Parent</th>
              <th>State</th>
              <th>Elapsed</th>
              <th>In polls</th>
              <th>Outside polls</th>
              <th>Polls</th>
              <th>Recorded event</th>
            </tr>
          </thead>
          <tbody>
            {matches.slice(current * 500, (current + 1) * 500).map(({ task, depth }) => (
              <tr key={task.id} class={selected === task.id ? 'pc-selected' : ''}>
                <td>
                  <button
                    aria-label={`Task ${task.id}: ${task.name}`}
                    onClick={() => onSelect(task)}
                    style={{ marginInlineStart: Math.min(depth, 8) * 12 + 'px' }}
                  >
                    <span class="pc-dim">#{task.id} </span>
                    {depth > 8 ? '… ' : ''}
                    {task.name}
                  </button>
                  <small>
                    {task.file}:{task.line}
                  </small>
                </td>
                <td>{task.parent === null ? '—' : `#${task.parent}`}</td>
                <td>{task.state}</td>
                <td>{duration(task.duration_ns)}</td>
                <td>{duration(task.busy_ns)}</td>
                <td>{duration(task.duration_ns - task.busy_ns)}</td>
                <td>{task.polls.toLocaleString('en-US')}</td>
                <td>
                  {events.has(task.id) ? (
                    <button
                      aria-label={`Jump to first poll of task ${task.id}`}
                      onClick={() => onEvent(events.get(task.id)!)}
                    >
                      First poll ↗
                    </button>
                  ) : (
                    <span class="pc-dim">No event</span>
                  )}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      <p class="pc-observation-note">
        In polls is elapsed time inside Future::poll. Outside polls includes scheduling and
        suspension. These durations do not measure CPU or I/O utilization.
      </p>
    </>
  )
}
