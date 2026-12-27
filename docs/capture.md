# Capture Python locally

Capture a script with Python 3.9 or later and the [CLI](quickstart.md).
The CLI launches your interpreter with an embedded SDK, so the target environment
needs no SDK installation.

## Capture a script

Choose a new output path for each run. Inspect function totals in the terminal and open the recording in your browser.

```sh
prof python --output sample.json app.py
prof hotspots --input sample.json --json
prof view --input sample.json
```

Put capture options before the script. Every argument after the script belongs
to the application, including `--output`.

```sh
prof --trace python --output trace.json app.py
prof python --python .venv/bin/python --no-source \
  --output private.json app.py --batch-size 8
```

The collector uses Python standard-library hooks. No benchmark establishes a
low-overhead guarantee. Use an unprofiled run to evaluate speed changes.

### Script execution

The launcher accepts a script path, but not `-m`, `-c`, interactive sessions,
or interpreter flags.

- It retains the current directory, standard input, standard output, standard error, and inherited environment.
- Script arguments and sibling imports follow direct script execution.
- Exception tracebacks include launcher frames.
- Subprocesses are not instrumented automatically.

The CLI returns the child exit code, including `128 + signal` on Unix. The SDK's
SIGTERM handler flushes and exits with 143, unless the application replaces it.
SIGKILL, `os._exit`, interpreter crashes, or overwritten tracing hooks can prevent
capture.

### Output and failures

The CLI rejects an existing output file before execution. It creates files with
owner-only permissions on Unix and writes capture messages to standard error.
If saving fails, a nonzero application exit is preserved. A successful
application with a failed save makes `prof` exit 1.

Capture saves data locally. Import the JSON into the dashboard or open it with `prof view`.

## Capture torchrun workers

