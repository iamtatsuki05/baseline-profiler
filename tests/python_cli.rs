use serde_json::{Value, json};
use std::{
    collections::HashSet,
    fs,
    path::Path,
    process::{Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};

fn python() -> &'static str {
    if cfg!(windows) { "python" } else { "python3" }
}

fn prof(dir: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_prof"));
    command
        .current_dir(dir)
        .env_remove("PROF_SERVER")
        .env_remove("PROF_TOKEN")
        .env_remove("PROF_KEY_FILE")
        .env("PYTHONPATH", dir)
        .env("PRIVATE_TEST_SECRET", "secret-environment-value")
        .args(args);
    command
}

fn output(mut command: Command) -> Output {
    let stdout = tempfile::NamedTempFile::new().unwrap();
    let stderr = tempfile::NamedTempFile::new().unwrap();
    command
        .stdout(Stdio::from(stdout.reopen().unwrap()))
        .stderr(Stdio::from(stderr.reopen().unwrap()));
    let mut child = command.spawn().unwrap();
    let deadline = Instant::now() + Duration::from_secs(45);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() >= deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!(
                "prof timed out: {}",
                fs::read_to_string(stderr.path()).unwrap()
            );
        }
        thread::sleep(Duration::from_millis(20));
    };
    Output {
        status,
        stdout: fs::read(stdout.path()).unwrap(),
        stderr: fs::read(stderr.path()).unwrap(),
    }
}

fn success(result: &Output) {
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}

fn records(path: &Path) -> Vec<Value> {
    let value: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    match value {
        Value::Array(values) => values,
        value => vec![value],
    }
}

fn has_event(run: &Value, name: &str) -> bool {
    run["profile"]["events"]
        .as_array()
        .unwrap()
        .iter()
        .any(|event| event["name"] == name)
}

#[test]
fn script_preserves_arguments_stdio_metadata_and_source_privacy() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("work.py"), "import json, sys\ndef observed_work(): return sum(range(200))\nobserved_work()\nprint(json.dumps(sys.argv[1:]))\nprint('target stderr', file=sys.stderr)\n").unwrap();
    fs::write(
        dir.path().join("metadata.json"),
        r#"{"args":{"batch":3},"context":{"target":"fixture"}}"#,
    )
    .unwrap();
    let result = output(prof(
        dir.path(),
        &[
            "--trace",
            "run",
            "--no-system",
            "--no-source",
            "--metadata",
            "metadata.json",
            "--",
            python(),
            "work.py",
            "--dry-run",
            "--output",
            "secret-argument",
            "two words",
            "",
        ],
    ));
    success(&result);
    assert_eq!(
        serde_json::from_slice::<Value>(&result.stdout).unwrap(),
        json!(["--dry-run", "--output", "secret-argument", "two words", ""])
    );
    assert!(String::from_utf8_lossy(&result.stderr).contains("target stderr"));
    let runs = records(&dir.path().join("prof-run.json"));
    assert_eq!(runs.len(), 1);
    let run = &runs[0];
    assert!(has_event(run, "observed_work"));
    assert_eq!(run["args"]["batch"], 3);
    assert_eq!(run["context"]["target"], "fixture");
    assert_eq!(run["profile"]["sources"], json!({}));
    assert_eq!(run["status"], "completed");
    assert!(run["args"]["prof_pid"].as_u64().unwrap() > 0);
    assert!(run["args"]["prof_ppid"].as_u64().unwrap() > 0);
    for private in [
        "secret-argument",
        "secret-environment-value",
        dir.path().to_str().unwrap(),
    ] {
        assert!(!run.to_string().contains(private));
    }
}

