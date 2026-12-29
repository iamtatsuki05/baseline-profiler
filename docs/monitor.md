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
| PyTorch on Apple silicon | Tensor, driver and recommended working-set memory with `--accelerator mps`. |
| Cloud TPU with LibTPU | Available per-chip duty cycle, TensorCore utilization and HBM readings with `--accelerator tpu`. |

Host measurements include other applications and the profiler. Process metrics
cover only the captured PID. Sensor availability and permissions determine which
series appear. Missing series never imply zero activity.

### Read sample timing

The host monitor targets a 250 ms cycle, including collection time. Slow sensors and
scheduling can extend the cycle. CPU utilization requires two refreshes.
A short run may have memory samples without CPU samples, or end before
the first reading.

The monitor timestamps host RAM and swap as soon as it reads them.
On Linux, when monitoring one target process, it also reads that process's
memory and disk counters before initializing CPU measurements. The
multi-process `prof run` launcher uses a shared monitor.

Each series has `name`, `unit`, `device`, and `points` with `[relative_ns, value]`
pairs. Capture and monitoring use an aligned monotonic origin. Host and process
samples use the time after their refresh. NVIDIA samples use query completion
time. Use these timestamps to find actual spacing, especially across GPU retry
gaps. `sampling_interval_ns` records the target cycle.

Samples describe observations. They do not interpolate between measurements or
attribute resources to a traced function.

### Long recordings

At 100,000 points per series, the host monitor progressively thins points while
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

For [command captures](capture.md#capture-a-python-command), one host monitor tracks
registered Python processes. Each Run includes only its own process counters
and the host and GPU readings within its time window. Overlapping Runs can
contain the same host observations. Do not sum them. A short-lived worker can
finish between refreshes. Single-script and Cargo captures track only the
launched process.

Disk counters describe OS-accounted physical I/O.
Buffered application reads and writes can differ from these counters, which can
include activity before monitoring began.

OS permissions and process exit can prevent process observations. Native
APIs may return zero for counters unavailable to this user. A recorded zero does
not prove that a process performed no application-level I/O. No command lines,
environment variables, network identifiers, or file contents are collected.

The host monitor uses `host`, `process:<pid>` and `gpu:<index>` device labels. A PID that has exited is
removed from subsequent process samples.

## Python accelerator metrics

Choose the device API used by the application. The flag only enables observation.
The application still selects its device. Open **System** in the viewer or run
`prof system` to inspect the series.

```sh
prof python --accelerator mps --output metal.json app.py
prof --trace python --accelerator tpu --output tpu.json train.py
prof system --input tpu.json --json
```

The same options work before `--` in [command](capture.md#capture-a-python-command)
and [torchrun](capture.md#capture-torchrun-workers) captures.
With the standalone Python SDK, use `configure(accelerator="mps")` or
`configure(accelerator="tpu")`. Omit the option to leave these collectors
disabled. It conflicts with `--no-system`.

### Apple MPS

In a PyTorch process, `mps:0` has up to three byte counters. The collector
uses [torch.mps](https://docs.pytorch.org/docs/stable/mps.html) once PyTorch
loads and reports that Metal Performance Shaders (MPS) is available.

| Series | Scope |
| --- | --- |
| MPS tensor memory | Live tensor allocations on the device. |
| MPS driver memory | Metal driver allocations for the process, including cached memory. |
| MPS recommended memory | Recommended maximum working set. This value is a guideline. |

Polling targets 250 ms. It does not synchronize the device or clear its cache.
Python call duration includes dispatch and any waits in the application.
These counters do not measure individual kernel durations, GPU load or power.

### Cloud TPU

For each local chip (for example, `tpu:0`), the profiler records the
values the [TPU Monitoring Library](https://docs.cloud.google.com/tpu/docs/tpu-monitoring-library)
returns for these counters.

| Series | LibTPU metric |
| --- | --- |
| TPU duty cycle (%) | `duty_cycle_pct` |
| TPU TensorCore utilization (%) | `tensorcore_util` |
| TPU HBM used (bytes) | `hbm_capacity_usage` |
| TPU HBM total (bytes) | `hbm_capacity_total` |

Use the `libtpu` package from the workload's own Python environment. The
collector waits for the application to load `libtpu` or set `TPU_LIBRARY_PATH`.
To avoid querying cloud metadata on CPU-only hosts, it checks for a local
`/dev/accelN` or `/dev/vfio/N` device before importing the monitoring API.

The collector polls once per second. Device counters have their own sampling
windows. Duty cycle and high-bandwidth memory (HBM) usage can repeat across
polls within the default five-second window. A counter can return an empty
list even after initialization. The profiler omits missing readings and
keeps measured zeros.
Indices are local to this host. Device-wide values can appear in several runs.

On a Colab v5e-1 with JAX 0.11.2 and LibTPU 0.0.50, we recorded duty cycle
and both HBM counters during computation and at idle. LibTPU listed
`tensorcore_util` but returned an empty list even without the profiler.
The recording has no TensorCore series in this case.

### Timing and limits

Both collectors use a background thread. At shutdown the profiler keeps a
reading already in progress or requests a final reading if the thread is idle.
It allows 200 ms for the thread to finish. This limit cannot interrupt a native
call holding the Python interpreter lock. Capture duration includes the last
completed reading.

A failed counter does not discard other measurements. Missing values stay
absent. The collector reports at most one warning per recording, including
when no readings arrive.

Each recording retains at most 64 accelerator series. `--max-events` limits
points per series independently of the application metrics and call timeline.
No per-kernel trace or cross-host clock alignment is inferred.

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

Live tests cover CPU, memory, I/O, monotonic timestamps and two NVIDIA RTX 2080 Ti
GPUs on one or two hosts. Fixtures also cover missing fields, retries and
cleanup. See [performance measurements](performance.md) for the workloads
and an example of a failed query followed by recovery.

Check counters against your hardware before interpreting GPU activity.
The profiler does not independently calibrate the sensors.
