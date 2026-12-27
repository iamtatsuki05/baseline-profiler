import type { FunctionSummary, Profile, TraceEvent } from '../types'

export type HotspotKind = 'samples' | 'spans'

export function hotspotData(profile: Profile, kind: HotspotKind) {
  const sampled = kind === 'samples'
  const summary = sampled
    ? undefined
    : profile.mode === 'sample'
      ? profile.span_summary
      : profile.summary
  if (summary) return { rows: summary.functions, selfAvailable: true, retained: false }
  if (sampled && profile.sample_summary)
    return {
      rows: profile.sample_summary.functions.map((f) => ({
        ...f,
        inclusive_ns: 0,
        self_ns: 0,
      })),
      selfAvailable: false,
      retained: false,
    }

  const isSample = (e: TraceEvent) =>
    e.kind === 'sample' || (e.kind === undefined && profile.mode === 'sample')
  const isMeasured = (e: TraceEvent) =>
    !isSample(e) && (profile.mode !== 'sample' || e.kind === 'span')
  const selfAvailable =
    !sampled &&
    profile.dropped === 0 &&
    !profile.events.some((e) => isMeasured(e) && e.complete === false)
  const children = new Map<number, TraceEvent[]>()
  if (selfAvailable) {
    for (const event of profile.events) {
      if (!isMeasured(event) || event.parent === null) continue
      let list = children.get(event.parent)
      if (!list) children.set(event.parent, (list = []))
      list.push(event)
    }
  }
  const groups = new Map<string, FunctionSummary>()
  for (const event of profile.events) {
    if (!(sampled ? isSample(event) : isMeasured(event)) || event.complete === false) continue
    const hasDefinition = event.definition_file !== undefined && event.definition_line !== undefined
    const file = hasDefinition ? event.definition_file! : event.file
    const line = hasDefinition ? event.definition_line! : event.line
    const key = JSON.stringify([event.name, file, line])
    let row = groups.get(key)
    if (!row)
      groups.set(
        key,
        (row = {
          name: event.name,
          file,
          line,
          recorded_count: 0,
          inclusive_ns: 0,
          self_ns: 0,
        }),
      )
    row.recorded_count++
    if (sampled) continue
    row.inclusive_ns += event.duration_ns
    if (!selfAvailable) continue
    const end = event.start_ns + event.duration_ns
    const ranges = (children.get(event.id) ?? [])
      .filter((child) => child.thread === event.thread)
      .map(
        (child) =>
          [
            Math.max(event.start_ns, child.start_ns),
            Math.min(end, child.start_ns + child.duration_ns),
          ] as const,
      )
      .filter(([start, end]) => start < end)
      .sort((a, b) => a[0] - b[0] || a[1] - b[1])
    let cursor = event.start_ns
    let covered = 0
    for (const [start, end] of ranges) {
      covered += Math.max(0, end - Math.max(cursor, start))
      cursor = Math.max(cursor, end)
    }
    row.self_ns += event.duration_ns - covered
  }
  return { rows: [...groups.values()], selfAvailable, retained: true }
}
