use serde_json::Value;
use std::{fs, process::Command};

#[test]
fn embedded_collectors_emit_device_series_inside_the_capture_window() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("sensors.py"),
        r#"import sys
import threading
from types import SimpleNamespace

polled = threading.Event()
def tensor_bytes():
    polled.set()
    return 512

if sys.argv[1] == "mps":
    mps = SimpleNamespace(is_available=lambda: True, current_allocated_memory=tensor_bytes)
    sys.modules["torch"] = SimpleNamespace(mps=mps)
else:
    from baseline_profiler import _tpu
    _tpu._has_device = lambda: True
    def get_metric(key):
        polled.set()
        return SimpleNamespace(data=lambda: ["0", "8.25"] if key == "duty_cycle_pct" else [])
    sys.modules["libtpu.sdk"] = SimpleNamespace(tpumonitoring=SimpleNamespace(get_metric=get_metric))
    sys.modules["libtpu"] = SimpleNamespace()
assert polled.wait(5)
"#,
    )
    .unwrap();
    for (backend, label, device, expected) in [
        ("mps", "MPS tensor memory", "mps:0", 512.0),
        ("tpu", "TPU duty cycle", "tpu:1", 8.25),
    ] {
        let output = format!("{backend}.json");
        let result = Command::new(env!("CARGO_BIN_EXE_prof"))
            .current_dir(dir.path())
            .env_remove("TPU_LIBRARY_PATH")
            .args([
                "--trace",
                "python",
                "--accelerator",
                backend,
                "--no-source",
                "--output",
                &output,
                "sensors.py",
                backend,
            ])
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let record: Value =
            serde_json::from_slice(&fs::read(dir.path().join(&output)).unwrap()).unwrap();
        assert_eq!(record["status"], "completed");
        assert!(record["metrics"].get(label).is_none());
        let profile = &record["profile"];
        assert!(
            profile["summary"]["functions"]
                .as_array()
                .unwrap()
                .iter()
                .all(|f| f["name"] != "tensor_bytes" && f["name"] != "get_metric")
        );
        let series = profile["series"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["device"] == device && s["name"] == label)
            .unwrap_or_else(|| panic!("{}", String::from_utf8_lossy(&result.stderr)));
        let point = &series["points"][0];
        assert_eq!(point[1].as_f64(), Some(expected));
        assert!(point[0].as_u64().unwrap() <= profile["duration_ns"].as_u64().unwrap());
        let summary = Command::new(env!("CARGO_BIN_EXE_prof"))
            .current_dir(dir.path())
            .args(["system", "--input", &output, "--json"])
            .output()
            .unwrap();
        assert!(summary.status.success());
        assert!(String::from_utf8_lossy(&summary.stdout).contains(device));
    }
}

#[test]
fn explicit_sensors_conflict_with_disabled_monitoring_before_launch() {
    for launcher in ["python", "torchrun"] {
        let result = Command::new(env!("CARGO_BIN_EXE_prof"))
            .args([
                launcher,
                "--accelerator",
                "tpu",
                "--no-system",
                "--python",
                "must-not-start",
            ])
            .args(if launcher == "python" {
                &["missing.py"][..]
            } else {
                &["--output-dir", "absent", "--", "missing.py"]
            })
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(2));
        let message = String::from_utf8_lossy(&result.stderr);
        assert!(
            message.contains("--accelerator") && message.contains("--no-system"),
            "{message}"
        );
    }
}
