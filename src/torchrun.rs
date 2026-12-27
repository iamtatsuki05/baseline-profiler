use crate::{capture, metadata};
use clap::Args as ClapArgs;
use serde_json::{Value, json};
use std::{error::Error, ffi::OsString, fs, path::PathBuf, process::Command};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const RANK_ARGS: [&str; 4] = [
    "torchrun_rank",
    "torchrun_local_rank",
    "torchrun_world_size",
    "torchrun_restart",
];

#[derive(ClapArgs, Debug)]
pub(crate) struct Args {
    #[command(flatten)]
    options: capture::CaptureOptions,
    /// Directory for attempt-N-rank-N.json worker recordings.
    #[arg(long)]
    output_dir: PathBuf,
    /// Torchrun options, script and script arguments, after --.
    #[arg(required = true, num_args = 1.., last = true, value_name = "TORCHRUN_ARGS")]
    command: Vec<OsString>,
}

#[derive(ClapArgs, Debug)]
pub(crate) struct WorkerArgs {
    #[arg(long)]
    config: PathBuf,
    #[arg(long)]
    python: OsString,
    #[arg(required = true, num_args = 1.., last = true)]
    command: Vec<OsString>,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct WorkerConfig {
    options: capture::CaptureOptions,
    output_dir: PathBuf,
    metadata: Value,
}

fn base_metadata(options: &metadata::Options) -> Result<Value> {
    let value = options.load()?.unwrap_or_else(|| json!({"args":{}}));
    let args = value["args"].as_object().ok_or("invalid metadata args")?;
    if RANK_ARGS.iter().any(|key| args.contains_key(*key)) {
        return Err("metadata args reserve torchrun_rank, torchrun_local_rank, torchrun_world_size and torchrun_restart".into());
    }
    if args.len() > 60 {
        return Err(
            "torchrun metadata accepts at most 60 arguments; four are reserved for worker identity"
                .into(),
        );
    }
    Ok(value)
}

#[cfg(unix)]
fn shutdown_signals() -> Result<[tokio::signal::unix::Signal; 4]> {
    use tokio::signal::unix::{SignalKind, signal};
    Ok([
        signal(SignalKind::interrupt())?,
        signal(SignalKind::terminate())?,
        signal(SignalKind::hangup())?,
        signal(SignalKind::quit())?,
    ])
}

pub(crate) fn run(args: Args, trace: bool) -> Result<i32> {
    if std::env::var_os("PYTHON_EXEC").is_some_and(|value| value.is_empty()) {
        return Err("PYTHON_EXEC is empty. Unset it or name a Python interpreter.".into());
    }
    let metadata = base_metadata(&args.options.metadata)?;
    fs::create_dir_all(&args.output_dir)?;
    let temporary = capture::scratch()?;
    let config_path = temporary.0.join("workers.json");
    let mut command = Command::new(&args.options.python);
    capture::private_write(
        &config_path,
        &WorkerConfig {
            options: args.options,
            output_dir: fs::canonicalize(&args.output_dir)?,
            metadata,
        },
    )?;
    command
        .arg("-u")
        .arg("-c")
        .arg(include_str!("../python/baseline_profiler/_torchrun.py"))
        .arg(std::env::current_exe()?);
    if trace {
        command.arg("--trace");
    }
    command
        .arg("torchrun-worker")
        .arg("--config")
        .arg(config_path);
    command.arg("--").args(args.command);
    #[cfg(unix)]
    let mut signals = shutdown_signals()?;
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command.spawn()?;
    #[cfg(unix)]
    let forward = {
        let pid = child.id() as libc::pid_t;
        tokio::spawn(async move {
            let [interrupt, terminate, hangup, quit] = &mut signals;
            loop {
                let signal = tokio::select! {
                    _ = interrupt.recv() => libc::SIGINT,
                    _ = terminate.recv() => libc::SIGTERM,
                    _ = hangup.recv() => libc::SIGHUP,
                    _ = quit.recv() => libc::SIGQUIT,
                };
                unsafe {
                    libc::kill(pid, signal);
                }
            }
        })
    };
    let waited = child.wait();
    #[cfg(unix)]
    forward.abort();
    let status = waited?;
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        Ok(status
            .code()
            .unwrap_or_else(|| 128 + status.signal().unwrap_or(1)))
    }
    #[cfg(not(unix))]
    Ok(status.code().unwrap_or(1))
}

