export type Scalar = number | string | boolean
export interface TraceEvent {
  id: number
  parent: number | null
  task_id?: number
  kind?: 'sample' | 'trace' | 'span'
  complete?: boolean
  name: string
  file: string
  line: number
  start_ns: number
  duration_ns: number
  thread: number
  definition_file?: string
  definition_line?: number
}
export interface AsyncTask {
  id: number
  parent: number | null
  name: string
  file: string
  line: number
  start_ns: number
  duration_ns: number
  busy_ns: number
  polls: number
  state: 'completed' | 'cancelled' | 'panicked'
}
export interface Series {
  name: string
  unit: string
  device: string
  sampling_interval_ns?: number
  point_limit_reached?: boolean
  sampling_stride?: number
  points: [number, number][]
}
export interface QaWindow {
  start: number
  end: number
  answer_start: number
  answer_end: number
  score: number
}
export interface QaExample {
  id: string
  question: string
  context: string
  gold: [number, number][]
  windows: QaWindow[]
}
export interface FunctionSummary {
  name: string
  file: string
  line: number
  recorded_count: number
  inclusive_ns: number
  self_ns: number
}
export interface ProfileSummary {
  total_calls: number
  incomplete_calls: number
  threads: number
  lost_transitions: number
  functions: FunctionSummary[]
}
export interface Profile {
  schema: 1
  duration_ns: number
  mode: 'sample' | 'trace' | 'spans'
  events: TraceEvent[]
  tasks?: AsyncTask[]
  task_summary?: { total_tasks: number; completed: number; cancelled: number; panicked: number }
  sample_summary?: {
    total_frames: number
    functions: Omit<FunctionSummary, 'inclusive_ns' | 'self_ns'>[]
  }
  span_summary?: ProfileSummary
  summary?: ProfileSummary
  sources: Record<string, string>
  gpu_observation?: {
    status: 'available' | 'retrying' | 'unavailable'
    last_success_ns?: number
    error_count: number
    reason?: 'missing_tool' | 'permission_denied' | 'query_failed' | 'timeout' | 'invalid_output'
  }
  series: Series[]
  dropped: number
  source_omissions?: string[]
  collector?: string
  capture_finished_unix_ms?: number
  sampling?: {
    interval_ns: number
    observations: number
    timestamps_ns: number[]
    gil_limited: boolean
    semantics: string
  }
  qa?: { examples: QaExample[] }
}
export interface Run {
  name: string
  args: Record<string, Scalar>
  metrics: Record<string, number>
  status?: string
  context?: Record<string, string>
  profile?: Profile
  evidence?: Record<string, unknown>
}
export interface SavedRun {
  id: number
  project: string
  group: string
  project_id?: number
  group_id?: number
  starred?: boolean
  run: Run
}
