# Performance measurements

Use the ordinary command to measure a speedup. Use a trace to find where
time went. Every recorded Python call has a cost, so tracing can change the
balance between short functions and time spent waiting.

## Measure your command

Run the same input with and without `prof`. Try this in a POSIX shell with
`prof` and `python` on your path.

```sh
job='print(sum(i*i for i in range(50000)))'
time python -c "$job"
time prof --trace run --output trace.json -- python -c "$job"
prof hotspots --input trace.json --limit 5 --json
```

Both invocations print `41665416675000`. In CPython, the generator resumes
once per item and once more to finish. Hotspots counted 50,001 activations
even though the timeline retained only 12,502 intervals across the run.

Use a fresh output path for each repeat. Warm up both commands, alternate
their order and verify the application outputs. Include startup and saving
when measuring the cost of the CLI. The profile's clock starts inside the
Python process and stops before the report is written.

## Python command times

We compared [4f65d4b](https://github.com/iamtatsuki05/baseline-profiler/commit/4f65d4bf171fe774e81937ea618a27fba5a54bbb)
and [eb85ac5](https://github.com/iamtatsuki05/baseline-profiler/commit/eb85ac505caaa56ed4418e397dd5b103b36b0d03)
on Linux. The times below are medians of six runs in seconds. **Overhead**
compares the newer trace with the unprofiled command. **Time saved**
compares the two tracers on the same inputs.

| Command | Unprofiled | Earlier trace | Newer trace | Overhead | Time saved |
| --- | ---: | ---: | ---: | ---: | ---: |
| MkDocs build | 0.984 | 3.851 | 3.039 | +209% | 21.1% |
| JSON batch | 0.777 | 5.475 | 4.379 | +464% | 20.0% |
| Two generator workers | 0.699 | 39.567 | 27.354 | +3,816% | 30.9% |

All three CPU jobs exceeded 10% overhead. Output and per-function counts
matched across tracers in every round. The generator trace counted
14,407,225 calls. Lowering `--max-events` limits timeline detail.
Each observed call still needs timestamps and contributes to the totals.

These tests used `prof --trace run` with system monitoring and the default
20,000 timeline entries per process. This includes Python calls in
installed packages. Add `--include-dependencies` for standard library
frames. Time inside a native function contributes to its Python caller.

## Two GPUs

We ran GPT-2 on two RTX 2080 Ti GPUs. One configuration used both
devices on one host. The other used one device per host. Each GPU used
one PyTorch worker. The command includes setup, warm-up, both measured
phases and saving. Each phase covers 24 steps. Times are medians of six
runs in seconds.

| Hosts | Interval | Unprofiled | Earlier trace | Newer trace | Overhead |
| ---: | --- | ---: | ---: | ---: | ---: |
| 1 | Command | 10.749 | 29.483 | 25.498 | +137% |
| 1 | Inference | 0.356 | 2.742 | 2.105 | +491% |
| 1 | Training | 1.230 | 3.672 | 2.980 | +142% |
| 2 | Command | 148.165 | 166.542 | 162.228 | +9.49% |
| 2 | Inference | 0.471 | 2.751 | 2.141 | +355% |
| 2 | Training | 103.431 | 104.500 | 104.243 | +0.79% |

Both the two-host command and its training phase stayed below 10%
overhead in all six rounds. Inference exceeded 10% in both configurations.

The unprofiled training phase took about 84 times as long on two hosts as
it did on one. That much longer baseline makes the relative cost of
tracing small. We did not isolate the cause of the difference. Results
from these hosts cannot predict overhead on a different cluster.

For the two-host command, paired overhead ranged from 2.32% to 9.92%.
An [earlier series](https://github.com/iamtatsuki05/baseline-profiler/tree/main/research/scale#variation-between-runs)
measured 10.04% overall, with three of six rounds below 10%.

The output tokens, loss at each step and a weight update matched across
variants. The [measurement notes and trial data](https://github.com/iamtatsuki05/baseline-profiler/tree/main/research/scale)
give the execution order and per-function checks.

## Concurrent workers

With [`prof run`](capture.md#capture-a-python-command), each observed
interpreter has a separate recording. For a large job, use
`--output-dir` to inspect one worker without scanning a combined file.

- On macOS, sampling and tracing captured the parent and all 200 concurrent
  workers. Process IDs, parent IDs and process-specific sensors matched.
- A separate trace of 32 workers counted all 800,000 calls to the test
  function. The CLI opened the first and last runs in the 81.6 MB array
  with [`--run-index`](inspect.md#input-and-limits).

## Long recordings

A six-hour test started 21,473 short-lived threads. The trace counted
5,561,509 calls, including all 2,748,544 calls to the inner function.
It kept 10,864 individual intervals and reported no incomplete calls
or lost transitions.

On Linux, a [15-hour trace](https://github.com/iamtatsuki05/baseline-profiler/tree/main/research/scale#two-worker-recordings)
counted 68,914,514 calls across a parent and two workers. All three
recordings exceeded 64 MiB, largely from the 110 system series per
process. For a trusted local file, choose an
[explicit size limit](inspect.md#large-local-recordings).

```sh
prof hotspots --input worker.json --single-run-mib 160 --json
prof system --input worker.json --single-run-mib 160 --json
```

Check `sampling_stride` to see how densely the
[system monitor](monitor.md) kept readings. It has a separate limit from
the function timeline.

## Short API requests

We served a local JSON endpoint with two Uvicorn workers and four clients
using [815a8d4](https://github.com/iamtatsuki05/baseline-profiler/commit/815a8d45858924afac94b0bdef8de3fd97438d8c).
Each trial made 100 warm-up requests and 6,000 timed requests. All 91,500
responses across the 15 trials matched their expected results.

| Mode | Median requests/s | Handler observations per trial |
| --- | ---: | --- |
| Unprofiled | 1,140 | No recorder |
| Sampling every 10 ms | 1,000 | 0 to 5 sampled frames in the handler |
| Tracing | 486 | 6,100 measured calls |

The sampler missed the short handler in three of five trials. Even a
[1 ms interval can miss work between waits](https://github.com/iamtatsuki05/baseline-profiler/tree/main/research/scale#http-service).
Use `--trace` if you need to count these calls. Unprofiled throughput ranged
from 432 to 1,498 requests/s on this shared host. The medians alone are
poor predictors of sampling overhead.

When we sent SIGTERM to Uvicorn's parent process, the launcher exited
with code 0. When we sent it to `prof`, the launcher forwarded the signal
and exited with code 143. In both cases, worker profiles showed
`interrupted` and eight open calls each. All handler calls had finished.

## Device readings

- In one launcher recording, a failed GPU query left a 1.51 s gap. The
  next query succeeded. Check both `status` and `error_count` in
  [`prof system`](monitor.md#optional-linux-nvidia-metrics) when a chart
  has gaps.
- On one Apple M1 Max, two workers ran PyTorch matrix multiplication and
  backward passes on Metal Performance Shaders (MPS). Each worker's three memory
  series included the values read directly from PyTorch. The parent had no
  MPS readings.
- [Offline W&B exports](integrations.md#export-selected-metrics) preserved
  the selected summaries, values and timestamps for 40 MPS readings
  and 1,372 readings across 14 series on two NVIDIA GPUs. We did
  not test online sync.

## What to check

- For a trace, compare known call counts with Hotspots. Check
  `incomplete_calls` and `lost_transitions` separately from timeline
  [compaction](capture.md#long-python-captures).
- For samples, check the observation count and timestamps. A short function
  can run many times between observations.
- For Rust, see [Cargo measurements](rust.md#timing-and-benchmark-references)
  for instrumentation and symbol resolution costs. The
  [warm Cargo runs](https://github.com/iamtatsuki05/baseline-profiler/tree/main/research/scale#rust-commands)
  separate loop time from command time.
