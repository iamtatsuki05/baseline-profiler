import { z } from 'zod'
import type { Run, SavedRun } from './types'
// The offline and Pages viewers forbid dynamic code generation.
z.config({ jitless: true })
const id = z.number().int().nonnegative()
const rec = <T extends z.ZodType>(item: T) => z.record(z.string(), item)
const scalar = z.union([
  z.string(),
  z.boolean(),
  z.number().min(-Number.MAX_SAFE_INTEGER).max(Number.MAX_SAFE_INTEGER),
])
const event = z.object({
  id,
  parent: id.nullable(),
  task_id: id.optional(),
  kind: z.enum(['sample', 'trace', 'span']).optional(),
  complete: z.boolean().optional(),
  name: z.string(),
  file: z.string(),
  line: id,
  start_ns: id,
  duration_ns: id,
  thread: id,
  definition_line: id.optional(),
  definition_file: z.string().optional(),
})
const task = z.object({
  id,
  parent: id.nullable(),
  name: z.string(),
  file: z.string(),
  line: z.number().int().positive(),
  start_ns: id,
  duration_ns: id,
  busy_ns: id,
  polls: id,
  state: z.enum(['completed', 'cancelled', 'panicked']),
})
function validParents<T extends { id: number; parent: number | null }>(rows: T[]): boolean {
  const byId = new Map(rows.map((r) => [r.id, r]))
  if (byId.size !== rows.length) return false
  const done = new Set<number>()
  for (const row of rows) {
    const chain = new Set<number>()
    let current: T | undefined = row
    while (current && !done.has(current.id)) {
      if (chain.has(current.id)) return false
      chain.add(current.id)
      if (current.parent === null) break
      current = byId.get(current.parent)
      if (!current) return false
    }
    chain.forEach((id) => done.add(id))
  }
  return true
}
const summary = z.object({
  total_calls: id,
  incomplete_calls: id,
  threads: id,
  lost_transitions: id,
  functions: z.array(
    z.object({
      name: z.string(),
      file: z.string(),
      line: z.number().int().positive(),
      recorded_count: id,
      inclusive_ns: id,
      self_ns: id,
    }),
  ),
})
const series = z.object({
  name: z.string(),
  unit: z.string(),
  device: z.string(),
  sampling_interval_ns: id.optional(),
  point_limit_reached: z.boolean().optional(),
  sampling_stride: z.number().int().positive().optional(),
  points: z.array(z.tuple([id, z.number()])),
})
const example = z
  .object({
    id: z.string(),
    question: z.string(),
    context: z.string(),
    gold: z.array(z.tuple([id, id])),
    windows: z
      .array(z.object({ start: id, end: id, answer_start: id, answer_end: id, score: z.number() }))
      .nonempty(),
  })
  .refine((ex) => {
    const n = Array.from(ex.context).length
    return (
      ex.gold.every(([a, b]) => a < b && b <= n) &&
      ex.windows.every(
        (w) =>
          w.start <= w.answer_start &&
          w.answer_start < w.answer_end &&
          w.answer_end <= w.end &&
          w.end <= n,
      )
    )
  }, 'Invalid QA span')
