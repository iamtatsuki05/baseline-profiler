# When the profiler competes with the target

On one Linux allocation the same million-call loop took about **174 ms without host metrics and 210 ms with them**. Ordinary Cargo took about 119 ms. The recorder reported no queue wait in the median run of either condition. We tested how much of the difference could be recovered while retaining both the platform clock and host monitoring.

**We kept the existing Linux scheduling policy.** The improvement on two physical cores reversed on four physical cores, and the large search slowed down in both two-core trials. No experiment met the 10% overhead target on the million-call loop.

All measurements below used rustc 1.100.1. Unless specified, Linux runs used one Xeon Gold 6226R with four allocated logical CPUs on two physical cores. The Mac comparison used a shared M1 Max. All machines had other users or workloads. The [boundary methods](../methods.md) describe the programs, output checks, coverage limits and order rotation. Times are warm medians in milliseconds. Overhead compares medians with ordinary Cargo in the same pass. Change compares the two profiled modes. No condition altered the device query or requested additional machine privileges.

## Can the writer check its status and mapping in one load?

The [experimental writer](single.patch) publishes a single pointer. It uses two impossible mapping addresses for the initializing and stopped states. The production recorder uses a separate status byte and mapping pointer. Both timestamp every instrumented entry and exit. We checked the publication race in a separate 16,384-iteration fixture on each platform.

| Host and pass | Rounds | Plain body | Normal recorder | One load | Normal overhead | One-load overhead |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Xeon, initial | 16 | 119.107 | 172.986 | 204.710 | +45.24% | +71.87% |
| Xeon, monitor | 24 | 119.516 | 209.959 | 255.920 | +75.67% | +114.13% |
| Xeon, repeat | 24 | 119.163 | 173.393 | 205.404 | +45.51% | +72.37% |
| M1 Max, monitor | 24 | 116.968 | 148.092 | 149.928 | +26.61% | +28.18% |
| M1 Max, off | 24 | 144.859 | 164.200 | 168.260 | +13.35% | +16.15% |

[Linux observations](probe.csv) · [Apple observations](apple-probe.csv)

