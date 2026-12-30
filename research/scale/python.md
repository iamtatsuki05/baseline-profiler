# Tracing GPT-2 and its Python workers

On two RTX 2080 Ti GPUs in one Linux host, replacing the Python recorder
with Rust cut the time for a traced forward pass by 75%. Changing the
events delivered to Rust cut traced inference time by 11.5% in
a separate comparison. Inference still exceeded 10% overhead.

[Run the two-worker workload](README.md#run-the-gpu-workload) with
CPython 3.12.13, PyTorch 2.15.0+cu132 and Transformers 4.56.1. All
timed GPU traces kept system monitoring on, omitted source bodies and
used the default 20,000 timeline slots per process. We used the
[same model, inputs and synchronization](README.md#distributed-gpu-commands)
in all GPU command comparisons. Each series started with one
warm-up command per variant and one sampling run. Each round then ran all three commands
in a different order.

## Rust recorder on one host

[python-trace.csv](python-trace.csv) uses the [same timing columns](README.md#read-the-timings)
with a different pair of builds. Here `old` is [b4e2a4a](https://github.com/iamtatsuki05/baseline-profiler/commit/b4e2a4a060a1defbc6eb852f1ffaef45880e4994)
and `new` is [8abec22](https://github.com/iamtatsuki05/baseline-profiler/commit/8abec222f3eb8ecd1ab75d623a8f1c823afae50f).
The measured source matches the linked merge commits. The old Linux
executable matched the binary from 894ce5b byte for byte. Use each
series' own unprofiled baseline. All three commands used CPython 3.12.13
with bytecode writes disabled.

| Interval | Old overhead | New overhead | New paired range | Within 10% |
| --- | ---: | ---: | ---: | ---: |
| Inference | +496.0% | +50.6% | +38.8% to +56.5% | 0/6 |
| Training | +145.2% | +7.6% | +1.8% to +13.6% | 5/6 |
| Command | +84.8% | +24.8% | +22.7% to +26.6% | 0/6 |

- All 22 commands, including four warm-ups, produced the same checked
  token IDs, per-step losses and maximum change in the checked weight.
  The 36 measured process traces had no incomplete calls or lost
  transitions. Counts for 31 driver and GPT-2 functions matched in
  both workers, including 696 attention calls per worker.
- A separate check compared the Python and Rust recorders over complete
  phase timelines, with room for one million events per process.
  IDs, thread, parent, name, caller and definition locations matched
  for 239,284 inference calls and 240,460 training calls per rank.
  PyTorch's `_pytree.py` accounted for 183,408 calls in each phase.
  We recomputed inclusive and self time from each trace's own intervals.
  Individual durations vary between executions.

## Interpreter-wide tracing on one host

We repeated the same command with two Rust collectors. `profile`
denotes [8abec22](https://github.com/iamtatsuki05/baseline-profiler/commit/8abec222f3eb8ecd1ab75d623a8f1c823afae50f)
and `monitoring` denotes [ea796d8](https://github.com/iamtatsuki05/baseline-profiler/commit/ea796d8e67a70f451e6b7f98280b3a0d9d0dfa11).
[python-monitoring.csv](python-monitoring.csv) has two six-round series.
Each has its own warm-ups and unprofiled baseline. The `order` column
shows the sequence of commands. Start with the longer worker time
per phase. Compute each overhead from the ratio of the median trace time
to the median unprofiled time, including all 12 rows for the combined figure.

| Interval | Monitoring, first six | Monitoring, repeat | Profile hook, all 12 | Monitoring, all 12 | Monitoring within 10% |
| --- | ---: | ---: | ---: | ---: | ---: |
| Inference | +24.84% | +30.65% | +44.63% | +28.05% | 0/12 |
| Training | +2.52% | +2.50% | +4.70% | +2.87% | 12/12 |
| Full command | +14.09% | +13.56% | +22.31% | +13.98% | 0/12 |

Monitoring was faster than the profile hook in 11 of 12 inference pairs
and all 12 full commands. All 44 commands, including warm-ups, agreed
on tokens, losses and the checked weight update. All 84 process traces
had zero lost transitions and incomplete calls. The six additional
warm-up recordings were samples.

We kept every round, including the two GPU polling timeouts in the
first series. The profile hook saw a timeout in round six and monitoring
saw one in round four. Each timeout affected one launcher and its two
workers. The launcher recovered after a gap of about 1.54 s between
readings. The workers finished while the sensor was still retrying.
All 22 commands finished. The post-run check for zero sensor errors
failed. All 45 recordings in the second series had zero GPU query errors.
Each interval row includes the same launcher error count. Use only
the command rows when counting failed queries.

### Separate check of thread coverage

We raised the timeline limit to one million and recorded one phase at
a time. The [main threads](thread-coverage.csv) had 959,488 activations
across two ranks. After matching IDs within each thread, every parent,
source location and function name agreed in call order. We also
recomputed inclusive and self time from each timeline.

During the 24 training steps, monitoring also recorded 8,064 calls per
rank on a second thread. Seven PyTorch functions accounted for 1,152
calls each. This difference caused a comparison that expected identical
thread coverage to fail. The extra calls did not appear during inference.

A second Python recorder subscribed to the same six monitoring events.
It matched all 975,616 calls, including the second thread. As an
independent check, `threading.setprofile_all_threads` counted the
same 1,152 calls per function on that thread. All three runs agreed
on every measured loss. The seven functions were `_dispatch`,
`eager_router`, `_bmm_outer_product_cond`, `_is_outer_product`,
`_is_acc_tensor`, `current_accelerator` and `is_dynamo_compiling`.

## Reusing the active caller

In [a separate pair of six-round series](active-frame.csv),
`monitoring` used ea796d8. The [`reused` build](https://github.com/iamtatsuki05/baseline-profiler/commit/d1a113d95d675bd9721458b4f07cd906ee96b738)
cached the identity of each open Python frame to reduce repeated lookups.
We used the same two GPUs, inputs, order rotation and recording limits.

| Interval | Plain | Monitoring | Reused | Reused overhead | Faster pairs |
| --- | ---: | ---: | ---: | ---: | ---: |
| Inference | 0.360 s | 0.462 s | 0.460 s | +27.58% | 6/12 |
| Training | 1.233 s | 1.257 s | 1.260 s | +2.20% | 6/12 |
| Full command | 17.151 s | 19.453 s | 19.449 s | +13.40% | 7/12 |

The ratio of median inference times favored reuse by 0.44%. The median
of the paired ratios went the other way by 0.22%. The full command
medians differed by less than 4 ms. These runs show no consistent
end-to-end improvement. The [in-process test](#cost-of-a-forward-pass-in-a-running-process)
isolates the smaller effect on the recording path.

All 44 commands agreed on model outputs and the checked weight update.
All 84 traces had zero incomplete calls and lost transitions.
The separate timeline check reproduced the same 975,616 activations.
The first series failed its sensor check after recording all timings.
There were three GPU query errors, one before and two after the change.
The caller cache left device polling and the 200 ms query deadline unchanged.
The second series passed with no query errors. We kept both series.

### Cost inside the recorder

In a [separate Linux CPU measurement](frame-costs.csv), we ran the
recorder in the Python process with a 20,000-event timeline. In
`dense`, a generator ran 50,000 iterations. Each called a parent that
summed two calls to a leaf computing `(i * 17) % 103`. The `pytree` workload used one 1,400-iteration
pass from [tree.py](tree.py). Each comparison used 30 rounds. Times
start after the recorder is installed and stop before saving. The CSV
also reports the time through saving in the same process.

| Workload | Calls | Before | Reused | Faster pairs |
| --- | ---: | ---: | ---: | ---: |
| Dense loop | 200,002 | 43.2 ms | 40.4 ms | 29/30 |
| PyTorch tree | 218,401 | 74.6 ms | 70.2 ms | 30/30 |

Reusing caller information adds 16 bytes per open stack slot on these
64-bit builds. Stack capacity grows with nesting depth.

## Cost of a forward pass in a running process

We repeated inference with a loaded model, bypassing the CLI. Each
[round](forward-probes.csv) compared five variants in a rotating order
with alternate reversals. We kept the same 24 forward passes per rank,
with five warm-ups before the timer and CUDA synchronization at the
boundaries. The median uses the slower rank in each of 30 measured rounds.

| Variant | Median | Overhead |
| --- | ---: | ---: |
| No hook | 386.9 ms | — |
| Profile hook | 535.2 ms | +38.3% |
| Monitoring | 473.5 ms | +22.4% |
| Reuse the active caller | 468.1 ms | +21.0% |
| Also watch code destruction | 465.8 ms | +20.4% |

Each recorder counted 289,129 calls per worker per round, including
warm-ups.
Losses, function counts and the retained timeline structure matched.
Reusing the caller was faster in 28 of 30 pairs, with a median paired
saving of 4.8 ms. The experimental code watcher consumed a shared
CPython watcher slot. None of these runs measures CLI launch or saving.

## Inference callback costs

[python-hooks.csv](python-hooks.csv) records a separate experiment.
Each rank reused a loaded model, ran 24 forward passes and synchronized
CUDA at the boundaries. We took the longer rank time, rotated the order
and reversed it on alternate rounds. The timing columns give nanoseconds.
The probes ran in isolation without the CLI, sensor polling or file output
inside the timer. They do not produce usable profiles.

| Probe | Work inside the callback | Median of 16 rounds |
| --- | --- | ---: |
| `plain` | No hook | 421.7 ms |
| `raw` | Empty native profile hook | 491.2 ms |
| `stamp` | Count events and read the clock at Python entry and return | 510.2 ms |
| `mon_raw` | Empty native monitoring callback | 440.9 ms |
| `mon_count` | Count Python entries and returns | 447.1 ms |
| `mon_stamp` | Also read the monotonic clock | 458.7 ms |
| `mon_code` | Also access frames and look up code and caller at entry | 472.4 ms |
| `mon_line` | Also resolve the caller line without a cache | 512.0 ms |

The [profile hook](https://docs.python.org/3.12/c-api/init.html#c.PyEval_SetProfile)
also receives C events. The [monitoring callbacks](https://docs.python.org/3.12/library/sys.monitoring.html)
listen for Python start, resume, throw, return, yield and unwind.
Both counting paths saw 248,010 Python entries per rank before source
filtering. The profile hook also saw 419,526 other events.
The two mechanisms differ in scope and tool registration. These timings
cannot establish full-trace overhead.

## PyTorch tree operations

PyTorch tree helpers accounted for 77% of calls during two-GPU inference.
To isolate those calls, we ran `torch.utils._pytree.tree_map` on CPU
with CPython 3.12.13 and PyTorch 2.15.0+cu132. The
[30 timed passes per variant](pytree.csv) compare the original command,
[8abec22](https://github.com/iamtatsuki05/baseline-profiler/commit/8abec222f3eb8ecd1ab75d623a8f1c823afae50f)
(`profile`) and [ea796d8](https://github.com/iamtatsuki05/baseline-profiler/commit/ea796d8e67a70f451e6b7f98280b3a0d9d0dfa11)
(`monitoring`).

| Interval | Plain | Profile hook | Monitoring |
| --- | ---: | ---: | ---: |
| One pass | 28.8 ms | 102.7 ms | 75.9 ms |
| Command | 2.920 s | 4.147 s | 3.721 s |

Each command ran one warm-up pass and five measured passes. We took
the median within each command, then the median across six rounds.
Monitoring was faster in all six pairs but still added 164% to pass
time. Both recorders counted the same 1,317,757 calls in the driver
and tree module per command, including 8,400 calls to `tree_map`.

Run [tree.py](tree.py) in a new directory for each command. We used
`python tree.py` and `prof --trace run --no-system --no-source -- python tree.py`.
This CPU test disables hardware polling. The distributed GPU commands
keep it on.

## Worker counts on macOS

The [same two builds](python-workers.csv) had similar command times on
an M1 Max with CPython 3.12.12. We reran the [CPU commands](README.md#run-the-cpu-workloads)
with source capture and system monitoring enabled, one warm-up and six
orders. Per-function counts matched in every pair. The two-worker total
includes the launcher.

| Command | Unprofiled | Profile hook | Monitoring | Calls per trace |
| --- | ---: | ---: | ---: | ---: |
| JSON batch | 0.574 s | 0.865 s | 0.861 s | 720,247 |
| Two workers | 0.524 s | 1.850 s | 1.851 s | 14,407,225 |
