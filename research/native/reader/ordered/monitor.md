# Host observation during short runs

**The production GPU query and sampling order are unchanged.** These additional experiments use a CPU-only Linux allocation on the same machine as the [reader comparison](README.md). Access to every physical NVIDIA device was denied. There were no GPU observations. The server had `nvidia-smi` installed. Results cannot be extrapolated to a job with an accessible GPU.

## Does invoking the utility explain the overhead?

Eight [isolated first-sample checks](phases.csv) on the monitor itself measured a median of 22.773 ms in the GPU query phase. This includes waiting for the subprocess. CPU time in that file is for the monitor thread only. The utility returned no devices. This cost can overlap the target program.

We compared complete launches in [two passes](monitor.csv). All times are median milliseconds. The first pass had 16 rounds per mode. The second had 24. Each pass used its own plain baseline. The `initial`, `ordered` and `edges` modes correspond to the builds in the [reader comparison](README.md). The unmonitored control is Edges with `--no-system`.

In the **denied** experiment only, a disposable copy of Edges skipped the GPU query if every enumerated NVIDIA GPU device explicitly denied both read and write access. The normal query still ran in the other monitored builds. In the CSV files, empty fields indicate values that were not recorded. Host and GPU series counts were collected in the check pass. The check pass verified the same 108 non-GPU series before any CPU-utilization warm-up in every monitored run. No permissions were changed.

| Pass | Build | Body | Body overhead | Command | Command overhead | Queue wait |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| initial | plain | 119.197 | +0.00% | 146.671 | +0.00% | — |
| initial | unmonitored | 174.101 | +46.06% | 258.863 | +76.49% | 0.000 |
| initial | initial | 204.101 | +71.23% | 287.152 | +95.78% | 0.000 |
| initial | edges | 206.365 | +73.13% | 288.392 | +96.63% | 0.000 |
| check | plain | 119.109 | +0.00% | 147.900 | +0.00% | — |
| check | unmonitored | 172.900 | +45.16% | 262.369 | +77.40% | 0.000 |
| check | initial | 207.472 | +74.19% | 290.589 | +96.48% | 0.000 |
| check | ordered | 211.261 | +77.37% | 299.859 | +102.74% | 0.000 |
| check | edges | 210.097 | +76.39% | 296.911 | +100.75% | 0.000 |
| check | denied | 210.621 | +76.83% | 302.281 | +104.38% | 0.000 |

The denied build did not shorten either median relative to Edges. Avoiding a call that takes 23 ms in isolation did not save 23 ms in the application. Device-file access alone also cannot predict the output of a custom utility. This experimental branch is absent from the distributed profiler.

## Does thread launch order matter?

A second [experiment](order.csv) used one instrumented executable with the same GPU query in all monitored modes. The target was started first. We then varied when the monitor was launched relative to the reader and symbol resolver. The reader always preceded the resolver. We rotated and reversed five modes over 30 rounds per mode. None of these results change the production order.

| Monitor launch | Body ms | Command ms | First host sample ms | Last host sample ms |
| --- | ---: | ---: | ---: | ---: |
| plain | 119.117 | 148.101 | — | — |
| no_system | 174.291 | 263.736 | — | — |
| first | 211.573 | 300.326 | 2.874 | 5.949 |
| middle | 189.838 | 275.744 | 7.886 | 15.063 |
| last | 211.058 | 297.501 | 2.623 | 5.822 |

Starting the monitor between the other two workers coincided with a shorter median body time and later first samples. All monitored modes produced 108 series, and every profile recorded the expected 1,000,006 calls. Later samples could miss work near startup. These observations do not identify a specific scheduling mechanism. The two physical cores in this allocation limit concurrent execution.

To repeat the ordinary monitored and unmonitored runs, follow the [reproduction instructions](reproduce.md). The denied-device check and launch-order variants were disposable research controls. Neither is a command-line option.
