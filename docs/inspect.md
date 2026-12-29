# Inspect a local profile

Inspection works offline. The commands read a local JSON file and do not contact a server. Each command accepts `--json` for compact machine-readable JSON. The default is indented JSON.

## Choose an inspection command

| Goal | Command | Result |
| --- | --- | --- |
| Rank functions | `prof hotspots --input run.json --limit 20` | Aggregate counts and available durations. |
| List recorded calls | `prof calls --input run.json --limit 50 --json` | Events ordered by start time and ID. |
| List direct children | `prof calls --input run.json --parent 1` | Retained children of event 1. |
| Explain an event | `prof explain --input run.json --event 1` | Parent, self time, and up to 100 child IDs. |
| Find source locations | `prof source resolve --input run.json --event 1` | Callsite, optional definition, and source availability. |
| Read captured source | `prof source show --input run.json --file example.py --line 10 --lines 20` | An excerpt from the embedded source body. |
| Summarize system samples | `prof system --input run.json --json` | Recorded series and their extrema. |

Replace event IDs and filenames with values from your recording. Start with `hotspots` for aggregate cost or `calls` to find an event ID.

## Input and limits

Input accepts a complete `prof export --json` response, a Run containing `profile`, a server row containing `run`, an array of either, or an object with a `runs` array.

- `--run-index N` selects a zero-based array element and defaults to 0.
- Single runs and object wrappers have a default 64 MiB limit.
- A top-level array may be larger. Each element has a 64 MiB read budget, including its separator and surrounding whitespace. Leading and trailing whitespace each have a separate 64 MiB budget.
- For a top-level array, the CLI keeps only the selected row and checks all other rows for valid JSON, including the end of the file.
- Only profile schema 1 is supported. A selected run without a profile fails.
- Invalid IDs, parent cycles, missing parent IDs, out-of-range timestamps, and nonpositive source line numbers are rejected.

### Large local recordings

By default the CLI buffers the input bytes for a single Run and decodes
its events and sensor points directly. To save more memory or open a
trusted file over 64 MiB, stream one Run with an explicit size limit.

```sh
prof hotspots --input worker.json --single-run-mib 192 --json
prof system --input worker.json --single-run-mib 192 --json
```

This option accepts 1 through 512 MiB. Streaming can take longer.
It requires a single Run with `name`, `args`, `metrics` and `profile`.
It cannot be combined with `--run-index` or used on arrays, server rows
or export wrappers. Decoded data also uses memory. Choose the smallest
limit that fits your file. Server upload limits are unchanged.

## Rank functions

`hotspots` groups functions by name and definition location, using the callsite when no definition is recorded. The CLI and browser share these default rankings.

- Measured summaries use self time.
- Sampled frames use count.
- Legacy retained events with unknown self time use inclusive duration.

Use `--sort self|inclusive|count` or the browser's sort selector to change the ranking. Ties use name, file label, then line. Samples cannot be sorted by measured duration. Requesting unavailable self time fails even with no rows. `self_time_available` reports availability independently of row count.

Aggregate rows expose the following fields.

- `inclusive_ns` and `self_ns` are decimal strings to prevent silent overflow of a 64-bit JSON integer. Other durations remain integer nanoseconds.
- `recorded_count` counts completed measured calls or observed frames, as specified by `kind` and `count_meaning`. Incomplete calls contribute neither counts nor durations to rankings.
- Sample duration fields are null. Sampled frames never have self time.

Without a collector summary, dropped timeline events or incomplete measured calls make self time unavailable. This also applies to retained measured spans in `explain`.

### Select samples or measured spans

For mixed Python captures, choose which measurements to rank.

| `--kind` | Ranking input |
| --- | --- |
| `samples` | Observed Python frames. |
| `spans` | Measured explicit spans. |
| `auto` | Samples when frames exist. Measured spans when there are zero frames and a span summary. |

