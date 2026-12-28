#[cfg(unix)]
mod terminal;

use crate::capture::{Scratch, monotonic_ns, private_file, python_sdk, scratch};
use serde_json::{Value, json};
use std::{
    error::Error,
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{BufReader, BufWriter, Read, Write},
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicI32, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(clap::Args, Debug, Default, PartialEq)]
pub(crate) struct Args {
    #[command(flatten)]
    metadata: crate::metadata::Options,
    /// Save one private Run, or an array of Runs for multiple processes.
    #[arg(long, conflicts_with = "output_dir")]
    output: Option<PathBuf>,
    /// Create a private directory containing one Run JSON per process capture.
    #[arg(long)]
    output_dir: Option<PathBuf>,
    /// Omit source bodies; retain relative file labels and line numbers.
    #[arg(long)]
    no_source: bool,
    /// Include bounded dependency source and standard library frames.
    #[arg(long)]
    include_dependencies: bool,
    /// Disable OS and GPU sensors.
    #[arg(long)]
    no_system: bool,
    /// Sample MPS or Cloud TPU metrics in Python processes.
    #[arg(long, value_parser = ["mps", "tpu"], conflicts_with = "no_system")]
    accelerator: Option<String>,
    /// Requested sampling interval in milliseconds (default: 10).
    #[arg(long, value_parser = clap::value_parser!(u64).range(1..=60_000))]
    interval_ms: Option<u64>,
    /// Timeline event budget per process (default: 20000).
    #[arg(long, value_parser = clap::value_parser!(u64).range(1..=1_000_000))]
    max_events: Option<u64>,
    /// Execute this command verbatim. The -- separator is required.
    #[arg(last = true, num_args = 1.., value_name = "COMMAND")]
    command: Vec<OsString>,
}

impl Args {
    pub(crate) fn supplied(&self) -> bool {
        *self != Self::default()
    }
}

fn create_private_dir(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(path)
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let staging = private_staging(path)?;
        let wide = |path: &Path| {
            path.as_os_str()
                .encode_wide()
                .chain(Some(0))
                .collect::<Vec<_>>()
        };
        if unsafe {
            windows_sys::Win32::Storage::FileSystem::MoveFileW(
                wide(&staging.0).as_ptr(),
                wide(path).as_ptr(),
            )
        } == 0
        {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }
}

fn private_staging(path: &Path) -> std::io::Result<crate::capture::Scratch> {
    let mut random = [0u8; 16];
    getrandom::fill(&mut random).map_err(std::io::Error::other)?;
    let suffix: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
    let staging = path.with_file_name(format!(".prof-{suffix}.tmp"));
    #[cfg(unix)]
    create_private_dir(&staging)?;
    #[cfg(windows)]
    crate::store::windows::create_private_dir(&staging)?;
    Ok(crate::capture::Scratch(staging))
}

