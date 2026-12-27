//! Cargo compiles the selected target. Only its runner starts the recording.
mod channel;
mod collect;
mod report;
mod scale;
mod symbols;

use crate::capture;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    env,
    error::Error,
    ffi::{OsStr, OsString},
    fs,
    path::{Path, PathBuf},
    process::{Command, ExitStatus},
    time::Instant,
};
type Result<T> = std::result::Result<T, Box<dyn Error>>;
const PROBE: &str = include_str!("probe.rs");
const SCALE: &str = include_str!("scale.rs");
const CHANNEL: &str = include_str!("channel.rs");
const OBJECT: &str = "PROF_NATIVE_OBJECT";
const FLAGS: &[&str] = &[
    "-Cpasses=sancov-module",
    "-Cllvm-args=-sanitizer-coverage-level=1",
    "-Cllvm-args=-sanitizer-coverage-trace-pc-entry-exit",
    "-Cdebuginfo=1",
    "-Cstrip=none",
];

#[derive(Debug, clap::Args)]
#[command(trailing_var_arg = true)]
pub struct Args {
    #[command(flatten)]
    metadata: crate::metadata::Options,
    /// Destination for the new recording.
    #[arg(long, default_value = "prof-run.json")]
    output: PathBuf,
    /// Omit project source snapshots.
    #[arg(long)]
    no_source: bool,
    /// Also snapshot bounded .rs files from the local Cargo registry.
    #[arg(long, conflicts_with = "no_source")]
    include_dependencies: bool,
    /// Timeline detail budget. Function totals cover the whole process.
    #[arg(long, default_value_t = 20_000, value_parser = clap::value_parser!(u32).range(1..=100_000))]
    max_events: u32,
    /// Disable host and process monitoring.
    #[arg(long)]
    no_system: bool,
    /// run [Cargo options] [-- application arguments]
    #[arg(required=true, num_args=1.., allow_hyphen_values=true)]
    command: Vec<OsString>,
}

fn exit(status: ExitStatus) -> i32 {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            return 128 + signal;
        }
    }
    status.code().unwrap_or(1)
}

// Cargo can start several target compilers at once. Build one probe per
// invocation, and none on a warm run where Cargo never calls the wrapper.
fn prepare_probe(rustc: &OsStr, object: &Path) -> Result<()> {
    if object.is_file() {
        return Ok(());
    }
    let dir = object.parent().ok_or("invalid probe path")?;
    let lock = fs::File::create(dir.join("compile.lock"))?;
    lock.lock()?;
    if object.is_file() {
        return Ok(());
    }
    let source = dir.join("probe.rs");
    fs::write(&source, PROBE)?;
    fs::write(dir.join("scale.rs"), SCALE)?;
    fs::write(dir.join("channel.rs"), CHANNEL)?;
    let status = Command::new(rustc)
        .args([
            "--edition=2024",
            "--crate-type=lib",
            "--emit=obj",
            "-Cpanic=abort",
            "-Copt-level=3",
        ])
        .arg(&source)
        .arg("-o")
        .arg(dir.join("building.o"))
        .env_remove(OBJECT)
        .status()?;
    if !status.success() {
        return Err("could not build the native recorder".into());
    }
    fs::rename(dir.join("building.o"), object)?;
    Ok(())
}

fn compiler(rustc: &OsStr, args: &[OsString], object: &OsStr) -> Result<i32> {
    let mut command = Command::new(rustc);
    command.args(args).env_remove(OBJECT);
    // Cargo passes --target only to target crates when given an explicit host triple.
    // Keep compiler plugins, host build scripts and compiler queries unmodified.
    if args.iter().any(|v| v == "--target")
        && args.iter().any(|v| v == "--crate-name")
        && !args
            .iter()
            .any(|v| v.to_string_lossy().starts_with("--print"))
    {
        if cfg!(windows)
            && !args
                .iter()
                .any(|v| v == "panic=abort" || v == "-Cpanic=abort")
        {
            return Err("Windows tracing requires a project already configured with panic = \"abort\" (LLVM cannot trace MSVC unwind)".into());
        }
        prepare_probe(rustc, Path::new(object))?;
        command.args(FLAGS);
        if cfg!(target_os = "macos") {
            command.arg("-Csplit-debuginfo=packed");
        }
        let mut flag = OsString::from("-Clink-arg=");
        flag.push(object);
        command.arg(flag);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        Err(command.exec().into())
    }
    #[cfg(not(unix))]
    Ok(exit(command.status()?))
}