`auto` is the default. Without a sample summary, it uses retained sampled frames only. Omitted frames remain unknown.

`sample_counts` and `span_counts` separate observed frames from completed and incomplete calls, retained details, and measured duration totals. Inclusive span totals overlap and are not wall time.

The browser has the same measurement selector. Selecting a function opens its recorded source location.

```sh
prof hotspots --input sample.json --kind spans --sort self
prof hotspots --input sample.json --kind samples --sort count
```

### Interpret time and coverage

Self time subtracts the union of recorded measured direct-child intervals on the same thread, clipped to the parent interval. Sampled frames do not reduce measured self time, even if a legacy event carries a duration. Self time is neither CPU utilization nor an attribution of unrecorded work.

Concurrent or recursive inclusive times overlap, so their sum is not wall-clock duration. The reported profile duration is wall-clock elapsed time from the recorder.

Every report includes capture mode, dropped-event count, and coverage limitation. Inspection cannot recover native code, GPU work, missing events, or instrumentation overhead.

## Inspect calls and source

`calls` orders events by relative start time and ID. `--parent ID` returns direct children only. `explain` shows one event, its parent, self time, and at most 100 child IDs. Neither command shows source bodies.

`source resolve` reports recorded callsite and optional definition locations, plus source body availability.

`source show` requires an exact captured filename and one-based line numbers. It reads only the profile's embedded `sources` mapping, never a source path on the current host. Missing bodies, including captures made with `--no-source`, produce an error. Excerpts allow at most 200 lines and 4,096 Unicode characters per line, with an explicit truncation flag.

## Summarize system samples

`system` summarizes each recorded series by name, unit, device, point count, minimum, maximum, and first/last relative timestamps. It does not query the current host or infer an average from irregular samples. Empty series have null extrema and timestamps. An empty series list means no system samples were recorded.

## Output limits and privacy

`hotspots`, `calls`, and `system` accept `--limit` between 1 and 1,000, defaulting to 20, 50, and 50 respectively. They report row truncation. Limits affect output only. Hotspots still aggregates all recorded events.

Only `source show` returns source content. Other reports expose event names and locations, so review them before sharing.

## Async tasks

```sh
prof tasks --input tasks.json --limit 20 --json
prof tasks --input tasks.json --task 1 --json
```

The task list shows parent task IDs, state, lifetime, poll count, and time in and outside polls. `first_event` links to the first recorded event for `prof explain` and is null if none was retained.

Older runs without tasks return an empty list. Unknown IDs fail. In instrumented async runs, `hotspots` counts individual polls alongside synchronous spans. See [Rust recording](rust.md) for timing boundaries.

<a id="continuous-rust-captures"></a>

## Whole-run summaries

Check `aggregation_source` in `prof hotspots` before interpreting a count.

| Source | What a row counts | Available time |
| --- | --- | --- |
| `summary` | Completed Python or Rust calls across the recording | Inclusive and self |
| `sample_summary` | Observed Python stack frames | Both durations are null |
| `span_summary` | Completed explicit spans in a sampled recording | Inclusive and self |
| `retained_events` | Events still present in the timeline | Depends on capture mode and completeness |

Compaction can remove individual calls while keeping their contribution to [function totals](data-format.md#whole-run-function-totals). Incomplete calls do not contribute durations. Inspection rejects inconsistent summaries.

- **Missing detail.** `calls`, `explain` and source resolution use retained intervals. `total_matches` and `child_count` cover those events only. A missing parent may have been compacted.
- **Loss.** In `capture_counts`, check `lost_transitions` and `incomplete_calls`. `dropped_events` also counts intentional timeline compaction.
- **Mixed recordings.** `recorded_events` includes all retained event kinds. With a sample summary, `capture_counts.retained_timeline_events` counts frames. In `hotspots`, compare `sample_counts` and `span_counts` separately.
- **Rust tasks.** With a `task_summary`, compare `total_tasks` and `retained_tasks` in `prof tasks`.