fn read_record<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    if !fs::symlink_metadata(path)?.file_type().is_file() {
        return Err("capture record is not a regular file".into());
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    const BUFFER_LIMIT: u64 = 8 * 1024 * 1024;
    let file = options.open(path)?;
    let size = file.metadata()?.len();
    if size >= BUFFER_LIMIT {
        return Ok(serde_json::from_reader(BufReader::new(file))?);
    }
    let mut bytes = Vec::with_capacity(size as usize + 1);
    file.take(size + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != size {
        return Err("capture record changed size during collection".into());
    }
    Ok(serde_json::from_slice(&bytes)?)
}

fn publish(path: &Path, write: impl FnOnce(&mut BufWriter<File>) -> Result<()>) -> Result<()> {
    let staging = private_staging(path)?;
    let staging_file = staging.0.join("capture.json");
    let mut file = BufWriter::new(private_file(&staging_file)?);
    let result = (|| {
        write(&mut file)?;
        file.write_all(b"\n")?;
        file.flush()?;
        file.get_ref().sync_all()?;
        fs::hard_link(&staging_file, path)?;
        Ok(())
    })();
    drop(file);
    result
}

fn prepare(args: &Args, trace: bool, arguments: Value) -> Result<Scratch> {
    let temporary = scratch()?;
    let package = python_sdk(&temporary, args.accelerator.as_deref())?;
    fs::write(
        package.join("_process.py"),
        include_str!("../python/baseline_profiler/_process.py"),
    )?;
    fs::write(
        temporary.0.join("sitecustomize.py"),
        include_str!("../python/baseline_profiler/_sitecustomize.py"),
    )?;
    fs::create_dir(temporary.0.join("active"))?;
    fs::create_dir(temporary.0.join("records"))?;
    let settings = json!({
        "root": std::env::current_dir()?, "mode": if trace { "trace" } else { "sample" },
        "clock_origin": true, "no_source": args.no_source,
        "include_dependencies": args.include_dependencies,
        "interval_ms": args.interval_ms.unwrap_or(10), "max_events": args.max_events.unwrap_or(20_000),
        "accelerator": args.accelerator, "args": arguments,
    });
    private_file(&temporary.0.join("settings.json"))?.write_all(&serde_json::to_vec(&settings)?)?;
    Ok(temporary)
}

pub(crate) fn run(args: Args, trace: bool) -> Result<i32> {
    let executable = args
        .command
        .first()
        .ok_or("run requires -- COMMAND [ARG ...]")?;
    let metadata = args.metadata.load()?;
    let arguments = metadata
        .as_ref()
        .map_or_else(|| json!({}), |value| value["args"].clone());
    let map = arguments
        .as_object()
        .ok_or("metadata args must be an object")?;
    if map.len() > 62 || map.contains_key("prof_pid") || map.contains_key("prof_ppid") {
        return Err(
            "local capture reserves prof_pid and prof_ppid; metadata accepts at most 62 arguments"
                .into(),
        );
    }
    let output = args.output.as_deref().unwrap_or(Path::new("prof-run.json"));
    let destination = args.output_dir.as_deref().unwrap_or(output);
    match fs::symlink_metadata(destination) {
        Ok(_) => return Err("capture output already exists".into()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    if let Some(directory) = &args.output_dir {
        create_private_dir(directory)?;
    } else if destination.file_name().is_none()
        || std::path::absolute(destination)?
            .parent()
            .is_none_or(|parent| !parent.is_dir())
    {
        return Err("choose a new output file in an existing directory".into());
    }
    let temporary = prepare(&args, trace, arguments)?;
    let active = temporary.0.join("active");
    let records = temporary.0.join("records");
    let mut python_path = vec![temporary.0.clone()];
    if let Some(existing) = std::env::var_os("PYTHONPATH") {
        python_path.extend(std::env::split_paths(&existing));
    }
    let interrupted = Arc::new(AtomicI32::new(0));
    #[cfg(unix)]
    let (mut interrupt, mut terminate) = (
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())?,
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?,
    );
    let origin = monotonic_ns()?;
    let mut command = Command::new(executable);
    command
        .args(&args.command[1..])
        .env("PYTHONPATH", std::env::join_paths(python_path)?);
    #[cfg(unix)]
    let (mut child, terminal) = terminal::Terminal::spawn(&mut command)?;
    #[cfg(windows)]
    let mut child = command.spawn()?;
    let pid = child.id();
    let monitor = (!args.no_system).then(|| crate::monitor::start_session(origin, active.clone()));
    let signal_flag = interrupted.clone();
    let running = Arc::new(AtomicBool::new(true));
    #[cfg(unix)]
    let signal_running = running.clone();
    let signals = tokio::spawn(async move {
        #[cfg(unix)]
        {
            loop {
                let signal = tokio::select! {
                    _ = interrupt.recv() => libc::SIGINT,
                    _ = terminate.recv() => libc::SIGTERM,
                };
                signal_flag.store(signal, Ordering::Relaxed);
                if signal_running.load(Ordering::Relaxed) {
                    unsafe {
                        libc::kill(-(pid as libc::pid_t), signal);
                    }
                }
            }
        }
        #[cfg(windows)]
        {
            let _ = tokio::signal::ctrl_c().await;
            signal_flag.store(2, Ordering::Relaxed);
        }
    });
    #[cfg(unix)]
    let waited = terminal.wait(&mut child);
    #[cfg(windows)]
    let waited = child.wait();
    #[cfg(windows)]
    if waited.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    running.store(false, Ordering::Relaxed);
    #[cfg(unix)]
    drop(terminal);
    let drain = Instant::now() + Duration::from_secs(1);
    let finished_pid = pid.to_string();
    while fs::read_dir(&active).is_ok_and(|mut entries| {
        entries.any(|entry| entry.is_ok_and(|entry| entry.file_name() != finished_pid.as_str()))
    }) && Instant::now() < drain
    {
        std::thread::sleep(Duration::from_millis(10));
    }
    let monitored = monitor.map(|monitor| monitor.finish()).unwrap_or_default();
    let status = match waited {
        Ok(status) => status,
        Err(error) => {
            signals.abort();
            return Err(error.into());
        }
    };
    #[cfg(unix)]
    let code = {
        use std::os::unix::process::ExitStatusExt;
        status
            .code()
            .unwrap_or_else(|| 128 + status.signal().unwrap_or(1))
    };
    #[cfg(windows)]
    let code = status.code().unwrap_or(1);
    let signal = interrupted.load(Ordering::Relaxed);
    let code = if signal != 0 { 128 + signal } else { code };
    let result = match collect(
        &records,
        &active,
        output,
        args.output_dir.as_deref(),
        &SessionResult {
            metadata: metadata.as_ref(),
            monitored: &monitored,
            origin,
            launcher_pid: pid,
            code,
        },
    ) {
        Ok(complete) => {
            if complete || code != 0 {
                code
            } else {
                1
            }
        }
        Err(error) => {
            eprintln!("prof: capture save failed: {error}");
            if code == 0 { 1 } else { code }
        }
    };
    signals.abort();
    let signal = interrupted.load(Ordering::Relaxed);
    Ok(if signal != 0 { 128 + signal } else { result })
}

struct SessionResult<'a> {
    metadata: Option<&'a Value>,
    monitored: &'a crate::monitor::MonitorOutput,
    origin: u64,
    launcher_pid: u32,
    code: i32,
}

struct Recording {
    path: PathBuf,
    pid: u32,
    start: u64,
    nonce: u64,
}

impl Recording {
    fn from_path(path: PathBuf) -> Option<Self> {
        let name = path.file_name()?.to_str()?.strip_suffix(".json")?;
        let (start, rest) = name.split_once('-')?;
        let (pid, nonce) = rest.split_once('-')?;
        if nonce.len() != 16 || !nonce.bytes().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let pid = pid.parse::<std::num::NonZeroU32>().ok()?.get();
        let start = start.parse().ok()?;
        let nonce = u64::from_str_radix(nonce, 16).ok()?;
        Some(Self {
            path,
            pid,
            start,
            nonce,
        })
    }

    fn read(&self, session: &SessionResult<'_>, last: bool) -> Result<Value> {
        let mut record: Value = read_record(&self.path)?;
        let start = record
            .as_object_mut()
            .and_then(|row| row.remove("_capture_origin_ns"))
            .and_then(|stamp| stamp.as_u64());
        if record["args"]["prof_pid"].as_u64() != Some(self.pid.into()) || start != Some(self.start)
        {
            return Err("recording does not match its process".into());
        }
        let parent = record["args"]["prof_ppid"]
            .as_u64()
            .ok_or("missing parent process ID")?;
        let duration = record["profile"]["duration_ns"]
            .as_u64()
            .ok_or("missing duration")?;
        if let Some(metadata) = session.metadata {
            crate::metadata::apply(&mut record, metadata)?;
        }
        if let Some(offset) = self.start.checked_sub(session.origin) {
            let monitored = session.monitored.for_process(self.pid, offset, duration);
            record["profile"]["series"]
                .as_array_mut()
                .ok_or("missing series")?
                .extend(monitored.series);
            if let Some(observation) = monitored.gpu_observation {
                record["profile"]["gpu_observation"] = serde_json::to_value(observation)?;
            }
        }
        // exec can produce multiple recordings with the same PID. A wait
        // result describes only the final invocation.
        if last {
            let exit = if self.pid == session.launcher_pid {
                i64::from(session.code)
            } else {
                let root = self.path.parent().ok_or("missing session")?;
                let outcome = root.with_file_name(format!("exit-{parent}-{}", self.pid));
                if outcome.try_exists()? {
                    read_record::<i64>(&outcome)?
                } else {
                    0
                }
            };
            if exit != 0 {
                record["status"] = json!(if matches!(exit, -2 | -15 | 130 | 143) {
                    "interrupted"
                } else {
                    "failed"
                });
            }
        }
        record["profile"]["capture_finished_unix_ms"] =
            json!(SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64);
        Ok(record)
    }
}

fn collect(
    records: &Path,
    active: &Path,
    output: &Path,
    output_dir: Option<&Path>,
    session: &SessionResult<'_>,
) -> Result<bool> {
    let unfinished = fs::read_dir(active)?.count();
    let mut invalid = 0;
    let mut entries = Vec::new();
    for entry in fs::read_dir(records)? {
        if let Some(item) = Recording::from_path(entry?.path()) {
            entries.push(item);
        } else {
            invalid += 1;
        }
    }
    entries.sort_unstable_by_key(|item| {
        (
            item.pid != session.launcher_pid,
            item.start,
            item.pid,
            item.nonce,
        )
    });
    let last: std::collections::HashMap<_, _> = entries
        .iter()
        .enumerate()
        .map(|(index, item)| (item.pid, index))
        .collect();
    let mut completed = entries
        .iter()
        .enumerate()
        .filter_map(
            |(index, item)| match item.read(session, last[&item.pid] == index) {
                Ok(record) => Some((item, record)),
                Err(error) => {
                    eprintln!("prof: could not read PID {}: {error}", item.pid);
                    invalid += 1;
                    None
                }
            },
        )
        .peekable();
    if completed.peek().is_none() {
        eprintln!(
            "prof: no Python capture was saved; {unfinished} unfinished, {invalid} invalid; child exit {}",
            session.code
        );
        return Ok(false);
    }
    let mut saved = 0;
    if let Some(directory) = output_dir {
        for (item, record) in completed {
            let name = format!("process-{}-{:016x}.json", item.pid, item.nonce);
            publish(&directory.join(name), |file| {
                serde_json::to_writer(file, &record)?;
                Ok(())
            })?;
            saved += 1;
        }
    } else {
        publish(output, |file| {
            if entries.len() > 1 {
                file.write_all(b"[")?;
            }
            for (_, record) in completed {
                if saved != 0 {
                    file.write_all(b",")?;
                }
                serde_json::to_writer(&mut *file, &record)?;
                saved += 1;
            }
            if entries.len() > 1 {
                file.write_all(b"]")?;
            }
            Ok(())
        })?;
    }
    eprintln!("prof: saved {saved} process captures");
    if unfinished + invalid != 0 {
        eprintln!(
            "prof: capture incomplete; {unfinished} unfinished and {invalid} invalid process captures"
        );
    }
    Ok(unfinished + invalid == 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::private_write;
    use clap::Parser;

    #[test]
    fn command_separator_preserves_server_names_and_flags() {
        let parsed = crate::Cli::try_parse_from([
            "prof",
            "run",
            "--no-system",
            "--",
            "list",
            "--dry-run",
            "--json",
            "--output",
            "child.json",
        ])
        .unwrap();
        let crate::Command::Server(crate::commands::ServerCommand::Run {
            command,
            capture,
            connection,
        }) = parsed.command
        else {
            panic!("wrong command");
        };
        assert!(command.is_none());
        assert!(!connection.dry_run && !connection.json);
        assert_eq!(
            capture.command,
            ["list", "--dry-run", "--json", "--output", "child.json"].map(OsString::from)
        );
        assert!(capture.no_system);
        assert!(crate::Cli::try_parse_from(["prof", "run", "python", "-c", "pass"]).is_err());
        assert!(
            crate::Cli::try_parse_from(["prof", "run", "--python", "python", "--", "true"])
                .is_err()
        );
    }

    #[test]
    fn server_run_subcommands_remain_distinct() {
        for command in [
            vec!["prof", "run", "list", "--dry-run"],
            vec!["prof", "run", "show", "1", "--json"],
            vec![
                "prof",
                "run",
                "--server",
                "http://localhost:1",
                "rename",
                "1",
                "name",
            ],
        ] {
            let parsed = crate::Cli::try_parse_from(command).unwrap();
            let crate::Command::Server(crate::commands::ServerCommand::Run {
                command,
                capture,
                ..
            }) = parsed.command
            else {
                panic!("wrong command");
            };
            assert!(command.is_some());
            assert!(!capture.supplied());
        }
    }

    #[test]
    fn explicit_default_options_are_still_capture_options() {
        let parsed =
            crate::Cli::try_parse_from(["prof", "run", "--interval-ms", "10", "list"]).unwrap();
        let crate::Command::Server(crate::commands::ServerCommand::Run { capture, .. }) =
            parsed.command
        else {
            panic!("wrong command");
        };
        assert!(capture.supplied());
    }

    fn record(pid: u32, origin: u64) -> Value {
        json!({"name":"worker", "status":"ok", "args":{"prof_pid":pid,"prof_ppid":1}, "_capture_origin_ns":origin, "profile":{"duration_ns":100,"series":[],"events":[]}})
    }

    #[test]
    fn collection_orders_launcher_first_and_preserves_worker_status() {
        let temp = tempfile::tempdir().unwrap();
        let records = temp.path().join("records");
        let active = temp.path().join("active");
        fs::create_dir(&records).unwrap();
        fs::create_dir(&active).unwrap();
        private_write(
            &records.join("101-20-0000000000000001.json"),
            &record(20, 101),
        )
        .unwrap();
        private_write(
            &records.join("102-10-0000000000000002.json"),
            &record(10, 102),
        )
        .unwrap();
        let output = temp.path().join("run.json");
        assert!(
            collect(
                &records,
                &active,
                &output,
                None,
                &SessionResult {
                    metadata: None,
                    monitored: &Default::default(),
                    origin: 100,
                    launcher_pid: 10,
                    code: 7
                }
            )
            .unwrap()
        );
        let values: Value = serde_json::from_reader(File::open(&output).unwrap()).unwrap();
        assert_eq!(values[0]["args"]["prof_pid"], 10);
        assert_eq!(values[0]["status"], "failed");
        assert_eq!(values[1]["status"], "ok");
        assert!(values[0].get("_capture_origin_ns").is_none());
        assert!(
            collect(
                &records,
                &active,
                &output,
                None,
                &SessionResult {
                    metadata: None,
                    monitored: &Default::default(),
                    origin: 100,
                    launcher_pid: 10,
                    code: 0
                }
            )
            .is_err()
        );
        assert_eq!(
            serde_json::from_reader::<_, Value>(File::open(&output).unwrap()).unwrap(),
            values
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(output).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }

    #[test]
    fn incomplete_capture_keeps_completed_single_run() {
        let temp = tempfile::tempdir().unwrap();
        let records = temp.path().join("records");
        let active = temp.path().join("active");
        fs::create_dir(&records).unwrap();
        fs::create_dir(&active).unwrap();
        private_write(
            &records.join("101-10-0000000000000001.json"),
            &record(10, 101),
        )
        .unwrap();
        fs::write(active.join("20"), "").unwrap();
        let output = temp.path().join("run.json");
        assert!(
            !collect(
                &records,
                &active,
                &output,
                None,
                &SessionResult {
                    metadata: None,
                    monitored: &Default::default(),
                    origin: 100,
                    launcher_pid: 10,
                    code: 0
                }
            )
            .unwrap()
        );
        let value: Value = serde_json::from_reader(File::open(output).unwrap()).unwrap();
        assert_eq!(value["args"]["prof_pid"], 10);
    }

    #[test]
    fn output_directory_is_private_and_never_reused() {
        let temp = tempfile::tempdir().unwrap();
        let output = temp.path().join("output");
        create_private_dir(&output).unwrap();
        assert!(create_private_dir(&output).is_err());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(output).unwrap().permissions().mode() & 0o777,
                0o700
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn collection_rejects_symlink_records() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("record.json");
        private_write(&path, &record(10, 101)).unwrap();
        let link = temp.path().join("link.json");
        std::os::unix::fs::symlink(path, &link).unwrap();
        assert!(read_record::<Value>(&link).is_err());
    }

    #[test]
    fn record_reader_preserves_values_and_rejects_trailing_data_at_all_sizes() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("record.json");
        let expected = json!({
            "label": "日本語\n\"\\",
            "numbers": [u64::MAX, i64::MIN, 5e-324, 1.2345678901234567, 1e308],
        });
        let source = serde_json::to_vec(&expected).unwrap();
        for size in [
            source.len(),
            8 * 1024 * 1024 - 1,
            8 * 1024 * 1024,
            8 * 1024 * 1024 + 1,
        ] {
            let mut bytes = source.clone();
            bytes.resize(size, b' ');
            fs::write(&path, &bytes).unwrap();
            assert_eq!(read_record::<Value>(&path).unwrap(), expected);
            bytes.extend_from_slice(b"null");
            fs::write(&path, &bytes).unwrap();
            assert!(read_record::<Value>(&path).is_err());
        }
    }

    #[test]
    fn record_reader_rejects_invalid_json_and_preserves_exit_codes() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("record.json");
        for bytes in [b"".as_slice(), b"{", b"[1,]", b"\"\xff\"", b"1e999"] {
            fs::write(&path, bytes).unwrap();
            assert!(read_record::<Value>(&path).is_err());
        }
        fs::write(&path, b"-15\n").unwrap();
        assert_eq!(read_record::<i64>(&path).unwrap(), -15);
        fs::write(&path, b"9223372036854775808").unwrap();
        assert!(read_record::<i64>(&path).is_err());
    }
}