Use the Python environment that contains PyTorch. Place capture options before
`--` and [torchrun options](https://docs.pytorch.org/docs/stable/elastic/run.html)
after it. The training script needs no changes.

```sh
prof --trace torchrun --python .venv/bin/python --output-dir rank-runs -- \
  --standalone --nproc-per-node=2 train.py --batch-size 8
prof hotspots --input rank-runs/attempt-0-rank-0.json --json
```

Omit `--trace` for sampling. The launcher uses PyTorch's own argument parser,
rendezvous and restart handling. Workers use unbuffered output. Unset `PYTHON_EXEC`
to use the launcher interpreter or set it to a valid executable. An empty
value stops the launch. Supply a Python script path. Module, non-Python and in-process launch
modes (`-m`, `--no-python`, `--run-path`) are unsupported.

Each worker saves `attempt-N-rank-R.json`. The global rank identifies a worker
within one attempt. It can change after a restart. Use a new directory for each
job. The recorder refuses to replace a file or an active worker reservation.

Open the files together in the [viewer](web.md) and compare
`args.torchrun_rank` with `metrics.wall_time_s`. Each worker has its own time
origin. Host and GPU counters can repeat across workers on a node. Avoid adding
those readings together. Use `--no-system` to omit them on all workers.

The four arguments `torchrun_rank`, `torchrun_local_rank`, `torchrun_world_size`
and `torchrun_restart` leave room for 60 additional arguments across metadata
and SDK calls. The recorder does not copy the command line or environment into
the recording.

The CLI returns the launcher's exit status. Python saves failed attempts when
it can flush. On Unix, TorchElastic signals each worker process group during
shutdown. A forced kill can leave an incomplete set of recordings and a lock
file. Use a fresh directory for the next job.

## Sampling and tracing

| Mode | Enable with | Use the result for |
| --- | --- | --- |
| Sampling | Default | Rank observed Python stack frames. |
| Tracing | `prof --trace python` | Inspect call intervals and nesting. |
| Explicit spans | `@profile` or `span()` | Measure selected synchronous operations. |

### Sampling

The default samples Python thread stacks using `sys._current_frames()` at a
requested interval of 10 ms. `--interval-ms 2` changes that request. The sampler
needs the GIL, so native code holding the GIL can delay or starve it.

Actual observation timestamps are retained in `profile.sampling.timestamps_ns`. There
is no interpolation across missing observations. Sample events have
`kind: "sample"` and `duration_ns: 0`. Each event records a stack observation.
It does not measure calls or execution duration. Use observation counts for a sample flame graph.
A short run may contain no observations.

### Tracing

`--trace` uses `sys.setprofile` for Python call and return events, including
threads started after capture begins. It rejects a pre-existing profile hook.
It does not instrument C/native function interiors. Generator and coroutine
resume/yield segments appear as separate intervals. Trace time includes profiling
overhead and is not an unbiased performance comparison. An application replacing
the profile hook interrupts collection. Integration with existing third-party profilers is unsupported.

### Recording size

`--max-events` defaults to 20,000. It bounds the retained timeline, observation
timestamps, and points per metric series. [Long captures](#long-python-captures)
continue to accumulate totals.

Source lookup caches at most 8,192 filenames and evicts cached lookups when full.
Source bodies are limited to 256 KiB per file and 2 MiB in total.

The default [server profile limit](cli-server.md#import-sizes) is 4 MiB. Use a local viewer for larger recordings or configure a trusted server with an appropriate limit. Reducing timeline details leaves function summaries intact.

## Explicit experiment metadata

Use `prof python --metadata experiment.json --output run.json app.py` to attach
opt-in arguments and comparison context without changing the workload. Put
`--metadata` before the script. Later options belong to the script.

```json
{
  "args": {"batch_size": 32, "cache": false, "label": "trial one"},
  "context": {
    "target": "evaluate", "source_id": "revision-1", "input_id": "fixture-1",
    "environment_id": "host-1", "measurement_id": "wall-time-v1"
  }
}
```

Either `args` or `context` may be omitted. Arguments retain their JSON types.

- At most 64 arguments are accepted, including SDK `argument()` calls.
- Names must start with an ASCII letter and follow the public Run identifier rules.
- Strings are limited to 1024 UTF-8 bytes and cannot contain control characters.
- Numbers must be finite with absolute value at most 9,007,199,254,740,991.
- Booleans are accepted. Nulls, arrays, and objects are not scalar arguments.

Context accepts only the five fields above, each a nonempty string of at most
1024 UTF-8 bytes, without control characters or surrounding whitespace. Partial
context is allowed, but comparison confirmation requires all five fields.

Files are limited to 128 KiB. Unknown fields, duplicate JSON keys and invalid
values fail before starting Python.

Metadata arguments are registered before the script starts. A colliding
`argument()` call raises an error and keeps the original value. The resulting capture is failed unless the application catches that
exception. The recorder cannot verify the declared experiment labels.

No raw command-line arguments or environment variables are captured implicitly.
Review private metadata before importing or sharing the recording.
For [agent comparisons](agent.md#compare-and-filter), import the run into a project
and keep the project field when you export it.

## Explicit spans and metrics

Inside a script launched by `prof`, import the embedded SDK and add `@profile`,
`span()`, or `metric()`. The CLI already configures and finishes the recording.

For standalone use, build the combined SDK and CLI distribution with `make dist`
and install the wheel from `dist/`. From this checkout, set `PYTHONPATH=python`
to use the SDK directly. The following standalone example configures its own
recording.

```python
from baseline_profiler import configure, profile, span, metric, finish

# Use configure only outside `prof`; a running CLI capture is already configured.
configure(output="spans.json", mode="spans")

@profile
def evaluate():
    with span("batch"):
        result = sum(range(1000))
    metric("score", result, unit="points")
    return result

evaluate()
finish()
```

### Configure and finish a recording

`configure(name="My capture")` accepts a nonblank name of at most 128 UTF-8 bytes,
without control characters. Invalid explicit names raise `ValueError` before
capture starts. The CLI clips generated script names at a UTF-8 boundary to fit
this limit. Source filenames remain unchanged.

Without `configure`, the first decorator call, span, or metric starts a standalone
spans capture in `prof-run.json`, flushed on normal interpreter shutdown. Call
`finish(status="failed")` yourself when handling an application failure in
standalone use. The CLI tracks exceptions and nonzero exits automatically.

After `finish()`, decorated functions still run, but later calls, spans, metrics,
and arguments do not start a new recording. Use `configure()` to start another
capture explicitly. You can call `finish()` repeatedly or from another thread.
Trace hooks on surviving threads detach when those threads next execute a profile
event. Hooks installed by the application during capture are preserved.

### Span behavior

`@profile` rejects async and generator functions. Nesting, recursive synchronous calls, thread IDs, and
exceptions within measured regions are recorded. Explicit spans can coexist
with sampling or tracing. When the active trace hook records a decorated
function, the decorator avoids a duplicate interval. A `functools.lru_cache` wrapper inside
`@profile` keeps its cache behavior and records both hits and misses as one interval
per wrapper call, using the wrapped function's definition location.

### Metrics and arguments

`metric` accepts a finite numeric scalar in the JSON-safe range, a stable unit,
and a device label. A name's latest value is saved in `run.metrics` and its
observations in `profile.series`. You can record up to 63 metric names.
`wall_time_s` is reserved for the capture duration.

Each series has its own point budget. At the limit, the recorder keeps the
latest value and thins earlier points at a regular stride. With a budget of
one, only the latest point remains. Check `point_limit_reached` and, when
present, `sampling_stride` on the series. Thinning metrics leaves the event
count in `profile.dropped` unchanged.

Arguments, locals, environment values, request bodies and input datasets are never recorded
implicitly. Use `from baseline_profiler import argument` and call, for example,
`argument("workers", options.workers)` once after parsing. You can save up to
64 distinct string, boolean or numeric settings. These values appear as
comparison axes. Only opt in non-sensitive fields. Source snapshots can still
contain literals, so use `--no-source` if those are private.

## Sources and timing

By default, observed project files under the current directory can be captured.
`--no-source` omits all source bodies while keeping relative file labels and line
numbers.

`--include-dependencies` includes observed external Python frames and
bounded source bodies under interpreter search paths. It is explicit because
package source can contain private information. Without it, observed project
calls still carry their callsite and their definition location. Files outside
these roots, native implementations, and unresolved dynamic code have no source
body.

Snapshots are read at capture end, so modifying source during execution can
make it differ from the executed code.

The Run JSON contains `name`, explicitly selected `args`, scalar `metrics`,
`status`, and a schema-1 `profile`. Trace and span events contain the following fields.

- An integer ID, parent ID, and thread.
- A relative monotonic start and duration.
- A callsite file and line, with an optional definition file and line.
- `complete: false` for unfinished events.

Source labels are relative paths. Dependencies use `@deps/`.

System series are collected by Rust unless `--no-system` is set. On macOS, Windows and
Linux their timestamps are aligned to CPython's monotonic origin and restricted
to the captured interval. Unsupported clock alignment omits them, rather than
claiming synchronization. Startup and final JSON writing are outside the profile
duration. Normal interpreter shutdown waits for non-daemon threads before
flushing their captured work. Host/device metrics are not function-specific resource attribution.

## Compare a Web API and inspect a batch job

These examples run from the repository root. The HTTP example binds an ephemeral
loopback port, serves 100 sequential requests, checks each decoded response
against the same 200 rows, and closes the listener. Only JSON whitespace changes.
The batch job imports a local scoring function and records six batches.

```sh
prof --trace python --output api.json python/examples/web_api.py
prof --trace python --output compact.json \
  python/examples/web_api.py --compact
prof --trace python --output batch.json python/examples/workload.py
```

Import the first two files together in **Local files**. Select **Scatter** and choose `args.compact` and
`response_bytes` to compare payload sizes. The 95th fastest of the 100 requests
is `p95_ms`, including connection establishment and response reading, excluding
validation. These traced loopback times are diagnostic only. Import the batch
record and follow a `score_batch` call to its definition in `workload_helpers.py`.

## Long Python captures

Trace and explicit-span captures aggregate completed calls through shutdown in
`profile.summary`. The timeline budget limits saved individual intervals.
When full, retained intervals are thinned and newer calls continue to be saved.
Their IDs can be sparse, and parent IDs refer only to retained parents.

Function totals prefer the recorded definition location. Incomplete calls do
not contribute durations. Keep synchronous spans inside a single execution
segment. If spans cross in a way that breaks nesting, the affected thread's
active stack is marked incomplete so parent self time is not overstated.

Recursive inclusive times overlap. Coroutine and generator counts refer to
execution segments, including resumptions. They do not count logical tasks.

Sample mode keeps `profile.sample_summary` with `total_frames` and per-function
`recorded_count` observations, covering the whole sampling period. These
counts describe observed stack frames. They are not call counts or durations.

If `@profile` or `span()` records explicit spans in sample mode, the capture also
keeps `profile.span_summary` with completed-call counts and measured inclusive
and self durations, including spans omitted from the timeline.

Sampling is independent of spans. Zero observed frames can coexist with measured
calls. Open or crossing spans count as incomplete and contribute no function
durations. Use
`prof hotspots --input sample.json --kind spans` or the browser's Hotspot
measurement selector to inspect these totals.

The saved observation timestamps and individual stack frames are bounded
representatives of the recording. A parent absent from the saved details may
have been omitted by compaction.

`dropped` includes intentionally compacted detail. Summary totals remain
available independently of that detail. Memory also depends on the number of
different functions, thread identifiers and currently open calls.
