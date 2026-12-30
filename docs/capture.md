# Capture Python locally

Use the [CLI](quickstart.md) to record a [command and its workers](#capture-a-python-command),
[a single script](#capture-a-script) or [torchrun ranks](#capture-torchrun-workers).
The CLI embeds the Python SDK. You can use the application's own environment
without installing the profiler in it.

## Capture a Python command

Activate the application's environment, then put the command after `--`.
The launcher uses the command's own interpreter and forwards its arguments,
standard input and output. It writes diagnostics to standard error.

```sh
prof run -- pytest tests/
prof --trace run --output suite.json -- python -m pytest -n 2 tests/
prof run --output api.json -- uvicorn app:app --workers 2
prof run --output batch.json -- uv run batch.py
prof run --output-dir workers -- accelerate launch train.py
```

These examples use the packages installed for each workload. The `-n` option
requires pytest-xdist. For a server, stop it gracefully so workers can flush.
Use `prof run list` and the other [workspace commands](cli-server.md#inspect-recorded-runs)
to manage saved runs. Workspace options such as `--dry-run` belong to those
commands. A flag after `--` always goes to the target.

### Read a process tree

The default `prof-run.json` or a new `--output` file contains a single Run
object for one process and an array for multiple recordings. The launcher's
recording comes first when available. Each recording has its own clock.
The viewer and inspection tools accept either form.

```sh
prof view --input suite.json
prof hotspots --input suite.json --run-index 1 --json
prof compare --input suite.json --x args.prof_pid --y metrics.wall_time_s --json
```

- `--run-index` starts at zero. A process ID (PID) is a separate identifier.
  Match `args.prof_ppid` to the parent's `args.prof_pid`. A parent can be
  outside the recording, for example a native launcher or a fork server.
- A Python `os.exec*` call ends the current recording before replacing the
  program. The next Python program can have the same PID. If the call fails
  and the original program continues, it starts a new recording.
- Use `--output-dir` with a new directory for large jobs. Each
  `process-<pid>-<id>.json` holds one recording. You can open several files
  together or pass one file to the [W&B exporter](integrations.md#export-selected-metrics).
  The directory is reserved before launch and can remain empty if startup fails.
- The two PID fields leave 62 argument slots for `--metadata` and SDK calls.
  The profiler does not copy argument values or the environment automatically.

### What gets captured

`prof run` uses a temporary [Python startup hook](https://docs.python.org/3/library/site.html#module-sitecustomize)
on `PYTHONPATH`. It chains an existing `sitecustomize` and leaves the installed
environment unchanged. CPython 3.9 and later can record ordinary subprocesses
and `multiprocessing` workers started by spawn, fork or forkserver, where
available. After a fork, each worker starts a fresh recorder. Imports run by
the worker are included. Modules preloaded in the fork server run outside
the worker's recording. The Rust process shares one [host monitor](monitor.md)
across the session.

The default samples stacks. Put `--trace` before `run` for Python call
intervals, especially for short commands that can finish between samples.
Fast loops and generators can produce many trace events. `--max-events` bounds
timeline detail separately for each process. Whole-run function totals continue.

The command launcher includes observed Python frames from installed packages
by default. Project source can be recorded. Use `--include-dependencies` to
also capture bounded dependency source and standard library frames, or
`--no-source` to exclude all source bodies. Inline code from `python -c` and
standard input has no source snapshot.

### Limits and failures

- The command actually runs. `-I`, `-E`, `-S`, an embedded interpreter that
  bypasses `site`, or a wrapper that removes `PYTHONPATH` can prevent capture.
  A process that never loads the hook cannot report its own absence.
- The application should wait for its children. After the command exits, the
  launcher allows up to one second for registered children to finish saving.
  Detached services, forced kills and `os._exit` can leave gaps.
- With [`multiprocessing.Pool`](https://docs.python.org/3/library/multiprocessing.html#multiprocessing.pool.Pool),
  `map()` can return before workers save their recordings. Call `pool.close()`
  and then `pool.join()` after the last task, inside the `with` block.
  Leaving the block without waiting can terminate workers during shutdown.
- A nonzero command exit is preserved. If the command succeeds but no process
  records, or registered captures are incomplete, `prof` reports the problem
  and exits nonzero. Completed records remain available.
- On Unix, `prof run` forwards SIGTERM to the running command's process
  group. It exits with 143 and marks the launcher's recording, if present,
  as interrupted. If you signal the application directly, its own exit
  status determines the result.
- For ordinary Python children, a waiting Python parent can report an exit
  that bypassed the exception hook. A saved recording by itself cannot prove
  that every task or detached child succeeded.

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
- This mode records the script process only. For subprocesses use `prof run -- python app.py`.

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
| Tracing | `prof --trace run` or `prof --trace python` | Inspect call intervals and nesting. |
| Explicit spans | `@profile` or `span()` | Measure selected synchronous operations. |

### Sampling

The default samples Python thread stacks using `sys._current_frames()` at a
requested interval of 10 ms. `--interval-ms 2` changes that request. The sampler
shares the global interpreter lock (GIL) with the workload. Native code
holding the lock can delay or starve it. In a loop with short bursts of
Python work, the sampler can also run only during the gaps between calls.

Actual observation timestamps are retained in `profile.sampling.timestamps_ns`. There
is no interpolation across missing observations. Sample events have
`kind: "sample"` and `duration_ns: 0`. Each event records a stack observation.
It does not measure calls or execution duration. Use observation counts for a sample flame graph.
Even a long-running service can have no samples in a busy handler.
Use `--trace` to count calls. See the [HTTP test](performance.md#short-api-requests).

### Tracing

`--trace` times each selected Python call. Each generator or coroutine
resume starts a new interval. A yield, return or exception that leaves
the frame ends it. Native code runs inside its Python caller's interval.
Compare [unprofiled runs](performance.md) to measure a speedup.

The CLI uses a Rust recorder on 64-bit CPython 3.11–3.15 with the standard
GIL build on Linux (glibc) and macOS. The interpreter and CLI must have
matching x86-64 or Arm64 architectures. Check `profile.collector` in the
recording to identify the event source.

| Recorder | Event source | Thread coverage |
| --- | --- | --- |
| CLI with Rust, CPython 3.12–3.15 | `python-sys.monitoring` | Existing and new threads in the interpreter, excluding the profiler's device sampler |
| CLI with Rust, CPython 3.11 | `python-sys.setprofile` | Launching thread and new `threading` workers |
| Python recorder | `python-sys.setprofile` | Launching thread and new `threading` workers |

[Monitoring](https://docs.python.org/3.12/library/sys.monitoring.html)
reserves `sys.monitoring.PROFILER_ID` and leaves `sys.getprofile()` unchanged.
Capture fails if that ID is busy. Both event sources reject a pre-existing
profile hook. Leave the registration in place until recording ends.
If the recorder detects replaced callbacks or a changed event mask at
shutdown, it reports the conflict and refuses to save an incomplete trace.

The standalone SDK, other platforms, free-threaded builds, trace-reference
builds and Linux systems with a `noexec` temporary directory use the
Python recorder. Its [profile hook](https://docs.python.org/3.12/c-api/init.html#c.PyEval_SetProfile)
also records individual calls. A load failure stops capture.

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

For `prof python`, `--include-dependencies` includes observed external Python frames and
bounded source bodies under interpreter search paths. It is explicit because
package source can contain private information. Without it, observed project
calls still carry their callsite and their definition location. Files outside
these roots, native implementations, and unresolved dynamic code have no source
body.

Generated Python code can lack a valid line number. The recorder marks that
location as `<unavailable:LINE>//FILE` with a placeholder line of `1`. A label
over 4,096 bytes uses a digest. The viewer can still open the other location
if the call site or definition has captured source and a valid line.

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

For long jobs with many CPU cores, sensor data can push one recording past
64 MiB. Save separate files with `--output-dir` and inspect each trusted
file with [`--single-run-mib`](inspect.md#large-local-recordings). See the
[long-run measurements](performance.md#long-recordings).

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
available independently of that detail.

Memory use also depends on distinct functions, live threads and open calls.
When a thread exits, the recorder keeps its stack only while a call is still
open. Completed calls still count toward the totals.
