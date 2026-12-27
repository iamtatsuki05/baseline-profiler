# Rust capture cost

The [boundary experiments](hardware/README.md) separate clock and queue costs, compare the Apple silicon recorder and test [Intel Processor Trace](hardware/pt/README.md).

The [Linux clock study](clocks/README.md) compares monotonic timestamps with CPU counters. Its [paired results](clocks/results.md) measure full capture. The [per-CPU recalibration study](clocks/periodic/README.md) tests periodic updates, CPU migration and the [cost across different call rates](clocks/periodic/performance.md).

The [clock and queue benchmark](transport/README.md) measures the cost of recording and processing every transition on Linux.

The [Linux measurements](linux/README.md) cover hook cost, Cargo startup, symbol resolution and the 10% target.

See the [follow-up on reader performance](reader/README.md) for the Linux and macOS loop results and new application measurements. The [GPT-2 benchmark](../gpu/README.md) reports synchronized GPU workloads and command times separately.

The native recorder added **17.9%** to the median time of a million-call loop on an Apple M1 Max. The previous recorder added 27.9% on the same run of the benchmark. In a four-thread search of 46.27 MB of Rust source, median time for the full profiling command fell from 1,129 ms to 708 ms.

This compares [the previous recorder](https://github.com/iamtatsuki05/baseline-profiler/commit/1e5ef12) and [the revised recorder](https://github.com/iamtatsuki05/baseline-profiler/commit/f7a6367). The two versions used the same compiler, instrumentation flags and event budget. Each workload had one warm-up per mode and nine measured rounds, rotating and reversing the order of ordinary Cargo, previous recorder and revised recorder. All builds were release builds. The runs used warm build caches, default source settings, 20,000 timeline details and `--no-system`.

## What the user waits for

Each cell gives the median and the observed minimum to maximum in milliseconds, measured around the entire command. This includes Cargo startup, running the program, and, for the profiled modes, symbol resolution and JSON output. Compilation was warmed up separately. The last column compares the medians of the two profiling commands.

| Workload | Ordinary Cargo | Previous | Revised | Reduction |
| --- | ---: | ---: | ---: | ---: |
| One million calls | 420 (254–456) | 625 (543–905) | 460 (411–681) | 26.5% |
| ripgrep, Tokio, 1 thread | 347 (312–481) | 620 (577–744) | 574 (520–666) | 7.5% |
| ripgrep, Tokio, 4 threads | 360 (316–477) | 661 (630–811) | 591 (488–657) | 10.6% |
| ripgrep, dependencies, 4 threads | 448 (360–513) | 1,129 (1,035–1,269) | 708 (621–797) | 37.3% |
| pulldown-cmark | 274 (163–370) | 565 (478–645) | 461 (324–480) | 18.5% |

## Inside the target

The [loop](workload.rs) sums 256 black-boxed integers per call. Its internal timer measured 117.104 ms (116.83–134.71) without profiling, 149.811 ms (148.57–158.07) before and 138.024 ms (137.71–164.89) after. Added time is the difference of the two medians divided by the ordinary median. The added time per call fell from 32.7 ns to 20.9 ns. The earlier 26% figure came from a separate session.

The two real applications ran without source edits. Their recorded outer `main` intervals exclude process startup and reporting. Only instrumented builds produce that interval. These columns compare the two recorders, so they do not measure overhead against an uninstrumented `main`.

| Application and input | Previous main, ms | Revised main, ms | Calls checked on each run |
| --- | ---: | ---: | ---: |
| ripgrep 14.1.1, Tokio, 1 thread | 41.0 (39.7–47.4) | 36.7 (32.6–41.4) | 22,677 searches |
| ripgrep 14.1.1, Tokio, 4 threads | 34.6 (33.0–40.4) | 22.6 (19.4–28.2) | 22,677 searches |
| ripgrep 14.1.1, dependencies, 4 threads | 507.4 (471.0–641.1) | 244.6 (231.4–286.2) | 487,618 searches |
| pulldown-cmark 0.12.2, Tokio Markdown | 36.7 (36.0–53.5) | 26.1 (25.6–30.6) | 20,887 tree appends |

The [raw observations](runs.csv) also contain `process_ms`. The profiler times spawn to exit, including startup. For ordinary Cargo this field is a separate direct executable launch timed by Python. It is a diagnostic, not a matched inner timer. For example, the median profiled process duration for the small single-thread search increased from 254 to 333 ms despite a shorter main interval. Startup varied under load.

## Coverage and limits

- ripgrep counted lines matching `pub|async|await` in Tokio 1.55.0's `src` tree (384 files, 3,759,233 bytes) and in 3,902 Rust files from this project's registry dependencies (46,273,564 bytes). The parser converted three Tokio Markdown files (225,786 bytes) to HTML.
- The 135 measured command outputs agreed within each workload. The check sorted ripgrep output lines to allow parallel ordering. HTML matched byte for byte. The loop returned the same numerical result. All 90 profiled runs reported zero lost transitions and zero incomplete calls. Function totals reconciled on each run.
- All versions saw the same set of function keys per workload. Individual counts varied for some keys, including internal hash table operations. For the large search, 1,086 of 1,113 keys had identical counts in all 18 recordings. The two real application checks above use `Regex::search_half` and `Tree::append`. They cannot prove identical timing or execution paths for every invocation.
- The shared queue mapping grows from about 1.5 MiB to 6 MiB. On the large search, median cumulative queue wait increased from 0 to 343 ms across producers. Workers can wait concurrently. This sum cannot be subtracted from wall time. Blocking and instrumentation still influence parent intervals. Use uninstrumented runs for speedup claims.
- The machine was shared and busy. The ranges describe this run, not confidence intervals. Some ranges overlap substantially. No Linux or Windows speedup is inferred. Individual timeline intervals can be compacted as before. The summary still includes all completed instrumented calls.

## Reproduce

Use macOS arm64, rustc 1.100.1, Bun 1.5.0, Python 3.10 or newer and Xcode Command Line Tools. Run from the repository root with the default host and Cargo target directory. Use a new directory for each measurement. The script writes local recordings containing source snapshots. Keep them private.

```sh
work=$(mktemp -d)
git worktree add --detach "$work/before" 1e5ef12
make -C "$work/before" build
make build
cargo fetch --locked --target aarch64-apple-darwin
cargo info ripgrep@14.1.1
cargo info pulldown-cmark@0.12.2
cargo info tokio@1.55.0
python3 research/native/bench.py --work "$work/cases" --stage research/native/workload.rs
for package in ripgrep-14.1.1 pulldown-cmark-0.12.2; do
  (cd "$work/cases/$package" && cargo fetch --locked --target aarch64-apple-darwin)
done
python3 research/native/bench.py --work "$work/cases" \
  --before "$work/before/target/release/prof" --after target/release/prof --rounds 9
git worktree remove "$work/before"
```

The CSV checked in here omits the local filenames of the per-run count tables. The script saves those tables next to the raw recordings for inspection. The dependency corpus follows the checked-out Cargo.lock. Use the lockfile at the revised commit to repeat these inputs.
