use clap::Args;
use serde_json::{Value, json};
use std::{
    error::Error,
    ffi::OsString,
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Args, Debug)]
#[command(trailing_var_arg = true)]
pub struct CaptureArgs {
    #[command(flatten)]
    pub(crate) options: CaptureOptions,
    /// Save a private Run JSON file. An existing file is never overwritten.
    #[arg(long, default_value = "prof-run.json")]
    pub output: PathBuf,
    #[arg(required = true, num_args = 1.., trailing_var_arg = true, allow_hyphen_values = true, value_name = "SCRIPT_AND_ARGS")]
    pub command: Vec<OsString>,
}

#[derive(Args, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct CaptureOptions {
    #[command(flatten)]
    #[serde(skip)]
    pub(crate) metadata: crate::metadata::Options,
    /// Python interpreter from the target environment.
    #[arg(long, default_value = if cfg!(windows) { "python" } else { "python3" })]
    pub python: OsString,
    /// Omit all source bodies; retain relative file labels and line numbers.
    #[arg(long)]
    pub no_source: bool,
    /// Include observed dependency frames and bounded dependency source bodies.
    #[arg(long)]
    pub include_dependencies: bool,
    /// Disable OS and GPU sensor initialization.
    #[arg(long)]
    pub no_system: bool,
    /// Sample MPS or Cloud TPU metrics in the Python process.
    #[arg(long, value_parser = ["mps", "tpu"], conflicts_with = "no_system")]
    pub accelerator: Option<String>,
    /// Requested stack sampling interval, in milliseconds (not a guarantee).
    #[arg(long, default_value_t = 10, value_parser = clap::value_parser!(u64).range(1..=60_000))]
    pub interval_ms: u64,
    /// Timeline detail budget. Whole-run aggregates continue when the timeline is full.
    #[arg(long, default_value_t = 20_000, value_parser = clap::value_parser!(u64).range(1..=1_000_000))]
    pub max_events: u64,
}

pub(crate) struct Scratch(pub(crate) PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        // NFS can report a directory as nonempty just after unlink. Retry
        // only rmdir so a file created after the first pass stays untouched.
        let mut result = fs::remove_dir_all(&self.0);
        for delay in [1, 4, 16] {
            if !result.is_err_and(|e| e.kind() == std::io::ErrorKind::DirectoryNotEmpty) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(delay));
            result = fs::remove_dir(&self.0);
        }
    }
}

