# Per-CPU TSC recalibration

**Periodic refitting improved agreement with the system clock. It did not meet the 10% time budget.** A shared fit also worked well with frequent updates, including across two sockets. The fastest per-CPU variant in the primary experiment took 47.89% longer than plain Rust on the original million-call loop. The production clock added 45.63% in the same comparison. [Additional transfer experiments](transfer.md) reduced bytes per event without reaching the target. On Linux, the production recorder still timestamps both boundaries with `CLOCK_MONOTONIC`. The counter experiment is confined to disposable builds.

## What we tested

The primary experiment used an Intel Xeon Gold 6226R, Linux x86-64, rustc 1.100.1, and four logical CPUs on two physical cores on one socket. The kernel clock source was `tsc`. The allocation exposed constant and nonstop TSC and RDTSCP. Additional clock checks crossed two sockets. We did not test suspend, clock-source changes or virtual machine migration.

- **TSC** is the CPU time-stamp counter. Plain RDTSC does not identify a CPU. The experiment uses [RDTSCP](https://intel.github.io/SDM/instruction/RDTSCP.html) with [LFENCE](https://intel.github.io/SDM/instruction/LFENCE.html) after the read to order subsequent instructions. We verify the complete TSC_AUX value for each pinned CPU. On this server the identifiers included additional high bits.
- **Clock contract.** The reference is the system monotonic clock in nanoseconds. A CPU-specific offset can account for stable differences between cores. A new slope can track rate changes. Linux can [adjust the monotonic multiplier](https://github.com/torvalds/linux/blob/master/kernel/time/timekeeping.c) while a program runs. Calibration estimates a mapping. It does not supply the exact kernel state at each past event.
- **Prior work.** [TSCNS](https://github.com/MengRao/tscns/blob/master/tscns.h) periodically revisits its conversion, while [quanta](https://docs.rs/quanta/0.13.0/src/quanta/lib.rs.html) reuses a global calibration. [Abseil](https://github.com/abseil/abseil-cpp/blob/master/absl/time/clock.cc) describes periodic resampling, including the risk of stale conversions. We compared these ideas under our own clock contract. We did not benchmark those libraries. See the [earlier profiler comparison](../README.md#how-other-profilers-read-time) for Tracy, LLVM XRay and uftrace.

## Accuracy on held-out events

In each epoch, the sampler visits every allowed CPU. It takes 16 counter readings, each bracketed by two monotonic reads, choosing the narrowest bracket per CPU for calibration. It pairs the counter with the midpoint in integer nanoseconds. Validation uses four **other** readings in that epoch. All methods replay exactly the same validation samples. A global fit uses CPU index 0 for all events. Local fits use each reading's CPU.

We ran three passes without added pressure and three more with three CPU workers on the same allocation. Each pass had 1,000 lead-in epochs, 30,000 test epochs and an ending calibration. The test targets an epoch every millisecond. Calibration intervals are in **samples**, since scheduling delays can stretch them. The nominal 10-sample update actually took a median of 10.000–10.001 ms per pass without added pressure and 28.614–29.977 ms under pressure. The longest observed per-CPU interval at this setting was 74.687 ms.

The table counts predictions outside the monotonic bracket, out of 360,000 per column. The 10-sample rolling comparison was selected before measuring. Each fixed fit joins the anchor at the start of validation to the one 200 epochs earlier. Rebase moves the time origin but keeps the initial slope. Rolling refits the slope over the previous 200 epochs, or over one full refresh period when that is longer. Interpolation requires the next anchor and only applies offline.

| Model | Refresh, samples | Shared | Per CPU | Shared, busy | Per CPU, busy |
| --- | ---: | ---: | ---: | ---: | ---: |
| Fixed | — | 298,850 | 196,023 | 320,650 | 286,639 |
| Rebase | 10 | 0 | 0 | 0 | 0 |
| Rolling | 1 | 0 | 0 | 0 | 0 |
| Rolling | 10 | 0 | 0 | 0 | 0 |
| Rolling | 100 | 0 | 0 | 582 | 609 |
| Rolling | 1,000 | 0 | 0 | 18,791 | 18,744 |
| Interpolate | 100 | 0 | 0 | 0 | 0 |
| Interpolate | 1,000 | 0 | 0 | 10,418 | 10,470 |

[Without added load](data/standard.csv) · [With added load](data/busy.csv)

**A prediction can be wrong by several nanoseconds and still fall inside the bracket.** The median bracket width ranged from 94 to 95 ns without pressure and 35 to 40 ns under pressure. A miss measures distance outside the bracket. Samples in the same run share calibration points. Do not count them as independent statistical trials. The reference can use the same hardware counter, so this does not establish absolute accuracy against an independent physical clock.

For each condition and policy, `same` and `switch` compare 90,000 intervals on one CPU or across a forced CPU change. If start and finish readings have reference brackets [a, b] and [c, d], the allowed duration is [c − b, d − a]. We retain negative estimates as failures. `between` uses all consecutive test epochs. The `update_to_*` rows break out the subset at refresh boundaries by destination CPU. They overlap with `between` and should not be added to it. The per-CPU 10-sample rolling method had no duration misses or reversals in these checks, including 8,997 update-crossing intervals per condition.

## Is one fit per CPU necessary?

The following additional allocations tested different CPU models and topologies. All used the same x86-64 binary source and three passes per configuration. Each row describes 360,000 held-out points. The counts are predictions outside the reference bracket. Columns headed **rolling** use a refresh every 10 samples and a 200-sample fit. Numbers for the two Gold rows are repeated from the main experiment.

| Allocation | Fixed shared | Fixed per CPU | Rolling shared | Rolling per CPU | Median bracket width by run |
| --- | ---: | ---: | ---: | ---: | ---: |
| [Gold 6226R, four logical CPUs](data/standard.csv) | 298,850 | 196,023 | 0 | 0 | 94–95 ns |
| [Gold 6226R, added load](data/busy.csv) | 320,650 | 286,639 | 0 | 0 | 35–40 ns |
| [Silver 4510, four cores](data/silver4510.csv) | 225,561 | 253,497 | 0 | 0 | 177–179 ns |
| [Silver 4210, four cores](data/silver4210.csv) | 102,013 | 180,009 | 0 | 0 | 146–165 ns |
| [Silver 4210, two sockets, eight cores](data/dual4210.csv) | 77,620 | 81,954 | 0 | 0 | 164–165 ns |

Across the five configurations, the fixed shared conversion missed 1,024,694 of 1,800,000 brackets and the fixed per-CPU conversion missed 998,122. The largest gaps outside a bracket were 7,148 and 7,339 ns respectively, both under load. Both 10-sample rolling methods stayed within the brackets throughout. Repositioning only the origin every 10 samples while keeping each original slope also passed this test. These counts describe this mix of runs and pressure conditions. They are not an estimate of an error rate on other machines.

The last allocation had two CPUs on one socket and six on the other. Cycling through adjacent CPUs in that mask crosses sockets on two of eight transitions, so 22,500 of its 90,000 forced changes crossed sockets. At the 10-sample setting neither rolling method produced a duration outside the allowed interval. We could not resolve a benefit from maintaining distinct per-CPU fits at this precision. Under the fixed policy differences in initial slope estimates can accumulate across CPUs. Treat differences between allocations as descriptive, since the loads, timings, CPU models and bracket widths varied.

## Full recording costs

The [research adapter](lab/README.md) records both boundaries of every instrumented call with the same queue, stack, report and timeline rules as the reference. One sampler thread visits all four allowed CPUs, publishing a set of fits every 10 ms when scheduled. It uses at most 20 refresh intervals of history to fit the slope. The short start initializes after one interval and grows the window up to 20. Each event uses its original generation and CPU. The writer version converts on the measured thread. The reader version sends the raw counter and a generation/CPU tag through shared memory for conversion during collection. It adds an eight-byte tag to the data written for each transition.

The [cost experiment](data/cost.csv) used 24 rotated rounds per mode and workload. Medians are milliseconds. The timer inside the unchanged [million-call loop](../../workload.rs) includes concurrent recalibration but excludes startup and report writing. Command time includes both. Each comparison is against the corresponding uninstrumented median. The sampler's CPU time overlaps application execution. It must not be subtracted from elapsed time.

| Clock | Initial calibration | Loop | Overhead | Command | Overhead | Sampler CPU |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Plain | — | 119.214 | — | 147.183 | — | — |
| System monotonic | — | 173.610 | +45.63% | 259.908 | +76.59% | — |
| Writer | 200.693 | 181.381 | +52.15% | 468.124 | +218.06% | 6.840 |
| Reader | 200.690 | 180.371 | +51.30% | 472.277 | +220.88% | 6.840 |
| Writer, short start | 10.375 | 180.505 | +51.41% | 278.044 | +88.91% | 2.264 |
| Reader, short start | 10.412 | 176.300 | +47.89% | 269.060 | +82.81% | 2.165 |

The time outside the workload timer also matters. Subtracting the body time from the command time in each run and then taking the median gave 28.062 ms for plain Cargo, 86.974 ms for the system clock and 98.000 ms for the short-start reader. These intervals include startup, finalization and reporting. They do not isolate any one phase.

In the short-start reader, the middle half of same-round loop overheads ranged from 44.06% to 51.58%, versus 45.02% to 46.33% for the system clock. These quartiles use linear interpolation over the 24 ratios in each series. None of the five recording modes met the 10% target in any of its 24 loop rounds.

Moving conversion off the measured thread did not remove the ordered counter read or the extra traffic. On the [small leaf](../../transport/density.rs), the short-start reader took 96.130 ms versus 73.468 ms for the production clock and 1.402 ms for the plain loop. Its median queue wait was 50.626 ms compared with 16.509 ms for the production clock.

The primary 288 measured commands included 240 profiles. They all passed output, coverage and interval checks, with exactly one million calls to each workload's tested function. Every experimental loop profile had at least 16 measured update commits inside the recorded `main` interval. The short leaf had at least seven. `in_main` counts only commits whose before/after system readings were strictly inside the recorded main span. It does not imply that a particular function used both generations.

## Clock-only controls

[The controls](data/control.csv) isolate the exact original loop from link, export and collection. They use two logical CPUs separately, 18 rounds each, in milliseconds. They discard all observations. They cannot establish the speed of a profiler.

| Timing only | CPU 23 | CPU 24 |
| --- | ---: | ---: |
| Plain | 117.886 | 118.066 |
| Empty hook | 119.422 | 119.507 |
| Unordered RDTSC | 126.841 | 127.045 |
| RDTSCP | 135.686 | 135.812 |
| RDTSCP then LFENCE | 150.237 | 150.198 |
| System monotonic | 151.023 | 151.252 |

Even before recording, the ordered CPU-identifying read added 27.44% and 27.22% in this diagnostic. Bare RDTSC added about 7.6% but provides neither atomic CPU identification nor equivalent ordering. In the primary full comparison a 119.214 ms plain loop leaves 11.92 ns per call for all profiling work at 10% overhead. The two ordered reads with callbacks in the controls added 32.35 and 32.13 ns per call relative to their own plain loops. These are measurements of particular binaries on this allocation. They are neither a hardware lower bound nor a correction to subtract from a profile.

## Checks with a running sampler

- [Live bounds](data/live.csv) reports three runs per startup window. Across the six passes 491,520,000 counter reads stayed in their reference brackets. Their mean width was about 98 ns. Only 230 closely spaced pairs actually crossed a calibration generation. The other observations should not be read as 491 million independent refresh tests.
- [Migration](data/migration.csv) records 30,000 calls per launch, alternating calls that remain pinned with calls that change CPU inside the function. Five modes ran five times. All 750,000 durations fell between the inner and outer application timers, with no observed reversal.
- A new fit can still move an estimate backwards for the **same counter value**. At a refresh, we project the new anchor through the previous fit and compare it with the new estimate at that tick. Negative corrections occurred in 3,197 of 10,288 comparisons across the 192 experimental timing runs. The largest absolute correction was 10 ns. The corrections compare two mathematical mappings at the same tick. We observed no backwards events in these runs. The adapter fails on an invalid mapping or negative elapsed interval.

When we applied the two mappings to [the same counter value](transfer.md#what-the-brackets-can-hide), they differed at 47.5% of the 61,440,000 readings even though both were within the reference interval. The maximum difference was 8 ns. This does not tell us which estimate was closer.

See [the separate work-per-call and production results](performance.md) for the regimes where total overhead fell below 10%.

## Reproduction

Use Linux x86-64 with RDTSCP and a fixed CPU allocation. The diagnostics change only their own affinity inside the existing mask. Run from the repository root with Python 3.12 and rustc 1.100.1. The optional stress test uses three busy workers on a four-CPU allocation. Do not run it on a login node.

```bash
set -eu
work=$(mktemp -d)
study=research/native/clocks
rustc --edition=2024 -O "$study/clock.rs" -o "$work/clock"
rustc --edition=2024 --test "$study/clock.rs" -o "$work/tests"
"$work/tests"
for i in 1 2 3; do "$work/clock" periodic > "$work/run-$i.csv"; done
python3 "$study/isolate.py" > "$work/controls.csv"
python3 "$study/periodic/stress.py" "$work/clock" "$work/loaded"
```

The checked-in files add a one-based run number to the repeated accuracy measurements. Quantiles are nearest ranks per pass. Summary counts add the three passes. The [isolated recorder instructions](lab/README.md) describe the full builds, transfer variants, live checks, migration and the work-per-call sweep.
