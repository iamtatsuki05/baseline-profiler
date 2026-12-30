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
and [894ce5b](https://github.com/iamtatsuki05/baseline-profiler/commit/894ce5b44fe038d30cc91b873694222f1d67ae98)
on Linux before the Rust recorder was introduced. Times are medians of
six runs in seconds. **Overhead**
compares the newer trace with the unprofiled command. **Time saved**
compares the two tracers on the same inputs.

| Command | Unprofiled | Earlier trace | Newer trace | Overhead | Time saved |
| --- | ---: | ---: | ---: | ---: | ---: |
| MkDocs build | 1.026 | 3.763 | 3.020 | +194% | 19.7% |
| JSON batch | 0.775 | 5.395 | 4.284 | +453% | 20.6% |
| Two generator workers | 0.705 | 39.295 | 27.164 | +3,753% | 30.9% |

All three CPU jobs exceeded 10% overhead. Output and per-function counts
matched across tracers in every round. The generator trace counted
14,407,225 calls. Lowering `--max-events` limits timeline detail.
Each observed call still needs timestamps and contributes to the totals.

These tests used `prof --trace run` with system monitoring and the default
20,000 timeline entries per process. This includes Python calls in
installed packages. Add `--include-dependencies` for standard library
frames. Time inside a native function contributes to its Python caller.

## Two GPUs

We ran GPT-2 with one PyTorch worker per RTX 2080 Ti. Each phase covers
24 steps after five warm-ups. The model stayed in evaluation mode to
disable dropout. Training includes the forward pass, backpropagation and
an optimizer update.

### One host with two GPUs

On CPython 3.12, the [CLI tracer](capture.md#tracing) added **27.58%**
for inference. The table compares the current trace with an unprofiled
run of the same command. Times are medians across 12 rounds.
Overhead uses unrounded times.

| Interval | Plain | Traced | Overhead |
| --- | ---: | ---: | ---: |
| Inference | 0.360 s | 0.460 s | +27.58% |
| Training | 1.233 s | 1.260 s | +2.20% |
| Full command | 17.151 s | 19.449 s | +13.40% |

Each phase uses the slower worker's time. The full command includes
startup, warm-up, both phases and saving. Training stayed within 10%
in all 12 pairs. Inference and the full command never did.

The largest gain came from moving call accounting into Rust. That cut
traced inference time by 75% in a separate comparison. Switching to
`sys.monitoring` cut it by 11.5% in another comparison.
Reusing the caller helped in a test of PyTorch tree operations. The
full-command medians differed by less than 4 ms. Reuse was faster in
seven pairs and slower in five.

PyTorch tree helpers accounted for 77% of recorded inference calls.
All timed GPU traces used the default timeline limit and kept system
monitoring on. See the [trial data and checks](https://github.com/iamtatsuki05/baseline-profiler/blob/main/research/scale/python.md)
for the cost of event delivery, clocks and caller lookup.

### Earlier comparison across hosts

Both traces below used the Python recorder. The +487% result comes
from this earlier series. Times are medians of six runs in seconds.
Baseline times changed between series, so compare columns within each table.

| Hosts | Interval | Unprofiled | Earlier trace | Newer trace | Overhead |
| ---: | --- | ---: | ---: | ---: | ---: |
| 1 | Command | 10.768 | 29.478 | 25.216 | +134% |
| 1 | Inference | 0.356 | 2.749 | 2.090 | +487% |
| 1 | Training | 1.233 | 3.624 | 3.003 | +143% |
| 2 | Command | 148.449 | 165.796 | 162.534 | +9.49% |
| 2 | Inference | 0.473 | 2.742 | 2.160 | +357% |
| 2 | Training | 103.301 | 104.174 | 104.176 | +0.85% |

On two hosts, training stayed below 10% overhead in all six rounds.
The whole command did so in five rounds. Inference exceeded 10% in
both configurations.

The unprofiled training phase took about 84 times as long on two hosts as
it did on one. That much longer baseline makes the relative cost of
tracing small. We did not isolate the cause of the difference. Results
from these hosts cannot predict overhead on a different cluster.

The two-host command ranged from −1.70% to +10.48% overhead. The
negative result coincided with the slowest unprofiled run.
[Two earlier series](https://github.com/iamtatsuki05/baseline-profiler/tree/main/research/scale#variation-between-runs)
measured +10.04% and +9.49% overall.

The output tokens, loss at each step and a weight update matched across
variants. The [measurement notes and trial data](https://github.com/iamtatsuki05/baseline-profiler/tree/main/research/scale)
give the execution order and per-function checks.

## One Cloud TPU

On a Colab v5e-1, we ran two sizes of a two-layer JAX network with
synthetic data. Each run included five warm-up calls per phase. We waited
for each device operation to finish before starting the next step.
The table compares full Python tracing with unprofiled execution using
the ratio of median times over six rounds.

| Network | Steps per phase | Whole command | Inference | Training |
| --- | ---: | ---: | ---: | ---: |
| Small | 256 | +27.16% | +29.32% | +23.86% |
| Large | 256 | +15.14% | +5.06% | +3.91% |
| Large | 8,192 | +7.17% | +4.09% | +1.90% |

Only the longer run stayed below 10% for the whole command in all
six rounds. The unprofiled command took 24.40 s and the trace took
26.15 s. Both include startup and compilation. The trace also includes
saving. The phase times cover just the synchronized steps after warm-up.

Each trace counted every call to the two Python step functions. These
counts do not describe individual operations inside compiled JAX code.
See the [trial data and workload](https://github.com/iamtatsuki05/baseline-profiler/tree/main/research/scale#one-cloud-tpu)
and [available TPU counters](monitor.md#cloud-tpu).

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

On macOS, a [15-hour trace](https://github.com/iamtatsuki05/baseline-profiler/tree/main/research/scale#two-worker-recordings)
counted 67,618,580 calls across three processes and retained 33,021
timeline intervals. Each worker's call count matched its own batch
counter. When budgeting memory, allow for saving the recording.
Periodic memory readings can miss a short peak at shutdown.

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

## Opening saved files

Reading a file takes place after the target program exits. On an M1 Max,
opening an eight-hour trace with `prof hotspots` went from 108 to 51 ms.
Peak resident memory fell from 141 to 36 MiB. These are medians of 12
commands per build.

For multi-worker arrays the CLI checks every row, even after the selected
one. On a 16-worker file, opening the last row took 113 ms versus 384 ms.
See the [file sizes, commands and trial data](https://github.com/iamtatsuki05/baseline-profiler/tree/main/research/scale#reading-recordings)
for separate single-run and array measurements.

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

- In the first six rounds of the one-host test, three GPU queries failed
  across the two builds. All commands finished and we kept their
  timings. The repeat had no query errors. If a GPU chart has gaps,
  check both `status` and `error_count` in
  [`prof system`](monitor.md#optional-linux-nvidia-metrics).
- On one Apple M1 Max, two workers ran PyTorch matrix multiplication and
  backward passes on Metal Performance Shaders (MPS). Each worker's three memory
  series included the values read directly from PyTorch. In a repeat with
  `sys.monitoring`, each worker recorded its three direct memory queries
  once each. The sampler added no calls to these totals. The parent had no
  MPS readings.
- [Offline W&B exports](integrations.md#export-selected-metrics) preserved
  the selected summaries, values and timestamps for 36 MPS readings
  and 1,358 readings across 14 series on two NVIDIA GPUs. We did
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
