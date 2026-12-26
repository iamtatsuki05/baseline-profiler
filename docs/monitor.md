# Host and device monitoring

Capture starts a Rust monitor alongside the recorded process. Every series has
`name`, `unit`, `device`, and `points` containing `[relative_ns, value]` pairs.
The capture and monitor share the same monotonic `Instant` origin. Host and
process metrics share a timestamp taken after their refresh; NVIDIA metrics use
the completion time of their separate query. Samples are observations, not
interpolated values or exact attribution to a traced function.

The monitor waits 250 ms between refreshes. Actual spacing also includes refresh
cost and, on Linux, the optional NVIDIA query. CPU utilization requires two
refreshes; a short run can therefore have memory samples but no CPU samples.
No missing samples are replaced with zeros. `sampling_interval_ns` is the target
wait interval, not an assertion of exact spacing. At 100,000 points per series,
recording of that series stops and `point_limit_reached` becomes true.

## Linux, macOS and Windows

The `sysinfo` crate reads native operating-system counters without elevated
privileges. Metrics are:

- Host CPU utilization, from 0 to 100 percent across all logical CPUs.
- Host used/total RAM and used swap, in bytes.
- The captured PID's resident memory, in bytes.
- The captured PID's CPU utilization, where one fully utilized logical CPU is
  100 percent; multithreaded processes can exceed 100 percent.
- The captured PID's cumulative disk read/write counters, in bytes.

Process metrics cover only the direct captured PID, not its children. Disk
counters describe OS-accounted physical I/O; buffered application reads/writes
need not match these counters. Counters can include activity before monitoring
began. OS permissions and process exit can prevent process observations. Native
APIs may return zero for counters unavailable to this user; a recorded zero is
not proof that a process performed no application-level I/O. No command lines,
environment variables, network identifiers, or file contents are collected.

`device` is `host`, `process:<pid>`, or `gpu:<index>`. A PID that has exited is
removed from subsequent process samples. Host measurements include other
applications and the profiler itself.

## Additional Linux host sensors

Network receive/transmit totals sum non-loopback interfaces in `/proc/net/dev`.
Only aggregate byte counts are stored, with no interface names or addresses.
Counters are cumulative since interface initialization, not bytes attributable
to the captured PID. Virtual interfaces can count the same traffic more than
once. Interface creation/removal or counter resets can make totals decrease;
these totals must not be treated as a continuously increasing application counter.
Malformed, missing, or unreadable files yield no network sample.

Each readable `/sys/devices/system/cpu/cpu*/cpufreq/scaling_cur_freq` supplies a
per-CPU frequency series in MHz. This is the kernel driver's reported current
frequency, which may reflect its requested operating point rather than an
instantaneous hardware measurement. No maximum or nominal frequency substitutes
for a missing reading.

CPU thermal readings use readable thermal zones with type `x86_pkg_temp`,
`cpu-thermal`, or `cpu_thermal`, and hwmon drivers `coretemp`, `k10temp`, or
`zenpower`. Each temperature input has a separate device label, preserving
multiple core/package sensors; thermal zones and hwmon may report overlapping
physical sensors. Millidegrees are converted to Celsius. Unrecognized sensors,
permission failures, nonfinite values, and nonpositive readings are omitted.
Sensors are rediscovered on each poll. Other drivers and macOS CPU thermal/
frequency readings are not collected. Missing series never imply zero activity.

## Optional Linux NVIDIA metrics

If the NVIDIA driver's `nvidia-smi` is installed and available on `PATH`, the
monitor invokes its [documented CSV query interface](https://docs.nvidia.com/deploy/nvidia-smi/index.html#selective-query-options):

```sh
nvidia-smi --query-gpu=index,utilization.gpu,memory.used,memory.total,power.draw,temperature.gpu,clocks.current.graphics,clocks.current.memory --format=csv,noheader,nounits
```

Every reported GPU gets separate utilization, used/total device memory, power,
temperature, and current graphics/memory clock series (MHz). MiB values are converted to bytes. Unsupported fields
such as `[N/A]` are omitted individually. GPU indices identify devices within
that recording, not across different hosts or driver reconfiguration. Values
are device-wide, not attributed to the captured PID. MIG-specific attribution
is not implemented.

Each query has a 200 ms deadline. Missing tools, driver errors, permission
errors, or timeout disable GPU collection for the rest of that capture. This
optional capability does not change the CPU tracing backend. Absent GPU series
mean unavailable evidence, not zero utilization. The monitor does not install
software, invoke a shell, request privileges, or change driver settings.
macOS Apple GPU utilization and power are not collected; the monitor does not
invoke privileged `powermetrics`.

## Integration and verification

Use `monitor::start(pid, origin)` after spawning the captured process, then call
`finish()` after it exits. `finish()` stops the thread and returns the series;
dropping the handle also stops and joins it. Shutdown can wait for an active
native refresh or the bounded NVIDIA query. When attaching samples to a completed
profile, discard points later than its recorded duration; an in-flight refresh
can complete just after the captured child exits.

Unit tests exercise multiple NVIDIA devices, unavailable fields, malformed
CSV, nonfinite values, successful query output, and subprocess timeout cleanup. A live-host test checks real CPU, memory and I/O
series and monotonic timestamps. Linux GPU parsing is fixture-tested; hardware
availability must be verified on a Linux NVIDIA machine before claiming live
GPU validation.

Long recordings keep at most 100,000 points per series. Older points are progressively thinned while preserving the first point and the latest observation. The field `sampling_stride` reports this thinning factor and `point_limit_reached` indicates that compaction occurred. Use the timestamps for actual spacing. The monitor targets a 250 ms cycle including collection time, although slow sensors and scheduling can extend it.