#[test]
fn module_and_inline_commands_preserve_user_site_hooks_and_pythonpath() {
    let dir = tempfile::tempdir().unwrap();
    let dependency = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("sitecustomize.py"),
        "import os\nos.environ['USER_SITE_HOOK'] = 'loaded'\n",
    )
    .unwrap();
    fs::write(dependency.path().join("local_module.py"), "import os\ndef module_work(): return sum(range(100))\nassert os.environ['USER_SITE_HOOK'] == 'loaded'\nmodule_work()\nprint('module ok')\n").unwrap();
    for (index, command) in [
        vec!["-m", "local_module"],
        vec!["-c", "import local_module\ndef inline_work(): return 1\nprivate_inline_secret = inline_work()"],
    ]
    .iter()
    .enumerate()
    {
        let filename = format!("run-{index}.json");
        let mut args = vec![
            "--trace",
            "run",
            "--no-system",
            "--no-source",
            "--output",
            &filename,
            "--",
            python(),
        ];
        args.extend(command.iter().copied());
        let mut command = prof(dir.path(), &args);
        command.env(
            "PYTHONPATH",
            std::env::join_paths([dir.path(), dependency.path()]).unwrap(),
        );
        let result = output(command);
        success(&result);
        assert_eq!(String::from_utf8_lossy(&result.stdout).trim(), "module ok");
        let run = &records(&dir.path().join(&filename))[0];
        assert!(has_event(run, "module_work"));
        if args.contains(&"-c") {
            assert!(has_event(run, "inline_work"));
        }
        assert!(!run.to_string().contains("private_inline_secret"));
    }
}

#[cfg(unix)]
#[test]
fn path_console_entry_uses_its_shebang_interpreter() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let entry = dir.path().join("fixture-console");
    fs::write(&entry, "#!/usr/bin/env python3\nimport sys\ndef console_work(): return 42\nconsole_work()\nprint(sys.argv[1])\n").unwrap();
    fs::set_permissions(&entry, fs::Permissions::from_mode(0o700)).unwrap();
    let mut command = prof(
        dir.path(),
        &[
            "--trace",
            "run",
            "--no-system",
            "--no-source",
            "--",
            "fixture-console",
            "console argument",
        ],
    );
    let paths = std::iter::once(dir.path().to_path_buf())
        .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap()))
        .collect::<Vec<_>>();
    command.env("PATH", std::env::join_paths(paths).unwrap());
    let result = output(command);
    success(&result);
    assert_eq!(
        String::from_utf8_lossy(&result.stdout).trim(),
        "console argument"
    );
    assert!(has_event(
        &records(&dir.path().join("prof-run.json"))[0],
        "console_work"
    ));
}

#[test]
fn nested_subprocesses_and_multiprocessing_keep_distinct_worker_records() {
    for mode in ["nested", "multiprocessing"] {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("workers.py"),
            include_str!("fixtures/python_cli/workers.py"),
        )
        .unwrap();
        let result = output(prof(
            dir.path(),
            &[
                "--trace",
                "run",
                "--no-system",
                "--no-source",
                "--",
                python(),
                "workers.py",
                mode,
                "2",
            ],
        ));
        success(&result);
        let observed: Vec<Value> = String::from_utf8_lossy(&result.stdout)
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let workers: Vec<_> = observed
            .iter()
            .filter(|value| value["pid"].is_number())
            .collect();
        if mode == "nested" {
            assert_eq!(workers.len(), 3);
        } else {
            let methods = observed
                .iter()
                .find_map(|value| value["methods"].as_array())
                .unwrap();
            assert!(methods.contains(&json!("spawn")));
            assert_eq!(workers.len(), methods.len() + 1);
        }
        let runs = records(&dir.path().join("prof-run.json"));
        let pids: HashSet<_> = runs
            .iter()
            .map(|run| run["args"]["prof_pid"].as_u64().unwrap())
            .collect();
        assert_eq!(pids.len(), runs.len());
        assert_eq!(runs[0]["args"]["prof_pid"], workers[0]["pid"]);
        for worker in workers {
            let run = runs
                .iter()
                .find(|run| run["args"]["prof_pid"] == worker["pid"])
                .expect("missing worker recording");
            assert_eq!(run["args"]["prof_ppid"], worker["ppid"]);
            assert_eq!(run["status"], "completed");
            assert!(has_event(run, "observed_work"), "{run}");
        }
    }
}

