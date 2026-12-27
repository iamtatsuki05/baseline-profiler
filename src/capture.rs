use clap::Args;
use serde_json::{Value, json};
use std::{
    error::Error,
    ffi::OsString,
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Args, Debug)]
#[command(trailing_var_arg = true)]
pub struct CaptureArgs {
    #[command(flatten)]
    pub(crate) metadata: crate::metadata::Options,
    /// Save a private Run JSON file. An existing file is never overwritten.
    #[arg(long, default_value = "prof-run.json")]
    pub output: PathBuf,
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
    /// Requested stack sampling interval, in milliseconds (not a guarantee).
    #[arg(long, default_value_t = 10, value_parser = clap::value_parser!(u64).range(1..=60_000))]
    pub interval_ms: u64,
    /// Timeline detail budget. Whole-run aggregates continue when the timeline is full.
    #[arg(long, default_value_t = 20_000, value_parser = clap::value_parser!(u64).range(1..=1_000_000))]
    pub max_events: u64,
    #[arg(required = true, num_args = 1.., trailing_var_arg = true, allow_hyphen_values = true, value_name = "SCRIPT_AND_ARGS")]
    pub command: Vec<OsString>,
}

pub(crate) struct Scratch(pub(crate) PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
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
pub(crate) fn monotonic_ns() -> u64 {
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
        return 0;
    }
    stamp.tv_sec as u64 * 1_000_000_000 + stamp.tv_nsec as u64
}

#[cfg(windows)]
pub(crate) fn monotonic_ns() -> u64 {
    use windows_sys::Win32::System::Performance::{
        QueryPerformanceCounter, QueryPerformanceFrequency,
    };
    let (mut ticks, mut frequency) = (0, 0);
    // CPython's Windows monotonic clock uses the same counter. Scale before dividing.
    if unsafe { QueryPerformanceFrequency(&mut frequency) } == 0
        || frequency <= 0
        || unsafe { QueryPerformanceCounter(&mut ticks) } == 0
        || ticks < 0
    {
        return 0;
    }
    (ticks as u128 * 1_000_000_000 / frequency as u128) as u64
}

pub(crate) fn private_write(
    path: &Path,
    value: &impl serde::Serialize,
) -> Result<(), Box<dyn Error>> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = std::io::BufWriter::new(options.open(path)?);
    serde_json::to_writer(&mut file, value)?;
    file.write_all(b"\n")?;
    file.flush()?;
    file.get_ref().sync_all()?;
    Ok(())
}

pub fn run(args: CaptureArgs, trace: bool) -> Result<i32, Box<dyn Error>> {
    if args.output.exists() {
        return Err(format!("output already exists: {}", args.output.display()).into());
    }
    let metadata = args.metadata.load()?;
    let script = PathBuf::from(args.command.first().ok_or("a Python script is required")?);
    if !script.is_file() {
        return Err(format!("Python script not found: {}", script.display()).into());
    }
    let root = std::env::current_dir()?;
    let temporary = scratch()?;
    let package = temporary.0.join("baseline_profiler");
    fs::create_dir(&package)?;
    fs::write(
        package.join("__init__.py"),
        include_str!("../python/baseline_profiler/__init__.py"),
    )?;
    fs::write(
        package.join("_runner.py"),
        include_str!("../python/baseline_profiler/_runner.py"),
    )?;
    let raw_output = temporary.0.join("capture.json");
    let mut config = json!({
        "output":raw_output,"clock_origin":true,"mode":if trace {"trace"} else {"sample"},"root":root,
        "no_source":args.no_source,"include_dependencies":args.include_dependencies,
        "interval_ms":args.interval_ms,"max_events":args.max_events,
        "name":script.file_name().unwrap_or_default().to_string_lossy(),
    });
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
    let clock_origin = monotonic_ns();
    let origin = Instant::now();
    #[cfg(unix)]
    let signal_streams = if tokio::runtime::Handle::try_current().is_ok() {
        Some((
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())?,
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?,
        ))
    } else {
        None
    };
    let mut child = Command::new(&args.python)
        .arg("-c")
        .arg(bootstrap)
        .arg(&script)
        .args(&args.command[1..])
        .env("BASELINE_PROFILER_CONFIG", config.to_string())
        .spawn()?;
    let monitor = if args.no_system {
        None
    } else {
        Some(crate::monitor::start(child.id(), origin))
    };
    #[cfg(unix)]
    let signals = if let Ok(runtime) = tokio::runtime::Handle::try_current() {
        let pid = child.id() as libc::pid_t;
        let (mut interrupt, mut terminate) = signal_streams.unwrap();
        Some(runtime.spawn(async move {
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
        }))
    } else {
        None
    };
    let waited = child.wait();
    #[cfg(unix)]
    if let Some(signals) = signals {
        signals.abort();
    }
    let mut series = monitor.map(|monitor| monitor.finish()).unwrap_or_default();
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
    let mut record: Value = match fs::read(&raw_output)
        .and_then(|bytes| serde_json::from_slice(&bytes).map_err(std::io::Error::other))
    {
        Ok(record) => record,
        Err(error) => {
            eprintln!("prof: no capture was saved ({error}); child exit {code}");
            return Ok(if code == 0 { 1 } else { code });
        }
    };
    if let Some(metadata) = metadata {
        crate::metadata::apply(&mut record, &metadata)?;
    }
    let python_origin = record
        .as_object_mut()
        .and_then(|value| value.remove("_capture_origin_ns"))
        .and_then(|value| value.as_u64());
    let duration = record["profile"]["duration_ns"].as_u64().unwrap_or(0);
    if let Some(offset) = python_origin
        .and_then(|stamp| stamp.checked_sub(clock_origin))
        .filter(|_| clock_origin != 0)
    {
        for series in &mut series {
            if let Some(points) = series["points"].as_array_mut() {
                points.retain_mut(|point| {
                    let Some(t) = point[0].as_u64().and_then(|t| t.checked_sub(offset)) else {
                        return false;
                    };
                    if t > duration {
                        return false;
                    }
                    point[0] = json!(t);
                    true
                });
            }
        }
        series.retain(|series| {
            series["points"]
                .as_array()
                .is_some_and(|points| !points.is_empty())
        });
    } else if !args.no_system {
        series.clear();
        eprintln!("prof: system series omitted because the monotonic clocks could not be aligned");
    }
    if let Some(points) = record["profile"]["series"].as_array_mut() {
        points.extend(series);
    }
    if !status.success() {
        record["status"] = json!(if code == 130 || code == 143 {
            "interrupted"
        } else {
            "failed"
        });
    }
    record["profile"]["capture_finished_unix_ms"] =
        json!(SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64);
    if let Err(error) = private_write(&args.output, &record) {
        eprintln!("prof: capture save failed: {error}");
        return Ok(if code == 0 { 1 } else { code });
    }
    let bytes = fs::metadata(&args.output)?.len();
    eprintln!(
        "prof: saved {} events, {} dropped, {} bytes",
        record["profile"]["events"].as_array().map_or(0, Vec::len),
        record["profile"]["dropped"],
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
                metadata: Default::default(),
                output: output.clone(),
                python: if cfg!(windows) { "python" } else { "python3" }.into(),
                no_source: true,
                include_dependencies: false,
                no_system: true,
                interval_ms: 10,
                max_events: 1000,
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
                metadata: Default::default(),
                output: output.clone(),
                python: "must-not-run".into(),
                no_source: true,
                include_dependencies: false,
                no_system: true,
                interval_ms: 10,
                max_events: 1000,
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
