# Inspect a local profile

Inspection works offline. The commands read a local JSON file and do not contact a server. Each command accepts `--json` for compact machine-readable JSON; the default is indented JSON.

```sh
prof hotspots --input run.json --limit 20
prof calls --input run.json --limit 50 --json
prof calls --input run.json --parent 1
prof explain --input run.json --event 1
prof source resolve --input run.json --event 1
prof source show --input run.json --file example.py --line 10 --lines 20
prof system --input run.json --json
```

The input may be a complete `prof export --json` response, a Run containing `profile`, a server row containing `run`, an array of either, or an object with a `runs` array. `--run-index N` selects a zero-based array element and defaults to 0. A run without a profile is an error. Input is limited to 64 MiB, and only profile schema 1 is supported. Invalid IDs, parent cycles, missing parent IDs, out-of-range timestamps, and nonpositive source line numbers are rejected.

`hotspots` groups events by name and definition location, using the callsite when no definition is recorded. Trace and span rows are ordered by inclusive duration, then by name and location. Sample-mode rows are ordered by recorded sample count, then by name and location. `inclusive_ns` and `self_ns` in these aggregate rows are decimal strings so summed durations cannot silently overflow a 64-bit JSON integer. Other durations remain integer nanoseconds. `recorded_count` is the number of recorded events; in sample mode it is the number of recorded samples, not an inferred invocation count. In sample mode the two aggregate duration fields are null. Explicit spans are excluded from sample counts. Incomplete events are excluded from rankings. Without a collector summary, self time is unavailable if a trace dropped events or contains incomplete calls.

Self time subtracts the union of recorded direct-child intervals on the same thread, clipped to the parent interval. It is neither CPU utilization nor an attribution of unrecorded work. Concurrent or recursive inclusive times overlap, so adding them does not give wall-clock duration. The reported profile duration is wall-clock elapsed time from the recorder. Every report includes the capture mode, dropped-event count, and coverage limitation. Native code, GPU work, missing events, and instrumentation overhead cannot be recovered by inspection.

`calls` orders events by relative start time and ID. `--parent ID` returns direct children only. `explain` shows one event, its parent, self time, and at most 100 child IDs. Neither command shows source bodies.

`source resolve` reports recorded callsite and optional definition locations, including whether a source body is available. `source show` requires an exact captured filename and uses one-based line numbers. It reads only the profile's embedded `sources` mapping; it never opens a source path on the current host. Missing bodies, including captures made with `--no-source`, produce an error. A source excerpt is limited to 200 lines, with each line limited to 4,096 Unicode characters and an explicit truncation flag.

`system` summarizes each recorded series by name, unit, device, point count, minimum, maximum, and first/last relative timestamps. It does not query the current host or infer an average from irregular samples. Empty series have null extrema and timestamps. An empty series list means no system samples were recorded.

`hotspots`, `calls`, and `system` accept `--limit` between 1 and 1,000 and report whether rows were truncated. Their defaults are 20, 50, and 50 respectively. Limits affect output only; hotspots still aggregates all recorded events. Source content is returned only by the explicit `source show` command. Event names and locations remain visible in other reports, so review those reports before sharing them.

## Async tasks

```sh
prof tasks --input tasks.json --limit 20 --json
prof tasks --input tasks.json --task 1 --json
```

The task list shows parent task IDs, state, lifetime, poll count and time in and outside polls. `first_event` links to the first recorded event for `prof explain` and is null if none was retained. An older run without tasks returns an empty list. A request for an unknown ID fails. In instrumented async runs, `hotspots` counts individual polls alongside synchronous spans. See [Rust recording](rust.md) for timing boundaries.

## Continuous Rust captures

For Python and Rust traces or spans with `profile.summary`, `hotspots` uses completed-call totals across the recording. Its `aggregation_source` is `summary`. For Python samples with `sample_summary`, it is `sample_summary`. Counts then refer to observed frames and duration fields remain null. For earlier recordings it is `retained_events`. Summary self times include calls omitted from the timeline. Incomplete calls have no contribution to these function totals.

Every inspection command returns `capture_counts` when the summary is present. Continuous Rust SDK captures can also report `task_summary`. In `prof tasks`, compare `total_tasks` with `retained_tasks` before interpreting the task list. Check `lost_transitions` for actual loss and `incomplete_calls` for open frames at shutdown. `dropped_events` counts all omitted timeline transitions, including intentional compaction. See [continuous Cargo traces](data-format.md#continuous-cargo-traces) for the field definitions.

`calls`, `explain` and source resolution inspect retained intervals. An absent parent or child may have been compacted. `total_matches` and `child_count` refer to retained events only. Invalid summaries are rejected.
