use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn python() -> &'static str {
    if cfg!(windows) { "python" } else { "python3" }
}

fn fake_torch(dir: &Path) {
    let package = dir.join("torch/distributed");
    fs::create_dir_all(&package).unwrap();
    fs::write(dir.join("torch/__init__.py"), "").unwrap();
    fs::write(package.join("__init__.py"), "").unwrap();
    fs::write(
        package.join("run.py"),
        r#"
import argparse
import os
import subprocess

def parse_args(argv):
    parser = argparse.ArgumentParser()
    parser.add_argument('--module', '-m', action='store_true')
    parser.add_argument('--no-python', action='store_true')
    parser.add_argument('--run-path', action='store_true')
    parser.add_argument('--max-restarts', type=int, default=0)
    parser.add_argument('--interrupt-group', action='store_true')
    parser.add_argument('training_script')
    parser.add_argument('training_script_args', nargs=argparse.REMAINDER)
    return parser.parse_args(argv)

def run(args):
    assert args.no_python
    if "PYTHON_EXEC" in os.environ:
        position = args.training_script_args.index("--python")
        assert args.training_script_args[position + 1] == os.environ["PYTHON_EXEC"]
    for attempt in range(args.max_restarts + 1):
        for rank in range(2):
            env = dict(os.environ, RANK=str(rank), LOCAL_RANK=str(rank),
                       WORLD_SIZE='2', TORCHELASTIC_RESTART_COUNT=str(attempt))
            command = [args.training_script] + args.training_script_args
            if args.interrupt_group:
                import signal
                import time
                with subprocess.Popen(command, env=env, start_new_session=True) as proc:
                    try:
                        deadline = time.monotonic() + 10
                        while not os.path.isfile("ready"):
                            if time.monotonic() > deadline or proc.poll() is not None:
                                raise RuntimeError("worker did not start")
                            time.sleep(0.01)
                        os.killpg(proc.pid, signal.SIGTERM)
                        raise SystemExit(proc.wait(timeout=10))
                    finally:
                        if proc.poll() is None:
                            os.killpg(proc.pid, signal.SIGKILL)
            code = subprocess.call(command, env=env)
            if code:
                raise SystemExit(code)
"#,
    )
    .unwrap();
}

fn prof(dir: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_prof"))
        .current_dir(dir)
        .env("PYTHONPATH", dir)
        .env("PYTHON_EXEC", python())
        .env("PRIVATE_TEST_SECRET", "not-in-record")
        .args(args)
        .output()
        .unwrap()
}

fn read_run(dir: &Path, attempt: u32, rank: u32) -> Value {
    serde_json::from_slice(
        &fs::read(dir.join(format!("runs/attempt-{attempt}-rank-{rank}.json"))).unwrap(),
    )
    .unwrap()
}

#[test]
fn workers_preserve_arguments_options_identity_and_restart_outputs() {
    let dir = tempfile::tempdir().unwrap();
    fake_torch(dir.path());
    fs::write(dir.path().join("train.py"), "import sys\nassert sys.stdout.write_through and sys.stderr.write_through\nassert sys.argv[1:] == ['--output', 'private-argument', '--trace', 'two words']\ndef work(): return sum(range(200))\nwork()\n").unwrap();
    fs::write(
        dir.path().join("metadata.json"),
        r#"{"args":{"batch_size":8},"context":{"target":"fixture"}}"#,
    )
    .unwrap();
    let args = [
        "--trace",
        "torchrun",
        "--python",
        python(),
        "--output-dir",
        "runs",
        "--no-source",
        "--no-system",
        "--interval-ms",
        "3",
        "--max-events",
        "100",
        "--metadata",
        "metadata.json",
        "--",
        "--max-restarts",
        "1",
        "train.py",
        "--output",
        "private-argument",
        "--trace",
        "two words",
    ];
    let result = prof(dir.path(), &args);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    for attempt in 0..2 {
        for rank in 0..2 {
            let run = read_run(dir.path(), attempt, rank);
            assert_eq!(run["status"], "completed");
            assert_eq!(
                run["args"],
                json!({"batch_size":8,"torchrun_rank":rank,"torchrun_local_rank":rank,"torchrun_world_size":2,"torchrun_restart":attempt})
            );
            assert_eq!(run["context"]["target"], "fixture");
            assert_eq!(
                run["name"],
                format!("train.py [rank {rank}, attempt {attempt}]")
            );
            assert_eq!(run["profile"]["sources"], json!({}));
            assert!(
                run["profile"]["events"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|event| event["name"] == "work")
            );
            let encoded = run.to_string();
            assert!(!encoded.contains("not-in-record"));
            assert!(!encoded.contains("private-argument"));
        }
    }
    let first = fs::read(dir.path().join("runs/attempt-0-rank-0.json")).unwrap();
    fs::write(
        dir.path().join("train.py"),
        "open('ran.marker', 'w').close()\n",
    )
    .unwrap();
    let result = prof(dir.path(), &args);
    assert!(!result.status.success());
    assert!(!dir.path().join("ran.marker").exists());
    assert_eq!(
        fs::read(dir.path().join("runs/attempt-0-rank-0.json")).unwrap(),
        first
    );
}

