import type { Profile, TraceEvent } from '../types'

type SourceTarget = { file: string; line: number; name: string }

export function hasLineInfo(file: string) {
  return file !== '<no line info>' && !(file.startsWith('<unavailable:') && file.includes('//'))
}

export function sourceIndex(events: TraceEvent[]) {
  const sources = new Map<string, Map<number, SourceTarget[]>>()
  const seen = new Map<string, Set<string>>()
  for (const event of events) {
    if (!event.definition_file || event.definition_line === undefined) continue
    if (!hasLineInfo(event.definition_file)) continue
    let lines = sources.get(event.file)
    if (!lines) sources.set(event.file, (lines = new Map()))
    let targets = lines.get(event.line)
    if (!targets) lines.set(event.line, (targets = []))
    const callsite = JSON.stringify([event.file, event.line])
    let visited = seen.get(callsite)
    if (!visited) seen.set(callsite, (visited = new Set()))
    const target = JSON.stringify([event.definition_file, event.definition_line, event.name])
    if (!visited.has(target)) {
      visited.add(target)
      targets.push({ file: event.definition_file, line: event.definition_line, name: event.name })
    }
  }
  return sources
}

export function profileIndex(profile: Profile) {
  const byId = new Map(profile.events.map((event) => [event.id, event]))
  const depths = new Map<number, number>()
  const maximumByThread = new Map<number, number>()
  const search = new Map<number, string>()
  let sampleFrames = 0
  const observations = new Set<number>()
  for (const event of profile.events) {
    if (!depths.has(event.id)) {
      const path: TraceEvent[] = []
      const visited = new Set<number>()
      let current: TraceEvent | undefined = event
      while (current && !depths.has(current.id) && !visited.has(current.id)) {
        visited.add(current.id)
        path.push(current)
        current = current.parent === null ? undefined : byId.get(current.parent)
      }
      let depth = current ? (depths.get(current.id) ?? -1) : -1
      for (let i = path.length - 1; i >= 0; i--) depths.set(path[i].id, ++depth)
    }
    maximumByThread.set(
      event.thread,
      Math.max(maximumByThread.get(event.thread) ?? 0, depths.get(event.id)!),
    )
    search.set(event.id, `${event.name} ${event.file}`.toLowerCase())
    if (event.kind === 'sample' || (event.kind === undefined && profile.mode === 'sample')) {
      sampleFrames++
      observations.add(event.start_ns)
    }
  }
  const chronological = [...profile.events].sort((a, b) => a.start_ns - b.start_ns || a.id - b.id)
  const positions = new Map(chronological.map((event, index) => [event.id, index]))
  const ranked = [...profile.events].sort((a, b) =>
    profile.mode === 'sample' ? a.start_ns - b.start_ns : b.duration_ns - a.duration_ns,
  )
  const threads = [...maximumByThread.keys()].sort((a, b) => a - b)
  const lanes = new Map<number, number>()
  let total = 0
  for (const thread of threads) {
    lanes.set(thread, total)
    total += maximumByThread.get(thread)! + 2
  }
  const entry =
    profile.collector === 'rust-llvm'
      ? chronological.find(
          (event) => event.name.endsWith('::main') && Object.hasOwn(profile.sources, event.file),
        )
      : undefined
  // Startup and post-exit work can dwarf the entire native trace. Frame all
  // recorded calls initially and keep the full process range for Reset zoom.
  const initialRange: [number, number] = [0, profile.duration_ns || 1]
  if (profile.collector === 'rust-llvm' && chronological.length) {
    const start = chronological[0]!.start_ns
    const end = chronological.reduce((last, e) => Math.max(last, e.start_ns + e.duration_ns), start)
    if (end > start) {
      initialRange[0] = start
      initialRange[1] = end
    }
  }
  return {
    initialRange,
    firstEvent: entry?.id ?? profile.events[0]?.id,
    byId,
    depths,
    chronological,
    positions,
    ranked,
    search,
    threads,
    lanes,
    total,
    sampleFrames,
    observations: observations.size,
    sources: sourceIndex(profile.events),
    tasks: new Map((profile.tasks ?? []).map((task) => [task.id, task])),
    sourceFiles: Object.keys(profile.sources),
  }
}

// Keep both ends of the viewport visible even for runs with dense call bursts.
export function timelineDetail(events: TraceEvent[]): TraceEvent[] {
  const limit = 2000
  if (events.length <= limit) return events.slice()
  const edge = 32
  const middle = limit - 2 * edge
  const step = (events.length - 2 * edge) / middle
  return [
    ...events.slice(0, edge),
    ...Array.from({ length: middle }, (_, i) => events[edge + Math.floor(i * step)]!),
    ...events.slice(-edge),
  ]
}
