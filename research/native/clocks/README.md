# Exact timestamps and short Rust functions

We kept the Linux `CLOCK_MONOTONIC` reading on entry and return. A calibrated counter was faster to read but failed a check against that clock. The target is at most 10% extra elapsed time relative to an ordinary release build of the same loop. The control measurements below do not produce profiles. [Full recorder measurements](results.md) include both clock reads, transfer and reporting.

The [periodic recalibration study](periodic/README.md) compares shared and per-CPU fits against the same reference readings. It includes a two-socket check, full recorder builds and a [sweep of work per call](periodic/performance.md).

The [Intel Processor Trace experiments](../hardware/pt/README.md) test which call and return edges a decoder can recover, which boundary times it can distinguish and how to validate explicit timestamps carried by PTWRITE.

## How other profilers read time

| Recorder | Clock and recording policy | Implication for this measurement |
| --- | --- | --- |
| Tracy | The [x86 hardware timer](https://github.com/wolfpld/tracy/blob/7b9b4c13729688edc45a8a35e33d8f80aef91c60/public/client/TracyProfiler.hpp) can read RDTSC. Its [timer calibration](https://github.com/wolfpld/tracy/blob/7b9b4c13729688edc45a8a35e33d8f80aef91c60/public/client/TracyProfiler.cpp) measures clock and counter deltas across a 200 ms sleep. | A single conversion factor is cheap. It cannot track subsequent changes to the operating system clock rate. |
| LLVM XRay | The [x86-64 implementation](https://github.com/llvm/llvm-project/blob/9b8fbbe26435fbbd14109ad848db29c56b2e97c7/compiler-rt/lib/xray/xray_x86_64.inc) uses RDTSCP. [Flight Data Recorder](https://github.com/llvm/llvm-project/blob/9b8fbbe26435fbbd14109ad848db29c56b2e97c7/compiler-rt/lib/xray/xray_fdr_controller.h) records CPU changes. It can discard calls below a [duration threshold](https://github.com/llvm/llvm-project/blob/9b8fbbe26435fbbd14109ad848db29c56b2e97c7/compiler-rt/lib/xray/xray_fdr_flags.inc) and [reuse buffers](https://llvm.org/docs/XRay.html#flight-data-recorder-mode). | We tested per-thread state and CPU changes. We retained all instrumented calls regardless of duration. |
| uftrace | Its [timer](https://github.com/namhyung/uftrace/blob/0339eac82d3d5865ee24fb2035f72b49c51b08ee/libmcount/internal.h) uses `clock_gettime` with a selectable clock. The [default is monotonic](https://github.com/namhyung/uftrace/blob/0339eac82d3d5865ee24fb2035f72b49c51b08ee/doc/uftrace-record.md). | This is the closest clock contract. We measured both function boundaries, with no estimated return times. |

[Linux ftrace](https://docs.kernel.org/trace/ftrace.html) also distinguishes a fast per-CPU clock from a system monotonic clock. [Perfetto](https://perfetto.dev/docs/concepts/clock-sync) records synchronization points between clock domains to align events at import time. Synchronization points alone do not specify the exact monotonic timestamp of every intervening function boundary.

These are implementation comparisons. We did not time the three tools against each other. [Intel documents ordering limitations for RDTSC](https://intel.github.io/SDM/instruction/RDTSC.html). Linux [adjusts the monotonic clock rate](https://man7.org/linux/man-pages/man3/clock_gettime.3.html). Its [vDSO implementation](https://github.com/torvalds/linux/blob/master/lib/vdso/gettimeofday.c) retries reads that race a clock update. The [x86 perf conversion fields](https://codebrowser.dev/linux/linux/arch/x86/events/core.c.html#2745) refer to the local clock and cannot generally reconstruct past monotonic timestamps.

## Counter cost and calibration

On a Xeon Gold 6226R with Linux x86-64, the kernel reported `tsc` as its current clock source. We timed two million reads per method over 15 rounds after warm-up. These numbers include the loop and consumption of each reading. They are not a hard lower bound for a different implementation.

| Method | Median time for two million reads | ns per read |
| --- | ---: | ---: |
| CLOCK_MONOTONIC | 32.98 ms | 16.49 |
| RDTSC | 14.11 ms | 7.05 |
| RDTSCP with auxiliary value | 20.67 ms | 10.34 |

[Clock diagnostic](clock.rs) · [Throughput observations](throughput.csv)

The calibration test checks one possible conversion, not the exact code of any third-party profiler. It fits an integer ratio from two pairs of TSC and monotonic readings separated by a 200 ms sleep on one logical CPU. At each endpoint we choose the narrowest of 128 brackets and use its midpoint. The test then rotates among four allocated logical CPUs, with a 1 ms sleep between samples. Each sample reads the monotonic clock, runs RDTSCP followed by LFENCE, then reads the monotonic clock again. An estimate outside that interval is inconsistent with the reference. An estimate inside the interval does not prove equality.

| Run | Outside the interval | Largest gap |
| --- | ---: | ---: |
| [1](calibration-1.csv) | 16,880 / 30,000 | 64 ns |
| [2](calibration-2.csv) | 3,190 / 30,000 | 1,307 ns |
| [3](calibration-3.csv) | 20,918 / 30,000 | 113 ns |

Across three runs, 40,988 of 90,000 estimates fell outside their brackets. The test cannot distinguish frequency changes, calibration uncertainty, CPU migration and other sources of divergence. It rejects this conversion as a transparent replacement for the existing clock.

## Isolating the clock in the original loop

Each process ran the [original loop](../workload.rs) once. It calls a function one million times, passing 256 integers through `black_box` per call. The four instrumented controls used the same LLVM instrumentation flags as the recorder. We varied the callback body in [control.rs](control.rs). The callbacks consumed the program counter or zero on return, plus the designated clock readings, and discarded the results. Each process was pinned to one logical CPU for this diagnostic only. The table reports internal elapsed time in milliseconds over 15 rounds per CPU. These are separate builds and code layout can affect timings.

| Control | Logical CPU 14 | Logical CPU 15 |
| --- | ---: | ---: |
| Plain Rust | 117.80 | 117.62 |
| Callbacks only | 119.26 | 119.30 |
| Callbacks and RDTSC | 126.80 | 126.63 |
| Callbacks and RDTSCP | 135.54 | 135.46 |
| Callbacks and CLOCK_MONOTONIC | 150.77 | 151.01 |

The [diagnostic observations](diagnostic.csv) show 28.00% and 28.38% additional time for callbacks with just the monotonic reads. The raw RDTSC controls stayed below 10% but had neither ordering guarantees at both boundaries nor an exact time conversion. They also omitted all transfer, collection and reporting.

## Repeating the clock checks

For the historical five controls and 15 rounds shown above, use [f9007ab](https://github.com/iamtatsuki05/baseline-profiler/commit/f9007ab). The current loop diagnostic adds RDTSCP followed by LFENCE, rotates and reverses the six modes in blocks and runs 18 rounds per CPU.

The diagnostic requires Linux x86-64 with both TSC instructions available and permitted. Run the calibration command inside an allocation with at least two logical CPUs. The standalone program changes only its own CPU affinity. It cycles through its current mask, so four logical CPUs reproduce the setup above. [The loop diagnostic](isolate.py) uses the first two CPUs in that mask. It requires Python 3 and the same Rust toolchain as the profiler (tested with rustc 1.100.1).

```sh
work=$(mktemp -d)
rustc --edition=2024 -O research/native/clocks/clock.rs -o "$work/clock"
"$work/clock" throughput > "$work/throughput.csv"
for i in 1 2 3; do "$work/clock" calibration > "$work/calibration-$i.csv"; done
python3 research/native/clocks/isolate.py > "$work/diagnostic.csv"
```
