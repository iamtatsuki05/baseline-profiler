# Symbol resolution on Apple silicon

These measurements predate inline frame support. The [current runner](../../../../docs/rust.md#trace-a-cargo-project-without-editing-source)
keeps the innermost frame from each group of lines returned by `atos -i`.

The macOS runner starts one `atos` process while the target runs. After capture, it streams the addresses in the summary and timeline through [standard input](https://man.freebsd.org/cgi/man.cgi?apropos=0&manpath=macOS+26.7&query=atos&sektion=1). The previous runner started a new process after exit for each batch of up to 4,096 addresses. Both pass the same image-relative offsets with `-offset -fullPath -o`.

The reader parses one line at a time so it can discard the original text of each source path after parsing it. A missing or extra line fails the report. Writes, responses and diagnostics drain concurrently. The runner still keeps the resolved frames and the tool's diagnostics in memory. Clock reads, the recorded function set, queue capacity and host monitor are unchanged.

## End-to-end measurements

Warm command medians in milliseconds on a shared M1 Max using rustc 1.100.1. The baseline is [e58b2f7](https://github.com/iamtatsuki05/baseline-profiler/commit/e58b2f7). Change compares the two profiled commands. Wins count same-round comparisons. The plain command runs Cargo without the profiler.

| Workload | Plain | Baseline | Stream | Change | Wins |
| --- | ---: | ---: | ---: | ---: | ---: |
| 10,000 distinct functions | 107.291 | 382.240 | 345.830 | −9.53% | 13/18 |
| Tokio search, one worker | 246.899 | 456.337 | 454.673 | −0.36% | 9/16 |
| Tokio search, four workers | 296.834 | 529.848 | 476.900 | −9.99% | 12/16 |
| 259 MB search, four workers | 875.274 | 2,813.387 | 2,655.130 | −5.63% | 10/16 |
| Million-call loop, monitor on | 220.421 | 322.513 | 325.624 | +0.96% | 10/24 |
| Million-call loop, monitor off | 223.281 | 324.084 | 321.141 | −0.91% | 13/24 |

[Many functions](many.csv) · [Searches](search.csv) · [Loops and worker cases](commands.csv)

Only the row marked **monitor on** used the default system metrics in this table. The function fixture ran each generated function once. Across all 36 profiled commands, all 360,000 expected name, file and line combinations matched in the summary and in call order in the timeline. Counting distinct function addresses matters here. A million calls to a single function need only one lookup for that address.

## Time inside the program

The same million-call [workload](../../workload.rs) with the host monitor took 117.111 ms plain, 135.496 ms before and 135.482 ms after in the final comparison (`order`). **Body overhead was 15.69% and command overhead was 47.73%.** With metrics off the body medians were 117.291, 135.406 and 135.424 ms. In a control with the same streaming parser but `atos` launched after target exit (`late`), the monitored body took 135.324 ms and the command took 331.410 ms.

The host load varied. The two earlier monitored comparisons measured body changes of −9.71% (`stream`) and +3.42% (`repeat`) relative to the previous profiler. In the repeat without monitoring, body time rose 7.77% while command time fell 4.13%. Four-worker microbenchmark command time rose 6.32% and 6.95% in those two passes, then fell 7.76% in the order check. Running the symbolizer alongside the application can compete for CPU and storage. A faster command alone cannot demonstrate less interference.

The recorded main interval for the 259 MB search fell from 2,283.155 to 2,177.949 ms, with just 8 of 16 paired wins. The median of the per-run differences between command time and main time fell from 540.100 to 468.463 ms. That difference also includes Cargo, launch and saving the report. We cannot ascribe it all to symbol resolution.

## Reproduce

Build e58b2f7 and the revision containing this experiment with `make build` in separate checkouts. Set `BEFORE` and `AFTER` to the absolute paths of the corresponding release executables. Run the commands from the newer checkout on a Mac. The fixture generates distinct non-inlined functions with known source lines. It checks their return sum, order, counts and source locations, and rejects incomplete captures.

```bash
set -euo pipefail
umask 077
lab="$PWD/research/native/hardware"
work=$(mktemp -d)
python3 "$lab/resolve/many.py" --before "$BEFORE" --after "$AFTER" --work "$work/many"
args=(--baseline "$BEFORE" --candidate "lines=$AFTER" --rounds 30)
python3 "$lab/run.py" "${args[@]}" --work "$work/monitored" --system --cases loop
python3 "$lab/run.py" "${args[@]}" --work "$work/unmonitored" --cases loop 4
python3 "$lab/summary.py" "$work/monitored/times.csv"
```

The two loop commands reproduce the `repeat` comparison. Use the [search procedure](../methods.md#real-application) for the other workloads. Each mode warmed once. The trials rotate and reverse the order. In `commands.csv` and `search.csv`, `baseline` is the profiler with the dedicated initial queue, `lines` is the new reader and `original` is the older 4960758 reference. The `pilot` used an experimental `buffered` version that kept all output text. The `stream` pass replaced it with the line reader. In the `order` pass the fourth mode `late` replaced the older reference. For the final search rows use `pass=stream`.

Across these files, 1,860 measured commands produced 1,368 profiles. All had reconciled function counts, zero reported losses and zero incomplete calls. These are paired measurements of these fixtures. The results do not imply a general 10% overhead bound.