pub(crate) fn scratch() -> Result<Scratch, Box<dyn Error>> {
    let mut random = [0u8; 16];
    getrandom::fill(&mut random)?;
    let suffix: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
    let path = std::env::temp_dir().join(format!("baseline-profiler-{suffix}"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(&path)?;
    }
    #[cfg(windows)]
    crate::store::windows::create_private_dir(&path)?;
    Ok(Scratch(path))
}

#[cfg(unix)]
pub(crate) fn monotonic_ns() -> std::io::Result<u64> {
    let mut stamp = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    #[cfg(target_os = "macos")]
    let clock = libc::CLOCK_UPTIME_RAW;
    #[cfg(not(target_os = "macos"))]
    let clock = libc::CLOCK_MONOTONIC;
    // CPython's monotonic clock uses mach_absolute_time on macOS and CLOCK_MONOTONIC on Linux.
    if unsafe { libc::clock_gettime(clock, &mut stamp) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    if stamp.tv_sec < 0 || !(0..1_000_000_000).contains(&stamp.tv_nsec) {
        return Err(std::io::Error::other("invalid monotonic clock reading"));
    }
    (stamp.tv_sec as u64)
        .checked_mul(1_000_000_000)
        .and_then(|seconds| seconds.checked_add(stamp.tv_nsec as u64))
        .ok_or_else(|| std::io::Error::other("monotonic clock exceeds nanosecond range"))
}

#[cfg(windows)]
pub(crate) fn monotonic_ns() -> std::io::Result<u64> {
    use windows_sys::Win32::System::Performance::{
        QueryPerformanceCounter, QueryPerformanceFrequency,
    };
    let (mut ticks, mut frequency) = (0, 0);
    // The embedded recorder uses this counter across Windows Python versions.
    if unsafe { QueryPerformanceFrequency(&mut frequency) } == 0
        || frequency <= 0
        || unsafe { QueryPerformanceCounter(&mut ticks) } == 0
        || ticks < 0
    {
        return Err(std::io::Error::other(
            "failed to read monotonic performance counter",
        ));
    }
    u64::try_from(ticks as u128 * 1_000_000_000 / frequency as u128)
        .map_err(|_| std::io::Error::other("monotonic clock exceeds nanosecond range"))
}

pub(crate) fn elapsed_ns(origin: u64) -> std::io::Result<u64> {
    monotonic_ns()?
        .checked_sub(origin)
        .ok_or_else(|| std::io::Error::other("monotonic clock moved backwards"))
}

pub(crate) fn private_file(path: &Path) -> std::io::Result<fs::File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

pub(crate) fn private_write(
    path: &Path,
    value: &impl serde::Serialize,
) -> std::io::Result<fs::File> {
    let mut file = std::io::BufWriter::new(private_file(path)?);
    serde_json::to_writer(&mut file, value)?;
    file.write_all(b"\n")?;
    file.into_inner().map_err(|error| error.into_error())
}

pub(crate) fn save_recording(path: &Path, value: &impl serde::Serialize) -> std::io::Result<()> {
    private_write(path, value)?.sync_all()
}

#[cfg(python_trace)]
const TRACE_LIBRARY: Option<(&str, &[u8])> = Some((
    env!("PROF_PYTHON_ARCH"),
    include_bytes!(concat!(env!("OUT_DIR"), "/_trace.so")),
));
#[cfg(not(python_trace))]
const TRACE_LIBRARY: Option<(&str, &[u8])> = None;

pub(crate) fn python_sdk(
    temporary: &Scratch,
    accelerator: Option<&str>,
    trace: bool,
) -> std::io::Result<(PathBuf, Option<&'static str>)> {
    let package = temporary.0.join("baseline_profiler");
    fs::create_dir(&package)?;
    fs::write(
        package.join("__init__.py"),
        include_str!("../python/baseline_profiler/__init__.py"),
    )?;
    fs::write(
        package.join("export.py"),
        include_str!("../python/baseline_profiler/export.py"),
    )?;
    let native = TRACE_LIBRARY.filter(|_| trace);
    if let Some((_, library)) = native {
        fs::write(
            package.join("_native.py"),
            include_str!("python_trace/adapter.py"),
        )?;
        fs::write(package.join("_trace.so"), library)?;
    }
    if let Some(backend) = accelerator {
        fs::write(
            package.join("_accelerators.py"),
            include_str!("../python/baseline_profiler/_accelerators.py"),
        )?;
        if backend == "tpu" {
            fs::write(
                package.join("_tpu.py"),
                include_str!("../python/baseline_profiler/_tpu.py"),
            )?;
        }
    }
    Ok((package, native.map(|(arch, _)| arch)))
}

// A timeline can repeat the same keys a million times. Typed rows avoid
// allocating a separate map and key strings for every event.
#[derive(serde::Deserialize, serde::Serialize)]
pub(crate) struct PythonRun {
    #[serde(rename = "_capture_origin_ns", skip_serializing)]
    pub(crate) origin: Option<u64>,
    pub(crate) profile: PythonProfile,
    #[serde(flatten)]
    pub(crate) fields: Value,
}

#[derive(serde::Deserialize, serde::Serialize)]
pub(crate) struct PythonProfile {
    pub(crate) duration_ns: u64,
    events: Vec<PythonEvent>,
    series: Vec<ProfileSeries>,
    // Flattened fields are buffered before conversion to Value. A large
    // function table would briefly occupy both trees.
    #[serde(
        default,
        deserialize_with = "read_summary",
        skip_serializing_if = "Option::is_none"
    )]
    summary: Option<Value>,
    #[serde(
        default,
        deserialize_with = "read_summary",
        skip_serializing_if = "Option::is_none"
    )]
    span_summary: Option<Value>,
    #[serde(
        default,
        deserialize_with = "read_summary",
        skip_serializing_if = "Option::is_none"
    )]
    sample_summary: Option<Value>,
    #[serde(flatten)]
    fields: Value,
}