#[test]
fn invalid_metadata_is_rejected_before_starting_python() {
    let dir = tempfile::tempdir().unwrap();
    let mut cases = Vec::new();
    for name in [
        "torchrun_rank",
        "torchrun_local_rank",
        "torchrun_world_size",
        "torchrun_restart",
    ] {
        cases.push(json!({"args":{name:0}}));
    }
    let arguments: serde_json::Map<String, Value> =
        (0..61).map(|i| (format!("a{i}"), json!(i))).collect();
    cases.push(json!({"args":arguments}));
    for metadata in cases {
        fs::write(dir.path().join("metadata.json"), metadata.to_string()).unwrap();
        let result = prof(
            dir.path(),
            &[
                "torchrun",
                "--python",
                "must-not-start",
                "--metadata",
                "metadata.json",
                "--output-dir",
                "runs",
                "--",
                "train.py",
            ],
        );
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains("metadata"));
        assert!(!dir.path().join("runs").exists());
    }
}

#[test]
fn unsupported_launch_modes_and_worker_failures_are_explicit() {
    let dir = tempfile::tempdir().unwrap();
    fake_torch(dir.path());
    fs::write(dir.path().join("train.py"), "raise SystemExit(7)\n").unwrap();
    for mode in ["--module", "--no-python", "--run-path"] {
        let result = prof(
            dir.path(),
            &[
                "torchrun",
                "--python",
                python(),
                "--output-dir",
                "runs",
                "--",
                mode,
                "train.py",
            ],
        );
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains("unsupported"));
        assert!(!dir.path().join("runs/attempt-0-rank-0.json").exists());
    }
    let result = prof(
        dir.path(),
        &[
            "torchrun",
            "--python",
            python(),
            "--no-system",
            "--no-source",
            "--output-dir",
            "runs",
            "--",
            "train.py",
        ],
    );
    assert_eq!(result.status.code(), Some(7));
    assert_eq!(read_run(dir.path(), 0, 0)["status"], "failed");
}

#[test]
fn sdk_arguments_cannot_replace_identity_or_exceed_the_combined_budget() {
    for full_budget in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        fake_torch(dir.path());
        let arguments: serde_json::Map<String, Value> = (0..if full_budget { 60 } else { 0 })
            .map(|i| (format!("a{i}"), json!(i)))
            .collect();
        fs::write(
            dir.path().join("metadata.json"),
            json!({"args":arguments}).to_string(),
        )
        .unwrap();
        let name = if full_budget {
            "extra"
        } else {
            "torchrun_rank"
        };
        fs::write(dir.path().join("train.py"), format!("from baseline_profiler import argument\nargument('{name}', 99)\nopen('ran.marker', 'w').close()\n")).unwrap();
        let result = prof(
            dir.path(),
            &[
                "torchrun",
                "--python",
                python(),
                "--metadata",
                "metadata.json",
                "--no-system",
                "--no-source",
                "--output-dir",
                "runs",
                "--",
                "train.py",
            ],
        );
        assert!(!result.status.success());
        assert!(!dir.path().join("ran.marker").exists());
        let run = read_run(dir.path(), 0, 0);
        assert_eq!(run["status"], "failed");
        assert_eq!(run["args"]["torchrun_rank"], 0);
        assert_eq!(
            run["args"].as_object().unwrap().len(),
            if full_budget { 64 } else { 4 }
        );
    }
}

#[test]
fn active_worker_reservation_stops_the_script_without_overwriting_files() {
    let dir = tempfile::tempdir().unwrap();
    fake_torch(dir.path());
    fs::create_dir(dir.path().join("runs")).unwrap();
    let lock = dir.path().join("runs/.attempt-0-rank-0.lock");
    fs::write(&lock, "retain me").unwrap();
    fs::write(
        dir.path().join("train.py"),
        "open('ran.marker', 'w').close()\n",
    )
    .unwrap();
    let result = prof(
        dir.path(),
        &[
            "torchrun",
            "--python",
            python(),
            "--no-system",
            "--output-dir",
            "runs",
            "--",
            "train.py",
        ],
    );
    assert!(!result.status.success());
    assert!(!dir.path().join("ran.marker").exists());
    assert!(!dir.path().join("runs/attempt-0-rank-0.json").exists());
    assert_eq!(fs::read_to_string(lock).unwrap(), "retain me");
}

#[cfg(unix)]
#[test]
fn worker_group_shutdown_signals_python_once_and_flushes() {
    let dir = tempfile::tempdir().unwrap();
    fake_torch(dir.path());
    fs::write(
        dir.path().join("train.py"),
        r#"import signal
import time

def shutdown(signum, frame):
    with open("signals", "a") as file:
        file.write(str(signum) + "\n")
    time.sleep(0.05)
    raise SystemExit(128 + signum)

signal.signal(signal.SIGTERM, shutdown)
open("ready", "w").close()
time.sleep(30)
"#,
    )
    .unwrap();
    let result = prof(
        dir.path(),
        &[
            "torchrun",
            "--python",
            python(),
            "--no-system",
            "--output-dir",
            "runs",
            "--",
            "--interrupt-group",
            "train.py",
        ],
    );
    assert_eq!(
        result.status.code(),
        Some(143),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("signals")).unwrap(),
        "15\n"
    );
    assert_eq!(read_run(dir.path(), 0, 0)["status"], "interrupted");
    assert!(!dir.path().join("runs/.attempt-0-rank-0.lock").exists());
}

#[test]
fn empty_python_exec_fails_before_starting_a_launcher_or_claiming_an_output() {
    let dir = tempfile::tempdir().unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_prof"))
        .env("PYTHON_EXEC", "")
        .current_dir(dir.path())
        .args([
            "torchrun",
            "--python",
            "must-not-start",
            "--output-dir",
            "runs",
            "--",
            "train.py",
        ])
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("PYTHON_EXEC"));
    assert!(!dir.path().join("runs").exists());
}
