# Timing a Rust command

Keep the profiler at one path and warm up each command once. If you are
testing two profiler builds, give each its own Cargo target directory.
Changing the path between runs can add startup work even when Cargo
does not recompile the target.

We used [eb85ac5](https://github.com/iamtatsuki05/baseline-profiler/commit/eb85ac505caaa56ed4418e397dd5b103b36b0d03)
and rustc 1.100.1. The [loop](../native/workload.rs) calls `work` one
million times. In every loop trace we checked the result, counted
one million calls to `work` and one each to `halfway` and `finalize`.
The loop CSVs give the minimum and maximum `work` counts and the total
lost transitions and incomplete calls across the four traces in each
round. We kept the default timeline budget and enabled host monitoring
except where stated.

## Shared Cargo targets

On each host we made two byte-identical copies of the profiler, A and B.
We tried all 120 orders of five commands. One ran plain Cargo. Each copy
ran once with a shared target directory and once with its own. We warmed
up all five before timing. The hosts were an M1 Max Mac and a Linux
server with a Xeon Gold 6226R. The Linux tests used four logical CPUs and
shared storage.

The table shows medians in milliseconds. Each plain median uses 120 runs.
Each trace median pools 240 runs from A and B. Overhead compares the
separate-directory median with the plain median.

| Host | Timer | Plain | Shared | Separate | Overhead |
| --- | --- | ---: | ---: | ---: | ---: |
| Mac | Loop | 117.182 | 135.412 | 135.302 | +15.46% |
| Mac | Command | 195.433 | 471.667 | 301.400 | +54.22% |
| Linux | Loop | 125.084 | 226.541 | 222.181 | +77.63% |
| Linux | Command | 165.109 | 434.636 | 361.023 | +118.66% |

On both hosts the contents of Cargo's `.rustc_info.json` changed on all
181 runs that switched the profiler path in the shared directory. They
stayed the same on the other 59 and all 240 runs in separate directories.
This test measured command time and file changes. It does not attribute
the entire time difference to a particular Cargo operation.

[Trial times and order](cargo-cache.csv) use nanoseconds. A value of 1 in
a `cache_changed` column means the file changed during that command.
The [earlier comparisons](README.md#rust-commands) also alternated
profiler paths. Their command times include any resulting startup work.

### Repeat the comparison

From a new Rust binary project named `continuous`, copy the loop above
to `src/main.rs` and run `cargo generate-lockfile --offline`. Set `PROF` to
the absolute path of your build. The commands below show one order. Rotate
the order between rounds and give each report a new name.

```sh
out=$(mktemp -d)
cp "$PROF" "$out/a"
cp "$PROF" "$out/b"
CARGO_TARGET_DIR="$out/plain" cargo run --release --locked --offline -- 1000000
for pair in shared/a shared/b first/a second/b; do
  CARGO_TARGET_DIR="$out/${pair%/*}" "$out/${pair#*/}" cargo \
    --output "$out/${pair%/*}-${pair#*/}.json" run --release --locked --offline -- 1000000
done
```

## Function placement

In a separate Linux test we set
`RUSTFLAGS=-Cllvm-args=--align-all-functions=5` on both plain and traced
commands. We used separate build directories for each layout. In the
default build the loop started at an offset of 0 modulo 32 bytes in the
plain executable and 16 in the instrumented executable. With 32-byte
function alignment both loops started at 0 modulo 32.

The [36 rounds](alignment.csv) balanced command positions and ordered
pairs of consecutive commands within rounds. We ran plain Cargo, the full
tracer and the tracer without host monitoring (`trace_off`) for each layout.

| Layout | Plain loop | Traced loop | Overhead | Plain command | Traced command |
| --- | ---: | ---: | ---: | ---: | ---: |
| Default | 125.675 | 230.873 | +83.71% | 166.373 | 371.821 |
| Aligned | 125.186 | 180.521 | +44.20% | 166.929 | 320.988 |

Medians are in milliseconds. Both traces in the table include host
monitoring. The aligned trace ran the loop faster in 34 of 36 rounds.
With monitoring off, loop overhead was +64.12% and +39.19% respectively.
All 144 traces exceeded 10% overhead on the loop.
Changing function alignment affects code throughout the binary.

We repeated the [ripgrep search](../native/linux/README.md#reproduce-the-search)
on shared storage with monitoring on. We tested both layouts on plain and
traced builds in all 24 orders for each worker count. All 192 commands
returned the same 368 lines after sorting. We checked the output during
each trial, joining sorted lines with a newline and no trailing newline.
The SHA-256 digest was
`d66f885ad5d6399f615ef3a176857b32c91a50e792bd828b0b048941454e66ad`.
All 96 recordings counted 7,581
entries at `Regex::search_half` line 975 with no incomplete calls or
lost transitions.

| Workers | Plain, default | Plain, aligned | Traced, default | Traced, aligned |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 391.337 | 381.874 | 867.541 | 896.421 |
| 4 | 261.630 | 258.717 | 892.298 | 921.565 |

These are whole-command medians in milliseconds. The aligned trace
finished faster in only 4 of 24 single-worker rounds and 6 of 24
four-worker rounds. We kept the default compiler settings.
[Search results](rg-alignment.csv) include each command's position, times
in nanoseconds and the per-trace call checks.
