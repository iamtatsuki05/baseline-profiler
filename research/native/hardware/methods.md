# Reproduce the boundary measurements

Use rustc 1.100.1, Python 3.9 or later, Git, Make, Bun and the platform tools in the [Rust guide](../../../docs/rust.md). Use a checkout containing both [the baseline](https://github.com/iamtatsuki05/baseline-profiler/commit/4960758) and [the Apple change](https://github.com/iamtatsuki05/baseline-profiler/commit/a171f9a). Keep the working directory outside a Cargo workspace and allow room for separate release builds. No hardware recording permissions are needed.

## Rebuild the measured versions

From the repository root, in Bash, run the block for your host. Each block uses the same loop driver. It creates a private directory, warms each mode once per case, and rotates the order on every round. After a full rotation it reverses the direction. Plain runs use ordinary Cargo. Profiled runs use the default timeline and source options. Each mode has its own target directory. The command timer excludes input setup and report validation. The driver checks every result and rejects unexpected recompilation. A complete pass produces `times.csv`. The driver keeps an unfinished file under `times.partial`.

### Apple silicon

```bash
set -euo pipefail
umask 077
lab="$PWD/research/native/hardware"
work=$(mktemp -d)
for revision in 4960758 a171f9a; do
    mkdir "$work/$revision"
    git archive "$revision" | tar -x -C "$work/$revision"
    (cd "$work/$revision" && make build)
done
args=(--baseline "$work/4960758/target/release/prof"
      --candidate "primary=$work/a171f9a/target/release/prof" --rounds 24)
python3 "$lab/run.py" "${args[@]}" --work "$work/release" --cases loop leaf 1 4 16
python3 "$lab/run.py" "${args[@]}" --work "$work/monitor" --system --cases loop
python3 "$lab/summary.py" "$work/release/times.csv"
python3 "$lab/summary.py" "$work/monitor/times.csv"
```

For the direct comparison after both Mac changes, build revision 1b844c5 in place of a171f9a. Use `--candidate "release=$work/1b844c5/target/release/prof" --rounds 30` and `--cases loop` for each monitor setting. Run the monitored comparison first.

### Linux x86-64

These two [research patches](lab) are alternatives built separately on 4960758. The owners version reserves queues for the first five threads. The timespec version sends seconds and nanoseconds separately and multiplies on the reader. The extra 64-bit word in each of 262,144 slots adds 2 MiB to the mapping (about 6 to 8 MiB) and increases reader and writer traffic. Both builds timestamp every entry and return and have their own queue identifiers.

```bash
set -euo pipefail
umask 077
lab="$PWD/research/native/hardware"
work=$(mktemp -d)
for mode in baseline owners timespec; do
    mkdir "$work/$mode"
    git archive 4960758 | tar -x -C "$work/$mode"
    (
        cd "$work/$mode"
        export GIT_CEILING_DIRECTORIES="$work"
        if [[ "$mode" != baseline ]]; then
            git apply --no-index "$lab/lab/$mode.patch"
        fi
        make build
    )
done
python3 "$lab/run.py" --baseline "$work/baseline/target/release/prof" \
    --candidate "owners=$work/owners/target/release/prof" \
    --candidate "timespec=$work/timespec/target/release/prof" \
    --work "$work/choose" --rounds 8
python3 "$lab/summary.py" "$work/choose/times.csv"
```

The Linux machine was a Xeon Gold 6226R with four allocated logical CPUs on two physical cores. The Mac was a shared M1 Max. Neither host was isolated. We used local storage and release builds. Host monitoring was off except for the `monitored` and `release-monitor` passes. The measurements use the clock and function-boundary behavior of each platform. No comparison between host medians isolates a hardware effect.

## Validate and interpret the data

```bash
lab="$PWD/research/native/hardware"
python3 -B -m unittest discover -s "$lab" -p test_bench.py
python3 -B "$lab/summary.py" "$lab/data/linux.csv"
python3 -B "$lab/summary.py" "$lab/data/apple.csv"
```

- [run.py](run.py) checks the workload answer, the requested monitor state, reconciled totals, named calls, source locations, complete retained intervals and nesting. Worker cases use 1,048,576 leaf calls across the specified worker count. Each worker must participate and every profile must contain the worker threads and the initiating thread. A timeline entry with an omitted parent can have a null parent.
- [summary.py](summary.py) groups observations by pass, case, monitor setting and mode. `overhead_pct` compares medians with ordinary Cargo. `change_pct` compares medians with the older profiler. `faster_than_baseline` and `within_ten_pct` count matched rounds. These descriptive measurements include outliers. They are sensitive to load and run order.
- `calls` counts all observed entries. `visible` counts events retained for display. `wait_ns` adds up overlapping waits on producers. `lost` and `incomplete` are the recorder's reported counts. Fields without a profile are empty. The data contain no captured source, absolute paths or trace addresses.

### Clock-only controls

Run `python3 research/native/hardware/hook_cost.py`. On Linux x86-64 GNU also run it with `--align`, on the same logical CPU using `taskset -c` with an allowed CPU number. Our Linux comparison used CPU 25. The script requires GNU objdump there. It checks the backward branch target relative to 32-byte boundaries in each executable. The aligned sensitivity run used `-Cllvm-args=--align-all-functions=5` for every workload executable. Do not mix those observations with the stock builds.

Each [control](hook_cost.rs) calls both hooks and discards the observations, except the plain program which has no hooks. `entry` passes the return address on entry and zero on exit. `identity` adds pthread_self. `stamp` reads the platform clock and `both` measures identity and clock together. The x86-only `ordered` mode reads the time-stamp counter and CPU identifier with RDTSCP followed by LFENCE. It performs no conversion. Run the [Intel PT experiments](pt/README.md) separately.

### Real application

Use the [ripgrep 14.1.1 commands](../linux/README.md#reproduce-the-search) and [input construction](../transport/README.md#reproduce) from revision 4960758. Keep the input directory names `../corpus` for Tokio 1.55.0 and `../sources` for the vendored Rust tree. Search the former with one and four workers and the latter with four. Warm every build, then rotate and reverse as in [run.py](run.py). The pass and mode columns of [search.csv](data/search.csv) identify which binaries participated in each comparison.

Wall time includes the full command. Only instrumented runs have a `main_ns` value. The output digest is SHA-256 of sorted output lines joined by newlines with no trailing newline. We also checked the sum of function counts, self time against inclusive time, completion and the count for Regex::search_half in regex-automata 0.4.7. The Linux build has one matching site. Mac symbolization reported two locations in src/meta/regex.rs. We checked both after discovering the difference during warmup.

| Input | Linux count or Mac line 975 (`anchor`) | Mac line 979 |
| --- | ---: | ---: |
| Tokio | 7,581 | 15,096 |
| Dependencies | 1,698,970 | 3,395,590 |

### Other experimental labels

The CSVs retain work leading to the release comparisons. They include experimental layouts whose implementations are not distributed. The replayable builds above cover the baseline, Apple release, Linux owners and timespec. The [initial Mac patch](lab/primary.patch) reproduces the earlier primary candidate on 4960758. The final Apple change scopes the updated header identifier to macOS arm64 and adds tests.

- **Linux.** `phase-normal` and `phase-aligned` compare worker code moved out of line, a thread-local identity and a direct virtual dynamic shared object (vDSO) clock call. The cache passes keep the initial thread's header pointer or a queue and identity in thread-local storage. Only passes ending in `-aligned` change function alignment.
- **Linux queues.** The 8-queue `local`, 16-queue `split` and 16-queue `stripes` experiments cache the assigned queue, with 5, 8 and 5 dedicated writers respectively. They share a total of 262,144 slots. In `quant` the `pair` and `quartet` builds keep the capacity limit near the write index and dedicate 2 or 5 of 8 queues. `balance` has five 32,768-slot dedicated queues and seven 16,384-slot shared queues. It uses spare queue storage for thread tags.
- **Mac.** `control` repeats the same recorder. `primary` dedicates the first queue. `public` moves secondary-queue code out of line. `key` reads a [private Darwin thread register](https://github.com/apple-oss-distributions/xnu/blob/main/libsyscall/os/tsd.h) as an opaque identifier. `key_primary` combines that read with a dedicated queue. `fast` also moves secondary-queue code out of line. `phase` publishes the queue lap in an address bit on aligned arm64 instructions and `key_phase` combines that with the register. `nine` adds a queue. `shared` lets workers use all eight queues while omitting the initial thread ID in queue zero.
