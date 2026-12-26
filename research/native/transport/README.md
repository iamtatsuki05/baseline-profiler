# Clock and queue measurements on Linux

The revised recorder cut the time spent inside a loop of very short calls by 26.08% and the full command time for a large four-worker search by 12.85%. **It missed the 10% overhead target.** On the original loop of one million calls, the instrumented body took slightly longer on both file systems.

The benefit was largest when the reader struggled to keep up. Median queue wait fell from 43.23 to 15.87 ms on the small leaf loop and from 12.39 to 9.95 seconds across the workers on the large search. Wait times overlap across threads. The original loop had zero median queue wait in both builds. Its shared-storage plain median was higher in this run than in the previous study. Comparing the new overhead with the historical 46% directly would overstate the improvement.

## Paired results

Medians are in milliseconds. Overhead is the ratio of the instrumented and plain medians minus one. Change compares revised and previous instrumented medians. Negative change means less time. An em dash means there is no matching timer. Small differences can reflect noise. The large percentages on short commands include reporting and symbol lookup.

| Workload | Timer | Plain | Previous | Revised | Previous overhead | Revised overhead | Change |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Loop, local | loop | 119.25 | 172.69 | 173.29 | +44.81% | +45.32% | +0.35% |
| Loop, local | command | 146.75 | 254.57 | 249.19 | +73.48% | +69.81% | -2.11% |
| Loop, shared | loop | 128.37 | 173.73 | 174.92 | +35.33% | +36.26% | +0.68% |
| Loop, shared | command | 172.63 | 314.38 | 313.69 | +82.11% | +81.71% | -0.22% |
| Small leaf | loop | 1.44 | 99.62 | 73.65 | +6822.33% | +5017.18% | -26.08% |
| Small leaf | command | 28.96 | 179.47 | 170.21 | +519.63% | +487.64% | -5.16% |
| Tokio -j1 | main | — | 35.92 | 33.82 | — | — | -5.85% |
| Tokio -j1 | command | 53.44 | 636.38 | 633.26 | +1090.90% | +1085.06% | -0.49% |
| Tokio -j4 | main | — | 37.28 | 35.56 | — | — | -4.62% |
| Tokio -j4 | command | 53.86 | 640.03 | 632.14 | +1088.36% | +1073.72% | -1.23% |
| Dependency tree -j4 | main | — | 3,951.35 | 3,427.82 | — | — | -13.25% |
| Dependency tree -j4 | command | 171.22 | 4,120.07 | 3,590.76 | +2306.34% | +1997.19% | -12.85% |

[Local loop](local.csv) · [Shared loop](shared.csv) · [Small leaf](density.csv) · [Tokio](tokio.csv) · [Dependency tree](dependencies.csv) · [Clock reads](clock.csv)

## Measurement conditions

We used one shared Linux x86-64 node with an Intel Xeon Gold 6226R, four allocated logical CPUs and rustc 1.100.1. We compared [7a40987](https://github.com/iamtatsuki05/baseline-profiler/commit/7a40987) with [d3c434d](https://github.com/iamtatsuki05/baseline-profiler/commit/d3c434d). No benchmark time includes an initial compilation. Every mode had its own warm Cargo target directory. We rotated and reversed launch order after one warm-up per mode. Each loop has 15 measured rounds. Each search has nine. The times reflect this allocation and include host variability.

The ordinary command is `cargo run --release --locked --offline`. Both profiler builds use `prof cargo --no-system --output PATH run --release --locked --offline` with source snapshots and the default 20,000-call timeline budget. The command interval includes starting Cargo, the program, symbol resolution and writing the report. The loop timer is inside the program. For ripgrep the `main` interval comes from each profile, so there is no uninstrumented value in that row.

We timed 216 commands. All 144 profiles reported zero lost transitions and zero incomplete calls. Each sum of function counts matched its profile total. Each loop returned the expected answer and recorded exactly one million calls to the tested function. We compared sorted search output and checked the same anchor count for every profile of an input. Randomized internal operations and parallel scheduling can change the remaining counts. These checks do not imply identical timings or instruction layout.

## Clock and transport

- Both boundaries still read `CLOCK_MONOTONIC`. The entry reading follows any queue wait, and the exit reading precedes it. The Linux call writes directly to previously uninitialized timespec storage. The probe checks the call result before using it. No sampling, interpolation or conversion from uncalibrated cycles is used.
- The dedicated Linux x86-64 queue writes the timestamp and full program counter in two 64-bit words. Its thread identifier is available in the header. Other lanes store a third word in a separate array. This reduces primary row writes from 24 to 16 bytes. The mapping remains about 6 MiB.
- Each Linux slot publishes the lap in the high bit of its nonnegative nanosecond timestamp. The reader can reject stale entries without clearing slots. It returns capacity in batches. The producer still waits before overwriting an unread slot. Linux timestamps above the signed 64-bit nanosecond range are rejected.
- Two consecutive rows can be processed together only when they are an entry and a return on the same thread. Both timestamps survive. Other calls use the normal per-thread stack. Aggregates include every completed instrumented function. Timelines still compact long recordings, selecting boundaries by start time and ID. A scratch vector of keys adds up to 625 KiB of key data at the default budget.
- A separate [clock diagnostic](clock.rs) timed two million reads in 15 rounds. The Linux C library took 32.98 ms and a direct virtual dynamic shared object (vDSO) call took 31.61 ms. A paired integration trial with direct lookup raised loop overhead from 44.80% to 69.53%. The placement of the target loop also changed, so we cannot attribute the increase to that clock alone. The shipped code uses the C library. The clock diagnostic is neither a strict lower bound nor a quantity to subtract from a profile.

## Reproduce

Build both profiler revisions with `make build`. Keep absolute paths to their executables in `BEFORE` and `AFTER`. For the [original loop](../workload.rs), follow [the Linux instructions](../linux/README.md#reproduce-the-loop) with a new `WORK` path on each file system. The [small leaf](density.rs) uses the same launch sequence in a separate Cargo package named `density`, with `1000000` as the sole argument. Check `density::leaf` and the returned value 1499999500000. To repeat the standalone clock diagnostic on Linux x86-64 with glibc, compile `clock.rs` using `rustc --edition=2024 -O`.

For the small searches, repeat [the ripgrep procedure](../linux/README.md#reproduce-the-search) on local storage with Tokio 1.55.0. The search function was called 7,581 times per profile. For the large search, vendor the root Cargo.lock dependencies with `cargo vendor --locked`. From each vendored package copy the regular, non-symlink `src/**/*.rs` files to a new tree preserving package names and relative paths. Use this tree as the input with four workers. The input had 8,265 files and 259,219,293 bytes. There were 1,698,970 calls to `Regex::search_half` per profile. Keep traces private because they can contain source code.