The [Linux baseline](https://github.com/iamtatsuki05/baseline-profiler/commit/4960758) and `revised`, the normal recorder in this table, produced [byte-identical probe objects](producer-checks.json) with matching SHA-256 digests. The revised driver included the Apple queue change and an intermediate macOS symbolizer. The Linux hot loop began on a 32-byte boundary in plain, baseline and revised executables. The single-load change shifted it by 16 bytes in every pass. As the [alignment control](../README.md#which-costs-remain-on-linux) shows, the observed difference cannot be attributed solely to the number of loads. On the Mac the reference already used the [streaming symbolizer](../resolve/README.md). We rejected the single-load change.

## Startup order

After launching the application, the runner starts its host monitor, queue reader and symbol resolver in that order. We changed the order of those last two workers in a single experimental executable. Another variant used the launching thread for reading and a worker to wait for process exit. All monitored runs had 108 metric series on this CPU-only allocation. No GPU was visible.

| [Timed pass](placement.csv) | Reader first | Resolver first | Launcher reads | Monitor off | First sample, reader first | First sample, resolver first |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| First, 30 rounds | 209.751 | 193.036 | 194.113 | 173.810 | 2.899 | 2.321 |
| Repeat, 30 rounds | 211.146 | 191.007 | 192.056 | 174.204 | 2.783 | 2.341 |

The resolver-first order won 22 of 30 paired body times in each pass. This did not establish why. In a separate 20-round diagnostic we read the [last CPU used by each task](https://man7.org/linux/man-pages/man5/proc_pid_stat.5.html) at 12, 40, 80, 115 and 150 ms after launch. We used the [socket and core identifiers](https://docs.kernel.org/admin-guide/cputopology.html) to distinguish siblings from separate cores. These reads are sequential snapshots. They cannot establish whether two threads were running simultaneously. The target and reader were on siblings at 24 of 100 observation points with the original order, versus 38 with the resolver first. We exclude all diagnostic runs from timing comparisons.

### Could a release build reproduce this?

We built the [same ordering change](order.patch) against [1b844c5](https://github.com/iamtatsuki05/baseline-profiler/commit/1b844c5) in a separate allocation. This version changed only monitored Linux x86-64 runs. Each mode had its own warmed target directory. The table compares recorded main intervals on searches and in-program timers elsewhere. A negative change means the experimental build was faster.

| Monitored case | Rounds | Body before | Body after | Body change | Command before | Command after | Command change |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Million calls | 24 | 208.158 | 201.163 | −3.36% | 286.109 | 287.970 | +0.65% |
| Million calls, repeat | 30 | 209.641 | 192.754 | −8.06% | 289.565 | 283.498 | −2.10% |
| Tiny leaf | 24 | 77.986 | 77.705 | −0.36% | 145.453 | 170.215 | +17.02% |
| Four workers | 24 | 101.307 | 92.181 | −9.01% | 189.151 | 191.203 | +1.08% |
| Sixteen workers | 24 | 95.412 | 98.170 | +2.89% | 196.897 | 198.535 | +0.83% |
| Tokio search, one worker | 12 | 40.423 | 40.496 | +0.18% | 653.980 | 650.123 | −0.59% |
| Tokio search, four workers | 12 | 39.019 | 39.478 | +1.17% | 658.512 | 655.141 | −0.51% |
| 259 MB search, four workers | 12 | 3,060.582 | 3,197.680 | +4.48% | 3,233.423 | 3,360.930 | +3.94% |

[Loop and worker commands](commands.csv) · [Search commands](search.csv)

The repeat with monitoring measured +75.85% body overhead with the previous order and +61.69% with the experimental order. The short leaf command was slower in 18 of 24 pairs. The larger search command was faster in just 5 of 12 pairs. Even the unmonitored control, where both builds run the same scheduling code, showed command median changes of +2.42% to +3.03%. We did not adopt the ordering change.

`first_ns` is the earliest initial observation across series. `last_first_ns` is the latest initial observation, with each series counted once. Some CPU utilization readings need a second observation. The long searches had 110 series with the latest initial observation around 251 ms, versus 108 series on the short cases. These counts describe that allocation. A machine with different hardware, access or program duration can expose a different set.

## Does the reader touch new rows too soon?

A reader can catch up to a writer even when the writer never reports a full queue. In the [next experiment](blocks.csv) the initial queue waited for 1,024 published rows (`batch`) or checked 2,048 rows ahead (`ahead`) before processing at most 1,024 at a time. A reservation that passed an unpublished row allowed the normal scan. Shutdown always drained the tail. The producer, clock and 32,768-slot capacity stayed the same. No condition suppressed an instrumented event.

We compared these two variants with the original reader, both launch orders and the option to start symbol resolution after the target exited (`late`). All profiled modes in the next table had monitoring enabled. All modes of this experiment shared a single guest executable. The two loop passes used 28 rounds each. The tiny leaf used 28 rounds.

| Strategy | Loop body | Loop command | Repeat body | Repeat command | Tiny leaf command |
| --- | ---: | ---: | ---: | ---: | ---: |
| Plain Cargo | 118.981 | 146.452 | 119.187 | 146.860 | 28.373 |
| Reader first | 213.029 | 298.132 | 210.664 | 290.275 | 154.237 |
| Resolver first | 202.993 | 282.179 | 190.859 | 276.370 | 157.902 |
| Launcher reads | 195.086 | 275.709 | 193.023 | 272.006 | 147.775 |
| Resolver after exit | 192.909 | 358.460 | 193.165 | 357.283 | 239.700 |
| Wait for 1,024 | 207.396 | 287.544 | 206.655 | 286.780 | 181.274 |
| Look ahead 2,048 | 206.691 | 294.816 | 207.963 | 290.520 | 182.334 |

Delaying resolution reduced the application interval but lost all 56 paired loop commands. The two block readers reduced loop body time by 1–3% and increased tiny leaf command time by 17.53% and 18.22%. In the separate 24-round pass without the monitor, looking ahead 2,048 rows reduced body time from 175.955 to 172.468 ms, still about 45% above plain Cargo. We rejected both block strategies.

With the launcher reading, the full loop command fell 7.52% and 6.29%, winning 22 and 18 pairs. The four-worker command fell 2.07% while the worker body median increased 4.20%. We selected this thread assignment for a separate comparison of release binaries.

## Let the launcher read while another thread waits

In the [role-swap experiment](launcher.patch) the existing launcher thread reads the queues. A scoped worker waits for the child. Once that wait returns, it records the duration, publishes the completion flag and wakes the reader to drain any remaining entries. The thread count, instrumentation, timeline budget, sensor queries, first monitor launch and symbolizer arguments stay the same. Process duration still includes any scheduling delay before the wait returns.

[Separate release binaries](launcher.csv) compare this arrangement with 1b844c5 on the same machine as the ordering experiment. The experimental build changes the assignment only for monitored Linux x86-64 runs. Times are median milliseconds. The last column counts faster full commands relative to the baseline.

| Workload | Plain body | Previous body | Launcher reads | Plain command | Previous command | Launcher reads | Wins |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Million calls | 119.015 | 209.877 | 193.893 | 145.953 | 288.461 | 274.163 | 12/24 |
| Million calls, repeat | 119.126 | 210.138 | 191.485 | 146.899 | 288.956 | 271.699 | 19/30 |
| Million calls, monitor off | 119.138 | 173.816 | 175.153 | 146.653 | 253.373 | 260.935 | 6/18 |
| Tiny leaf | 1.441 | 78.205 | 77.772 | 28.559 | 155.613 | 167.182 | 7/24 |
| Four workers | 1.240 | 105.245 | 99.189 | 28.656 | 195.546 | 199.471 | 14/24 |
| Sixteen workers | 2.062 | 96.828 | 95.459 | 29.652 | 197.645 | 198.444 | 11/24 |

Monitoring was enabled except in the third row. The loop body was faster in 17 of 24 pairs and 21 of 30 in the repeat. Its overhead went from +76.34% to +62.91%, then from +76.40% to +60.74%. The command still added 84.96% in the repeat. The 108 sensor series remained present. The median time to the earliest reading went from 2.825 to 2.373 ms and the latest initial reading from 6.362 to 6.221 ms in the repeat.

The probe still reads the same monotonic clock at entry and return. Without monitoring the same scheduling code ran in both binaries, giving +45.89% and +47.02% body overhead. The tiny leaf command took 7.43% longer in the monitored test. The two unmonitored leaf commands also differed by 6.30%. Counts and times in the table describe the whole comparison, including noise in the control.

### Two rounds of application checks

[Two sets of release measurements](applications.csv) used ripgrep with default monitoring. Each comparison warmed each mode and then ran 12 rotations. The recorded main intervals and end-to-end commands can move in different directions.

| Case | Pass | Previous main | Launcher main | Previous command | Launcher command | Command change | Wins |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Tokio, one worker | First | 41.261 | 41.470 | 646.026 | 645.373 | −0.10% | 7/12 |
| Tokio, one worker | Repeat | 40.723 | 40.859 | 650.842 | 638.901 | −1.83% | 8/12 |
| Tokio, four workers | First | 39.963 | 41.477 | 653.515 | 647.335 | −0.95% | 7/12 |
| Tokio, four workers | Repeat | 38.395 | 38.218 | 650.005 | 646.701 | −0.51% | 8/12 |
| Dependencies, four workers | First | 3,052.876 | 3,194.100 | 3,220.327 | 3,348.341 | +3.98% | 4/12 |
| Dependencies, four workers | Repeat | 3,095.336 | 3,114.605 | 3,246.036 | 3,279.113 | +1.02% | 3/12 |

The larger search was slower in 17 of 24 paired commands with four logical CPUs. The smaller searches saw little change in absolute terms. Plain commands on the large input took 165.007 and 165.499 ms, respectively. The profiled runs each recorded roughly 36.5 million calls.

### Does the result hold with more CPU cores?

We repeated the [release comparison](wide.csv) on the same Xeon, with eight logical CPUs on four physical cores. The source files, compiler flags, monitor behavior, inputs and order rotation were the same. We changed the allocation, the check of its size and the output directory. These passes ran at different times. The difference between allocations can also include changes in system load.

| Million-call loop | Rounds | Plain body | Previous body | Launcher body | Previous overhead | Launcher overhead | Faster bodies |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Monitor on | 24 | 119.154 | 178.223 | 181.680 | +49.57% | +52.48% | 7/24 |
| Monitor on, repeat | 30 | 118.978 | 177.435 | 179.487 | +49.13% | +50.86% | 8/30 |
| Monitor off | 18 | 118.966 | 178.015 | 178.784 | +49.63% | +50.28% | 6/18 |

The monitored command increased 2.21% and 2.62% on four physical cores. On the repeated run this was 267.502 to 274.515 ms, compared with 145.658 ms for plain Cargo. The tiny leaf command rose 6.01%. These results did not support changing which thread reads the queues by default.

In the [eight-CPU searches](wide-search.csv), the 259 MB command rose from 2,637.741 to 2,696.163 ms (+2.21%) in the first pass and from 2,516.081 to 2,774.392 ms (+10.27%) in the second. The launcher was faster in five of the twelve pairs in each pass. Across both CPU allocations, it won 17 of 48 paired searches of the larger tree.

We kept the existing production arrangement. Launching a separate reader and waiting for the child on the original thread avoids trading the two-core loop gain for repeated slowdowns in the large application.

## Coverage

The ten CSV files in this directory cover 4,272 measured commands and 3,104 profiles, including the experiments that did not ship. Program outputs matched, named function counts were checked, totals reconciled, and no profile reported a lost transition or an incomplete call. Each recorded loop had 1,000,006 calls including the 1,000,000 calls to work. The Cargo integration test brackets 12 intervals against both a caller and a callee timer in each monitor setting. Inlined functions and dependencies without hooks have no independent intervals.

## Reproduce

Use the [build prerequisites](../methods.md) and start in the repository root. The following commands rebuild the three experimental changes on separate copies of 1b844c5. Each patch applies independently. The example compares the normal and launcher builds.

```bash
set -euo pipefail
umask 077
lab="$PWD/research/native/hardware"
work=$(mktemp -d)
for variant in reference order single launcher; do
    mkdir "$work/$variant"
    git archive 1b844c5 | tar -x -C "$work/$variant"
    (
        cd "$work/$variant"
        export GIT_CEILING_DIRECTORIES="$work"
        if [[ "$variant" != reference ]]; then
            git apply --no-index "$lab/launch/$variant.patch"
        fi
        make build
    )
done
BEFORE="$work/reference/target/release/prof"
AFTER="$work/launcher/target/release/prof"
args=(--baseline "$BEFORE" --candidate "launcher=$AFTER")
python3 "$lab/run.py" "${args[@]}" --work "$work/default" --cases loop leaf 4 16 --system --rounds 24
python3 "$lab/run.py" "${args[@]}" --work "$work/off" --cases loop leaf 4 --rounds 18
python3 "$lab/run.py" "${args[@]}" --work "$work/repeat" --cases loop --system --rounds 30
python3 "$lab/summary.py" "$work/default/times.csv"
```

Run the [ripgrep procedure](../methods.md#real-application) twice with 12 rounds per case, removing `--no-system` to include the monitor. Keep the target directories separate between builds and warm each mode once in every pass. The first and second searches reuse their build directories. To repeat the resolver-first release comparison, set `AFTER="$work/order/target/release/prof"` before constructing the argument array.

The placement and block trials used temporary instrumented runners with several scheduling choices per executable. These diagnostics are represented by the recorded data and methods above. They add no public environment variables or CLI modes. The distributed profiler uses neither an estimated time nor a reduced set of instrumented calls.
