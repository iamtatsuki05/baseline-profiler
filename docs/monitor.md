# Host and device monitoring

Capture starts a Rust monitor alongside the recorded process. Every series has
`name`, `unit`, `device`, and `points` containing `[relative_ns, value]` pairs.
The capture and monitor share the same monotonic `Instant` origin. Host and
process metrics share a timestamp taken after their refresh; NVIDIA metrics use
the completion time of their separate query. Samples are observations, not
interpolated values or exact attribution to a traced function.

The monitor targets a 250 ms cycle including collection time. Slow sensors and
scheduling can extend it. CPU utilization requires two refreshes; a short run
can therefore have memory samples but no CPU samples. No missing samples are
replaced with zeros. `sampling_interval_ns` is the target cycle, not an assertion
of exact spacing. At 100,000 points per series, points are progressively thinned
while retaining the first point and latest observation. `point_limit_reached`
indicates compaction and `sampling_stride` reports the thinning factor.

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

Each query has a 200 ms deadline and a 64 KiB output limit. The first query is
always attempted, including when GPU device files are inaccessible. A missing
executable or denied execution permission marks collection unavailable for this
capture. Driver failures, timeouts, and output without valid numeric samples
use retry delays of 1, 2, 4, 8, 16, then 30 seconds, plus cycle scheduling.
A successful query resets the backoff; host sampling continues throughout.
Shutdown does not wait for the backoff, only an active bounded query or refresh.

The optional `profile.gpu_observation` records the final collection status
(`available`, `retrying`, or `unavailable`), failed query count within the profile,
latest successful observation time within the profile, and a fixed failure
category when applicable. `retrying` describes the final capture state, not an
ongoing process after capture. `prof system` and the System view display this
state even if no GPU series was captured. Missing success time means there is
no retained GPU observation. No raw errors, executable paths, or GPU identifiers
are added to this status. Non-Linux captures omit it.

Query completion times determine the observation window: both start and end
are inclusive. The state at the end is the latest completed query at or before
the end; a known state established before profile start carries into the window,
but earlier failures do not count toward `error_count`. Queries completing after
the end cannot change the reported state, count, or reason. No completed query
by the end means no status is emitted. Native capture signals the monitor to
stop as soon as the child exits, before waiting for symbol resolution.

Internal status history coalesces consecutive successes and retains at most
100,000 changed-state/failure checkpoints plus the preceding checkpoint. If an
older window boundary can no longer be reconstructed exactly, status is omitted
rather than estimated. Metric series remain available under their own point limit.

This optional capability does not change the CPU tracing backend. Absent GPU
series mean unavailable evidence, not zero utilization. The monitor does not
install software, invoke a shell, request privileges, or change driver settings.
macOS Apple GPU utilization and power are not collected; the monitor does not
invoke privileged `powermetrics`.

## Integration and verification

Use `monitor::start(pid, origin)` after spawning the captured process, then call
`finish()` after it exits. `finish()` stops the thread and returns `MonitorOutput`
with series and optional GPU observation status. Dropping the handle also stops
and joins it. Shutdown can wait for an active
native refresh or the bounded NVIDIA query. When attaching samples to a completed
profile, discard points later than its recorded duration; an in-flight refresh
can complete just after the captured child exits.

Unit tests exercise multiple NVIDIA devices, unavailable fields, malformed
CSV, nonfinite values, successful query output, subprocess timeout cleanup,
backoff, recovery, and timestamp alignment. A live-host test checks real CPU,
memory and I/O series and monotonic timestamps. Linux GPU parsing is fixture-tested; hardware
availability must be verified on a Linux NVIDIA machine before claiming live
GPU validation.

Use sample timestamps for actual spacing, particularly across GPU retry gaps.
