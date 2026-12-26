# Reproduce the reader comparisons

Use a full checkout containing [399ceab](https://github.com/iamtatsuki05/baseline-profiler/commit/399ceab). The commands below are for Bash, Linux x86-64, rustc 1.100.1 with LLVM 23, Python 3.12 and the [regular build tools](../../../../docs/quickstart.md). We used four logical CPUs on two physical cores. Keep the output private. Ordinary profiles can contain source text. The temporary binary streams contain IDs and timing information. The larger stream alone used about 876 MB.

## Isolated builds

Start at the repository root. Only the disposable trees receive the [edge scan](edges.patch), [parent encoding](small.patch) and [stream recorder](record.patch). The **spool** executable requires a fresh `BENCH_ORDER_FILE` on every run and is only used to prepare input. Do not use it in the command timings.

```bash
set -euo pipefail
umask 077
lab=$PWD/research/native/reader/ordered
work=$(mktemp -d)
for build in ordered edges small spool; do
  mkdir "$work/$build"
  git archive 399ceab | tar -x -C "$work/$build"
  (
    cd "$work/$build"
    export GIT_CEILING_DIRECTORIES="$work"
    case "$build" in
      edges) git apply --no-index "$lab/edges.patch" ;;
      small)
        git apply --no-index "$lab/edges.patch"
        git apply --no-index "$lab/small.patch"
        ;;
      spool) git apply --no-index "$lab/record.patch" ;;
    esac
    make build
  )
done
before=$work/ordered/target/release/prof
after=$work/small/target/release/prof
```

## Timed commands

The [loop driver](../loop.py) creates its own package. It requires a destination that does not yet exist and uses a separate Cargo target directory for each mode. The `--system` option belongs to the benchmark driver. It runs the profiler with its default monitoring and checks for samples.

```bash
args=(--before "$before" --after "$after" --rounds 24)
python3 "$lab/../loop.py" "${args[@]}" --work "$work/loop"
python3 "$lab/../loop.py" "${args[@]}" --work "$work/monitored" --system
```

For the shared-storage case, copy both executables to the shared file system and repeat the unmonitored command with a new work directory on that file system. For the leaf and searches, follow the [small leaf and dependency procedure](../../transport/README.md#reproduce) and [ripgrep instructions](../../linux/README.md#reproduce-the-search) with 24 measured rounds. Use ripgrep 14.1.1, Tokio 1.55.0 and the root lockfile from f9007ab. The dependency input contained 8,265 Rust files and 259,219,293 bytes.

Each three-mode run starts with one warm-up per mode. Rotate plain, before and after by the zero-based round number modulo three, then reverse on odd rounds. Verify the workload output, the sum of function counts, completion, losses and the search anchor in the [results](README.md). Background load, instruction placement and thread scheduling can affect timings. For the work-per-call grid follow the [clock study sweep](../../clocks/periodic/lab/README.md#validation-and-extra-work-per-call) with Ordered as `--current` and Small as `--revised`.

## Four-slot control

For each disposable build of Ordered and Small, the additional control changes only the index lookup in `Capture::complete` in `src/native/collect.rs`. Replace `let (pc, direct) = &mut self.direct[slot(frame.pc)];` with the following block. Keep the subsequent assignment and map handling. Rebuild each copy and use distinct Cargo target directories.

```rust
let mut index = slot(frame.pc);
for _ in 1..4 {
    let key = self.direct[index].0;
    if key == frame.pc || key == 0 {
        break;
    }
    index = (index + 1) % DIRECT_SLOTS;
}
let (pc, direct) = &mut self.direct[index];
```

For this control only, rotate the order plain, Small, Ordered, Ordered4, Small4 by the round number modulo five and reverse it in alternate blocks of five rounds.

## Replay the same decisions

After preparing the inputs, set `RG` to the absolute path of the ripgrep source tree. Place the Tokio source tree at `../corpus` and the dependency tree at `../sources` relative to that checkout. Keep traces and build outputs outside the input directories.

```bash
: "${RG:?set the ripgrep source directory}"
for input in corpus sources; do
  (
    cd "$RG"
    BENCH_ORDER_FILE="$work/$input.bin" CARGO_TARGET_DIR="$work/spool-target" \
      "$work/spool/target/release/prof" cargo --no-system --output "$work/$input.json" \
      run --release --locked --offline -- -j4 -c --no-heading --no-config --no-ignore \
      --color never 'pub|async|await' "../$input" > "$work/$input.txt"
  )
  python3 - "$work/$input" <<'PY'
import json, pathlib, sys
base = pathlib.Path(sys.argv[1])
report = json.loads(base.with_suffix(".json").read_bytes())
summary = report["profile"]["summary"]
assert report["status"] == "completed"
assert summary["lost_transitions"] == summary["incomplete_calls"] == 0
assert base.with_suffix(".bin").stat().st_size == summary["total_calls"] * 24
PY
done
bash "$lab/replay.sh" "$work/corpus.bin" "$work/sources.bin" > "$work/results.csv"
```

The [replay script](replay.sh) extracts the three timeline implementations from the fixed source and patches into a temporary directory, compiles [the driver](replay.rs) and compares retained IDs, starts, self times and stride after each block. Each little-endian triple is 24 bytes. The driver supplies deterministic placeholders for fields that selection does not read. It cannot reconstruct the original call graph. A fresh recording can have a different completion order and different self times. Compare the algorithms on **the same pair of streams**.
