# Linux recording cost

The one-million-call loop and the short search commands remain above the 10% overhead target. The main improvements are a faster reservation on the initial thread and less time waiting for symbol resolution after exit.

Times are medians in milliseconds. Overhead compares each profiler with ordinary Cargo. Change compares the revised profiler with the previous one. Negative change means less elapsed time. Each loop measurement uses 15 rounds. Each search uses nine.

| Interval | Plain | Previous | Revised | Previous overhead | Revised overhead | Change |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Loop body, local | 119.44 | 187.42 | 175.04 | +56.91% | +46.55% | -6.61% |
| Loop command, local | 147.83 | 365.04 | 261.76 | +146.93% | +77.07% | -28.29% |
| Loop body, shared | 120.36 | 189.44 | 176.15 | +57.40% | +46.36% | -7.02% |
| Loop command, shared | 154.31 | 419.60 | 307.54 | +171.92% | +99.30% | -26.71% |
| ripgrep main, -j1 | — | 35.31 | 35.56 | — | — | +0.69% |
| ripgrep command, -j1 | 54.01 | 703.78 | 665.27 | +1203.06% | +1131.76% | -5.47% |
| ripgrep main, -j4 | — | 36.04 | 39.82 | — | — | +10.49% |
| ripgrep command, -j4 | 54.16 | 718.51 | 678.39 | +1226.60% | +1152.52% | -5.58% |

[Local loop](local.csv) · [Shared loop](shared.csv) · [Search](search.csv) · [Symbol resolution](symbols.csv)

The four-thread search spent 3.78 ms longer in `main` even though the command finished 40.12 ms sooner. Median aggregate queue wait rose from 42.44 to 49.89 ms. Overlapping symbolization with the application can increase CPU contention. The observed command gains do not establish a general reduction in the cost of each function call.

All 96 profiles in these comparisons had zero lost transitions and zero incomplete calls. Counts summed to the reported total on every run. The loop returned the expected value and the profiler recorded one million calls to `work` each time. All 54 search outputs agreed after sorting. Each search profile counted 7,581 calls to `Regex::search_half`. Randomized internal operations and scheduling can change other counts. The search command includes reading a binary with debug information and writing a multi-megabyte profile. Its uninstrumented command can be very short.

## What changed

- On Linux x86-64, only the initial pthread can write to the first queue. It reserves an entry with one aligned `xadd` instruction. Writers on the other seven queues still use a locked atomic reservation. The shared mapping retains eight queues with 32,768 entries each.
- Cargo metadata, the compiler version and the symbolizer check run concurrently. Missing executables and invalid Cargo settings still prevent launch. Cargo selects and runs the requested binary.
- On Linux, one `addr2line` process starts during the target run. A query for the ELF entry point warms the debug information. Its answer is discarded. All observed addresses then go through the same process, with concurrent pipe reads and writes. This uses CPU and memory during capture and can affect target timing. The symbolizer keeps no cross-run cache.
- Direct counters increased from 256 to 2,048 slots. This costs an extra 56 KiB per capture. Distinct addresses that collide are still tracked separately in the full map.

## Conditions

We compared [bb171bc](https://github.com/iamtatsuki05/baseline-profiler/commit/bb171bc) with [714608e](https://github.com/iamtatsuki05/baseline-profiler/commit/714608e). These paired results use Linux x86-64, an Intel Xeon Gold 6226R, rustc 1.100.1 and four logical CPUs on a shared node. Each mode has its own warmed target directory. Alternating profiler executable paths in one shared target can invalidate Cargo's compiler-information cache. Earlier results with a shared target are a separate experiment. Plain runs used stock Cargo. The earlier 51.64% figure came from a separate session. The paired previous version measured 57.40% here on shared storage.

The commands used release mode and offline dependencies. Each comparison warmed each mode once, rotated launch order and reversed it on alternate rounds. The profiled commands used `--no-system`, source snapshots and the default 20,000-call timeline budget. Source-built Rust code gets entry and exit hooks. The recorder still reads the monotonic clock at both boundaries. Optimized-away functions and uninstrumented binaries have no separate hooks. The timeline can be compacted, and its size is independent of the exact count of completed instrumented calls.

## Two focused measurements

- Two million consecutive `clock_gettime(CLOCK_MONOTONIC)` reads took a median of 32.6 ms over 15 runs. At the measured plain loop speed the 10% budget is about 12 ms for the million calls. Reads in a running program can overlap other work. This diagnostic is neither a lower bound nor a correction to subtract from a profile.
- On a separate ELF executable with 10,000 distinct functions and line information, the previous and revised Rust resolvers returned identical names and paths with line numbers for every address. Median time for the complete resolver fell from 75.89 to 35.53 ms across ten alternating rounds after warm-up. This includes reading the ELF header and reaping the symbolizer, with no simultaneous application work.

## Reproduce the loop

Build the reference and the revision separately using `make build`. Set `BEFORE` and `AFTER` to the absolute paths to the two `target/release/prof` binaries. Use the same toolchain for both. Run the following from the new checkout, once on node-local storage and once on shared storage with both executables and the workspace on the selected file system.

```sh
python3 research/native/reader/loop.py --before "$BEFORE" --after "$AFTER" --work "$WORK"
```

Use a fresh path for `WORK`. Check `$WORK/loop.csv`. The script checks the result, one million calls to `work`, one call each to `halfway` and `finalize`, zero lost transitions, zero incomplete calls, and agreement between per-function counts and the total. The application timer excludes process launch and reporting. The command timer includes Cargo, execution, symbol resolution and durable JSON output.

## Reproduce the search

Use an unmodified ripgrep 14.1.1 crate on local storage. Copy the `src` directory from Tokio 1.55.0 to `../corpus` next to the ripgrep directory. Fetch the locked dependencies before running offline. From the ripgrep root, run the three commands below with `J=1` and then `J=4`. Set `OUT` to a private directory outside the source tree and use a new `I` for each round. Warm up each build first, then rotate and reverse the order as in [the loop driver](../reader/loop.py) for nine rounds per thread count.

```bash
args=(run --release --locked --offline -- "-j$J" -c --no-heading --no-config --no-ignore --color never 'pub|async|await' ../corpus)
CARGO_TARGET_DIR="$PWD/target/plain" cargo "${args[@]}"
CARGO_TARGET_DIR="$PWD/target/before" "$BEFORE" cargo --no-system --output "$OUT/$J-$I-before.json" "${args[@]}"
CARGO_TARGET_DIR="$PWD/target/after" "$AFTER" cargo --no-system --output "$OUT/$J-$I-after.json" "${args[@]}"
```

The harness captured stdout and stderr in memory, stopped the command timer, sorted the 368 result lines and compared their digest without a trailing newline. The recorded `main` interval is available only in the instrumented runs. Thread queue wait is cumulative across threads and can exceed elapsed time.
