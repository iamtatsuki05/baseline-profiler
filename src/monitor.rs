use serde_json::{Value, json};
use std::collections::BTreeMap;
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
type Series = BTreeMap<(String, String, String), Samples>;

pub struct MonitorHandle {
    stop: Sender<()>,
    worker: Option<JoinHandle<Vec<Value>>>,
}

pub fn start(pid: u32, origin: Instant) -> MonitorHandle {
    let (stop, receiver) = mpsc::channel();
    MonitorHandle {
        stop,
        worker: Some(thread::spawn(move || collect(pid, origin, receiver))),
    }
}

impl MonitorHandle {
    pub fn finish(mut self) -> Vec<Value> {
        let _ = self.stop.send(());
        self.worker
            .take()
            .unwrap()
            .join()
            .expect("host monitor panicked")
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

fn push(series: &mut Series, name: &str, unit: &str, device: &str, time: u64, value: f64) {
    if !value.is_finite() || value < 0.0 {
        return;
    }
    let samples = series
        .entry((name.into(), unit.into(), device.into()))
        .or_default();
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

fn collect(pid: u32, origin: Instant, stop: Receiver<()>) -> Vec<Value> {
    let mut system = System::new();
    let pid = Pid::from_u32(pid);
    let process_device = format!("process:{}", pid.as_u32());
    let mut series = Series::new();
    let mut warmed_up = false;
    #[cfg(target_os = "linux")]
    let mut gpu_enabled = true;
    loop {
        let cycle = Instant::now();
        system.refresh_cpu_usage();
        system.refresh_memory();
        system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&[pid]),
            true,
            ProcessRefreshKind::nothing()
                .without_tasks()
                .with_cpu()
                .with_memory()
                .with_disk_usage(),
        );
        let time = origin.elapsed().as_nanos().min(u64::MAX as u128) as u64;
        push(
            &mut series,
            "Memory used",
            "bytes",
            "host",
            time,
            system.used_memory() as f64,
        );
        push(
            &mut series,
            "Memory total",
            "bytes",
            "host",
            time,
            system.total_memory() as f64,
        );
        push(
            &mut series,
            "Swap used",
            "bytes",
            "host",
            time,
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
        if let Some(process) = system.process(pid) {
            push(
                &mut series,
                "Resident memory",
                "bytes",
                &process_device,
                time,
                process.memory() as f64,
            );
            if warmed_up {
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
        #[cfg(target_os = "linux")]
        linux_host_samples(&mut series, origin);
        #[cfg(target_os = "linux")]
        if gpu_enabled {
            match nvidia_sample() {
                Some(csv) => {
                    let time = origin.elapsed().as_nanos().min(u64::MAX as u128) as u64;
                    for (name, unit, device, value) in parse_nvidia(&csv) {
                        push(&mut series, name, unit, &device, time, value);
                    }
                }
                None => gpu_enabled = false,
            }
        }
        warmed_up = true;
        match stop.recv_timeout(INTERVAL.saturating_sub(cycle.elapsed())) {
            Err(mpsc::RecvTimeoutError::Timeout) => (),
            _ => break,
        }
    }
    series
        .into_iter()
        .map(|((name, unit, device), mut samples)| {
            if let Some(last) = samples.latest
                && samples.points.last() != Some(&last)
            {
                samples.points.push(last);
            }
            json!({"name": name, "unit": unit, "device": device, "points": samples.points,
            "sampling_interval_ns": INTERVAL.as_nanos() as u64,
            "point_limit_reached": samples.compacted,
            "sampling_stride": samples.stride.max(1)})
        })
        .collect()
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
fn linux_host_samples(series: &mut Series, origin: Instant) {
    use std::fs;
    let timestamp = || origin.elapsed().as_nanos().min(u64::MAX as u128) as u64;
    if let Some((rx, tx)) = fs::read_to_string("/proc/net/dev")
        .ok()
        .and_then(|text| network_totals(&text))
    {
        let time = timestamp();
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
                push(series, "CPU frequency", "MHz", &name, timestamp(), value);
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
                    push(series, "CPU temperature", "°C", &device, timestamp(), value);
                }
            }
        }
    }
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
fn nvidia_sample() -> Option<String> {
    let mut command = std::process::Command::new("nvidia-smi");
    command.args([
        "--query-gpu=index,utilization.gpu,memory.used,memory.total,power.draw,temperature.gpu,clocks.current.graphics,clocks.current.memory",
        "--format=csv,noheader,nounits",
    ]);
    query_output(command)
}

#[cfg(any(target_os = "linux", all(test, unix)))]
fn query_output(mut command: std::process::Command) -> Option<String> {
    use std::io::Read;
    use std::process::Stdio;
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    {
        use std::os::fd::AsRawFd;
        let mut stdout = child.stdout.take()?;
        let fd = stdout.as_raw_fd();
        // Drain while the command runs; inherited pipe handles must not hold shutdown open.
        if unsafe { libc::fcntl(fd, libc::F_SETFL, libc::O_NONBLOCK) } == -1 {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        let deadline = Instant::now() + Duration::from_millis(200);
        let mut output = Vec::new();
        let result = loop {
            let mut buffer = [0u8; 4096];
            match stdout.read(&mut buffer) {
                Ok(0) => match child.try_wait() {
                    Ok(Some(status)) if status.success() => break String::from_utf8(output).ok(),
                    Ok(None) => (),
                    _ => break None,
                },
                Ok(n) => {
                    if output.len() + n > 64 * 1024 {
                        break None;
                    }
                    output.extend_from_slice(&buffer[..n]);
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => (),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break None,
            }
            if Instant::now() >= deadline {
                break None;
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
    fn long_series_retains_beginning_and_shutdown_with_bounded_storage() {
        let mut series = Series::new();
        for i in 0..MAX_POINTS * 5 {
            push(&mut series, "load", "%", "host", i as u64, i as f64);
        }
        let samples = series.values().next().unwrap();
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
        linux_host_samples(&mut live, Instant::now());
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
        let mut success = std::process::Command::new("/bin/sh");
        success.args(["-c", "printf '0, 54, 1024, 8192, 70.5, 61, 1500, 5000\\n'"]);
        assert_eq!(parse_nvidia(&query_output(success).unwrap()).len(), 7);
        let mut inherited = std::process::Command::new("/bin/sh");
        inherited.args(["-c", "sleep 0.4 & printf ok"]);
        let began = Instant::now();
        assert!(query_output(inherited).is_none());
        assert!(began.elapsed() < Duration::from_secs(1));
        let mut large = std::process::Command::new("/bin/sh");
        large.args(["-c", "dd if=/dev/zero bs=50000 count=1 2>/dev/null"]);
        assert_eq!(query_output(large).unwrap().len(), 50000);
        let mut timeout = std::process::Command::new("/bin/sh");
        timeout.args(["-c", "exec sleep 10"]);
        let began = Instant::now();
        assert!(query_output(timeout).is_none());
        assert!(began.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn real_host_collects_aligned_memory_cpu_and_io() {
        let origin = Instant::now();
        let monitor = start(std::process::id(), origin);
        thread::sleep(Duration::from_millis(650));
        let series = monitor.finish();
        let end = origin.elapsed().as_nanos() as u64;
        for metric in &series {
            let points = metric["points"].as_array().unwrap();
            assert!(!points.is_empty());
            let mut previous = 0;
            for point in points {
                let time = point[0].as_u64().unwrap();
                assert!(time >= previous && time <= end);
                assert!(point[1].as_f64().unwrap().is_finite());
                previous = time;
            }
        }
        assert!(
            series
                .iter()
                .any(|v| v["name"] == "Memory total" && v["points"][0][1].as_f64().unwrap() > 0.0)
        );
        assert!(
            series
                .iter()
                .any(|v| v["name"] == "CPU utilization" && v["device"] == "host")
        );
        assert!(
            series.iter().any(
                |v| v["name"] == "Resident memory" && v["points"][0][1].as_f64().unwrap() > 0.0
            )
        );
        assert!(series.iter().any(|v| v["name"] == "Disk read total"));
    }
}
