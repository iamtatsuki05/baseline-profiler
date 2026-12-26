# Full recording with the monotonic clock

**The original million-call loop missed the 10% overhead target.** On local storage, the previous recorder added 45.69% and the new one added 45.71%. Neither version blocked on a full queue in the median run. The [clock-only control](README.md#isolating-the-clock-in-the-original-loop) already added about 28% without storing events. That is a measurement of this implementation and machine, not a universal bound.

The largest improvement came from a four-worker ripgrep search over 259 MB. The command took 3.12 seconds with the revised recorder, down from 3.42 seconds. The same search without recording took 166 ms. Cumulative queue wait across the workers decreased from 9.33 to 8.26 seconds. Waits can overlap. They cannot be subtracted from wall time.

Plain loop time varied by file system and run. The change from the historical 46% to 35.91% in the shared-storage row is mostly due to its slower plain run. The paired previous recorder was also at 36.07% in that experiment.

## Reading the comparison

Each cell is the median elapsed time in milliseconds. Overhead compares the measured median with plain Cargo. Change compares the new and previous profiler medians. A negative change means less time. The application timer excludes Cargo startup and output. Only instrumented searches provide a `main` interval, so those rows compare two profilers and leave overhead blank.

| Workload | Interval | Plain | Previous | Revised | Previous overhead | Revised overhead | Change |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Loop on local disk | body | 119.519 | 174.124 | 174.155 | +45.69% | +45.71% | +0.02% |
| Loop on local disk | command | 149.645 | 261.211 | 261.205 | +74.55% | +74.55% | 0.00% |
| Loop on shared storage | body | 127.753 | 173.837 | 173.624 | +36.07% | +35.91% | -0.12% |
| Loop on shared storage | command | 172.898 | 324.039 | 320.584 | +87.42% | +85.42% | -1.07% |
| Small leaf | body | 1.443 | 73.415 | 72.465 | +4989.04% | +4923.18% | -1.29% |
| Small leaf | command | 28.200 | 172.633 | 173.037 | +512.17% | +513.60% | +0.23% |
| Tokio -j1 | main | — | 33.414 | 32.816 | — | — | -1.79% |
| Tokio -j1 | command | 53.094 | 649.246 | 641.564 | +1122.83% | +1108.36% | -1.18% |
| Tokio -j4 | main | — | 36.066 | 34.149 | — | — | -5.32% |
| Tokio -j4 | command | 54.118 | 646.753 | 645.551 | +1095.09% | +1092.87% | -0.19% |
| Dependencies -j4 | main | — | 3,266.603 | 2,944.866 | — | — | -9.85% |
| Dependencies -j4 | command | 166.209 | 3,419.710 | 3,118.010 | +1957.47% | +1775.95% | -8.82% |

[Local loop](local.csv) · [Shared loop](shared.csv) · [Small leaf](dense.csv) · [Tokio](tokio.csv) · [Dependency tree](dependencies.csv)

## What changed

The probe reserves space before writing anything. On entry it now stores the program counter and any required thread ID before reading the clock. The release store of the timestamp remains the publication point. A return is timestamped before any queue wait. On Linux x86-64, a blocked writer yields, polls for progress with up to 64 processor pause hints, then rechecks the queue before reading the stall clock again. This changes watchdog polling only. The probe still timestamps both boundaries with the platform clock and the two-second stall check remains in force.

The [clock study](README.md) explains why we rejected fixed-factor cycle conversion. We also tested separate worker dispatch, thread-local state and reader lookahead. A short sleep after a full queue reduced elapsed time in one large search trial. It would introduce a system call that a restricted process may be unable to make. We kept the existing system call requirements.

## Conditions and checks

We compared [caa9c2c](https://github.com/iamtatsuki05/baseline-profiler/commit/caa9c2c) and [246ac36](https://github.com/iamtatsuki05/baseline-profiler/commit/246ac36) on the same Xeon Gold 6226R allocation with four logical CPUs under Linux, using rustc 1.100.1. Each mode used a separate warmed Cargo target. Compilation was excluded. Plain runs used ordinary Cargo. Captures used `--no-system`, default sources and the default 20,000-call timeline budget. We kept the full function summaries. Counts are for hooks on compiled Rust functions, including source-built dependencies. The compiler can inline functions. Other runtimes and precompiled libraries do not get hooks.

After exploratory comparisons, we repeated the selected build against the reference. The table uses this confirmation pass only. Mode order rotated and reversed between rounds. The loops ran for 15 rounds per mode. Each ripgrep search ran for nine. The allocation was shared. Observed ranges overlap and small differences can arise from load or instruction placement.

Across 216 timed commands, all 144 instrumented runs had zero lost transitions and zero incomplete calls. Counts reconciled with the totals. The loop results matched the expected answers with one million calls in every profile. Sorted search results agreed within each input. The anchor function ran 7,581 times for Tokio and 1,698,970 times for the dependency tree. A separate test brackets 12 traced calls with the caller's timer and an inner timer in the callee, checking each recorded duration against both bounds.

Use the [loop and search instructions](../linux/README.md#reproduce-the-loop) with the two profiler builds above. Repeat the [small leaf and dependency tree procedure](../transport/README.md#reproduce) using the root lockfile at caa9c2c. The large input consisted of 8,265 Rust files with 259,219,293 bytes. Cumulative queue wait adds up across threads and can exceed wall time.