const profile = z
  .object({
    schema: z.literal(1),
    mode: z.enum(['trace', 'sample', 'spans']),
    duration_ns: id,
    events: z.array(event),
    tasks: z.array(task).optional(),
    task_summary: z
      .object({ total_tasks: id, completed: id, cancelled: id, panicked: id })
      .optional(),
    summary: summary.optional(),
    span_summary: summary.optional(),
    sample_summary: z
      .object({
        total_frames: id,
        functions: z.array(
          z.object({
            name: z.string(),
            file: z.string(),
            line: z.number().int().positive(),
            recorded_count: z.number().int().positive(),
          }),
        ),
      })
      .optional(),
    gpu_observation: z
      .object({
        status: z.enum(['available', 'retrying', 'unavailable']),
        last_success_ns: id.optional(),
        error_count: id,
        reason: z
          .enum(['missing_tool', 'permission_denied', 'query_failed', 'timeout', 'invalid_output'])
          .optional(),
      })
      .optional(),
    series: z.array(series),
    sources: rec(z.string()),
    dropped: id,
    source_omissions: z.array(z.string()).optional(),
    collector: z.string().optional(),
    capture_finished_unix_ms: id.optional(),
    sampling: z
      .object({
        interval_ns: id,
        observations: id,
        timestamps_ns: z.array(id),
        gil_limited: z.boolean(),
        semantics: z.string(),
      })
      .optional(),
    qa: z.object({ examples: z.array(example).nonempty() }).optional(),
  })
  .refine((p) => {
    if (
      p.gpu_observation?.last_success_ns !== undefined &&
      p.gpu_observation.last_success_ns > p.duration_ns
    )
      return false
    if (!validParents(p.events) || !validParents(p.tasks ?? [])) return false
    if (p.task_summary) {
      const s = p.task_summary
      if (
        p.mode !== 'spans' ||
        p.collector !== 'rust-instrumented' ||
        s.total_tasks - s.completed - s.cancelled !== s.panicked
      )
        return false
      for (const state of ['completed', 'cancelled', 'panicked'] as const) {
        if ((p.tasks ?? []).filter((t) => t.state === state).length > s[state]) return false
      }
    }
    if (p.sample_summary) {
      if (p.summary || p.mode !== 'sample' || p.collector !== 'python-current-frames') return false
      let remaining = p.sample_summary.total_frames
      const keys = new Set<string>()
      for (const f of p.sample_summary.functions) {
        const key = JSON.stringify([f.name, f.file, f.line])
        if (keys.has(key) || f.recorded_count > remaining) return false
        keys.add(key)
        remaining -= f.recorded_count
      }
      if (
        remaining !== 0 ||
        p.events.filter((e) => !e.kind || e.kind === 'sample').length >
          p.sample_summary.total_frames
      )
        return false
    }
    if (
      p.span_summary &&
      (p.mode !== 'sample' || p.collector !== 'python-current-frames' || p.summary)
    )
      return false
    for (const s of [p.summary, p.span_summary]) {
      if (!s) continue
      const spans = s === p.span_summary
      const events = spans ? p.events.filter((e) => e.kind === 'span') : p.events
      if (
        (!spans &&
          !(
            (p.mode === 'trace' &&
              ['rust-llvm', 'python-sys.setprofile'].includes(p.collector ?? '')) ||
            (p.mode === 'spans' &&
              ['python-explicit-spans', 'rust-instrumented', 'rust-explicit-spans'].includes(
                p.collector ?? '',
              ))
          )) ||
        (s.total_calls > 0 && s.threads === 0) ||
        s.threads > s.total_calls ||
        s.incomplete_calls > s.total_calls ||
        s.lost_transitions > p.dropped
      )
        return false
      let remaining = s.total_calls - s.incomplete_calls
      const functions = new Set<string>()
      for (const f of s.functions) {
        const key = JSON.stringify([f.name, f.file, f.line])
        if (
          functions.has(key) ||
          f.self_ns > f.inclusive_ns ||
          f.recorded_count > remaining ||
          f.recorded_count === 0
        )
          return false
        functions.add(key)
        remaining -= f.recorded_count
      }
      if (remaining !== 0) return false
      const incomplete = events.filter((e) => e.complete === false).length
      if (
        incomplete > s.incomplete_calls ||
        events.length - incomplete > s.total_calls - s.incomplete_calls ||
        new Set(events.map((e) => e.thread)).size > s.threads
      )
        return false
    }
    const tasks = new Map((p.tasks ?? []).map((t) => [t.id, t]))
    for (const t of tasks.values()) {
      if (
        t.busy_ns > t.duration_ns ||
        t.start_ns > p.duration_ns ||
        t.duration_ns > p.duration_ns - t.start_ns
      )
        return false
      if (t.polls === 0 && t.busy_ns !== 0) return false
    }
    for (const e of p.events) {
      if (e.start_ns > p.duration_ns || e.duration_ns > p.duration_ns - e.start_ns) return false
      if (e.task_id === undefined) continue
      const t = tasks.get(e.task_id)
      if (
        !t ||
        e.start_ns < t.start_ns ||
        e.start_ns > t.start_ns + t.duration_ns ||
        e.duration_ns > t.start_ns + t.duration_ns - e.start_ns
      )
        return false
    }
    return true
  }, 'Invalid call tree')
export const run = z.object({
  name: z.string().min(1),
  args: rec(scalar),
  metrics: rec(z.number()).refine((x) => Object.keys(x).length > 0),
  status: z.string().optional(),
  context: rec(z.string()).optional(),
  profile: profile.optional(),
  evidence: rec(z.unknown()).optional(),
})
export const saved = z.object({
  id,
  project: z.string(),
  group: z.string(),
  project_id: id.optional(),
  group_id: id.optional(),
  starred: z.boolean().optional(),
  run,
})
export function parseRuns(data: unknown): Run[] {
  if (data && typeof data === 'object') {
    if ('ok' in data) {
      if (
        data.ok !== true ||
        !('schema' in data) ||
        data.schema !== 1 ||
        !('data' in data) ||
        !Array.isArray(data.data) ||
        Object.keys(data).length !== 3
      )
        throw Error('Expected a successful schema 1 run export.')
      data = data.data
    } else if ('runs' in data) {
      if ('next_after' in data || 'name' in data || !Array.isArray(data.runs))
        throw Error('Expected a complete run collection.')
      data = data.runs
    }
  }
  const array = Array.isArray(data) ? data : [data]
  const result = z
    .array(z.union([run, saved.transform((x) => x.run)]))
    .nonempty()
    .safeParse(array)
  if (!result.success)
    throw Error(
      'Expected one or more profiler runs with name, args and metrics. Check profile data and spans.',
    )
  return result.data
}
export function asRows(runs: Run[], project = 'Local', group = 'Files'): SavedRun[] {
  return runs.map((run, i) => ({ id: i + 1, project, group, run }))
}
export function parseFile(text: string) {
  return parseRuns(
    JSON.parse(text, (_, v: unknown) => {
      if (typeof v === 'number' && !(Math.abs(v) <= Number.MAX_SAFE_INTEGER))
        throw Error('Numeric field exceeds the safe range.')
      return v
    }),
  )
}