pub fn internal() -> Result<Option<i32>> {
    let Some(object) = env::var_os(OBJECT) else {
        return Ok(None);
    };
    let argv: Vec<_> = env::args_os().skip(1).collect();
    let (first, args) = argv.split_first().ok_or("missing Cargo wrapper command")?;
    if first == "__native_run" {
        let (binary, params) = args.split_first().ok_or("missing Cargo executable")?;
        return execute(
            Path::new(&object).parent().ok_or("invalid probe path")?,
            Path::new(binary),
            params,
        )
        .map(Some);
    }
    if Path::new(first).file_stem() == Some(OsStr::new("rustc")) {
        return compiler(first, args, &object).map(Some);
    }
    Ok(None)
}

fn checked(mut command: Command) -> Result<String> {
    let result = command.output()?;
    if !result.status.success() {
        return Err(String::from_utf8_lossy(&result.stderr).into_owned().into());
    }
    Ok(String::from_utf8(result.stdout)?)
}

fn workspace(args: &[OsString]) -> Result<(PathBuf, PathBuf)> {
    let mut cmd = Command::new("cargo");
    cmd.args(["metadata", "--no-deps", "--format-version=1"]);
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "--" {
            break;
        }
        let text = arg.to_string_lossy();
        let key = text.split('=').next().unwrap();
        match key {
            "--target" | "--target-dir" | "--config" => {
                return Err(format!("prof cargo manages {key}").into());
            }
            "--manifest-path" => {
                cmd.arg(arg);
                if text == key {
                    cmd.arg(iter.next().ok_or("missing manifest path")?);
                }
            }
            "--locked" | "--offline" | "--frozen" => {
                cmd.arg(arg);
            }
            _ => {}
        }
    }
    let meta: Value = serde_json::from_str(&checked(cmd)?)?;
    let path = |key: &str| {
        meta[key]
            .as_str()
            .map(PathBuf::from)
            .ok_or("incomplete cargo metadata")
    };
    Ok((path("workspace_root")?, path("target_directory")?))
}

