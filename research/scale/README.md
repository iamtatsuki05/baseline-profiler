# Profiling benchmarks

[User guide](../../docs/performance.md)

On one Linux host with two GPUs, the [latest CLI comparison](python.md#reusing-the-active-caller)
measured 27.58% overhead for GPT-2 inference, 2.20% for training and
13.40% for the full command. Only training met the 10% target.
[Earlier comparisons](python.md) isolate the effect of changing the recorder
and the Python event source.

[CPU commands](#python-cpu-commands) · [Two GPUs](#distributed-gpu-commands) ·
[TPU](#one-cloud-tpu) · [HTTP](#http-service) · [Memory](#recording-memory) ·
[Reading files](#reading-recordings) · [Long runs](#long-recordings) ·
[Rust](#rust-commands)

## Read the timings

Each row of [repeat.csv](repeat.csv) gives one round in nanoseconds
for the earlier comparison of two Python recorders.
The `order` column lists commands in execution order.

| Label | Timing column | Invocation |
| --- | --- | --- |
| `plain` | `plain_ns` | Original command |
| `old` | `trace_before_ns` | [4f65d4b](https://github.com/iamtatsuki05/baseline-profiler/commit/4f65d4bf171fe774e81937ea618a27fba5a54bbb) with `prof --trace run` |
| `new` | `trace_after_ns` | [894ce5b](https://github.com/iamtatsuki05/baseline-profiler/commit/894ce5b44fe038d30cc91b873694222f1d67ae98) with `prof --trace run` |

We ran each variant once to warm up. GPU jobs also had a sampling warm-up.
We then ran the commands in all six possible orders. Both builds kept
system monitoring on and the default 20,000 timeline entries per process.
Command times include startup, shutdown and file output.

For each workload and interval, take the median of each timing column.
Use these medians to compute the following percentages.

- Tracing overhead = `100 × (new / plain − 1)`.
- Time saved compared with the earlier tracer = `100 × (1 − new / old)`.

We also calculate overhead within each round to count how often the
measurement stayed within 10%.

## Python CPU commands

We used four logical CPUs on a Linux x86-64 host with a Xeon Gold 6226R
and CPython 3.12.13. We enabled source capture and used `--output`
for both profilers. We checked application results, per-function counts,
the timeline size and the absence of incomplete calls or lost transitions.

- **docs** built this project's documentation with MkDocs 1.6.1.
  The 48 generated files, including 18 HTML pages, matched byte for byte.
- **batch** compressed, decompressed and parsed 3,000 JSON records 240
  times and counted names with `collections.Counter`.
- **pipeline** started two Python interpreters. Each ran 1,200 stages,
  summing `(j ^ i) % 127` for 6,000 values of `j` at stage `i`.

### Run the CPU workloads

The [CPU driver](workload.py) runs in a POSIX shell. From the repository
root, set `PROF` to the absolute
path of the build under test. Use fresh output paths for each run.
Both the unprofiled and profiled calls print `720000` for the batch
and `902744320` for the two workers.

```sh
work=$(mktemp -d)
cp research/scale/workload.py "$work/"
(
  cd "$work" || exit 1
  export PYTHONHASHSEED=0 PYTHONDONTWRITEBYTECODE=1
  for job in batch pipeline; do
    time python -m workload "$job"
    time "$PROF" --trace run --output "$job.json" -- python -m workload "$job"
  done
)
```

To repeat the documentation workload, install MkDocs in the active
environment and use a checkout containing the earlier commit.

```sh
work=$(mktemp -d)
git archive 4f65d4b docs docs-theme mkdocs.yml | tar -x -C "$work"
(
  cd "$work" || exit 1
  export PYTHONHASHSEED=0 SOURCE_DATE_EPOCH=1704067200 PYTHONDONTWRITEBYTECODE=1
  time "$PROF" --trace run --output run.json -- mkdocs build --clean --strict --site-dir site
)
```

### Cost of Python callbacks

We also ran these workloads without the profiler. Each process loaded the
same startup module. It installed either no callback, an empty
`sys.setprofile` callback, or empty `sys.monitoring` callbacks for Python
starts, returns, resumes, yields, throws and unwinds. The callbacks never
read a clock, built a call tree or wrote a trace.

| Workload | No callback | Empty profile hook | Empty monitoring callbacks |
| --- | ---: | ---: | ---: |
| MkDocs | 0.749 s | 1.025 s | 0.821 s |
| JSON batch | 0.748 s | 0.850 s | 0.845 s |
| Two workers | 0.655 s | 1.703 s | 1.492 s |

These medians use six additional rounds with the same inputs and output
checks. Even the empty callbacks exceeded 10% overhead for the two-worker
case. They account for only part of the full recorder's cost.

## Clock checks and function counts

On an M1 Max, we ran CPython 3.9 through 3.15 with eight worker threads.
Each worker called a leaf function 384 times. We read the recorder clock
immediately outside and inside each call. All 3,072 intervals per version
fit between the outside readings and contained the inside readings, even
when workers cleared the path cache. We recomputed each function's
inclusive and self time from a complete timeline and compared both with
the summary. These checks apply to the instrumented run.

A separate program mixed task cancellation, generator resumes and
exceptions with a worker thread. A second process using the standard
Python profile hooks observed 34 calls and 34 returns in the application.
The per-function counts and program outputs matched at both 20,000 and
three timeline entries. A resumed frame counts as another activation.

We repeated the MkDocs and JSON workloads with `--include-dependencies`
on macOS and CPython 3.13.14, using 4f65d4b and 815a8d4. All six pairs
agreed on every function count, including standard library frames. A MkDocs run
counted 421,525 calls and the JSON job counted 721,706. This check is
separate from the Linux timings.

## Distributed GPU commands

Each job used two NVIDIA GeForce RTX 2080 Ti GPUs. One configuration placed
both on a single host. The other used one per host. Each host ran
`torchrun` under `prof --trace run --no-source --output-dir DIR --`
with its own output directory. Each GPU handled one PyTorch
DistributedDataParallel rank. The two-host command includes two launchers.

We used PyTorch 2.15.0+cu132, Transformers 4.56.1 and the
[GPT-2 input and checkpoint](../gpu/README.md). Each rank received two
sequences of 128 tokens. The model used float32, eager attention, evaluation
mode to disable dropout and no key-value cache.

- **Inference** measured 24 forward passes with next-token loss and no
  gradients after five warm-up passes.
- **Training** measured 24 forward, backward and optimizer steps using
  stochastic gradient descent with a learning rate of `1e-5`. After five
  warm-up steps, we restored the weights before starting the timer.

Each interval used a rank barrier before timing and CUDA synchronization
at both ends. We report the longer rank interval for each phase and the
longer host command time. The two phase times omit startup and warm-up.
We compared output token IDs and every step's loss against the unprofiled
run, checked that a weight tensor changed and agreed across ranks, and
verified 29 calls per phase per worker in each trace. Both configurations
reported all seven counters per GPU. In the 894ce5b comparison we
checked 45 single-host and 60 two-host recordings across all variants.
These included 49 traces from each build and seven warm-up recordings
in sampling mode. All reported zero GPU query errors.

In the [eb85ac5 series](timings.csv), we kept a single-host trace with a
sensor gap in round two (execution 8, `new`). The launcher recorded one
failed query. All 14 GPU series went 1.51 seconds between readings,
then received 80 more readings.
The final state was `available`, with `error_count` equal to 1. The
specific error was no longer present. Both worker records had zero
errors. We verified the recorded values, timestamps
and device assignments separately after the zero-error check failed.

A worker made 58 model calls, including warm-up. With 12 blocks, that
means 696 calls to the eager attention function. We also checked each
backward pass and optimizer step, and compared counts by file, line and
name for all 31 definitions in the driver and GPT-2 module. Import and
launcher counts can vary with scheduling. We do not assume that their
totals are constant.

The [Python trace comparison](python.md) repeats the one-host commands
with the Rust recorder. It covers both event sources, call counts by
thread, sensor timeouts and separate timing probes.

### Run the GPU workload

Use two allocated GPUs and the [two-rank driver](ddp.py). Set `PROF` to
the absolute path of the executable and `MODEL` to the absolute path of the local [GPT-2 snapshot](https://huggingface.co/openai-community/gpt2/tree/607a30d783dfa663caf39e06633721c8d4cfcd7e).
The [512 input tokens](ids.json) match the digest in the
[reference results](../gpu/reference.json). Keep the output private.
It contains host names, device IDs and process IDs.

Run this setup once per trial from the repository root. For two hosts,
use a new private directory on shared storage and make the same `work`
path available to both hosts.

```sh
work=$(mktemp -d)
cp research/scale/ddp.py research/scale/ids.json research/gpu/reference.json "$work/"
mkdir "$work/result"
```

For one host, set the following variables with an available port.

```sh
NNODES=1 NODE_RANK=0 MASTER_ADDR=127.0.0.1 MASTER_PORT=29500 LOCAL_ADDR=127.0.0.1
```

For two hosts, set `NNODES=2`, give each host a different `NODE_RANK`
(0 or 1) and set `LOCAL_ADDR` on each host. Set `MASTER_ADDR` and
`MASTER_PORT` to the same reachable rank-zero address and port. Expose
one GPU per host. Start this command on each host.

```sh
(
  cd "$work" || exit 1
  export MODEL TOKENIZERS_PARALLELISM=false HF_HUB_OFFLINE=1 HF_DATASETS_OFFLINE=1
  export OMP_NUM_THREADS=2 OPENBLAS_NUM_THREADS=1 MKL_NUM_THREADS=2
  export CUBLAS_WORKSPACE_CONFIG=:4096:8 CUDA_DEVICE_ORDER=PCI_BUS_ID
  export PYTHONNOUSERSITE=1 WANDB_MODE=disabled
  time "$PROF" --trace run --no-source --output-dir "profiles-$NODE_RANK" -- \
    torchrun --nnodes="$NNODES" --node-rank="$NODE_RANK" --nproc-per-node="$((2 / NNODES))" \
    --master-addr="$MASTER_ADDR" --master-port="$MASTER_PORT" --local-addr="$LOCAL_ADDR" \
    --max-restarts=0 ddp.py result cuda 24
)
```

For the control, omit the profiler prefix between `time` and `torchrun`.
Take the larger of the two `inference.ns` values in `result/rank-*.json` and
repeat for `training.ns`. Check `tokens`, both lists of losses and
`delta` against the control. `delta` measures the largest absolute
change in one weight tensor.

PyTorch 2.15 warns about `broadcast_buffers=False`. This benchmark keeps
that setting because `forward_sync_buffers=False` still synchronizes
buffers during initialization.

### Variation between runs

We kept the inputs, GPU placement, reference build and execution order
fixed. Each series used a separate allocation and includes all six rounds.
Differences between series cannot isolate the effect of a patch.

| Two-host command | Overall overhead | Paired range | Rounds at or below 10% |
| --- | ---: | ---: | ---: |
| [815a8d4](earlier.csv) | +10.043% | +8.64% to +17.96% | 3 of 6 |
| [eb85ac5](timings.csv) | +9.491% | +2.32% to +9.92% | 6 of 6 |
| [894ce5b](repeat.csv) | +9.488% | −1.70% to +10.48% | 5 of 6 |

In the 894ce5b series the unprofiled command took 165.45 seconds
in round six, compared with 147.14 to 148.86 seconds in the first five.
The negative overhead in that round does not establish a speedup. The
median of the six paired overheads was 9.38%. When we left out one
round at a time and recomputed overhead from the two medians, it
ranged from 9.39% to 9.59%.

### Restarting a worker

In a separate two-host test with one GPU on each host, we triggered
a failure during the first attempt and allowed one restart. We used
the dedicated `prof torchrun` launcher. Both failed attempts remained
visible. Both replacement ranks completed nine calls per phase, with
no lost transitions. We checked this on [bcd075e](https://github.com/iamtatsuki05/baseline-profiler/commit/bcd075e6d695044005a0f0bdc4a957ab50e163f2)
with standard library tracing enabled. Both workers retained CPU, memory,
disk and GPU readings. This test does not contribute to the timing table.

## One Cloud TPU

We ran [894ce5b](https://github.com/iamtatsuki05/baseline-profiler/commit/894ce5b44fe038d30cc91b873694222f1d67ae98)
on one Colab v5e-1 with CPython 3.13.18, JAX and jaxlib 0.11.2, and LibTPU
0.0.50. [All 56 runs](tpu.csv) used synthetic data, a fixed seed and two
linear layers with a ReLU between them. The model runs inference on the
initial weights, then trains on the same batch using mean squared error.
Each step waits for the device to finish.

| Case | Batch | Input / hidden / output | Steps per phase | Plain command | Traced command | Overhead |
| --- | ---: | --- | ---: | ---: | ---: | ---: |
| `small` | 1,024 | 512 / 1,024 / 128 | 256 | 5.526 s | 7.027 s | +27.16% |
| `large` | 4,096 | 2,048 / 4,096 / 512 | 256 | 8.419 s | 9.694 s | +15.14% |
| `sustained` | 4,096 | 2,048 / 4,096 / 512 | 8,192 | 24.404 s | 26.152 s | +7.17% |

Exclude round −1, the first run of each mode. Each short case used the
six permutations of plain, sample and trace. We added the sustained case
after those trials because the short phases lasted less than a second.
It alternated the order of plain and trace across six pairs. In that
case, the additional time per command ranged from 5.52% to 7.59%.
All three cases used the same binary. The longer workload changes the
fraction of time spent in setup.

- `slot` gives the zero-based position in a round. Divide the median
  `wall_ns` for trace by that for plain and subtract one. Use `infer_ns`
  and `train_ns` for the two phases. Each phase excludes five warm-up
  steps, while the command includes both warm-ups and startup.
- Within each case, prediction and final weight hashes, initial loss
  (`first`) and final step loss (`last`) matched across all modes.
  All 21 traces counted `steps + 5` calls each to `infer_one` and
  `train_one`, with no lost transitions or incomplete calls. Total
  Python calls varied by four within each case across two JAX sites.
  Blank trace counts mean the mode did not collect them.
- `duty_max` is the highest recorded duty cycle in percent. It stayed
  at zero in the short traces despite verified TPU results. The six
  measured sustained traces peaked at 81.68–82.69%. A zero in
  `tensorcore_points` counts returned values, not device utilization.
  See [counter availability](../../docs/monitor.md#cloud-tpu).

### Repeat a TPU run

Use an allocated single-chip TPU with the above packages. Run these
commands in `research/scale`. The [driver](tpu.py) combines the three
original scripts behind a case argument and labels the prediction hash
`prediction`. Choose a fresh output directory per round.

```sh
export JAX_PLATFORMS=tpu OMP_NUM_THREADS=2 PYTHONDONTWRITEBYTECODE=1 PYTHONHASHSEED=0
out=$(mktemp -d)
time python tpu.py small
time prof run --accelerator tpu --no-source --output "$out/sample.json" -- python tpu.py small
time prof --trace run --accelerator tpu --no-source --output "$out/trace.json" -- python tpu.py small
```

Use `large` or `sustained` for the larger network. Omit the sampling
command for `sustained`. For the recorded command times we used
`time.perf_counter_ns()` around `subprocess.run` in a separate process.

## HTTP service

The HTTP study used [815a8d4](https://github.com/iamtatsuki05/baseline-profiler/commit/815a8d45858924afac94b0bdef8de3fd97438d8c).
We ran Uvicorn 0.58.0 on one Apple M1 Max with CPython 3.12.12, two workers,
`asyncio` and `h11`. Each loopback request opened a fresh connection and
ran a 12,000-iteration integer loop before returning JSON. Four clients
checked response IDs, computed values and worker process IDs.

An initial run exhausted local ports during back-to-back trials, including
an unprofiled trial. We discarded that series and repeated all three modes
five times with 75 seconds between trials. The pause falls outside the
timed interval. The [HTTP results](http.csv) include the 6,000 timed
requests per trial. Handler counts include another 100 warm-up requests.
The two profiled modes used `--no-source` and kept system monitoring enabled.

In a separate scheduling test at [744774c](https://github.com/iamtatsuki05/baseline-profiler/commit/744774c74e69df8703912f24d0f67ae8b2761ddd),
we called the same handler 2,400 times without HTTP. With back-to-back calls and a 1 ms interval, the sampler
observed the handler 239 to 288 times in three runs. With a 250 µs sleep
between calls, the sampler made 1,638 to 2,205 observations per run and
missed the handler every time. An independent sampling thread using
`sys._current_frames()` also missed it in all three runs with that pause.
Tracing counted all 2,400 calls under both schedules.

In a separate shutdown test, both workers accepted requests before we sent
SIGTERM. We held all 24 requests until after the signal and checked each
response. Signalling Uvicorn's parent let the supervised command exit with
zero. Signalling `prof` made it forward SIGTERM and exit with 143. In both
cases the trace counted every handler and reported eight open calls per
worker. No server processes remained.

## Recording memory

We replayed two sets of inputs without running the application. One
contained the Python records of a distributed launcher and one GPU
worker, without system samples. The other contained a synthetic table
of 100,000 sampled functions. Each replay published a file. We compared
parsed contents after removing the private clock origin and normalizing
the finish timestamp.

Peak resident memory is the median of 12 runs per build, measured in
MiB. On Linux we launched the CLI through GNU Time to keep the Python
verifier's memory out of the measurement. An initial direct measurement
returned the same 70.83 MiB for all 24 launcher-and-worker runs. We
excluded that series and repeated both builds with the same launcher.

| Host | Input | [bcd075e](https://github.com/iamtatsuki05/baseline-profiler/commit/bcd075e6d695044005a0f0bdc4a957ab50e163f2) | [eb85ac5](https://github.com/iamtatsuki05/baseline-profiler/commit/eb85ac505caaa56ed4418e397dd5b103b36b0d03) |
| --- | --- | ---: | ---: |
| Linux | Launcher and worker | 32.8 | 27.5 |
| Linux | Synthetic function table | 124.5 | 95.5 |
| macOS | Launcher and worker | 37.2 | 32.3 |
| macOS | Synthetic function table | 121.0 | 92.3 |

In two smaller macOS tests, an HTTP recording and a 201-process recording,
the differences between the two builds were below 0.1 MiB.

## Reading recordings

The [inspection trials](inspection.csv) measured the time and memory to
open existing files. They include CLI startup and JSON output. We used
release builds on an M1 Max and a Xeon Gold 6226R. Each output matched
the earlier command byte for byte.

- **Single runs** compare [3966922](https://github.com/iamtatsuki05/baseline-profiler/commit/3966922ccd97e5173981b8371b49e77828899081)
  with [9068468](https://github.com/iamtatsuki05/baseline-profiler/commit/9068468eb56869770cf46c060051cc753e8651d1).
  On the Mac, `trace` and `sample` are individual files from eight-hour
  recordings. We also checked a ripgrep trace and a small Rust program.
  The third Mac command (`stream`) used the earlier CLI with
  `--single-run-mib 64`. Linux used the smallest and largest of 28 files
  from the two-host GPU test at eb85ac5.
- **Arrays** compare 9068468 with 894ce5b. The Mac arrays have a parent
  and 16 or 32 workers, each calling a test function 25,000 times.
  The Linux arrays contain four or all 28 of the GPU recordings.
  `index` is the zero-based position passed to `--run-index`.

Run `prof COMMAND --input FILE --json` with the `command` in the CSV.
Warm up each build and follow the listed order. We timed 12 rounds per
single file and eight per array position with a monotonic clock around
the command. The CSV gives elapsed nanoseconds and peak resident bytes.
We obtained memory readings from `time` and kept the filesystem cache
warm. The table gives medians.

| Host and input | Command | Before, ms | After, ms | Before, MiB | After, MiB |
| --- | --- | ---: | ---: | ---: | ---: |
| Mac, eight-hour trace | `hotspots` | 108.08 | 50.86 | 141.48 | 36.10 |
| Mac, eight-hour sample | `system` | 108.88 | 51.05 | 141.23 | 36.55 |
| Linux, largest GPU file | `hotspots` | 140.57 | 48.71 | 74.50 | 21.00 |
| Mac, 16 workers, index 16 | `hotspots` | 384.44 | 112.61 | 508.64 | 81.88 |
| Mac, 32 workers, index 32 | `hotspots` | 1,269.68 | 850.10 | 41.72 | 41.39 |
| Linux, 28 files, index 27 | `hotspots` | 3,477.46 | 2,162.65 | 70.96 | 70.00 |

The 32-worker file already exceeded the 64 MiB threshold for streaming.
The reader still checks the entire array. The last row took less time
to open, with little change in peak memory.

## Long recordings

### Thread lifetimes

On macOS we ran a six-hour trace with the [thread stack fix](https://github.com/iamtatsuki05/baseline-profiler/commit/d130620ed50b0e4f2262c3772babf90750fb4dbd).
The program created and joined a thread roughly once per second. Each
thread processed 128 values. We checked every result, the final thread
count (21,474 including the main thread) and the totals of the request,
batch and inner functions. Python's `tracemalloc` reported a peak of
11.6 MiB for traced allocations. This excludes native allocations and
memory allocated before tracking began.

### Two-worker recordings

A parent launched two Python workers and waited for both. Each worker
repeated a batch of 128 function calls followed by a 200 ms pause.
A separate counter and checksum gave the expected call count for that
run. This fixed-duration workload measures coverage and memory. Faster
runs can complete more batches.

We checked trace totals, first and last event IDs, retained parent links,
sensor timestamps and each worker's result. Sampling counts observed
frames. Each process has a separate 20,000-entry timeline and each
sensor a 100,000-point limit. Across [ten runs](long.csv), `prof system`
and `prof hotspots` produced matching JSON at eb85ac5 and 894ce5b for
all 30 files. We set an explicit per-file limit for the large Linux
recordings.

We sampled resident set size (RSS) every 30 seconds with `ps`. Summing
the CLI, parent and two workers can count shared pages more than once.
The highest sampled sum can miss short peaks during saving. The
`wait4` high-water mark covers a single process and includes shutdown.
It is unavailable for the two eight-hour Mac runs at 4f65d4b.

On one M1 Max, we started all four 15-hour jobs together. We checked
each worker's inner function count against its own batch counter in
both traces. Neither trace reported lost transitions or incomplete calls.

| Revision | Mode | Calls or sampled frames | Peak sampled RSS sum | Single-process peak |
| --- | --- | ---: | ---: | ---: |
| 4f65d4b | Trace | 67,539,761 calls | 125.11 MiB | 190.3 MiB |
| eb85ac5 | Trace | 67,618,580 calls | 125.05 MiB | 56.6 MiB |
| 4f65d4b | Sample | 21,084,684 frames | 139.33 MiB | 194.9 MiB |
| eb85ac5 | Sample | 21,088,244 frames | 137.78 MiB | 61.2 MiB |

The sampled RSS sums changed little even though the single-process
peaks fell. Each combination ran once on the same machine. We measured
the eight-hour runs separately, so their memory readings are a separate
series. In the CSV, `last_observation_lag_ms` is the largest gap across
the three processes between the last sensor reading and the end of
that process's recording.

On a 64-logical-CPU Linux host, each 15-hour run stored 110 sensor series
per recording. The first run saved all three files, then failed during
inspection because each file exceeded the 64 MiB default. We verified
the original files using the explicit limit in the
[large-recording reader](../../docs/inspect.md#large-local-recordings).
The second run used that option during its closing checks.

| Revision | Calls | Largest file | Peak sampled RSS sum | Single-process peak |
| --- | ---: | ---: | ---: | ---: |
| 744774c | 68,630,585 | 138.7 MiB | 299.2 MiB | 1,329.0 MiB |
| 815a8d4 | 68,914,514 | 138.5 MiB | 298.6 MiB | 323.3 MiB |

These are single observations of different builds. The difference in
peak memory includes all changes between the two revisions.

## Rust commands

These comparisons alternated profiler paths in one Cargo project. Changing
the path can add startup time even after warm-up. See the [separate target
directories and code layout experiments](cargo.md) for steady-state timings.

[Cargo trials](native.csv) use 4f65d4b as `old` and 815a8d4 as `new`.
We compared
`cargo run --release --locked --offline` with `prof cargo` using those
same Cargo flags and an explicit output file. We used rustc 1.100.1 on
both hosts. Each command ran once to warm up. Twelve measured rounds
covered the six execution orders twice.

The [loop](../native/workload.rs) calls a non-inlined function 1,000 or
1,000,000 times. We checked the checksum, every call to the loop function,
and the midpoint and final calls. The body timer comes from the program.
The command timer also includes Cargo, process startup, symbol resolution
and saving. The table gives median times for one million calls in milliseconds.

| Host and scope | Unprofiled | Earlier trace | Newer trace | Overhead |
| --- | ---: | ---: | ---: | ---: |
| Xeon Gold 6226R, body | 129.108 | 235.154 | 251.809 | +95.0% |
| Xeon Gold 6226R, command | 178.139 | 447.336 | 460.987 | +158.8% |
| Apple M1 Max, body | 130.206 | 154.029 | 162.277 | +24.6% |
| Apple M1 Max, command | 216.933 | 531.417 | 515.466 | +137.6% |

The Linux run had four logical CPUs. All runs kept host monitoring on.
The shorter Linux program often exited before the first system sample.
The initial check expected a reading and failed during warm-up. In the
repeat we checked function counts and recorded sensor availability
separately. The newer build had readings in one of 12 short runs.

On the Mac, we also searched the 384 files in the Tokio 1.55.0 crate's
`src` directory using ripgrep 14.1.1 with four workers. We ran
`-j4 -c --no-heading --no-config --no-ignore --color never 'pub|async|await'`
followed by the input directory. Sorted output matched across commands.
Both builds attributed 22,677 entries to `Regex::search_half`. Of those,
7,581 came from its entry on line 975. Two inlined hooks accounted for
the other 15,096 on line 979. The [original comparison](../native/hardware/methods.md#real-application)
kept the two source lines separate. Only command times are available
for this workload.

These results include host scheduling and other activity. The two builds
use the same native function hooks. The timings do not establish a
consistent improvement in Rust execution.

### Early sensor readings

We repeated the 1,000-call program in [24 Linux rounds](short.csv)
with
[815a8d4](https://github.com/iamtatsuki05/baseline-profiler/commit/815a8d45858924afac94b0bdef8de3fd97438d8c)
and [bcd075e](https://github.com/iamtatsuki05/baseline-profiler/commit/bcd075e6d695044005a0f0bdc4a957ab50e163f2).
The earlier build had process readings once, with zero resident memory.
The later build reported positive resident memory and both disk counters
in every round. A process can still exit before the monitor starts.

[All 120 orders](monitor.csv) of five commands tested the million-call
loop. Both files use `before` for 815a8d4 and `after` for bcd075e.
The `_off` columns disable only host monitoring. With monitoring on,
the earlier and later median loop times were 231.79 and 229.84 ms.
An initial slowdown in 12 rounds did not recur in the balanced test.
