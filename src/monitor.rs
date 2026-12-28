use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

const INTERVAL: Duration = Duration::from_millis(250);
const MAX_POINTS: usize = 100_000;

#[derive(Default)]
struct Samples {
    points: Vec<(u64, f64)>,
    observations: usize,
    stride: usize,
    compacted: bool,
    latest: Option<(u64, f64)>,
}
type Series = BTreeMap<(&'static str, &'static str), BTreeMap<String, Samples>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GpuStatus {
    Available,
    Retrying,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GpuFailure {
    MissingTool,
    PermissionDenied,
    QueryFailed,
    Timeout,
    InvalidOutput,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GpuObservation {
    pub status: GpuStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_success_ns: Option<u64>,
    pub error_count: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<GpuFailure>,
}

#[derive(Clone, Copy)]
struct GpuCheckpoint {
    time: u64,
    status: GpuStatus,
    error_count: u64,
    reason: Option<GpuFailure>,
}

#[derive(Default)]
struct GpuHistory {
    checkpoints: VecDeque<GpuCheckpoint>,
    preceding: Option<GpuCheckpoint>,
}

impl GpuHistory {
    #[cfg(any(target_os = "linux", test))]
    fn record(&mut self, time: u64, observation: &GpuObservation) {
        if self.checkpoints.back().is_some_and(|last| {
            last.status == observation.status
                && last.error_count == observation.error_count
                && last.reason == observation.reason
        }) {
            return;
        }
        if self.checkpoints.len() == MAX_POINTS {
            self.preceding = self.checkpoints.pop_front();
        }
        self.checkpoints.push_back(GpuCheckpoint {
            time,
            status: observation.status,
            error_count: observation.error_count,
            reason: observation.reason,
        });
    }

    fn within(&self, offset: u64, duration: u64) -> Option<GpuObservation> {
        let end = offset.checked_add(duration)?;
        // A discarded boundary cannot be reconstructed from newer observations.
        if self
            .preceding
            .is_some_and(|p| p.time > end || (offset != 0 && p.time >= offset))
        {
            return None;
        }
        let before = if offset == 0 {
            0
        } else {
            self.checkpoints
                .partition_point(|p| p.time < offset)
                .checked_sub(1)
                .map(|index| self.checkpoints[index])
                .or(self.preceding)
                .map_or(0, |p| p.error_count)
        };
        let last = self
            .checkpoints
            .partition_point(|p| p.time <= end)
            .checked_sub(1)
            .map(|index| self.checkpoints[index])
            .or(self.preceding)?;
        Some(GpuObservation {
            status: last.status,
            last_success_ns: None,
            error_count: last.error_count - before,
            reason: last.reason,
        })
    }
}

#[derive(Serialize)]
#[cfg_attr(test, derive(Deserialize))]
pub struct SensorSeries {
    pub points: Vec<(u64, f64)>,
    #[serde(flatten)]
    pub metadata: Value,
}

#[derive(Default)]
pub struct MonitorOutput {
    pub series: Vec<SensorSeries>,
    pub gpu_observation: Option<GpuObservation>,
    gpu_history: GpuHistory,
}

impl MonitorOutput {
    pub(crate) fn for_process(&self, pid: u32, offset: u64, duration: u64) -> Self {
        let device = format!("process:{pid}");
        let end = offset.saturating_add(duration);
        let mut series = Vec::new();
        for source in &self.series {
            if source.metadata["device"]
                .as_str()
                .is_some_and(|name| name.starts_with("process:") && name != device)
            {
                continue;
            }
            let first = source.points.partition_point(|point| point.0 < offset);
            let last = source.points.partition_point(|point| point.0 <= end);
            if first == last {
                continue;
            }
            series.push(SensorSeries {
                points: source.points[first..last]
                    .iter()
                    .map(|&(time, value)| (time - offset, value))
                    .collect(),
                metadata: source.metadata.clone(),
            });
        }
        let mut output = Self {
            series,
            gpu_observation: self.gpu_history.within(offset, duration),
            gpu_history: GpuHistory::default(),
        };
        output.align_gpu_success();
        output
    }

    pub fn align(&mut self, offset: u64, duration: u64) {
        for series in &mut self.series {
            series.points.retain_mut(|point| {
                let Some(time) = point.0.checked_sub(offset) else {
                    return false;
                };
                if time > duration {
                    return false;
                }
                point.0 = time;
                true
            });
        }
        self.series.retain(|s| !s.points.is_empty());
        self.gpu_observation = self.gpu_history.within(offset, duration);
        self.align_gpu_success();
    }

    fn align_gpu_success(&mut self) {
        if let Some(observation) = &mut self.gpu_observation {
            observation.last_success_ns = self
                .series
                .iter()
                .filter(|s| {
                    s.metadata["device"]
                        .as_str()
                        .is_some_and(|d| d.starts_with("gpu:"))
                })
                .filter_map(|s| s.points.last().map(|point| point.0))
                .max();
        }
    }
}

#[cfg(any(target_os = "linux", test))]
struct GpuPoll {
    observation: GpuObservation,
    next: Duration,
    failures: u32,
    history: GpuHistory,
}

#[cfg(any(target_os = "linux", test))]
impl GpuPoll {
    fn new() -> Self {
        Self {
            observation: GpuObservation {
                status: GpuStatus::Retrying,
                last_success_ns: None,
                error_count: 0,
                reason: None,
            },
            next: Duration::ZERO,
            failures: 0,
            history: GpuHistory::default(),
        }
    }

    fn due(&self, elapsed: Duration) -> bool {
        !matches!(self.observation.status, GpuStatus::Unavailable) && elapsed >= self.next
    }

    fn observe(
        &mut self,
        series: &mut Series,
        elapsed: Duration,
        result: Result<String, GpuFailure>,
    ) {
        let result = result.and_then(|csv| {
            let samples = parse_nvidia(&csv);
            if samples.is_empty() {
                return Err(GpuFailure::InvalidOutput);
            }
            let time = elapsed.as_nanos().min(u64::MAX as u128) as u64;
            for (name, unit, device, value) in samples {
                push(series, name, unit, &device, time, value);
            }
            Ok(())
        });
        self.record(elapsed, result);
    }

    fn record(&mut self, elapsed: Duration, result: Result<(), GpuFailure>) {
        match result {
            Ok(()) => {
                self.observation.status = GpuStatus::Available;
                self.observation.reason = None;
                self.observation.last_success_ns =
                    Some(elapsed.as_nanos().min(u64::MAX as u128) as u64);
                self.failures = 0;
                self.next = elapsed;
            }
            Err(reason) => {
                self.observation.error_count = self.observation.error_count.saturating_add(1);
                self.observation.reason = Some(reason);
                self.observation.status = if matches!(
                    reason,
                    GpuFailure::MissingTool | GpuFailure::PermissionDenied
                ) {
                    GpuStatus::Unavailable
                } else {
                    GpuStatus::Retrying
                };
                self.failures = self.failures.saturating_add(1);
                self.next = elapsed
                    + Duration::from_secs((1u64 << self.failures.min(6).saturating_sub(1)).min(30));
            }
        }
        self.history.record(
            elapsed.as_nanos().min(u64::MAX as u128) as u64,
            &self.observation,
        );
    }
}

pub struct MonitorHandle {
    stop: Sender<()>,
    worker: Option<JoinHandle<std::io::Result<MonitorOutput>>>,
}

enum Target {
    Process(u32),
    Session(PathBuf),
}

impl Target {
    fn pids(&self) -> std::io::Result<Vec<Pid>> {
        match self {
            Self::Process(pid) => Ok(vec![Pid::from_u32(*pid)]),
            Self::Session(active) => {
                let mut pids = Vec::new();
                for entry in std::fs::read_dir(active)? {
                    let name = entry?.file_name();
                    let Some(name) = name.to_str() else {
                        continue;
                    };
                    if !name.is_empty()
                        && name.bytes().all(|byte| byte.is_ascii_digit())
                        && let Ok(pid) = name.parse::<u32>()
                        && pid != 0
                    {
                        pids.push(Pid::from_u32(pid));
                    }
                }
                Ok(pids)
            }
        }
    }
}

pub fn start(pid: u32, origin: u64) -> MonitorHandle {
    start_target(Target::Process(pid), origin)
}

pub(crate) fn start_session(origin: u64, active: PathBuf) -> MonitorHandle {
    start_target(Target::Session(active), origin)
}

fn start_target(target: Target, origin: u64) -> MonitorHandle {
    let (stop, receiver) = mpsc::channel();
    MonitorHandle {
        stop,
        worker: Some(thread::spawn(move || collect(target, origin, receiver))),
    }
}

impl MonitorHandle {
    pub fn stop(&self) {
        let _ = self.stop.send(());
    }

    pub fn finish(mut self) -> MonitorOutput {
        let _ = self.stop.send(());
        self.worker
            .take()
            .unwrap()
            .join()
            .expect("host monitor panicked")
            .unwrap_or_else(|error| {
                eprintln!("prof: system series omitted because monitoring failed: {error}");
                MonitorOutput::default()
            })
    }
}

impl Drop for MonitorHandle {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn push(
    series: &mut Series,
    name: &'static str,
    unit: &'static str,
    device: &str,
    time: u64,
    value: f64,
) {
    if !value.is_finite() || value < 0.0 {
        return;
    }
    let devices = series.entry((name, unit)).or_default();
    let samples = match devices.get_mut(device) {
        Some(samples) => samples,
        None => devices.entry(device.to_owned()).or_default(),
    };
    let stride = samples.stride.max(1);
    samples.latest = Some((time, value));
    if samples.observations.is_multiple_of(stride) {
        if samples.points.len() == MAX_POINTS - 1 {
            let mut index = 0;
            samples.points.retain(|_| {
                let keep = index % 2 == 0;
                index += 1;
                keep
            });
            samples.stride = stride * 2;
            samples.compacted = true;
        }
        if samples.observations.is_multiple_of(samples.stride.max(1)) {
            samples.points.push((time, value));
        }
    }
    samples.observations += 1;
}

fn collect(target: Target, origin: u64, stop: Receiver<()>) -> std::io::Result<MonitorOutput> {
    let mut system = System::new();
    let mut previous_pids = BTreeSet::new();
    let mut series = Series::new();
    let mut warmed_up = false;
    #[cfg(target_os = "linux")]
    let mut gpu = GpuPoll::new();
    loop {
        let cycle = Instant::now();
        system.refresh_memory();
        let memory_time = crate::capture::elapsed_ns(origin)?;
        let read_process_first =
            cfg!(target_os = "linux") && !warmed_up && matches!(target, Target::Process(_));
        let mut refresh = ProcessRefreshKind::nothing()
            .without_tasks()
            .with_memory()
            .with_disk_usage();
        if !read_process_first {
            system.refresh_cpu_usage();
            refresh = refresh.with_cpu();
        }
        let pids = target.pids()?;
        system.refresh_processes_specifics(ProcessesToUpdate::Some(&pids), true, refresh);
        let time = crate::capture::elapsed_ns(origin)?;
        push(
            &mut series,
            "Memory used",
            "bytes",
            "host",
            memory_time,
            system.used_memory() as f64,
        );
        push(
            &mut series,
            "Memory total",
            "bytes",
            "host",
            memory_time,
            system.total_memory() as f64,
        );
        push(
            &mut series,
            "Swap used",
            "bytes",
            "host",
            memory_time,
            system.used_swap() as f64,
        );
        if warmed_up {
            push(
                &mut series,
                "CPU utilization",
                "%",
                "host",
                time,
                system.global_cpu_usage() as f64,
            );
        }
        for &pid in &pids {
            let Some(process) = system.process(pid) else {
                continue;
            };
            let process_device = format!("process:{}", pid.as_u32());
            push(
                &mut series,
                "Resident memory",
                "bytes",
                &process_device,
                time,
                process.memory() as f64,
            );
            if previous_pids.contains(&pid) {
                push(
                    &mut series,
                    "CPU utilization",
                    "%",
                    &process_device,
                    time,
                    process.cpu_usage() as f64,
                );
            }
            let io = process.disk_usage();
            push(
                &mut series,
                "Disk read total",
                "bytes",
                &process_device,
                time,
                io.total_read_bytes as f64,
            );
            push(
                &mut series,
                "Disk write total",
                "bytes",
                &process_device,
                time,
                io.total_written_bytes as f64,
            );
        }
        if read_process_first {
            // CPU utilization needs a baseline. Take it after the first memory and
            // I/O readings so CPU discovery cannot push them past a short run.
            system.refresh_cpu_usage();
            system.refresh_processes_specifics(
                ProcessesToUpdate::Some(&pids),
                true,
                ProcessRefreshKind::nothing().without_tasks().with_cpu(),
            );
        }
        #[cfg(target_os = "linux")]
        linux_host_samples(&mut series, origin)?;
        #[cfg(target_os = "linux")]
        if gpu.due(Duration::from_nanos(crate::capture::elapsed_ns(origin)?)) {
            let result = nvidia_sample();
            gpu.observe(
                &mut series,
                Duration::from_nanos(crate::capture::elapsed_ns(origin)?),
                result,
            );
        }
        warmed_up = true;
        previous_pids = pids.into_iter().collect();
        match stop.recv_timeout(INTERVAL.saturating_sub(cycle.elapsed())) {
            Err(mpsc::RecvTimeoutError::Timeout) => (),
            _ => break,
        }
    }
    let series = series
        .into_iter()
        .flat_map(|((name, unit), devices)| {
            devices
                .into_iter()
                .map(move |(device, samples)| ((name, unit, device), samples))
        })
        .map(|((name, unit, device), mut samples)| {
            if let Some(last) = samples.latest
                && samples.points.last() != Some(&last)
            {
                samples.points.push(last);
            }
            SensorSeries {
                points: samples.points,
                metadata: json!({"name": name, "unit": unit, "device": device,
                    "sampling_interval_ns": INTERVAL.as_nanos() as u64,
                    "point_limit_reached": samples.compacted,
                    "sampling_stride": samples.stride.max(1)}),
            }
        })
        .collect();
    Ok(MonitorOutput {
        series,
        #[cfg(target_os = "linux")]
        gpu_observation: Some(gpu.observation),
        #[cfg(not(target_os = "linux"))]
        gpu_observation: None,
        #[cfg(target_os = "linux")]
        gpu_history: gpu.history,
        #[cfg(not(target_os = "linux"))]
        gpu_history: GpuHistory::default(),
    })
}

#[cfg(any(target_os = "linux", test))]
fn network_totals(text: &str) -> Option<(u64, u64)> {
    let mut rx = 0u64;
    let mut tx = 0u64;
    let mut count = 0;
    for line in text.lines().skip(2) {
        let (interface, counters) = line.split_once(':')?;
        if interface.trim() == "lo" {
            continue;
        }
        let fields: Vec<_> = counters.split_whitespace().collect();
        if fields.len() != 16 {
            return None;
        }
        rx = rx.checked_add(fields[0].parse::<u64>().ok()?)?;
        tx = tx.checked_add(fields[8].parse::<u64>().ok()?)?;
        count += 1;
    }
    (count > 0).then_some((rx, tx))
}

#[cfg(any(target_os = "linux", test))]
fn scaled_sensor(text: &str, scale: f64) -> Option<f64> {
    let value = text.trim().parse::<f64>().ok()? / scale;
    (value.is_finite() && value > 0.0).then_some(value)
}

#[cfg(any(target_os = "linux", test))]
fn cpu_sensor(name: &str) -> bool {
    matches!(
        name.trim(),
        "x86_pkg_temp" | "cpu-thermal" | "cpu_thermal" | "coretemp" | "k10temp" | "zenpower"
    )
}

#[cfg(any(target_os = "linux", test))]
fn linux_host_samples(series: &mut Series, origin: u64) -> std::io::Result<()> {
    use std::fs;
    let timestamp = || crate::capture::elapsed_ns(origin);
    if let Some((rx, tx)) = fs::read_to_string("/proc/net/dev")
        .ok()
        .and_then(|text| network_totals(&text))
    {
        let time = timestamp()?;
        push(
            series,
            "Network receive total",
            "bytes",
            "host",
            time,
            rx as f64,
        );
        push(
            series,
            "Network transmit total",
            "bytes",
            "host",
            time,
            tx as f64,
        );
    }
    if let Ok(cpus) = fs::read_dir("/sys/devices/system/cpu") {
        for cpu in cpus.flatten() {
            let name = cpu.file_name().to_string_lossy().into_owned();
            if !name.strip_prefix("cpu").is_some_and(|suffix| {
                !suffix.is_empty() && suffix.bytes().all(|c| c.is_ascii_digit())
            }) {
                continue;
            }
            if let Some(value) = fs::read_to_string(cpu.path().join("cpufreq/scaling_cur_freq"))
                .ok()
                .and_then(|text| scaled_sensor(&text, 1000.0))
            {
                push(series, "CPU frequency", "MHz", &name, timestamp()?, value);
            }
        }
    }
    for (root, type_file) in [("/sys/class/thermal", "type"), ("/sys/class/hwmon", "name")] {
        let Ok(sensors) = fs::read_dir(root) else {
            continue;
        };
        for sensor in sensors.flatten() {
            let Ok(kind) = fs::read_to_string(sensor.path().join(type_file)) else {
                continue;
            };
            if !cpu_sensor(&kind) {
                continue;
            }
            let Ok(files) = fs::read_dir(sensor.path()) else {
                continue;
            };
            for file in files.flatten() {
                let name = file.file_name().to_string_lossy().into_owned();
                if name != "temp" && !(name.starts_with("temp") && name.ends_with("_input")) {
                    continue;
                }
                if let Some(value) = fs::read_to_string(file.path())
                    .ok()
                    .and_then(|text| scaled_sensor(&text, 1000.0))
                {
                    let device = format!(
                        "cpu-sensor:{}:{}",
                        sensor.file_name().to_string_lossy(),
                        name
                    );
                    push(
                        series,
                        "CPU temperature",
                        "°C",
                        &device,
                        timestamp()?,
                        value,
                    );
                }
            }
        }
    }
    Ok(())
}

#[cfg(any(target_os = "linux", test))]
fn parse_nvidia(csv: &str) -> Vec<(&'static str, &'static str, String, f64)> {
    let fields = [
        ("GPU utilization", "%", 1.0),
        ("GPU memory used", "bytes", 1048576.0),
        ("GPU memory total", "bytes", 1048576.0),
        ("GPU power", "W", 1.0),
        ("GPU temperature", "°C", 1.0),
        ("GPU graphics clock", "MHz", 1.0),
        ("GPU memory clock", "MHz", 1.0),
    ];
    let mut samples = Vec::new();
    for line in csv.lines() {
        let values: Vec<_> = line.split(',').map(str::trim).collect();
        if values.len() != 8 {
            continue;
        }
        let Ok(index) = values[0].parse::<u32>() else {
            continue;
        };
        for ((name, unit, multiplier), value) in fields.iter().zip(&values[1..]) {
            if let Ok(value) = value.parse::<f64>()
                && (value * multiplier).is_finite()
                && value >= 0.0
            {
                samples.push((*name, *unit, format!("gpu:{index}"), value * multiplier));
            }
        }
    }
    samples
}

#[cfg(target_os = "linux")]
fn nvidia_sample() -> Result<String, GpuFailure> {
    let mut command = std::process::Command::new("nvidia-smi");
    command.args([
        "--query-gpu=index,utilization.gpu,memory.used,memory.total,power.draw,temperature.gpu,clocks.current.graphics,clocks.current.memory",
        "--format=csv,noheader,nounits",
    ]);
    query_output(command)
}

#[cfg(any(target_os = "linux", all(test, unix)))]
fn query_output(mut command: std::process::Command) -> Result<String, GpuFailure> {
    use std::io::Read;
    use std::process::Stdio;
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| match error.kind() {
            std::io::ErrorKind::NotFound => GpuFailure::MissingTool,
            std::io::ErrorKind::PermissionDenied => GpuFailure::PermissionDenied,
            _ => GpuFailure::QueryFailed,
        })?;
    {
        use std::os::fd::AsRawFd;
        let mut stdout = child.stdout.take().expect("piped stdout");
        let fd = stdout.as_raw_fd();
        // Drain while the command runs; inherited pipe handles must not hold shutdown open.
        if unsafe { libc::fcntl(fd, libc::F_SETFL, libc::O_NONBLOCK) } == -1 {
            let _ = child.kill();
            let _ = child.wait();
            return Err(GpuFailure::QueryFailed);
        }
        let deadline = Instant::now() + Duration::from_millis(200);
        let mut output = Vec::new();
        let result = loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break Err(GpuFailure::Timeout);
            }
            let mut buffer = [0u8; 4096];
            match stdout.read(&mut buffer) {
                Ok(0) => match child.try_wait() {
                    Ok(Some(status)) if status.success() => {
                        break String::from_utf8(output).map_err(|_| GpuFailure::InvalidOutput);
                    }
                    Ok(None) => (),
                    _ => break Err(GpuFailure::QueryFailed),
                },
                Ok(n) => {
                    if output.len() + n > 64 * 1024 {
                        break Err(GpuFailure::InvalidOutput);
                    }
                    output.extend_from_slice(&buffer[..n]);
                    continue;
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    let mut descriptor = libc::pollfd {
                        fd,
                        events: libc::POLLIN,
                        revents: 0,
                    };
                    // stdout owns this descriptor throughout the bounded poll.
                    if unsafe {
                        libc::poll(&mut descriptor, 1, remaining.as_millis().max(1) as i32)
                    } == -1
                        && std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted
                    {
                        break Err(GpuFailure::QueryFailed);
                    }
                    continue;
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break Err(GpuFailure::QueryFailed),
            }
            if Instant::now() >= deadline {
                break Err(GpuFailure::Timeout);
            }
            thread::sleep(Duration::from_millis(1));
        };
        let _ = child.kill();
        let _ = child.wait();
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpu_failures_back_off_recover_and_keep_real_samples() {
        let mut gpu = GpuPoll::new();
        let mut series = Series::new();
        assert!(gpu.due(Duration::ZERO));
        gpu.observe(
            &mut series,
            Duration::ZERO,
            Ok("0, 54, 1024, 8192, 70.5, 61, 1500, 5000".into()),
        );
        assert!(matches!(gpu.observation.status, GpuStatus::Available));
        gpu.observe(
            &mut series,
            Duration::from_secs(1),
            Err(GpuFailure::Timeout),
        );
        assert!(matches!(gpu.observation.status, GpuStatus::Retrying));
        assert_eq!(gpu.observation.last_success_ns, Some(0));
        assert!(!gpu.due(Duration::from_millis(1999)));
        assert!(gpu.due(Duration::from_secs(2)));
        gpu.observe(&mut series, Duration::from_secs(2), Ok("malformed".into()));
        assert_eq!(gpu.next, Duration::from_secs(4));
        assert!(
            series
                .values()
                .flat_map(|devices| devices.values())
                .all(|s| s.points.len() == 1)
        );
        gpu.observe(
            &mut series,
            Duration::from_secs(4),
            Ok("0, 0, 1024, 8192, [N/A], 61, 1500, 5000".into()),
        );
        assert!(matches!(gpu.observation.status, GpuStatus::Available));
        assert_eq!(gpu.observation.reason, None);
        assert_eq!(gpu.observation.error_count, 2);
        assert_eq!(gpu.observation.last_success_ns, Some(4_000_000_000));
        assert_eq!(
            series[&("GPU utilization", "%")]["gpu:0"].points,
            vec![(0, 54.0), (4_000_000_000, 0.0)]
        );
        gpu.record(Duration::from_secs(5), Err(GpuFailure::QueryFailed));
        assert_eq!(gpu.next, Duration::from_secs(6));
        for _ in 0..100 {
            let now = gpu.next;
            gpu.record(now, Err(GpuFailure::QueryFailed));
            assert!(gpu.next - now <= Duration::from_secs(30));
        }
    }

    #[test]
    fn gpu_missing_or_unexecutable_tool_is_not_retried() {
        for reason in [GpuFailure::MissingTool, GpuFailure::PermissionDenied] {
            let mut gpu = GpuPoll::new();
            gpu.record(Duration::ZERO, Err(reason));
            assert!(matches!(gpu.observation.status, GpuStatus::Unavailable));
            assert!(!gpu.due(Duration::from_secs(1000)));
            assert_eq!(gpu.observation.last_success_ns, None);
        }
    }

    #[test]
    fn gpu_window_excludes_late_failure_and_late_recovery() {
        let mut gpu = GpuPoll::new();
        gpu.record(Duration::from_nanos(5), Ok(()));
        gpu.record(Duration::from_nanos(15), Err(GpuFailure::Timeout));
        gpu.record(Duration::from_nanos(25), Ok(()));
        let before_failure = gpu.history.within(0, 10).unwrap();
        assert_eq!(before_failure.status, GpuStatus::Available);
        assert_eq!(before_failure.reason, None);
        assert_eq!(before_failure.error_count, 0);
        let before_recovery = gpu.history.within(0, 20).unwrap();
        assert_eq!(before_recovery.status, GpuStatus::Retrying);
        assert_eq!(before_recovery.reason, Some(GpuFailure::Timeout));
        assert_eq!(before_recovery.error_count, 1);
        let recovered = gpu.history.within(0, 25).unwrap();
        assert_eq!(recovered.status, GpuStatus::Available);
        assert_eq!(recovered.error_count, 1);
        assert!(gpu.history.within(0, 4).is_none());
    }

    #[test]
    fn gpu_window_carries_initial_state_but_counts_only_in_window_errors() {
        let mut gpu = GpuPoll::new();
        gpu.record(Duration::from_nanos(5), Err(GpuFailure::Timeout));
        gpu.record(Duration::from_nanos(15), Err(GpuFailure::QueryFailed));
        let initial = gpu.history.within(10, 4).unwrap();
        assert_eq!(initial.status, GpuStatus::Retrying);
        assert_eq!(initial.reason, Some(GpuFailure::Timeout));
        assert_eq!(initial.error_count, 0);
        let end = gpu.history.within(10, 5).unwrap();
        assert_eq!(end.reason, Some(GpuFailure::QueryFailed));
        assert_eq!(end.error_count, 1);
        assert_eq!(gpu.history.within(15, 0).unwrap().error_count, 1);
        let mut unavailable = GpuPoll::new();
        unavailable.record(Duration::from_nanos(5), Err(GpuFailure::MissingTool));
        let status = unavailable.history.within(10, 100).unwrap();
        assert_eq!(status.status, GpuStatus::Unavailable);
        assert_eq!(status.error_count, 0);
    }

    #[test]
    fn gpu_history_coalesces_successes_and_bounds_changed_states() {
        let mut gpu = GpuPoll::new();
        for time in 0..MAX_POINTS * 2 {
            gpu.record(Duration::from_nanos(time as u64), Ok(()));
        }
        assert_eq!(gpu.history.checkpoints.len(), 1);
        let start = (MAX_POINTS * 2) as u64;
        for time in 0..MAX_POINTS + 3 {
            gpu.record(
                Duration::from_nanos(start + time as u64),
                Err(GpuFailure::Timeout),
            );
        }
        assert_eq!(gpu.history.checkpoints.len(), MAX_POINTS);
        assert!(gpu.history.within(1, 1).is_none());
        assert!(gpu.history.within(start + 1, MAX_POINTS as u64).is_none());
        let whole = gpu
            .history
            .within(0, start + MAX_POINTS as u64 + 3)
            .unwrap();
        assert_eq!(whole.error_count, MAX_POINTS as u64 + 3);
        let retained = gpu.history.within(start + 4, 10).unwrap();
        assert_eq!(retained.error_count, 11);
    }

    #[test]
    fn gpu_observation_uses_latest_retained_aligned_sample() {
        let mut history = GpuHistory::default();
        history.record(
            5,
            &GpuObservation {
                status: GpuStatus::Available,
                last_success_ns: Some(5),
                error_count: 0,
                reason: None,
            },
        );
        let mut output = MonitorOutput {
            series: vec![
                serde_json::from_value(
                    json!({"device":"gpu:0", "points":[[5,1],[15,2],[25,3],[35,4]]}),
                )
                .unwrap(),
            ],
            gpu_history: history,
            gpu_observation: Some(GpuObservation {
                status: GpuStatus::Available,
                last_success_ns: Some(35),
                error_count: 0,
                reason: None,
            }),
        };
        output.align(10, 20);
        assert_eq!(
            serde_json::to_value(&output.series[0]).unwrap()["points"],
            json!([[5, 2.0], [15, 3.0]])
        );
        assert_eq!(
            output.gpu_observation.as_ref().unwrap().last_success_ns,
            Some(15)
        );
        output.align(20, 20);
        assert!(output.series.is_empty());
        assert_eq!(output.gpu_observation.unwrap().last_success_ns, None);
    }

    #[test]
    fn session_windows_keep_only_the_process_and_preserve_sampling_metadata() {
        let mut gpu = GpuPoll::new();
        gpu.record(Duration::from_nanos(5), Ok(()));
        gpu.record(Duration::from_nanos(25), Err(GpuFailure::Timeout));
        let output = MonitorOutput {
            series: ["host", "gpu:0", "process:10", "process:20"]
                .into_iter()
                .map(|device| {
                    let points = if device == "gpu:0" {
                        json!([[5, 1], [15, 2]])
                    } else {
                        json!([[5, 1], [15, 2], [25, 3], [35, 4]])
                    };
                    serde_json::from_value(json!({
                        "name": "load", "unit": "%", "device": device,
                        "points": points,
                        "sampling_interval_ns": 250_000_000,
                        "sampling_stride": 8, "point_limit_reached": true,
                        "future": {"flags": [true, null], "scale": 0.12345678901234567}
                    }))
                    .unwrap()
                })
                .collect(),
            gpu_history: gpu.history,
            gpu_observation: Some(gpu.observation),
        };
        let first = output.for_process(10, 10, 5);
        assert_eq!(first.series.len(), 3);
        for metric in serde_json::to_value(&first.series)
            .unwrap()
            .as_array()
            .unwrap()
        {
            assert_ne!(metric["device"], "process:20");
            assert_eq!(metric["points"], json!([[5, 2.0]]));
            assert_eq!(metric["sampling_stride"], 8);
            assert_eq!(metric["point_limit_reached"], true);
            assert_eq!(metric["sampling_interval_ns"], 250_000_000);
            assert_eq!(
                metric["future"],
                json!({"flags": [true, null], "scale": 0.12345678901234567})
            );
        }
        let observation = first.gpu_observation.unwrap();
        assert_eq!(observation.status, GpuStatus::Available);
        assert_eq!(observation.last_success_ns, Some(5));
        assert_eq!(observation.error_count, 0);
        let second = output.for_process(20, 25, 10);
        assert!(
            second
                .series
                .iter()
                .all(|s| s.metadata["device"] != "process:10")
        );
        assert_eq!(
            serde_json::to_value(&second.series[0]).unwrap()["points"],
            json!([[0, 3.0], [10, 4.0]])
        );
        let observation = second.gpu_observation.unwrap();
        assert_eq!(observation.error_count, 1);
        assert_eq!(observation.status, GpuStatus::Retrying);
        assert_eq!(observation.last_success_ns, None);
        assert_eq!(
            serde_json::to_value(&output.series[0]).unwrap()["points"],
            json!([[5, 1.0], [15, 2.0], [25, 3.0], [35, 4.0]])
        );
        assert!(output.for_process(10, 100, 10).series.is_empty());
    }

    #[test]
    fn session_gpu_window_omits_unrecoverable_compacted_history() {
        let mut gpu = GpuPoll::new();
        for time in 0..MAX_POINTS + 3 {
            gpu.record(Duration::from_nanos(time as u64), Err(GpuFailure::Timeout));
        }
        let output = MonitorOutput {
            gpu_history: gpu.history,
            gpu_observation: Some(gpu.observation),
            ..MonitorOutput::default()
        };
        assert!(output.for_process(1, 1, 1).gpu_observation.is_none());
        assert_eq!(
            output
                .for_process(1, 4, 10)
                .gpu_observation
                .unwrap()
                .error_count,
            11
        );
    }

    #[test]
    fn session_discovers_active_filenames_without_reading_records() {
        let active = tempfile::tempdir().unwrap();
        for name in ["123", "456", "0", "7.json", "-1", "4294967296"] {
            std::fs::write(active.path().join(name), b"").unwrap();
        }
        let target = Target::Session(active.path().to_owned());
        let mut pids: Vec<_> = target
            .pids()
            .unwrap()
            .into_iter()
            .map(Pid::as_u32)
            .collect();
        pids.sort();
        assert_eq!(pids, vec![123, 456]);
        std::fs::remove_file(active.path().join("123")).unwrap();
        assert_eq!(target.pids().unwrap(), vec![Pid::from_u32(456)]);
        assert!(
            Target::Session(active.path().join("missing"))
                .pids()
                .is_err()
        );
    }

    #[test]
    fn shared_session_collects_a_process_registered_after_start() {
        let active = tempfile::tempdir().unwrap();
        let origin = crate::capture::monotonic_ns().unwrap();
        let monitor = start_session(origin, active.path().to_owned());
        thread::sleep(Duration::from_millis(50));
        let offset = crate::capture::elapsed_ns(origin).unwrap();
        std::fs::write(active.path().join(std::process::id().to_string()), b"").unwrap();
        thread::sleep(Duration::from_millis(650));
        let duration = crate::capture::elapsed_ns(origin).unwrap() - offset;
        let output = monitor
            .finish()
            .for_process(std::process::id(), offset, duration);
        let device = format!("process:{}", std::process::id());
        for name in ["Resident memory", "CPU utilization", "Disk read total"] {
            assert!(
                output
                    .series
                    .iter()
                    .any(|s| s.metadata["name"] == name && s.metadata["device"] == device)
            );
        }
        assert!(output.series.iter().any(|s| s.metadata["device"] == "host"));
        for metric in output.series {
            assert!(metric.points.iter().all(|p| p.0 <= duration));
        }
    }

    #[test]
    fn series_keeps_metrics_units_and_devices_distinct() {
        let mut series = Series::new();
        for (name, unit, device, value) in [
            ("load", "%", "gpu:1", 10.0),
            ("load", "%", "gpu:0", 20.0),
            ("load", "bytes", "gpu:0", 30.0),
            ("memory", "bytes", "host", 40.0),
        ] {
            push(&mut series, name, unit, device, 1, value);
        }
        push(&mut series, "load", "%", "gpu:1", 2, 50.0);
        assert_eq!(series[&("load", "%")]["gpu:0"].points, vec![(1, 20.0)]);
        assert_eq!(
            series[&("load", "%")]["gpu:1"].points,
            vec![(1, 10.0), (2, 50.0)]
        );
        assert_eq!(series[&("load", "bytes")]["gpu:0"].points, vec![(1, 30.0)]);
        assert_eq!(series[&("memory", "bytes")]["host"].points, vec![(1, 40.0)]);
    }

    #[test]
    fn long_series_retains_beginning_and_shutdown_with_bounded_storage() {
        let mut series = Series::new();
        for i in 0..MAX_POINTS * 5 {
            push(&mut series, "load", "%", "host", i as u64, i as f64);
        }
        let samples = &series[&("load", "%")]["host"];
        assert!(samples.compacted);
        assert!(samples.points.len() < MAX_POINTS);
        assert_eq!(samples.points.first(), Some(&(0, 0.0)));
        assert_eq!(samples.latest.unwrap().0, (MAX_POINTS * 5 - 1) as u64);
        assert!(samples.points.last().unwrap().0 > (MAX_POINTS * 4) as u64);
        assert!(samples.points.windows(2).all(|p| p[0].0 < p[1].0));
    }

    #[test]
    fn linux_network_and_sensor_fixtures() {
        let fixture = "Inter-| Receive | Transmit\n face |bytes packets errs drop fifo frame compressed multicast|bytes packets errs drop fifo colls carrier compressed\n lo: 900 0 0 0 0 0 0 0 900 0 0 0 0 0 0 0\n eth0: 100 1 0 0 0 0 0 0 200 2 0 0 0 0 0 0\n wlan0: 20 1 0 0 0 0 0 0 30 2 0 0 0 0 0 0\n";
        assert_eq!(network_totals(fixture), Some((120, 230)));
        assert_eq!(network_totals("header\nheader\neth0: bad"), None);
        assert_eq!(network_totals("header\nheader\n"), None);
        assert_eq!(scaled_sensor("3200000\n", 1000.0), Some(3200.0));
        assert_eq!(scaled_sensor("42500\n", 1000.0), Some(42.5));
        assert_eq!(scaled_sensor("NaN", 1000.0), None);
        assert_eq!(scaled_sensor("0", 1000.0), None);
        assert!(cpu_sensor("coretemp\n"));
        assert!(cpu_sensor("x86_pkg_temp"));
        assert!(!cpu_sensor("acpitz"));
        let mut live = Series::new();
        linux_host_samples(&mut live, crate::capture::monotonic_ns().unwrap()).unwrap();
    }

    #[test]
    fn nvidia_multiple_devices_and_unavailable_fields() {
        let samples = parse_nvidia(
            "0, 54, 1024, 8192, 70.5, 61, 1500, 5000\n1, 12, 2048, 16384, [N/A], 42, 900, [N/A]\n",
        );
        assert_eq!(samples.len(), 12);
        assert!(samples.contains(&("GPU graphics clock", "MHz", "gpu:0".into(), 1500.0)));
        assert!(samples.contains(&("GPU memory clock", "MHz", "gpu:0".into(), 5000.0)));
        assert!(
            !samples
                .iter()
                .any(|(name, _, device, _)| *name == "GPU memory clock" && device == "gpu:1")
        );
        assert!(samples.contains(&("GPU memory used", "bytes", "gpu:1".into(), 2147483648.0)));
        assert!(samples.contains(&("GPU power", "W", "gpu:0".into(), 70.5)));
        assert!(
            !samples
                .iter()
                .any(|(name, _, device, _)| *name == "GPU power" && device == "gpu:1")
        );
    }

    #[test]
    fn nvidia_rejects_malformed_and_nonfinite_samples() {
        assert!(
            parse_nvidia(
                "bad, 1, 2, 3, 4, 5\n0, 1, 2\n0, NaN, inf, -1, [N/A], unsupported, NaN, -1\n"
            )
            .is_empty()
        );
    }

    #[test]
    #[cfg(unix)]
    fn query_reads_output_and_kills_timed_out_child() {
        let temp = tempfile::tempdir().unwrap();
        assert_eq!(
            query_output(std::process::Command::new(temp.path().join("absent"))),
            Err(GpuFailure::MissingTool)
        );
        let mut failed = std::process::Command::new("/bin/sh");
        failed.args(["-c", "exit 1"]);
        assert_eq!(query_output(failed), Err(GpuFailure::QueryFailed));
        let mut success = std::process::Command::new("/bin/sh");
        success.args(["-c", "printf '0, 54, 1024, 8192, 70.5, 61, 1500, 5000\\n'"]);
        assert_eq!(parse_nvidia(&query_output(success).unwrap()).len(), 7);
        let mut inherited = std::process::Command::new("/bin/sh");
        inherited.args(["-c", "sleep 0.4 & printf ok"]);
        let began = Instant::now();
        assert!(query_output(inherited) == Err(GpuFailure::Timeout));
        assert!(began.elapsed() < Duration::from_secs(1));
        let mut large = std::process::Command::new("/bin/sh");
        large.args(["-c", "dd if=/dev/zero bs=50000 count=1 2>/dev/null"]);
        assert_eq!(query_output(large).unwrap().len(), 50000);
        let mut timeout = std::process::Command::new("/bin/sh");
        timeout.args(["-c", "exec sleep 10"]);
        let began = Instant::now();
        assert!(query_output(timeout) == Err(GpuFailure::Timeout));
        assert!(began.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn invalid_clock_omits_system_output() {
        assert!(crate::capture::elapsed_ns(u64::MAX).is_err());
        let output = start(std::process::id(), u64::MAX).finish();
        assert!(output.series.is_empty());
        assert!(output.gpu_observation.is_none());
    }

    #[test]
    #[cfg(unix)]
    fn query_bounds_output_and_waits_for_exit_after_eof() {
        for (script, expected) in [
            ("dd if=/dev/zero bs=65536 count=1 2>/dev/null", Ok(65536)),
            (
                "dd if=/dev/zero bs=65537 count=1 2>/dev/null",
                Err(GpuFailure::InvalidOutput),
            ),
            ("printf '\\377'", Err(GpuFailure::InvalidOutput)),
            ("exec 1>&-; exec sleep 10", Err(GpuFailure::Timeout)),
        ] {
            let mut command = std::process::Command::new("/bin/sh");
            command.args(["-c", script]);
            let began = Instant::now();
            assert_eq!(query_output(command).map(|output| output.len()), expected);
            assert!(began.elapsed() < Duration::from_secs(2));
        }
    }

    #[test]
    fn real_host_collects_aligned_memory_cpu_and_io() {
        let origin = crate::capture::monotonic_ns().unwrap();
        thread::sleep(Duration::from_millis(20));
        let before_start = crate::capture::elapsed_ns(origin).unwrap();
        let monitor = start(std::process::id(), origin);
        thread::sleep(Duration::from_millis(650));
        let series: Vec<Value> = monitor
            .finish()
            .series
            .iter()
            .map(|s| serde_json::to_value(s).unwrap())
            .collect();
        let end = crate::capture::elapsed_ns(origin).unwrap();
        let keys: Vec<_> = series
            .iter()
            .map(|metric| {
                (
                    metric["name"].as_str().unwrap(),
                    metric["unit"].as_str().unwrap(),
                    metric["device"].as_str().unwrap(),
                )
            })
            .collect();
        assert!(keys.windows(2).all(|pair| pair[0] < pair[1]));
        for metric in &series {
            let points = metric["points"].as_array().unwrap();
            assert!(!points.is_empty());
            let mut previous = before_start;
            for point in points {
                let time = point[0].as_u64().unwrap();
                assert!(time >= previous && time <= end);
                assert!(point[1].as_f64().unwrap().is_finite());
                previous = time;
            }
        }
        let first_memory_reading = |name: &str| {
            let metric = series.iter().find(|v| v["name"] == name).unwrap();
            let point = &metric["points"][0];
            assert!(point[1].as_f64().unwrap() > 0.0);
            point[0].as_u64().unwrap()
        };
        assert!(first_memory_reading("Memory total") < first_memory_reading("Resident memory"));
        let process = format!("process:{}", std::process::id());
        for device in ["host", &process] {
            assert!(
                series
                    .iter()
                    .any(|v| v["name"] == "CPU utilization" && v["device"] == device)
            );
        }
        assert!(series.iter().any(|v| v["name"] == "Disk read total"));
    }
}
