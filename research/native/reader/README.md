# Full-run aggregation under load

The [reader change](https://github.com/iamtatsuki05/baseline-profiler/commit/b6bae13) helped when queues filled. It did little for a single thread with a fast reader. **Neither host met the 10% loop overhead target.** The baseline is [a7b610e](https://github.com/iamtatsuki05/baseline-profiler/commit/a7b610e).

The new reader gives the first address in each of 256 slots its own counters. Other addresses go to a map keyed by the full address. This costs 8 KiB per recording while collecting. A single address never has two sets of totals. The timeline still thins blocks by powers of two, now using a bit mask. The hooks, timestamps, thread queues, compiler options and default 20,000-call timeline budget are unchanged. The retained timeline can be smaller than the full set of calls.

The [ordered reader experiment](ordered/README.md) checks whether faster timeline processing also speeds up the profiled application. It includes a direct replay of the same completion order.

## One million calls

[Loop observations](loop.csv), trial `reader`. Each time is the median of 15 warm runs in milliseconds. The overhead is the ratio of the two body medians minus one. The [same loop](../workload.rs) sums 256 integers per call. It checks the result and the profiled runs check one million calls to `work`, one call each to `halfway` and `finalize`, and zero lost transitions or incomplete calls.

| Host | Plain body | Previous | Reader | Previous overhead | Reader overhead |
| --- | ---: | ---: | ---: | ---: | ---: |
| Apple M1 Max, macOS | 116.814 | 137.505 | 137.573 | 17.71% | 17.77% |
| Xeon Gold 6226R, Linux | 122.013 | 185.410 | 185.014 | 51.96% | 51.64% |

The full commands took 291, 589 and 591 ms on macOS and 156, 447 and 456 ms on Linux, respectively. Median cumulative queue wait was zero on macOS. On Linux it fell from 0.771 ms to zero. Even an infinitely fast reader could remove very little wait from this particular loop. The two instrumented versions use the same target executable, including both clock reads per call.

## Applications

[Application observations](applications.csv), trial `reader`. The same M1 Max ran the [nine-round application suite](../README.md#reproduce). Times are medians in milliseconds. `main` is the recorded interval in each instrumented build. The command columns include Cargo, startup, symbolization and report writing. The ordinary binary has no matching `main` timer.

| Workload | Previous main | Reader main | Plain command | Previous command | Reader command |
| --- | ---: | ---: | ---: | ---: | ---: |
| Loop (internal timer) | 137.69 | 137.58 | 266 | 667 | 672 |
| ripgrep, Tokio, 1 thread | 68.35 | 68.92 | 353 | 763 | 858 |
| ripgrep, Tokio, 4 threads | 21.24 | 20.41 | 308 | 640 | 594 |
| ripgrep, dependencies, 4 threads | 239.48 | 224.00 | 397 | 838 | 801 |
| pulldown-cmark | 26.25 | 21.35 | 207 | 561 | 520 |

For Markdown, median `main` fell 18.7% and cumulative queue wait fell from 11.93 to 7.52 ms. For the 46.27 MB search, `main` fell 6.5% and cumulative queue wait fell from 349 to 306 ms. Workers can wait concurrently. The wall-time ranges overlap, and the single-thread search had a higher command median. These shared-host results do not establish a general speedup.

All 135 outputs matched within each case after normalizing parallel search order and excluding the loop timer. All 90 profiles reconciled function counts to the total and had zero lost transitions and incomplete calls. The deterministic checks matched on every run (22,677 or 487,618 searches, 20,887 tree appends). Counts for internal operations can vary. One of the 18 small parallel searches had one additional hash table function call. The large search had the same 1,113 function keys and 1,083 stable counts across all 18 profiles.

## Rejected hook change

The [intermediate experiment](https://github.com/iamtatsuki05/baseline-profiler/commit/cfc6b26) specialized the two callbacks and moved cold paths out of line. The Linux loop median increased from 187.21 to 219.01 ms. The first M1 trial ran under heavy load (plain 274.81 ms, previous 300.99 ms, experiment 329.64 ms). A second M1 trial gave 117.16, 138.85 and 137.25 ms. We restored the original hooks. The CSVs keep these trials separate as `hook-1`, `hook-2` and `hook`. In each trial `before` is a7b610e, `after` is the candidate for that trial and `plain` is uninstrumented Cargo.

## Reproduce

Use rustc 1.100.1, Python 3.10 or newer and the platform tools in the [Rust guide](../../../docs/rust.md). Build a7b610e and b6bae13 with `make build` in separate checkouts. Run the following from the checkout containing this script, setting the two paths to the release executables. It uses one warm-up per mode and rotates and reverses the order for 15 rounds. Keep recordings private.

```sh
work=$(mktemp -d)
python3 research/native/reader/loop.py --before "$BEFORE" --after "$AFTER" --work "$work/case"
```

Use the [application procedure](../README.md#reproduce) with the same two profiler paths for the second table. The raw command observations include startup variability. The application suite also launches the plain executable separately to record a diagnostic process duration.
