# Run and profile format

A run is a JSON object. The same fields describe imported results and captured programs. Server IDs and project membership are stored outside the run object.

## Run

| Field | Type | Meaning |
| --- | --- | --- |
| `name` | string | Display name |
| `args` | object | Argument names mapped to strings, booleans, or numbers |
| `metrics` | object | Metric names mapped to numbers |
| `context` | object, optional | Private string metadata |
| `status` | string, optional | Recorded execution status |
| `profile` | object, optional | Private execution record |
| `evidence` | object, optional | Private supporting records |

`name`, `args`, and `metrics` are required. Metrics must not be empty. JSON does not allow `NaN` or infinity. Arguments are scalar values, not arrays or nested objects. Put structured records in `profile` or `evidence`.

By default the API limits a profile and an evidence object to 4 MiB each, with a 16 MiB request limit. A server administrator can [increase the profile limit](cli-server.md#import-sizes) independently. Additional field validation applies at import. See the [server guide](cli-server.md) for request envelopes and error handling.

## Profile schema 1

All fields in this example are required, even when their collections are empty.

```json
{
	"schema": 1,
	"duration_ns": 1000000,
	"mode": "spans",
	"events": [],
	"sources": {},
	"series": [],
	"dropped": 0
}
```

`mode` is `trace`, `sample`, or `spans`. Timestamps are monotonic nanoseconds relative to the recording's start. `duration_ns` is the recording duration. `dropped` counts omissions in the event list. For a continuous recording, check the summary separately for recording loss.

### Events

Each event has these fields:

| Field | Type | Meaning |
| --- | --- | --- |
| `id` | integer | Event identifier |
| `parent` | integer or null | Parent event identifier |
| `name` | string | Event name |
| `file` | string | Call-site file label |
| `line` | integer | One-based call-site line |
| `start_ns` | number | Relative start time |
| `duration_ns` | number | Recorded duration |
| `thread` | integer | Recorded thread identifier |
| `definition_file` | string, optional | Function-definition file label |
| `definition_line` | integer, optional | One-based function-definition line |

A source label is not a path to fetch. `sources` maps recorded file labels to source text. Captures made with `--no-source` omit source bodies. An event can still identify its file and line without an embedded body.

### Continuous Cargo traces

Cargo, Python trace and explicit spans, and the continuous Rust SDK can attach `profile.summary`. The viewer and [inspection CLI](inspect.md#continuous-rust-captures) read older captures without a summary using only their saved events.

- `total_calls` counts observed entries. `incomplete_calls` counts entries still open when capture ended. `threads` counts distinct observed thread identifiers.
- `functions` groups completed calls by `name`, `file` and `line`. Each row contains `recorded_count`, `inclusive_ns` and `self_ns`. Self time excludes direct child intervals on the same thread. Concurrent and recursive inclusive times overlap.
- `lost_transitions` counts unread entry or exit records at shutdown. A thread can stop after reserving a buffer slot and before publishing it. The reader stops at that gap to avoid matching unrelated calls.
- `profile.dropped` includes both lost transitions and those omitted from the saved timeline. A compacted completed call accounts for two omitted transitions. Compaction preserves function totals.
- Event IDs remain original entry numbers and can have gaps. A parent ID is present only when the immediate parent was retained. Incomplete events carry `complete: false` and do not contribute durations to function totals.

### Samples and task outcomes

Python `sample_summary.total_frames` counts observed stack frames. Each function row contains `name`, `file`, `line` and `recorded_count`. A recursive frame can occur multiple times in one observation. The sampling timestamp count refers to observation ticks. Neither field measures elapsed function time.

A Python sample capture (`mode: "sample"`, `collector: "python-current-frames"`)
may additionally contain `span_summary` when explicit spans were entered. Its
fields have the same contract as `summary`: `total_calls`, `incomplete_calls`,
`threads`, `lost_transitions`, and `functions` with completed `recorded_count`,
`inclusive_ns`, and `self_ns`. Function keys use the recorded name, source label,
and definition line; labels do not authorize reading local paths. Completed
function counts plus incomplete calls equal total calls. Retained `kind: "span"`
counts, incomplete counts, and distinct span threads cannot exceed these totals.
Samples are excluded from these checks and durations. Event timestamps stay
within `duration_ns`. Both summaries survive timeline compaction independently;
`summary` and `span_summary` cannot coexist. Older captures without
`span_summary` remain readable but have no recoverable whole-run span totals.

For continuous Rust SDK runs, `task_summary.total_tasks` equals `completed + cancelled + panicked` across all recorded tasks. The retained task list can be shorter. The function summary counts execution intervals, including individual future polls.

### System series

Each series has a `name`, `unit`, `device`, and `points`. Each point is a two-element array containing relative nanoseconds and a measured value.

```json
{
	"name": "memory",
	"unit": "bytes",
	"device": "process",
	"points": [[0, 1048576], [1000000, 2097152]]
}
```

This is a format example, not a prescribed sensor name or measured result. A missing series means there is no recorded series. It is not a zero measurement.

### GPU collection status

Linux system monitoring adds optional `profile.gpu_observation`. Older records,
non-Linux captures, and captures without system monitoring omit it. It is also
omitted if no query completed by the profile end or the bounded internal history
cannot reconstruct the requested window exactly.

- `status`: `available` after valid observations, `retrying` after a transient
  failure, or `unavailable` when the executable is missing or cannot be executed.
  This is the state of the last query completed by the inclusive profile end;
  retries end when capture stops. An already known state from before profile
  start carries into the window; later query outcomes are excluded.
- `last_success_ns`: optional timestamp of the latest retained GPU sample,
  relative to profile origin and no later than `duration_ns`. Omitted when no
  successful observation is retained. Failures never create zero-valued samples.
- `error_count`: failed queries completing within the inclusive profile start/end
  window, including failures before recovery but excluding pre-start failures.
- `reason`: optional fixed category `missing_tool`, `permission_denied`,
  `query_failed`, `timeout`, or `invalid_output`; cleared after recovery.

The status contains no raw command output, paths, or hardware identifiers.
Like the rest of `profile`, it is excluded from public share snapshots.


### Question-answering records

An optional `qa` object holds an `examples` array. Each example contains `id`, `question`, `context`, `gold`, and `windows`.

`gold` is an array of `[start, end]` annotated answer spans. Each window contains `start`, `end`, `answer_start`, `answer_end`, and `score`. There is one saved best answer candidate per window.

All text offsets count Unicode code points and use half-open intervals: the start is included and the end is excluded. They are not UTF-8 byte offsets or JavaScript UTF-16 indices.

For a retained set of windows, the highest score wins. Ties use the original window order. Replaying a prefix uses stored candidates, not new model inference. The record does not imply a measured duration for every prefix.

## Privacy

Context, profiles, evidence, and source bodies are private fields. Public shares exclude them. A project-scoped API key also needs the `private` scope to read them or arguments.

These boundaries do not sanitize a local JSON file. Review source bodies, question text, file labels, arguments, and metadata before sending the file to another person or service.

## Async task records

An instrumented Rust run can add `profile.tasks` and an event's optional `task_id`. Old recordings remain valid without them. A task has an integer `id`, nullable parent task ID `parent`, a `name`, `file`, one-based `line`, `start_ns`, `duration_ns`, `busy_ns`, `polls` and `state` (`completed`, `cancelled` or `panicked`). All times use the profile's monotonic clock. `busy_ns` sums inclusive poll time and cannot exceed task duration.

Task parentage is distinct from event parentage. A spawned child may outlive its creator. Each poll that fits the event budget has its own span on the executing thread. Nested synchronous calls carry the active task ID. Cancellation before the first poll produces a task with zero polls and no event. Missing intervals and periods outside polls do not imply idle CPU time.
