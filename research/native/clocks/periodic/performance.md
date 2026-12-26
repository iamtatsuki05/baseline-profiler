# Full capture across call rates

**The original test still exceeds 10% overhead.** This experiment separates the time in a million calls from the time to run Cargo and receive a complete report. The [clock comparison](README.md#full-recording-costs), the work-per-call sweep and the production comparison below are three separate passes. Compare each with its own uninstrumented run.

## How much work amortizes recording?

We kept one million calls and varied only the number of integers passed through `black_box` in each call to [work](../../workload.rs). The first row uses the original source. We checked the sum, the two marker functions and the call counts. Each of the 240 profiles in [320 measured commands](data/sweep.csv) recorded 1,000,006 calls, with no lost transitions or incomplete calls. The number of calls includes the six other invocations outside `work`.

Each cell compares medians over 16 rounds per mode. The plain column is in milliseconds. **Previous** and **revised** both use the system clock. **Reader** is the experimental per-CPU fit with a 10 ms initial window and deferred conversion, built on the previous revision. Body time comes from the workload's internal timer. Command time includes startup and reporting.

| Integers per call | Interval | Plain ms | Previous | Revised | Reader |
| ---: | --- | ---: | ---: | ---: | ---: |
| 256 | Body | 119.079 | +45.12% | +47.16% | +52.31% |
| 256 | Command | 146.783 | +78.19% | +77.92% | +88.08% |
| 512 | Body | 229.220 | +23.68% | +23.50% | +24.28% |
| 512 | Command | 257.058 | +47.17% | +43.84% | +51.20% |
| 1024 | Body | 448.949 | +12.35% | +12.33% | +13.53% |
| 1024 | Command | 477.209 | +25.88% | +23.14% | +27.87% |
| 2048 | Body | 888.339 | +6.48% | +6.27% | +7.66% |
| 2048 | Command | 917.311 | +13.91% | +13.41% | +15.80% |
| 4096 | Body | 1,769.155 | +3.51% | +3.62% | +4.59% |
| 4096 | Command | 1,795.019 | +7.22% | +7.02% | +9.31% |

In this grid, 2,048 was the first size below 10% for the body. The revised recorder met the target in 16 of 16 same-round body comparisons at that size and 0 of 16 command comparisons. At 4,096 the median command overhead was below 10%, with 14 of 16 paired rounds meeting the target for the revised recorder and 11 of 16 for the experimental reader. Code placement and load can change the crossover. The larger cases leave the original short-function result unchanged.

## Production reader

We compared [f9007ab](https://github.com/iamtatsuki05/baseline-profiler/commit/f9007ab) with [399ceab](https://github.com/iamtatsuki05/baseline-profiler/commit/399ceab). The revised reader checks whether calls are already ordered by start time and call ID. In order, both timeline boundaries can be read in place. Otherwise the reader still copies and partitions keys. This changes how the reader finds boundaries during compaction. Every completed instrumented function still contributes to the summary. Both builds use the same probe, queue, nanosecond clock reads and timeline policy.

Times are median milliseconds. Overhead is 100 × (profiled median / plain median − 1). Change compares the revised median with the previous median. Negative change means less elapsed time. Search `main` times come from profiles, so no plain time is available for those intervals.

| Workload | Timer | Plain | Previous | Revised | Previous overhead | Revised overhead | Change |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Loop, local | body | 119.099 | 175.931 | 174.776 | +47.72% | +46.75% | -0.66% |
| Loop, local | command | 148.319 | 273.023 | 265.917 | +84.08% | +79.29% | -2.60% |
| Loop, shared | body | 120.533 | 173.390 | 176.093 | +43.85% | +46.10% | +1.56% |
| Loop, shared | command | 152.989 | 298.084 | 298.340 | +94.84% | +95.01% | +0.09% |
| Small leaf | body | 1.439 | 73.974 | 64.287 | +5040.60% | +4367.39% | -13.10% |
| Small leaf | command | 29.990 | 194.892 | 190.265 | +549.85% | +534.42% | -2.37% |
| Tokio -j1 | main | — | 34.616 | 34.543 | — | — | -0.21% |
| Tokio -j1 | command | 53.933 | 753.703 | 748.316 | +1297.49% | +1287.50% | -0.71% |
| Tokio -j4 | main | — | 40.362 | 42.447 | — | — | +5.17% |
| Tokio -j4 | command | 57.346 | 761.255 | 749.290 | +1227.48% | +1206.61% | -1.57% |
| Dependency search -j4 | main | — | 3,057.075 | 3,019.199 | — | — | -1.24% |
| Dependency search -j4 | command | 175.765 | 3,230.797 | 3,184.434 | +1738.13% | +1711.75% | -1.44% |

[Local loop](data/local.csv) · [Shared loop](data/shared.csv) · [Small leaf](data/dense.csv) · [Tokio](data/tokio.csv) · [Dependency search](data/dependencies.csv)

The largest improvement was in the small leaf. Median cumulative queue wait dropped from 16.307 to 6.548 ms. The previous loop times ranged from 69.98 to 75.25 ms, the revised times from 60.21 to 66.22 ms. The absolute cost is still high for such short calls. Results on the original loop varied with storage and run order. Even the 13.10% reduction in small-leaf time says little about the original loop, which had zero median queue wait. The four-worker Tokio main interval got longer. The large search command ranges overlapped. Treat small changes as descriptive.

## Conditions and reproduction

All timings were collected on the same Linux Xeon Gold 6226R allocation using rustc 1.100.1. Each mode used its own warmed Cargo target directory. We rotated and reversed launch order. The ordinary command was `cargo run --release --locked --offline`. Profiling used `prof cargo --no-system --output PATH run --release --locked --offline` with source capture and the default 20,000-call timeline budget. The command includes Cargo startup, execution, symbol resolution and output. Compilation was excluded. Inlined code has no separate call boundary. Precompiled libraries without instrumentation are outside these counts.

The production comparison used 15 rounds for each loop and nine for each search. All 144 profiles in 216 commands reconciled per-function and total counts with no lost transitions or incomplete calls. Both retained shared-storage loop reports matched on the names, locations and counts of all seven functions. Sorted ripgrep outputs matched within each input. The anchor `Regex::search_half` ran 7,581 times per Tokio profile and 1,698,970 times per dependency profile. Thread scheduling and internal operations can change other counts.

To reproduce, use [the sweep instructions](lab/README.md#validation-and-extra-work-per-call) and the two revisions above. For production comparisons, follow the [loop and search instructions](../../linux/README.md#reproduce-the-loop) and the [small leaf and dependency search procedure](../../transport/README.md#reproduce). The search used ripgrep 14.1.1, Tokio 1.55.0 and a second input of 8,265 Rust files totaling 259,219,293 bytes from the vendored dependencies of f9007ab.