#[test]
fn failed_target_keeps_exit_code_and_uninstrumented_success_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let result = output(prof(
        dir.path(),
        &[
            "run",
            "--no-system",
            "--no-source",
            "--",
            python(),
            "-c",
            "raise SystemExit(7)",
        ],
    ));
    assert_eq!(result.status.code(), Some(7));
    assert_eq!(
        records(&dir.path().join("prof-run.json"))[0]["status"],
        "failed"
    );
    let result = output(prof(
        dir.path(),
        &[
            "run",
            "--no-system",
            "--output",
            "uncaptured.json",
            "--",
            python(),
            "-S",
            "-c",
            "print('uncaptured')",
        ],
    ));
    assert!(!result.status.success());
    assert_eq!(String::from_utf8_lossy(&result.stdout).trim(), "uncaptured");
    assert!(!result.stderr.is_empty());
    assert!(!dir.path().join("uncaptured.json").exists());
}

#[test]
fn existing_outputs_and_reserved_metadata_stop_before_workload() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("prof-run.json"), "retain me").unwrap();
    fs::create_dir(dir.path().join("runs")).unwrap();
    fs::write(dir.path().join("runs/keep"), "retain me too").unwrap();
    for options in [vec![], vec!["--output-dir", "runs"]] {
        let mut args = vec!["run", "--no-system"];
        args.extend(options);
        args.extend(["--", python(), "-c", "open('ran.marker', 'w').close()"]);
        assert!(!output(prof(dir.path(), &args)).status.success());
        assert!(!dir.path().join("ran.marker").exists());
    }
    assert_eq!(
        fs::read_to_string(dir.path().join("prof-run.json")).unwrap(),
        "retain me"
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("runs/keep")).unwrap(),
        "retain me too"
    );
    let oversized: serde_json::Map<String, Value> =
        (0..63).map(|i| (format!("arg{i}"), json!(i))).collect();
    for metadata in [
        json!({"args": {"prof_pid": 0}}),
        json!({"args": {"prof_ppid": 0}}),
        json!({"args": oversized}),
    ] {
        fs::write(dir.path().join("metadata.json"), metadata.to_string()).unwrap();
        let result = output(prof(
            dir.path(),
            &[
                "run",
                "--metadata",
                "metadata.json",
                "--output",
                "new.json",
                "--",
                python(),
                "-c",
                "open('ran.marker', 'w').close()",
            ],
        ));
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains("metadata"));
        assert!(!dir.path().join("ran.marker").exists());
    }
}

#[test]
fn run_help_and_remote_list_keep_their_existing_meaning() {
    let dir = tempfile::tempdir().unwrap();
    let help = output(prof(dir.path(), &["run", "--help"]));
    success(&help);
    assert!(String::from_utf8_lossy(&help.stdout).contains("list"));
    let mixed = output(prof(
        dir.path(),
        &[
            "run",
            "--metadata",
            "must-not-be-opened",
            "list",
            "--dry-run",
        ],
    ));
    assert!(!mixed.status.success());
    assert!(String::from_utf8_lossy(&mixed.stderr).contains("capture options"));
    let result = output(prof(
        dir.path(),
        &[
            "run",
            "list",
            "--json",
            "--dry-run",
            "--server",
            "http://127.0.0.1:1",
        ],
    ));
    success(&result);
    let request: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(request["data"]["method"], "GET");
    assert!(request["data"]["path"].as_str().unwrap().contains("runs"));
    assert!(!dir.path().join("prof-run.json").exists());
}

#[test]
fn default_sampling_writes_a_fresh_output_directory() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("sample.py"), "import time\ndef sampled_work():\n    deadline = time.monotonic() + 0.2\n    while time.monotonic() < deadline:\n        sum(range(100))\nsampled_work()\n").unwrap();
    let result = output(prof(
        dir.path(),
        &[
            "run",
            "--no-system",
            "--interval-ms",
            "1",
            "--output-dir",
            "runs",
            "--",
            python(),
            "sample.py",
        ],
    ));
    success(&result);
    let files: Vec<_> = fs::read_dir(dir.path().join("runs"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(files.len(), 1);
    let run = &records(&files[0])[0];
    let pid = run["args"]["prof_pid"].as_u64().unwrap();
    assert!(
        files[0]
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with(&format!("process-{pid}-"))
    );
    assert!(has_event(run, "sampled_work"));
    assert!(!run["profile"]["sources"].as_object().unwrap().is_empty());
}

#[test]
fn completed_children_survive_failed_or_incomplete_parent_capture() {
    for abrupt in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("child.py"),
            "def child_work(): return 42\nchild_work()\n",
        )
        .unwrap();
        let exit = if abrupt {
            "os._exit(0)"
        } else {
            "raise SystemExit(9)"
        };
        fs::write(dir.path().join("parent.py"), format!("import os, subprocess, sys\nsubprocess.run([sys.executable, 'child.py'], check=True, timeout=15)\n{exit}\n")).unwrap();
        let result = output(prof(
            dir.path(),
            &[
                "--trace",
                "run",
                "--no-system",
                "--no-source",
                "--",
                python(),
                "parent.py",
            ],
        ));
        assert!(!result.status.success());
        if !abrupt {
            assert_eq!(result.status.code(), Some(9));
        }
        let runs = records(&dir.path().join("prof-run.json"));
        let child = runs
            .iter()
            .find(|run| has_event(run, "child_work"))
            .expect("completed child must remain available");
        assert_eq!(child["status"], "completed");
    }
}

