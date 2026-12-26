# Reproduce the isolated clock experiment

The TSC recorder is a research build for Linux x86-64. Its outputs are estimates. It is **not installed** by the normal build. Do not use the experimental binaries for production traces. Keep the recordings, which may include source snapshots, in a private directory.

The experiment uses rustc 1.100.1 with LLVM 23, Python 3.12, binutils, Bash, Git and the [ordinary build tools](../../../../../docs/quickstart.md). Use four logical CPUs in one allocation. Check RDTSCP support, permitted user access to the counter, and `sched_setaffinity` permission within that mask. The sampler rejects duplicate AUX identifiers or collisions in its 256-bucket table. Linux AUX values may include node bits. Neither the diagnostic nor the recorder assumes that AUX is a CPU array index.

## Isolated binaries

Start in a clean checkout containing the study with the history for f9007ab and 399ceab available. The following commands create a separate source tree at the measured parent revision, then copy just the inputs for another disposable build. Only that copy gets [the adapter](adapter.patch). All script paths after the build refer to the checkout containing this study.

```bash
set -eu
umask 077
work=$(mktemp -d)
study="$PWD/research/native/clocks/periodic"
lab="$study/lab"
mkdir "$work/base"
git archive f9007ab | tar -x -C "$work/base"
make -C "$work/base" build-web
(cd "$work/base" && cargo fetch --locked)
bash "$lab/build.sh" "$work/base" "$work/tools"
args=(--current "$work/tools/current" --writer "$work/tools/writer" --reader "$work/tools/reader")
python3 "$lab/measure.py" "${args[@]}" --work "$work/timings" --rounds 24
python3 "$lab/migrate.py" "${args[@]}" --work "$work/migration"
```

The script builds the two additional transfer experiments described below, runs their encoding and lookup tests and restores the reader sources in the disposable tree. It does not install any binaries. The writer and reader variants carry the same 64-generation per-CPU conversion table and reserve an extra tag array for each queue. Only the reader variant writes the tag on each transition. Both emit a diagnostic warning and a `study_clock` field in the run arguments. Conversion rejects missing, mismatched or recycled epochs. The production queue, capacity checks, hooks, symbols and report are retained. The two variants use different Cargo cache keys from the production recorder.

The **writer** converts at the hook. The **reader** converts at collection time using the generation that the hook observed. Both read the generation before RDTSCP, then issue LFENCE. A generation change during that sequence can leave an event using the previous fit. The worker publishes the new generation only after updating every CPU. Each fit uses the newest and oldest anchors in the rolling window with a 48-bit fractional scale. The lab keeps small per-update diagnostic vectors for these bounded workloads. The warm-up and calibration effort appear in command latency. Neither the startup nor the underlying clock can be inferred from the inner timer alone.

The writer and reader are exercised with `PROF_STUDY_INIT_MS=200` or `10` (the modes with suffix 10). Only the research binaries accept this environment setting. The sampler checks the allowed CPU set at launch. It does not account for dynamically adding CPUs or suspend. Keep the CPU set unchanged during the experiment.

## Validation and extra work per call

```bash
(
  cd "$work/tools/build"
  cargo test --locked --offline --release --bin prof native::audit::reject_missing_cpus_and_recycled_epochs -- --exact
  for ms in 10 200; do
    for pass in 1 2 3; do
      PROF_STUDY_INIT_MS="$ms" cargo test --locked --offline --release --bin prof native::audit::live_bounds -- --exact --nocapture
    done
  done
)
mkdir "$work/revised"
git archive 399ceab | tar -x -C "$work/revised"
make -C "$work/revised" build
python3 "$lab/measure.py" "${args[@]}" --work "$work/sweep" --sweep \
  --rounds 16 --revised "$work/revised/target/release/prof"
```

`live_bounds` uses the reader build's real publication and conversion path. It prints `check` records with kind, count, misses, maximum gap, inversions and total bracket width. `point` checks a converted counter against monotonic calls on both sides. `inverse` checks the middle monotonic read against the two converted readings. `update` is the subset spanning a generation change. `order` uses the last reference from one pair between the previous pair's second converted time and the next pair's first converted time. Subsets are correlated and cannot be added as independent samples.

The migration check expects a complete single-thread timeline with consecutive entry IDs. For each call, the program prints an interval inside the function and a longer interval around it. The script checks the observed duration against both values, including when the function changes CPU. Counts of reversed intervals also include overlapping successive calls. A zero does not establish exact nanosecond equivalence.

The sweep varies the constant in the original loop, checks the answer computed from the series sum and verifies the named function counts. Different binaries can have different instruction layouts. The sweep illustrates when recording cost can be amortized. It does not replace the 256-integer test.

## Fewer bytes per transition

Run these checks in the same shell as the original experiment. Each option compares a separate transfer mechanism against ordinary Cargo, the unchanged system clock and the short-start reader. The aligned pass adds the same LLVM flag to all four application builds. It is a sensitivity check on the placement of compiled functions.

```bash
for mode in packed common; do
  variant=("--$mode" "$work/tools/$mode")
  python3 "$lab/measure.py" "${args[@]}" "${variant[@]}" --work "$work/$mode" --rounds 24
  RUSTFLAGS=-Cllvm-args=--align-all-functions=5 python3 "$lab/measure.py" \
    "${args[@]}" "${variant[@]}" --work "$work/$mode-aligned" --rounds 24
  python3 "$lab/migrate.py" "${args[@]}" "${variant[@]}" --work "$work/$mode-migration"
done
```

Each experiment writes `cost.csv` or `migration.csv` inside the selected work directory. To inspect code placement, disassemble the four executables under each loop directory. Compare the address targeted by the loop's backwards branch. The checked-in results use rustc 1.100.1. Toolchain, link and binary layout changes can affect the offsets.

```bash
find "$work/packed/loop/target" -path '*/release/continuous' -type f -print \
  -exec objdump -d --demangle {} \; | sed -n -e '/release\/continuous$/p' -e '/<continuous::work>:/,/^$/p'
```

## Two estimates from one tick

The [paired diagnostic](paired.rs) uses the shared-fit variant's test build. It converts each counter sample once with the event's CPU and generation and once with the shared lookup. This isolates conversion differences from the spacing of independent hardware reads. Run it in the disposable tree created by `build.sh`.

```bash
(
  cd "$work/tools/build"
  export GIT_CEILING_DIRECTORIES="$work/tools"
  git apply --no-index "$lab/common.patch"
  for ms in 10 200; do
    for pass in 1 2 3; do
      PROF_STUDY_INIT_MS="$ms" cargo test --release --locked --offline --bin prof \
        native::paired::same_tick -- --exact --nocapture
    done
  done
  git apply --no-index --reverse "$lab/common.patch"
)
```

The `same_tick` records split the first CPU from the other three. Each reports the number of points, misses for each fit, points inside both brackets, disagreements within that subset, disagreements above 1 ns, maximum absolute disagreement there and total reference width. These tests use the same physical clock. They assess agreement with a reference interval and cannot identify the exact monotonic reading at the tick.
