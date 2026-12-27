# Run and profile format

A run is a JSON object that describes an imported result or a captured program. Server IDs and project membership are stored outside the run object.

## Run

| Field | Type | Meaning |
| --- | --- | --- |
| `name` | string | Display name |
| `args` | object | Argument names mapped to strings, booleans, or numbers |
| `metrics` | object | Metric names mapped to numbers |
| `context` | object, optional | Private string metadata |
| `status` | string, optional | `completed` and `succeeded` count as successful for [planning](agent.md#clone-a-configuration-grid) |
| `profile` | object, optional | Private execution record |
| `evidence` | object, optional | Private supporting records |

`name`, `args`, and `metrics` are required. Include at least one metric. Keep numeric arguments and measurements finite and in the range −9,007,199,254,740,991 to 9,007,199,254,740,991. Put structured records in `profile` or `evidence`.

The API defaults to 4 MiB each for profile and evidence objects and 16 MiB per request. A server administrator can [increase the profile limit](cli-server.md#import-sizes) independently. Additional field validation applies at import. See the [server guide](cli-server.md) for request envelopes and error handling.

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

| Field | Type | Meaning |
| --- | --- | --- |
| `id` | integer | Event identifier |
| `parent` | integer or null | Parent event identifier |
| `name` | string | Event name |
| `file` | string | Call-site file label |
| `line` | integer | One-based call-site line |
| `start_ns` | nonnegative integer | Relative start time in nanoseconds |
| `duration_ns` | nonnegative integer | Recorded duration in nanoseconds |
| `thread` | integer | Recorded thread identifier |
| `definition_file` | string, optional | Function-definition file label |
| `definition_line` | integer, optional | One-based function-definition line |
| `kind` | string, optional | `sample`, `trace`, or `span` |
| `complete` | boolean, optional | `false` for an entry still open at capture end |
| `task_id` | integer, optional | Associated [async task](#async-task-records) |

`sources` maps recorded file labels to embedded source text. Source labels do not authorize file access. Captures made with `--no-source` omit source bodies. Events can still identify their file and line.

<a id="continuous-cargo-traces"></a>

### Whole-run function totals

Cargo traces, Python traces and spans, and continuous Rust SDK recordings can include `profile.summary`. The viewer and [inspection CLI](inspect.md#whole-run-summaries) read older captures without a summary using only their saved events.

- `total_calls` counts observed entries. `incomplete_calls` counts entries still open when capture ended. `threads` counts distinct observed thread identifiers.
- `functions` groups completed calls by `name`, `file` and `line`. Each row contains `recorded_count`, `inclusive_ns` and `self_ns`. Self time excludes direct child intervals on the same thread. Concurrent and recursive inclusive times overlap.
- `lost_transitions` counts unread entry or exit records at shutdown. A thread can stop after reserving a buffer slot and before publishing it. The reader stops at that gap to avoid matching unrelated calls.
- `profile.dropped` includes both lost transitions and those omitted from the saved timeline. A compacted completed call accounts for two omitted transitions. Compaction preserves function totals.
- Event IDs remain original entry numbers and can have gaps. A parent ID is present only when the immediate parent was retained. Incomplete events carry `complete: false` and do not contribute durations to function totals.

### Samples and task outcomes

Python `sample_summary.total_frames` counts observed stack frames. Each function row contains `name`, `file`, `line` and `recorded_count`. A recursive frame can occur multiple times in one observation. The sampling timestamp count refers to observation ticks. Neither field measures elapsed function time.

A Python sample capture with `mode: "sample"` and `collector: "python-current-frames"` can also contain `span_summary` for explicit spans.

- `span_summary` uses the same fields as `summary`. Function rows contain `recorded_count`, `inclusive_ns`, and `self_ns` for completed spans.
- Function keys use the recorded name, source label, and definition line. Source labels do not authorize file access.
- Completed function counts plus `incomplete_calls` equal `total_calls`. Retained span counts, incomplete counts, and distinct span threads cannot exceed the corresponding totals.
- Samples are excluded from span counts and durations. Event timestamps stay within `duration_ns`.
- `sample_summary` and `span_summary` survive timeline compaction independently. `summary` and `span_summary` cannot coexist.

Older captures without `span_summary` remain readable. Whole-run span totals cannot be recovered from their retained events alone.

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

Sensor names and values depend on the collector. A missing series means no series was recorded. It does not mean a zero measurement.

A compacted series can include `point_limit_reached` and `sampling_stride`. A stride of 8 retains every eighth observation and can also keep the latest point. Series compaction is independent of event loss.

### GPU collection status

Linux system monitoring can add `profile.gpu_observation`. The field is omitted in these cases.

- The capture uses another operating system or has no system monitoring.
- No query completed by the profile end.
- The bounded internal history cannot reconstruct the requested window exactly.

| Field | Type | Meaning |
| --- | --- | --- |
| `status` | string | `available` after valid observations, `retrying` after a transient failure, or `unavailable` when the executable is missing or cannot run |
| `last_success_ns` | integer, optional | Latest retained GPU sample time relative to the profile origin, no later than `duration_ns` |
| `error_count` | integer | Failed queries that completed within the inclusive profile window |
| `reason` | string, optional | `missing_tool`, `permission_denied`, `query_failed`, `timeout`, or `invalid_output`. Cleared after recovery |

`status` reflects the last query completed by the inclusive profile end. A known state from before the profile start carries into the window. Later outcomes are excluded, and retries stop when capture stops.

`last_success_ns` is omitted when no successful observation is retained. Failed queries never create zero-valued samples. `error_count` includes failures before recovery and excludes failures before the profile start.

The status contains no raw command output, paths, or hardware identifiers. Like the rest of `profile`, it is excluded from public share snapshots. Older records remain readable without it.

### Question-answering records

An optional `qa` object holds an `examples` array. Each example contains `id`, `question`, `context`, `gold`, and `windows`.

`gold` is an array of `[start, end]` annotated answer spans. Each window contains `start`, `end`, `answer_start`, `answer_end`, and `score`. There is one saved best answer candidate per window.

All text offsets count Unicode code points in half-open intervals, including the start and excluding the end. Convert offsets before indexing UTF-8 bytes or JavaScript UTF-16 strings.

For a retained set of windows, the highest score wins. Ties use the original window order. Replaying a prefix selects among stored candidates without new model inference. The record does not imply a measured duration for every prefix.

## Privacy

Context, profiles, evidence, and source bodies are private fields. Public shares exclude them. A project-scoped API key also needs the `private` scope to read them or arguments.

These boundaries do not sanitize a local JSON file. Review source bodies, question text, file labels, arguments, and metadata before sending the file to another person or service.

## Async task records

An instrumented Rust run can add `profile.tasks` and an event's optional `task_id`. Old recordings remain valid without them. Each task contains these fields.

- An integer `id` and nullable parent task ID `parent`.
- A `name`, `file`, and one-based `line`.
- `start_ns`, `duration_ns`, and `busy_ns` on the profile's monotonic clock. `busy_ns` sums inclusive poll time and cannot exceed task duration.
- `polls` and `state` (`completed`, `cancelled`, or `panicked`).

Task parentage is distinct from event parentage. A spawned child may outlive its creator. Each poll that fits the event budget has its own span on the executing thread. Nested synchronous calls carry the active task ID. Cancellation before the first poll produces a task with zero polls and no event. Missing intervals and periods outside polls do not imply idle CPU time.