pub fn run(args: Args) -> Result<i32> {
    if args.command[0] != "run" {
        return Err("expected prof cargo [options] run [Cargo flags] [-- args]".into());
    }
    let output = std::path::absolute(&args.output)?;
    if output.try_exists()? {
        return Err(format!("output already exists: {}", output.display()).into());
    }
    let metadata = args.metadata.load()?;
    let opts = &args.command[1..];
    let config = cargo_config2::Config::load()?;
    if config
        .build
        .rustc
        .as_ref()
        .is_some_and(|r| Some(r.as_os_str()) != env::var_os("RUSTC").as_deref())
        || config
            .build
            .rustc_wrapper
            .as_ref()
            .is_some_and(|p| !p.as_os_str().is_empty())
        || config
            .build
            .rustc_workspace_wrapper
            .as_ref()
            .is_some_and(|p| !p.as_os_str().is_empty())
    {
        return Err(
            "prof cargo requires the default rustc and no configured compiler wrappers".into(),
        );
    }
    let rustc = env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    if Path::new(&rustc).file_stem() != Some(OsStr::new("rustc"))
        || env::var_os("RUSTC_WRAPPER").is_some_and(|s| !s.is_empty())
        || env::var_os("RUSTC_WORKSPACE_WRAPPER").is_some_and(|s| !s.is_empty())
    {
        return Err("prof cargo requires rustc without other compiler wrappers".into());
    }
    let mut version_cmd = Command::new(&rustc);
    version_cmd.arg("-vV");
    let (meta, version, tool) = std::thread::scope(|scope| {
        let version = scope.spawn(|| checked(version_cmd).map_err(|err| err.to_string()));
        let tool = scope.spawn(|| symbols::check().map_err(|err| err.to_string()));
        let meta = workspace(opts);
        (meta, version.join().unwrap(), tool.join().unwrap())
    });
    let (root, target) = meta?;
    let version = version?;
    let host = version
        .lines()
        .find_map(|s| s.strip_prefix("host: "))
        .ok_or("no rustc host")?;
    if !matches!(
        host,
        "aarch64-apple-darwin"
            | "x86_64-apple-darwin"
            | "x86_64-unknown-linux-gnu"
            | "aarch64-unknown-linux-gnu"
            | "x86_64-pc-windows-msvc"
    ) {
        return Err(format!("unsupported native trace host: {host}").into());
    }
    if config.runner(host)?.is_some() {
        return Err("prof cargo cannot override a configured Cargo runner".into());
    }
    if config
        .build_target_for_cli(std::iter::empty::<&str>())?
        .iter()
        .any(|target| target != host)
    {
        return Err("prof cargo cannot override a configured nonhost build target".into());
    }
    tool?;
    let dir = capture::scratch()?;
    let object = dir.0.join("probe.o");
    let exe = env::current_exe()?;
    let config = format!(
        "target.{host}.runner={}",
        serde_json::to_string(&(&exe, "__native_run"))?
    );
    let mut settings = serde_json::json!({
        "root":root, "output":output, "source":!args.no_source, "registry":args.include_dependencies,
        "system":!args.no_system, "limit":args.max_events
    });
    if let Some(metadata) = metadata {
        settings["metadata"] = metadata;
    }
    capture::private_write(&dir.0.join("options"), &settings)?;
    // Cargo does not fingerprint flags inserted by a wrapper. Keep these artifacts
    // separate from normal builds and invalidate them with the injected code.
    let key: String = Sha256::digest([PROBE, CHANNEL, SCALE, include_str!("mod.rs")].concat())[..8]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let target = target.join("prof").join(key);
    eprintln!("prof: recording native Rust calls -> {}", output.display());
    let status = Command::new("cargo")
        .args(["run", "--config", &config, "--target", host, "--target-dir"])
        .arg(target)
        .args(opts)
        .env("RUSTC_WRAPPER", &exe)
        .env(OBJECT, &object)
        .status()?;
    if status.success() && !output.is_file() {
        return Err("Cargo finished without a native recording".into());
    }
    Ok(exit(status))
}

fn execute(dir: &Path, binary: &Path, params: &[OsString]) -> Result<i32> {
    let mut opts: Value = serde_json::from_slice(&fs::read(dir.join("options"))?)?;
    let log = dir.join("trace");
    let channel = collect::Channel::create(&log)?;
    let limit = opts["limit"]
        .as_u64()
        .filter(|n| (1..=100_000).contains(n))
        .ok_or("invalid detail limit")? as usize;
    let origin = capture::monotonic_ns();
    let start = Instant::now();
    let mut child = Command::new(binary)
        .args(params)
        .env_remove(OBJECT)
        .env_remove("RUSTC_WRAPPER")
        .env("PROF_NATIVE_LOG", &log)
        .spawn()?;
    let monitor = (opts["system"] == true).then(|| crate::monitor::start(child.id(), start));
    let done = std::sync::atomic::AtomicBool::new(false);
    let (status, duration, recording, resolver) = std::thread::scope(|scope| {
        let reader = scope.spawn(|| channel.collect(origin, limit, &done));
        let symbols = scope.spawn(|| symbols::Resolver::new(binary).map_err(|err| err.to_string()));
        let status = child.wait();
        let duration = start.elapsed().as_nanos() as u64;
        if let Some(monitor) = &monitor {
            monitor.stop();
        }
        done.store(true, std::sync::atomic::Ordering::Release);
        reader.thread().unpark();
        (
            status,
            duration,
            reader.join().unwrap(),
            symbols.join().unwrap(),
        )
    });
    let code = exit(status?);
    let series = monitor.map(|m| m.finish()).unwrap_or_default();
    opts["status"] = Value::from(match code {
        0 => "completed",
        130 => "interrupted",
        _ => "failed",
    });
    let result = match (recording, resolver) {
        (Ok(capture), Ok(resolver)) => {
            report::save(binary, capture, resolver, &opts, duration, series)
        }
        (Err(reason), _) => Err(reason.into()),
        (_, Err(reason)) => Err(reason.into()),
    };
    if let Err(err) = result {
        eprintln!("prof: native capture failed: {err}");
        if code == 0 {
            return Ok(1);
        }
    }
    Ok(code)
}