fn worker_identity(values: [&str; 4]) -> Result<[u64; 4]> {
    let mut identity = [0; 4];
    for (index, value) in values.iter().enumerate() {
        if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(format!("{} must be a nonnegative integer", RANK_ARGS[index]).into());
        }
        let number: u64 = value.parse()?;
        if number > 9_007_199_254_740_991 {
            return Err(format!("{} exceeds the Run integer limit", RANK_ARGS[index]).into());
        }
        identity[index] = number;
    }
    let [rank, local_rank, world_size, _] = identity;
    if world_size == 0 || rank >= world_size || local_rank >= world_size {
        return Err("torchrun ranks must be less than the positive world size".into());
    }
    Ok(identity)
}

pub(crate) struct Worker {
    pub label: String,
    #[cfg(unix)]
    signals: [tokio::signal::unix::Signal; 4],
}

#[cfg(unix)]
impl Worker {
    pub fn pending_shutdown(&mut self) -> Option<i32> {
        use std::task::{Context, Waker};
        let mut cx = Context::from_waker(Waker::noop());
        self.signals
            .iter_mut()
            .zip([libc::SIGINT, libc::SIGTERM, libc::SIGHUP, libc::SIGQUIT])
            .find_map(|(stream, signal)| stream.poll_recv(&mut cx).is_ready().then_some(signal))
    }
}

struct Reservation(PathBuf);

impl Reservation {
    fn acquire(path: PathBuf) -> std::io::Result<Self> {
        let mut options = fs::OpenOptions::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.create_new(true).write(true).open(&path)?;
        Ok(Self(path))
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub(crate) fn worker(args: WorkerArgs, trace: bool) -> Result<i32> {
    let mut config: WorkerConfig = serde_json::from_reader(fs::File::open(&args.config)?)?;
    let mut metadata = metadata::validate(config.metadata)?;
    if RANK_ARGS
        .iter()
        .any(|key| metadata["args"].get(*key).is_some())
    {
        return Err("worker metadata contains reserved torchrun arguments".into());
    }
    let values = [
        "RANK",
        "LOCAL_RANK",
        "WORLD_SIZE",
        "TORCHELASTIC_RESTART_COUNT",
    ]
    .map(std::env::var);
    let values = values
        .into_iter()
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let identity = worker_identity([&values[0], &values[1], &values[2], &values[3]])?;
    for (key, value) in RANK_ARGS.into_iter().zip(identity) {
        metadata["args"][key] = json!(value);
    }
    let metadata = metadata::validate(metadata)?;
    let [rank, _, _, restart] = identity;
    let stem = format!("attempt-{restart}-rank-{rank}");
    let output = config.output_dir.join(format!("{stem}.json"));
    config.options.python = args.python;
    // TorchElastic signals the whole worker group. Guard the collector before
    // reserving the output, and let Python receive its own copy of the signal.
    let mut worker = Worker {
        label: format!(" [rank {rank}, attempt {restart}]"),
        #[cfg(unix)]
        signals: shutdown_signals()?,
    };
    let _reservation = Reservation::acquire(config.output_dir.join(format!(".{stem}.lock")))?;
    capture::run_with_metadata(
        capture::CaptureArgs {
            options: config.options,
            output,
            command: args.command,
        },
        trace,
        Some(metadata),
        Some(&mut worker),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_identity_rejects_invalid_values() {
        assert_eq!(worker_identity(["1", "1", "2", "3"]).unwrap(), [1, 1, 2, 3]);
        for values in [
            ["0", "0", "0", "0"],
            ["2", "0", "2", "0"],
            ["0", "2", "2", "0"],
            ["-1", "0", "2", "0"],
            ["0", "0", "2", "+1"],
            ["0", "0", "2", "9007199254740992"],
            ["", "0", "2", "0"],
        ] {
            assert!(worker_identity(values).is_err(), "{values:?}");
        }
    }
}