#[test]
fn subprocess_exits_are_attributed_to_the_reaped_child() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("children.py"),
        r#"import subprocess, sys, time
for method, code in [
    ("wait", "import sys; sys.exit(7)"),
    ("poll", "raise SystemExit(8)"),
    ("communicate", "try: raise SystemExit(9)\nexcept SystemExit: pass"),
]:
    child = subprocess.Popen([sys.executable, "-c", code])
    if method == "poll":
        while child.poll() is None:
            time.sleep(0.01)
    else:
        getattr(child, method)()
    print(child.pid, child.returncode)
"#,
    )
    .unwrap();
    let result = output(prof(
        dir.path(),
        &[
            "--trace",
            "run",
            "--no-source",
            "--no-system",
            "--",
            python(),
            "children.py",
        ],
    ));
    success(&result);
    let runs = records(&dir.path().join("prof-run.json"));
    assert_eq!(runs.len(), 4);
    assert_eq!(runs[0]["status"], "completed");
    for line in String::from_utf8_lossy(&result.stdout).lines() {
        let (pid, code) = line.split_once(' ').unwrap();
        let pid = pid.parse::<u64>().unwrap();
        let child = runs.iter().find(|r| r["args"]["prof_pid"] == pid).unwrap();
        assert_eq!(
            child["status"],
            if code == "0" { "completed" } else { "failed" },
            "{line}"
        );
    }
}

#[cfg(unix)]
#[test]
fn terminal_input_and_interrupts_reach_the_command_once() {
    let dir = tempfile::tempdir().unwrap();
    let mut command = Command::new(python());
    command
        .current_dir(dir.path())
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/python_cli/terminal.py"
        ))
        .arg(env!("CARGO_BIN_EXE_prof"));
    success(&output(command));
}

#[cfg(unix)]
#[test]
fn forked_child_starts_while_another_thread_owns_recorder_locks() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("work.py"),
        include_str!("fixtures/python_cli/locked_fork.py"),
    )
    .unwrap();
    let result = output(prof(
        dir.path(),
        &["--trace", "run", "--no-system", "--", python(), "work.py"],
    ));
    success(&result);
    let runs = records(&dir.path().join("prof-run.json"));
    assert_eq!(runs.len(), 2);
    assert!(!has_event(&runs[0], "child_work"));
    assert!(has_event(&runs[1], "child_work"));
}

#[cfg(python_trace)]
#[test]
fn embedded_trace_matches_python_counts_times_locations_and_compaction() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("work.py"),
        include_str!("fixtures/trace_contract.py"),
    )
    .unwrap();
    let result = output(prof(
        dir.path(),
        &[
            "--trace",
            "python",
            "--no-system",
            "--python",
            python(),
            "work.py",
        ],
    ));
    success(&result);
    // Importing ctypes during setup would erase its initialization from
    // applications that ask to trace their dependencies.
    let mut plain = Command::new(python());
    plain
        .current_dir(dir.path())
        .env("PYTHONPATH", dir.path())
        .args(["-c", "import sys; print('ctypes' in sys.modules)"]);
    let expected = output(plain);
    success(&expected);
    assert_eq!(result.stdout, expected.stdout);
}
