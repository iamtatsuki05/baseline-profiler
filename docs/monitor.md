# Host and device monitoring

Python and Cargo captures collect host and process metrics by default. Inspect
them with `prof system` or the viewer's **System** tab.

## Inspect monitoring data

```sh
prof python --output run.json app.py
prof system --input run.json --json
```

Put `--no-system` before the script path or Cargo's `run` to disable monitoring.

```sh
prof python --no-system --output no-system.json app.py
prof cargo --no-system run --release
```

| Platform | Available measurements |
| --- | --- |
| Linux, macOS, Windows | Host CPU and memory, captured process CPU, memory, and disk counters. |
| Linux | Aggregate network counters and supported CPU frequency and thermal sensors. |
| Linux with `nvidia-smi` | Device-wide NVIDIA utilization, memory, power, temperature, and clocks. |

Host measurements include other applications and the profiler. Process metrics
cover only the captured PID. Sensor availability and permissions determine which
series appear. Missing series never imply zero activity.

### Read sample timing

The monitor targets a 250 ms cycle, including collection time. Slow sensors and
scheduling can extend the cycle. CPU utilization requires two refreshes, so a
short run can have memory samples without CPU samples.

Each series has `name`, `unit`, `device`, and `points` with `[relative_ns, value]`
pairs. Capture and monitoring use an aligned monotonic origin. Host and process
samples use the time after their refresh. NVIDIA samples use query completion
time. Use these timestamps to find actual spacing, especially across GPU retry
gaps. `sampling_interval_ns` records the target cycle.

Samples describe observations. They do not interpolate between measurements or
attribute resources to a traced function.

### Long recordings

At 100,000 points per series, the monitor progressively thins points while
retaining the first point and latest observation. `point_limit_reached` indicates
compaction, and `sampling_stride` reports the thinning factor.

## Linux, macOS and Windows

The `sysinfo` crate reads these native operating-system counters without elevated
privileges.

- Host CPU utilization, from 0 to 100 percent across all logical CPUs.
- Host used/total RAM and used swap, in bytes.
- The captured PID's resident memory, in bytes.
- The captured PID's CPU utilization, where one fully utilized logical CPU is
  100 percent. Multithreaded processes can exceed 100 percent.
- The captured PID's cumulative disk read/write counters, in bytes.

Child processes are excluded. Disk counters describe OS-accounted physical I/O.
Buffered application reads and writes can differ from these counters, which can
include activity before monitoring began.

OS permissions and process exit can prevent process observations. Native
APIs may return zero for counters unavailable to this user. A recorded zero does
not prove that a process performed no application-level I/O. No command lines,
environment variables, network identifiers, or file contents are collected.

`device` is `host`, `process:<pid>`, or `gpu:<index>`. A PID that has exited is
removed from subsequent process samples.

## Additional Linux host sensors

### Network counters

Network receive and transmit totals sum non-loopback interfaces in `/proc/net/dev`.
Only aggregate byte counts are stored, with no interface names or addresses.

- Counters accumulate since interface initialization and cannot attribute bytes to the captured PID.
- Virtual interfaces can count the same traffic more than once.
- Interface creation, removal, or counter resets can make totals decrease. Do not treat them as a continuously increasing application counter.
- Malformed, missing, or unreadable files yield no network sample.

### CPU frequency

Each readable `/sys/devices/system/cpu/cpu*/cpufreq/scaling_cur_freq` supplies a
per-CPU frequency series in MHz. This is the kernel driver's reported current
frequency, which may reflect its requested operating point rather than an
instantaneous hardware measurement. No maximum or nominal frequency substitutes
for a missing reading.

### CPU temperature

CPU thermal readings use readable thermal zones with type `x86_pkg_temp`,
`cpu-thermal`, or `cpu_thermal`, and hwmon drivers `coretemp`, `k10temp`, or
`zenpower`. Each temperature input has a separate device label, preserving
multiple core and package sensors. Thermal zones and hwmon may report
overlapping physical sensors. Millidegrees are converted to Celsius. Unrecognized sensors,
permission failures, nonfinite values, and nonpositive readings are omitted.

Sensors are rediscovered on each poll. Other drivers and macOS CPU temperature
and frequency readings are not collected.

## Optional Linux NVIDIA metrics

If the NVIDIA driver's `nvidia-smi` is installed and available on `PATH`, the
monitor requests CSV output. See **Selective query options** in the [NVIDIA reference](https://docs.nvidia.com/deploy/nvidia-smi/index.html).

```sh
nvidia-smi \
  --query-gpu=index,utilization.gpu,memory.used,memory.total,power.draw,temperature.gpu,clocks.current.graphics,clocks.current.memory \
  --format=csv,noheader,nounits
```

Each GPU gets separate utilization, used and total memory, power, temperature,
and graphics and memory clock series. Clocks use MHz. Memory values are
converted from MiB to bytes. Unsupported fields such as `[N/A]` are omitted
individually. GPU indices identify devices within that recording. They can change across hosts or driver reconfiguration.
Values cover the whole device and cannot attribute usage to the captured PID. MIG-specific attribution
is not implemented.

### Query limits and retries

Each query has a 200 ms deadline and a 64 KiB output limit. The first query is
always attempted, including when GPU device files are inaccessible. A missing
executable or denied execution permission marks collection unavailable for this
capture.

Driver failures, timeouts, and output without valid numeric samples
use retry delays of 1, 2, 4, 8, 16, then 30 seconds, plus cycle scheduling.
A successful query resets the backoff. Host sampling continues throughout.
Shutdown does not wait for the backoff, only an active bounded query or refresh.

### GPU collection status

The optional `profile.gpu_observation` records the final collection status
(`available`, `retrying`, or `unavailable`), failed query count within the profile,
latest successful observation time within the profile, and a fixed failure
category when applicable.

`retrying` describes the state when capture and collection end. `prof system` and
the System view display this state even if no GPU series was captured. Missing
success time means there is no retained GPU observation.

The status contains no raw errors, executable paths, or GPU identifiers.
Non-Linux captures omit it.

### Status timestamps

Query completion times determine the observation window. Both boundaries
are inclusive. The state at the end is the latest completed query at or before
the end. A known state established before profile start carries into the window.

Earlier failures do not count toward `error_count`. Queries completing after
the end cannot change the reported state, count, or reason. No completed query
by the end means no status is emitted. Native capture signals the monitor to
stop as soon as the child exits, before waiting for symbol resolution.

Internal status history coalesces consecutive successes and retains at most
100,000 changed-state/failure checkpoints plus the preceding checkpoint. If an
older window boundary can no longer be reconstructed exactly, status is omitted
rather than estimated. Metric series remain available under their own point limit.

### Platform and permission limits

GPU monitoring leaves CPU tracing unchanged. Missing GPU series leave
utilization unknown. The monitor does not install software, invoke a shell,
request privileges, or change driver settings. It does not collect Apple GPU
utilization or power on macOS, or invoke privileged `powermetrics`.

## Integration and verification

The CLI starts the monitor with the child process and stops it on exit. It discards samples beyond the recorded duration. Shutdown can wait for a native refresh or an in-flight NVIDIA query.

Live-host tests check CPU, memory, I/O and monotonic timestamps. NVIDIA tests cover multiple devices, missing fields, retry and cleanup using fixtures. Confirm counters against the target hardware before interpreting GPU activity.
