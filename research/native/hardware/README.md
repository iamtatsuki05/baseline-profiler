# What does an exact function boundary cost?

The original million-call loop still exceeds **10% overhead**. We adopted a dedicated queue for the initial thread on Apple silicon and streamed macOS symbol lookup. The second change helped workloads with many distinct functions. The loop did not get consistently faster. On Linux the same two clock reads alone exceeded the budget in a separate control. We kept the existing recorder after testing the candidates on two CPU allocations.

[Hardware tracing](pt/README.md) · [Mac symbol resolution](resolve/README.md) · [Linux worker scheduling](launch/README.md) · [How to reproduce](methods.md) · [Linux runs](data/linux.csv) · [Mac runs](data/apple.csv) · [Search runs](data/search.csv) · [Clock controls](data/hooks.csv)

## What shipped

The [end-to-end Mac check](data/apple-release.csv) compares [4960758](https://github.com/iamtatsuki05/baseline-profiler/commit/4960758) directly with [1b844c5](https://github.com/iamtatsuki05/baseline-profiler/commit/1b844c5) after both changes. These are warm medians in milliseconds for 30 rounds per setting on a shared M1 Max. The rebuild matched the binary used for the line-by-line symbol tests byte for byte.

| Host monitoring | Plain body | Before | After | Final overhead | Plain command | Before | After | Final overhead |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| On | 188.614 | 225.733 | 227.424 | +20.58% | 307.604 | 513.069 | 495.977 | +61.24% |
| Off | 203.007 | 242.424 | 255.595 | +25.90% | 333.926 | 546.694 | 547.706 | +64.02% |

With monitoring on, the command median fell 3.33% while the body median rose 0.75%. With monitoring off they rose 0.19% and 5.43%. Load varied enough for the plain monitored comparison to span 142.485–281.895 ms inside the loop. The new command won 20/30 and 19/30 paired rounds, respectively. A ratio of medians can move in the opposite direction to the majority of pairs. The lower overheads below come from isolated changes in earlier passes. They cannot be added together.

Across the original trials, the [symbol experiments](resolve/README.md), the [scheduling study](launch/README.md) and this direct check, 12,847 measured commands produced 9,480 profiles. All passed the applicable output, count and recording checks. This total includes rejected variants and placement diagnostics. Clock-only controls and offline Intel PT tests are separate.

## Same workload, two timers

The [workload](../workload.rs) calls a non-inlined Rust function one million times. Each call sums 256 integers. The baseline is [4960758](https://github.com/iamtatsuki05/baseline-profiler/commit/4960758). [The Apple silicon change](https://github.com/iamtatsuki05/baseline-profiler/pull/33) stores the initial thread ID once in the header. The producer writes 16 bytes per transition on that thread, down from 24. It still takes a timestamp at each entry and exit, uses atomic reservations and shares the same 6 MiB allocation across eight queues.

All times are warm medians in milliseconds. **Body** measures the loop inside the application. **Command** includes Cargo, the target, symbol resolution and saving a report. Overhead is the ratio of each median to its plain Cargo counterpart minus one. **Hits** counts individual body pairs at or below 10% overhead.

| Host and pass | Build | Rounds | Plain body | Body | Overhead | Hits | Plain command | Command | Overhead |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| M1 Max, release-monitor | Baseline | 24 | 117.080 | 139.467 | +19.12% | 3 | 199.114 | 325.053 | +63.25% |
| M1 Max, release-monitor | Primary | 24 | 117.080 | 135.606 | +15.82% | 3 | 199.114 | 322.065 | +61.75% |
| M1 Max, release | Baseline | 24 | 117.131 | 138.961 | +18.64% | 0 | 211.459 | 330.880 | +56.47% |
| M1 Max, release | Primary | 24 | 117.131 | 135.646 | +15.81% | 0 | 211.459 | 367.596 | +73.84% |
| Xeon, quant | Baseline | 10 | 119.218 | 175.211 | +46.97% | 0 | 146.330 | 251.319 | +71.75% |
| Xeon, quant | Quartet | 10 | 119.218 | 174.753 | +46.58% | 0 | 146.330 | 250.486 | +71.18% |

Only release-monitor uses the default host monitor in this table. The Apple change reduced the loop time in 21 of 24 paired rounds with the monitor, and all 24 with it off. With monitoring off, the primary loop took 134.645–136.696 ms versus 136.813–148.680 ms for baseline. The full command took **11.10% longer** by median in that pass. The monitored command median fell 0.92%. Neither establishes a general command speedup.

The same release pass had 24 rounds each for the [tiny leaf](../transport/density.rs) and [workers](workers.rs). The primary change took the tiny leaf from 31.544 to 29.139 ms. Plain Cargo took just 1.227 ms. One, four and sixteen worker bodies changed by +3.44%, −0.94% and −1.46% relative to baseline. Reserving the first queue leaves seven for workers. An extra queue required 12.5% more queue memory and changed the loop by less than 0.1% relative to the eight-queue primary build.

## Which costs remain on Linux?

In the separate [clock controls](hook_cost.py), both callbacks run but the observations are discarded. A 116.928 ms plain loop leaves 11.69 ns per call for **all** extra work at 10%. The operating-system clock control added 34.92 ns per call. The ordered counter added 31.88 ns even before conversion to the application clock. These are differences between measured medians on one CPU. Other processors and code layouts can give different results.

| Aligned control | Body, ms | Range, ms | Overhead |
| --- | ---: | ---: | ---: |
| Plain | 116.928 | 116.739–118.050 | — |
| Boundary callbacks | 119.443 | 119.099–122.279 | +2.15% |
| Callbacks and thread identity | 123.266 | 122.959–125.443 | +5.42% |
| Callbacks and CLOCK_MONOTONIC | 151.847 | 151.256–153.521 | +29.86% |
| Callbacks, thread identity and clock | 152.144 | 151.653–153.493 | +30.12% |
| Callbacks and RDTSCP followed by LFENCE | 148.807 | 148.405–149.793 | +27.26% |

The 24-round diagnostic aligns all functions to 32 bytes, including the plain executable. Without the flag, the empty callbacks moved the hot loop by 16 bytes relative to a 32-byte boundary and measured +30.76%. We checked the backward jump in each binary. Comparing binaries without checking placement would attribute some of the layout change to the clock. Production flags are unchanged.

The reader-side conversion experiment stored a separate word for nanoseconds and increased queue storage by 2 MiB. The loop took 177.493 ms versus 174.295 ms with the ordinary layout in the eight-round choose pass. Caching the initial thread pointer helped by 1.50% in the aligned cache pass and slowed the normally linked loop by 17.68%. Four extra queue owners had a mixed effect on applications. We kept the Linux recorder unchanged. [Per-CPU recalibration](../clocks/periodic/README.md) also failed to reach the target.

## Does it help a large program?

These are four-worker ripgrep 14.1.1 searches across 8,265 Rust files totaling 259,219,293 bytes. The changes compare profiled commands against the previous profiler. Plain Cargo gives the end-to-end reference. Only profiled commands have a recorded main interval.

| Pass | Candidate | Rounds | Plain command | Baseline command | Candidate command | Change | Paired wins | Main change |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Linux | Owners | 10 | 167.706 | 3,254.623 | 3,112.544 | −4.37% | 7 | −4.51% |
| Linux repeat | Owners | 12 | 164.539 | 3,178.375 | 3,073.824 | −3.29% | 8 | −4.40% |
| Mac | Primary | 12 | 760.731 | 2,767.337 | 2,562.178 | −7.41% | 6 | −10.42% |
| Mac repeat | Primary | 18 | 599.296 | 2,001.007 | 2,011.285 | +0.51% | 8 | +1.45% |

The Linux owners build also increased the 64-worker body by **17.20%** (103.474 to 121.274 ms, slower in all eight pairs). The Mac search effect changed sign. Loads varied substantially on these shared hosts. The [raw trials](data/search.csv) include the one- and four-worker Tokio searches and all competing builds in these passes.

## Coverage and uncertainty

The 6,535 measured Cargo invocations in the original Linux, Mac and search files included 4,888 profiles. They passed output and function-count checks with zero reported losses and zero incomplete calls. Every loop profile counted 1,000,000 calls to work, one to halfway and one to finalize. The summary totals cover every instrumented transition pair. The timeline retains a bounded selection. Optimized-away, inlined and precompiled functions without hooks have no independent observation.

These measurements do not establish that instrumentation leaves individual durations unchanged. Waiting inside a child can still change its parent's time. Active worker waits can overlap. On the Mac an experimental thread-register build once measured +7.02%, then +18.18% and +13.49% on repeats. Its private ABI dependency and variable results ruled it out.

Three Xeons denied user-mode Intel Processor Trace recording. The [offline test](pt/README.md#reproduce-without-recording-privileges) distinguishes reconstructing branches from getting a time at every boundary. The Mac's M1 Max predates the [Apple Processor Trace hardware](https://developer.apple.com/videos/play/wwdc2025/308/). We have no physical trace speed result.
