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
const series = z.object({
  name: z.string(),
  unit: z.string(),
  device: z.string(),
  sampling_interval_ns: id.optional(),
  point_limit_reached: z.boolean().optional(),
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
    const rows = new Map(p.events.map((e) => [e.id, e]))
    if (rows.size !== p.events.length) return false
    const done = new Set<number>()
    for (const e of p.events) {
      const seen = new Set<number>()
      let next: typeof e | undefined = e
      while (next && !done.has(next.id)) {
        if (seen.has(next.id)) return false
        seen.add(next.id)
        if (next.parent === null) break
        next = rows.get(next.parent)
        if (!next) return false
      }
      seen.forEach((key) => done.add(key))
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