// Preserve a present null separately from an absent summary.
fn read_summary<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    serde::Deserialize::deserialize(d).map(Some)
}

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(untagged, from = "Value")]
enum ProfileSeries {
    Python(Value),
    System(crate::monitor::SensorSeries),
}

impl From<Value> for ProfileSeries {
    fn from(value: Value) -> Self {
        Self::Python(value)
    }
}

#[derive(serde::Deserialize, serde::Serialize)]
struct PythonEvent {
    complete: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    definition_file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    definition_line: Option<i64>,
    duration_ns: u64,
    file: String,
    id: u64,
    kind: String,
    // Generated Python code can have no entry in its line table.
    line: Option<i64>,
    name: String,
    parent: Option<u64>,
    start_ns: u64,
    thread: u64,
    #[serde(flatten)]
    extra: std::collections::BTreeMap<String, Value>,
}

impl PythonProfile {
    pub(crate) fn finish(
        &mut self,
        monitored: Option<crate::monitor::MonitorOutput>,
    ) -> Result<(), Box<dyn Error>> {
        if let Some(monitored) = monitored {
            self.series
                .extend(monitored.series.into_iter().map(ProfileSeries::System));
            if let Some(observation) = monitored.gpu_observation {
                self.fields["gpu_observation"] = serde_json::to_value(observation)?;
            }
        }
        self.fields["capture_finished_unix_ms"] =
            json!(SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64);
        Ok(())
    }
}

pub fn run(args: CaptureArgs, trace: bool) -> Result<i32, Box<dyn Error>> {
    let metadata = args.options.metadata.load()?;
    run_with_metadata(args, trace, metadata, None)
}

