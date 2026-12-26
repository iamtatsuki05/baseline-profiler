# Reading the same calls faster

**A faster timeline replay did not make the full search faster.** We kept the reader from [399ceab](https://github.com/iamtatsuki05/baseline-profiler/commit/399ceab) for this comparison. The experimental version reduced the time waiting for a full queue on the smallest functions. On a 259 MB source search, its full command took 4.31% longer. We did not adopt this change.

All builds in the reader comparison used the same compiler hooks, queue size and monotonic clock at both boundaries. The [per-CPU clock experiments](../../clocks/periodic/README.md) are separate. None of the reader builds use calibrated timestamps.

## What changed in the experiments?

- **Ordered** is the reference. During timeline compaction it reads the two cutoffs directly if the records are already ordered by start time and call ID. It selects the largest self-time spike in the middle in a separate pass.
- **Edges** checks the two ends first. When the middle is in order it finds the spike in the same pass. If any pair is out of order it discards the partial maximum and partitions by timestamp and ID. It checks edge membership only for calls that might beat the current maximum.
- **Small** adds a parent representation to Edges. Each call stores the distance to its parent ID. A parent always predates its child, leaving zero for roots. On the measured target, this reduces the buffered record from 72 to 64 bytes. The queue format is identical across builds. The JSON still contains the original parent ID, or null for a root or an omitted parent.

## Full commands

[Direct comparison](commands.csv) on a Linux x86-64 Xeon Gold 6226R with two physical cores, four logical CPUs and rustc 1.100.1. We rotated and reversed the order of plain Cargo, Ordered and Small, with 24 measured rounds per case following one warm-up per mode. **Change** compares Small with Ordered. **Overhead** compares Small with plain Cargo. Both use ratios of median times in milliseconds. **Faster** counts rounds where Small was faster than Ordered. Command time includes startup, execution, symbol resolution and writing the report. Search main intervals come from the traces.

The runs used `--no-system` except for the row pair labeled **host metrics**, which used the ordinary monitor. A profile includes a full count of completed instrumented calls and a bounded timeline. The default 20,000-call timeline budget does not cap these counts. Inlined functions and precompiled dependencies without hooks have no independent observations.

| Case | Interval | Plain | Ordered | Small | Change | Overhead | Faster |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Local loop | body | 119.864 | 174.955 | 175.052 | +0.06% | +46.04% | 13/24 |
| Local loop | command | 149.086 | 264.174 | 264.380 | +0.08% | +77.33% | 11/24 |
| Local loop, host metrics | body | 119.414 | 206.122 | 208.323 | +1.07% | +74.45% | 11/24 |
| Local loop, host metrics | command | 148.669 | 299.434 | 292.396 | -2.35% | +96.68% | 15/24 |
| Shared loop | body | 127.203 | 174.708 | 176.076 | +0.78% | +38.42% | 9/24 |
| Shared loop | command | 170.120 | 302.269 | 304.702 | +0.81% | +79.11% | 11/24 |
| Small leaf | body | 1.441 | 64.433 | 63.016 | -2.20% | +4273.90% | 17/24 |
| Small leaf | command | 30.065 | 177.911 | 178.207 | +0.17% | +492.74% | 11/24 |
| Tokio -j1 | main | — | 33.364 | 33.817 | +1.36% | — | 10/24 |
| Tokio -j1 | command | 52.891 | 658.454 | 656.284 | -0.33% | +1140.82% | 12/24 |
| Tokio -j4 | main | — | 38.068 | 37.055 | -2.66% | — | 13/24 |
| Tokio -j4 | command | 54.316 | 671.612 | 669.210 | -0.36% | +1132.06% | 10/24 |
| Dependencies -j4 | main | — | 3,091.991 | 3,215.182 | +3.98% | — | 7/24 |
| Dependencies -j4 | command | 172.168 | 3,251.238 | 3,391.317 | +4.31% | +1869.77% | 7/24 |

Across 504 commands, all 336 profiles reported zero lost transitions and zero incomplete calls. Per-function counts reconciled with the totals. Each loop returned the expected result and recorded one million calls to its tested function. For ripgrep, the sorted outputs agreed within each input. The search anchor ran 7,581 times on Tokio and 1,698,970 times on the dependency tree. Other counts can vary with execution order.

Median cumulative queue wait on the small leaf fell from 6.935 to 5.002 ms. On the large search it increased from 8.78 to 9.18 seconds across the workers. These waits overlap. The search had about 36.5 million calls per run. Speeding up one stage of a concurrent profiler does not determine the end-to-end cost.

The [preceding comparisons](aggregation.csv) include the intermediate Edges version. In the first pass (`repeat`), its large search command took 0.70% less time than Ordered. In the second pass (`five`), it took 6.29% more. The initial build in that file is [f9007ab](https://github.com/iamtatsuki05/baseline-profiler/commit/f9007ab). The passes used 16 and 20 rounds per loop and eight and ten per search respectively. We followed up with the direct comparison above to avoid choosing a result from a single favorable run.

## Replay

We saved only the call ID, start time and self time used for selection. The input preserves completion order across the five threads of each four-worker search. All three readers consumed the same triples in blocks of 131,072. We compared the stride and every retained triple after each block. All passes checked the final retained triples. In the first two passes the driver reset the stride before its last comparison. The verified pass also preserved and checked the stride after final compaction. A mismatch aborts the replay.

[Replay times](playback.csv) cover input decoding, constructing records, timeline insertion, compaction and the final ID sort. They exclude file reads, comparison of results, queue synchronization, function totals, symbolization and reporting. The original trace capture also wrote the triples to disk, so that capture is excluded from the command table. Each pass has 12 timed rounds per mode. All times are median milliseconds. The second pass added checks of the fields filled with synthetic values. The final pass uses the published driver. Only the final pass reports `final_stride` in the CSV. **Change** compares Small with Ordered.

| Pass | Input | Calls | Retained | Ordered | Edges | Small | Change | Faster |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| pilot | tokio | 257,487 | 14,599 | 10.961 | 10.928 | 9.765 | -10.91% | 12/12 |
| pilot | deps | 36,494,680 | 15,949 | 1,192.223 | 1,192.544 | 1,081.612 | -9.28% | 12/12 |
| replay | tokio | 257,487 | 14,599 | 12.337 | 12.493 | 11.431 | -7.34% | 9/12 |
| replay | deps | 36,494,680 | 15,949 | 1,241.240 | 1,254.270 | 1,168.120 | -5.89% | 12/12 |
| verified | tokio | 257,487 | 14,599 | 11.409 | 10.808 | 10.573 | -7.33% | 10/12 |
| verified | deps | 36,494,680 | 15,949 | 1,296.824 | 1,243.530 | 1,169.295 | -9.83% | 12/12 |

## Effect of work per call

The [sweep](sweep.csv) uses the original one million calls with five loop lengths and 16 rounds per mode. **Plain** is the median time in milliseconds. The percentages are overheads relative to the corresponding plain median. **TSC** is the separate short-start per-CPU reader, which uses estimated timestamps. **Hits** counts paired rounds where Small stayed within 10% of the plain time. The larger cases change the amount of work. Only 256 matches the original target.

| Integers | Plain body | Ordered | Small | TSC | Hits | Plain command | Ordered | Small | TSC | Hits |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 256 | 119.027 | +45.71% | +46.23% | +49.11% | 0/16 | 146.729 | +77.84% | +79.05% | +88.08% | 0/16 |
| 512 | 229.278 | +23.60% | +23.45% | +25.38% | 0/16 | 256.402 | +43.25% | +41.62% | +50.11% | 0/16 |
| 1024 | 449.053 | +12.24% | +12.29% | +14.17% | 1/16 | 475.974 | +25.74% | +23.17% | +28.73% | 0/16 |
| 2048 | 888.814 | +6.13% | +6.20% | +7.02% | 16/16 | 917.011 | +13.79% | +13.54% | +15.81% | 0/16 |
| 4096 | 1,767.233 | +3.42% | +3.37% | +4.13% | 16/16 | 1,796.488 | +7.30% | +6.53% | +8.64% | 16/16 |

## Function counter collisions

A separate experiment held the direct table at 2,048 slots. The reference checks one slot and sends collisions to a map keyed by the full function address. In the two variants ending in **4**, the reader checks up to four consecutive slots before using the same map. The scan wraps at the end. It stops on a matching or empty slot and never evicts a previous address. The [comparison](collisions.csv) has 20 rotated rounds per loop and ten per search with the system monitor disabled. We included plain Cargo in the rotation. Each change is relative to the corresponding single-slot build.

| Case | Interval | Ordered ms | Ordered4 ms | Small ms | Small4 ms | Ordered change | Small change |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Original loop | body | 174.538 | 173.582 | 174.677 | 174.269 | -0.55% | -0.23% |
| Original loop | command | 266.697 | 265.371 | 266.003 | 265.357 | -0.50% | -0.24% |
| Small leaf | body | 65.171 | 67.829 | 62.403 | 63.473 | +4.08% | +1.72% |
| Small leaf | command | 185.180 | 184.943 | 177.492 | 182.544 | -0.13% | +2.85% |
| Tokio -j1 | main | 33.177 | 33.420 | 33.922 | 33.360 | +0.73% | -1.66% |
| Tokio -j1 | command | 661.488 | 664.162 | 665.295 | 665.187 | +0.40% | -0.02% |
| Tokio -j4 | main | 40.426 | 43.199 | 42.088 | 41.096 | +6.86% | -2.36% |
| Tokio -j4 | command | 747.154 | 756.086 | 754.732 | 744.305 | +1.20% | -1.38% |
| Dependencies -j4 | main | 3,195.457 | 3,257.285 | 3,316.114 | 3,323.773 | +1.93% | +0.23% |
| Dependencies -j4 | command | 3,385.581 | 3,444.018 | 3,509.790 | 3,485.541 | +1.73% | -0.69% |

The extra lookups shortened the original body by less than 1% on both variants. With the smallest leaf they increased elapsed body time by 4.08% on Ordered and 1.72% on Small. The dependency search command took 1.73% longer on Ordered4 than on Ordered. These results did not justify changing the lookup policy.

For the effect of enabling monitoring, see the [host monitor experiment](monitor.md). The [reproduction guide](reproduce.md) covers the isolated builds, comparisons and replay.
