#![cfg(target_os = "linux")]

use serde_json::Value;
use std::{env, fs, os::unix::fs::PermissionsExt, process::Command};

#[test]
fn transient_query_failure_recovers_inside_python_capture() {
    let root = tempfile::tempdir().unwrap();
    let tool = root.path().join("nvidia-smi");
    // The monitor can start before Python. Trigger a single failure only
    // after the application marks the beginning of its measured interval.
    fs::write(
        &tool,
        r#"#!/bin/sh
if [ -f active ]; then
    if [ ! -f failed ]; then
        : > failed
        exit 1
    fi
    : > recovered
fi
echo '0, 17, 10, 40, 50, 64, 900, 1200'
echo '1, 31, 20, 40, 65, 57, 950, 1300'
"#,
    )
    .unwrap();
    fs::set_permissions(&tool, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(
        root.path().join("app.py"),
        r#"from pathlib import Path
import time
Path('active').touch()
deadline = time.monotonic() + 12
while not Path('recovered').exists():
    if time.monotonic() > deadline:
        raise RuntimeError('GPU monitor did not retry')
    time.sleep(.05)
time.sleep(.25)
"#,
    )
    .unwrap();
    let path = env::var_os("PATH").unwrap();
    let path =
        env::join_paths(std::iter::once(root.path().to_owned()).chain(env::split_paths(&path)))
            .unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_prof"))
        .current_dir(root.path())
        .env("PATH", path)
        .args(["python", "--no-source", "app.py"])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let run: Value =
        serde_json::from_slice(&fs::read(root.path().join("prof-run.json")).unwrap()).unwrap();
    let profile = &run["profile"];
    let observation = &profile["gpu_observation"];
    assert_eq!(observation["status"], "available");
    assert_eq!(observation["error_count"], 1);
    let last = observation["last_success_ns"].as_u64().unwrap();
    assert!(last <= profile["duration_ns"].as_u64().unwrap());
    let series = profile["series"].as_array().unwrap();
    for (device, value) in [("gpu:0", 17.0), ("gpu:1", 31.0)] {
        let utilization = series
            .iter()
            .find(|s| s["device"] == device && s["name"] == "GPU utilization")
            .unwrap();
        let points = utilization["points"].as_array().unwrap();
        assert_eq!(points.last().unwrap()[0], last);
        assert!(points.iter().all(|point| point[1].as_f64() == Some(value)));
    }
    assert!(
        series
            .iter()
            .any(|s| s["device"] == "host" && s["points"].as_array().unwrap().len() >= 2)
    );
}