pub(crate) fn run_with_metadata(
    args: CaptureArgs,
    trace: bool,
    metadata: Option<Value>,
    worker: Option<&mut crate::torchrun::Worker>,
) -> Result<i32, Box<dyn Error>> {
    if args.output.exists() {
        return Err(format!("output already exists: {}", args.output.display()).into());
    }
    let script = PathBuf::from(args.command.first().ok_or("a Python script is required")?);
    if !script.is_file() {
        return Err(format!("Python script not found: {}", script.display()).into());
    }
    let root = std::env::current_dir()?;
    let temporary = scratch()?;
    let (package, trace_arch) = python_sdk(&temporary, args.options.accelerator.as_deref(), trace)?;
    fs::write(
        package.join("_runner.py"),
        include_str!("../python/baseline_profiler/_runner.py"),
    )?;
    let raw_output = temporary.0.join("capture.json");
    let mut name = script
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let suffix = worker.as_ref().map_or("", |worker| worker.label.as_str());
    while name.len() + suffix.len() > 128 {
        name.pop();
    }
    name.push_str(suffix);
    let mut config = json!({
        "output":raw_output,"clock_origin":true,"mode":if trace {"trace"} else {"sample"},"root":root,
        "no_source":args.options.no_source,"include_dependencies":args.options.include_dependencies,
        "interval_ms":args.options.interval_ms,"max_events":args.options.max_events,
        "name":name, "_trace_arch":trace_arch,
    });
    if let Some(backend) = &args.options.accelerator {
        config["accelerator"] = json!(backend);
    }
    if let Some(metadata) = &metadata {
        // Keep opted-in values out of the child environment and avoid platform
        // environment size limits for a large but valid configuration.
        let path = temporary.0.join("arguments.json");
        private_write(&path, &metadata["args"])?;
        config["metadata_args_path"] = json!(path);
    }
    // Import the embedded SDK without changing the target's inherited PYTHONPATH.
    let bootstrap = format!(
        "import sys; sys.path.insert(0, {}); from baseline_profiler._runner import main; main()",
        serde_json::to_string(&temporary.0.to_string_lossy())?
    );
    eprintln!(
        "prof: {} capture -> {}",
        if trace { "trace" } else { "sample" },
        args.output.display()
    );
    let clock_origin = if args.options.no_system {
        None
    } else {
        match monotonic_ns() {
            Ok(origin) => Some(origin),
            Err(error) => {
                eprintln!(
                    "prof: system series omitted because the monotonic clock failed: {error}"
                );
                None
            }
        }
    };
    #[cfg(unix)]
    let signal_streams = if worker.is_none() && tokio::runtime::Handle::try_current().is_ok() {
        Some((
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())?,
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?,
        ))
    } else {
        None
    };
    let mut command = Command::new(&args.options.python);
    if worker.is_some() {
        command.arg("-u");
    }
    command
        .arg("-c")
        .arg(bootstrap)
        .arg(&script)
        .args(&args.command[1..])
        .env("BASELINE_PROFILER_CONFIG", config.to_string());
    // Group signals sent while preparing the embedded SDK have no Python
    // recipient yet. Once started, the worker receives them directly.
    #[cfg(unix)]
    if let Some(signal) = worker.and_then(crate::torchrun::Worker::pending_shutdown) {
        return Ok(128 + signal);
    }
    let mut child = command.spawn()?;
    let monitor = clock_origin.map(|origin| crate::monitor::start(child.id(), origin));
    #[cfg(unix)]
    let signals = signal_streams.map(|(mut interrupt, mut terminate)| {
        let pid = child.id() as libc::pid_t;
        tokio::spawn(async move {
            loop {
                let signal = tokio::select! {
                    _ = interrupt.recv() => libc::SIGINT,
                    _ = terminate.recv() => libc::SIGTERM,
                };
                // The pid belongs to the child held and waited by this invocation.
                unsafe {
                    libc::kill(pid, signal);
                }
            }
        })
    });
    let waited = child.wait();
    #[cfg(unix)]
    if let Some(signals) = signals {
        signals.abort();
    }
    let mut monitored = monitor.map(|monitor| monitor.finish()).unwrap_or_default();
    let status = waited?;
    #[cfg(unix)]
    let code = {
        use std::os::unix::process::ExitStatusExt;
        status
            .code()
            .unwrap_or_else(|| 128 + status.signal().unwrap_or(1))
    };
    #[cfg(not(unix))]
    let code = status.code().unwrap_or(1);
    let mut record: PythonRun = match fs::read(&raw_output)
        .and_then(|bytes| serde_json::from_slice(&bytes).map_err(std::io::Error::other))
    {
        Ok(record) => record,
        Err(error) => {
            eprintln!("prof: no capture was saved ({error}); child exit {code}");
            return Ok(if code == 0 { 1 } else { code });
        }
    };
    if let Some(metadata) = metadata {
        crate::metadata::apply(&mut record.fields, &metadata)?;
    }
    if let Some(offset) = record
        .origin
        .zip(clock_origin)
        .and_then(|(stamp, origin)| stamp.checked_sub(origin))
    {
        monitored.align(offset, record.profile.duration_ns);
    } else if clock_origin.is_some() {
        monitored = crate::monitor::MonitorOutput::default();
        eprintln!("prof: system series omitted because the monotonic clocks could not be aligned");
    }
    if !status.success() {
        record.fields["status"] = json!(if code == 130 || code == 143 {
            "interrupted"
        } else {
            "failed"
        });
    }
    record.profile.finish(Some(monitored))?;
    if let Err(error) = save_recording(&args.output, &record) {
        eprintln!("prof: capture save failed: {error}");
        return Ok(if code == 0 { 1 } else { code });
    }
    let bytes = fs::metadata(&args.output)?.len();
    eprintln!(
        "prof: saved {} events, {} dropped, {} bytes",
        record.profile.events.len(),
        record.profile.fields["dropped"],
        bytes
    );
    if bytes > 4 * 1024 * 1024 {
        eprintln!(
            "prof: over the default 4 MiB server limit. Use a local viewer or an appropriately configured --max-profile-mib."
        );
    }
    Ok(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_run_preserves_timeline_and_metadata_except_private_origin() {
        let mut input = json!({
            "name": "処理", "args": {"speed": 0.12345678901234567}, "_capture_origin_ns": 700,
            "profile": {
                "duration_ns": 900, "series": [{"points": [[3, 4.5]]}],
                "summary": {"total_calls": 2, "incomplete_calls": 1},
                "events": [
                    {"id": 0, "parent": null, "name": "job", "kind": "span", "file": "job.py",
                     "line": null, "thread": 1, "start_ns": 10, "duration_ns": 890, "complete": false},
                    {"id": 1, "parent": 0, "name": "call", "kind": "trace", "file": "job.py",
                     "line": 5, "thread": 1, "start_ns": 24, "duration_ns": 7, "complete": true,
                     "definition_file": "helper.py", "definition_line": -1,
                     "extra": {"id": 2, "flags": [true, null]}}
                ]
            }
        });
        let run: PythonRun = serde_json::from_slice(&serde_json::to_vec(&input).unwrap()).unwrap();
        assert_eq!(run.origin, Some(700));
        input.as_object_mut().unwrap().remove("_capture_origin_ns");
        assert_eq!(serde_json::to_value(run).unwrap(), input);
    }

    #[test]
    fn python_summary_fields_distinguish_missing_null_and_extended_values() {
        for key in ["summary", "span_summary", "sample_summary"] {
            for value in [
                Value::Null,
                json!({
                    "functions": [{"name": "step", "recorded_count": 9007199254740993_u64,
                        "line": null, "extra": [null, true, 0.125]}],
                    "extra": {"count": u64::MAX}
                }),
            ] {
                let mut input = json!({"duration_ns": 10, "events": [], "series": []});
                input[key] = value;
                let profile: PythonProfile =
                    serde_json::from_slice(&serde_json::to_vec(&input).unwrap()).unwrap();
                assert_eq!(serde_json::to_value(profile).unwrap(), input);
            }
        }
    }

    #[test]
    fn python_series_remain_untyped_when_combined_with_system_samples() {
        let original = json!([
            {"name": "SDK", "unit": "custom", "device": "python", "points": [[0, 9007199254740993_u64]],
             "future": {"flags": [true, null], "ratio": 0.12345678901234567}},
            {"name": "Resident memory", "unit": "MiB", "device": "process:1", "points": [[1, 2.5]],
             "sampling_stride": 2, "future": [1, "x"]},
            {"points": "invalid"}, null, [1, 2]
        ]);
        let mut profile: PythonProfile = serde_json::from_value(json!({
            "duration_ns": 10, "events": [], "series": original
        }))
        .unwrap();
        let mut monitored = crate::monitor::MonitorOutput::default();
        monitored.series.push(crate::monitor::SensorSeries {
            points: vec![(3, 0.12345678901234567), (10, -0.0)],
            metadata: json!({"name": "CPU utilization", "unit": "%", "device": "host",
                "sampling_interval_ns": 250_000_000, "sampling_stride": 1,
                "point_limit_reached": false, "future": {"flags": [false, null]}}),
        });
        let expected_system = json!({
            "name": "CPU utilization", "unit": "%", "device": "host",
            "points": [[3, 0.12345678901234567], [10, -0.0]],
            "sampling_interval_ns": 250_000_000, "sampling_stride": 1,
            "point_limit_reached": false, "future": {"flags": [false, null]}
        });
        profile.finish(Some(monitored)).unwrap();
        let encoded = serde_json::to_vec(&profile).unwrap();
        let output: Value = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(
            &output["series"].as_array().unwrap()[..5],
            original.as_array().unwrap()
        );
        assert_eq!(output["series"][5], expected_system);
        assert!(
            output["series"][5]["points"][1][1]
                .as_f64()
                .unwrap()
                .is_sign_negative()
        );
        assert!(output["capture_finished_unix_ms"].as_u64().is_some());
    }

    #[test]
    fn child_settings_are_complete_before_the_file_is_closed() {
        let dir = scratch().unwrap();
        let path = dir.0.join("options");
        let settings = json!({"args": {"label": "設定".repeat(4096)}});
        let file = private_write(&path, &settings).unwrap();
        assert!(private_write(&path, &json!({})).is_err());
        let bytes = fs::read(&path).unwrap();
        assert!(bytes.ends_with(b"\n"));
        assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap(), settings);
        drop(file);
        drop(dir);
        assert!(!path.exists());
        assert!(!path.parent().unwrap().exists());
    }

    #[test]
    fn arguments_after_script_are_never_profiler_options() {
        use clap::Parser;
        #[derive(Parser)]
        struct TestCli {
            #[command(flatten)]
            capture: CaptureArgs,
        }
        let parsed = TestCli::parse_from([
            "prof",
            "--output",
            "run.json",
            "app.py",
            "--output",
            "child.json",
            "--trace",
        ]);
        assert_eq!(parsed.capture.output, PathBuf::from("run.json"));
        assert_eq!(
            parsed.capture.command,
            vec![
                OsString::from("app.py"),
                "--output".into(),
                "child.json".into(),
                "--trace".into()
            ]
        );
    }

    #[test]
    fn capture_preserves_failure_and_writes_private_run() {
        let directory = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
        let script = directory.path().join("program.py");
        let output = directory.path().join("run.json");
        fs::write(
            &script,
            "import sys\ndef child(): return 12\nchild()\nsys.exit(7)\n",
        )
        .unwrap();
        let code = run(
            CaptureArgs {
                output: output.clone(),
                options: CaptureOptions {
                    metadata: Default::default(),
                    python: if cfg!(windows) { "python" } else { "python3" }.into(),
                    no_source: true,
                    include_dependencies: false,
                    no_system: true,
                    accelerator: None,
                    interval_ms: 10,
                    max_events: 1000,
                },
                command: vec![script.into_os_string()],
            },
            true,
        )
        .unwrap();
        assert_eq!(code, 7);
        let record: Value = serde_json::from_slice(&fs::read(&output).unwrap()).unwrap();
        assert_eq!(record["status"], "failed");
        assert_eq!(record["args"], json!({}));
        assert!(record.get("context").is_none());
        assert_eq!(record["profile"]["sources"], json!({}));
        assert!(
            record["profile"]["events"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["name"] == "child")
        );
        assert!(record.get("_capture_origin_ns").is_none());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&output).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }

    #[test]
    fn refuses_existing_output_before_starting_child() {
        let directory = tempfile::tempdir().unwrap();
        let output = directory.path().join("run.json");
        fs::write(&output, b"retain me").unwrap();
        let result = run(
            CaptureArgs {
                output: output.clone(),
                options: CaptureOptions {
                    metadata: Default::default(),
                    python: "must-not-run".into(),
                    no_source: true,
                    include_dependencies: false,
                    no_system: true,
                    accelerator: None,
                    interval_ms: 10,
                    max_events: 1000,
                },
                command: vec!["absent.py".into()],
            },
            true,
        );
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("output already exists")
        );
        assert_eq!(fs::read(&output).unwrap(), b"retain me");
    }
}
