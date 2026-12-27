use serde_json::{Value, json};
use std::{fs, process::Command};

#[test]
fn dry_run_selects_a_local_series_without_an_sdk_server_or_disk_output() {
    let dir = tempfile::tempdir().unwrap();
    let input = json!({
        "name":"private", "metrics":{"latency":0.5,"secret":2},
        "profile":{"duration_ns":23,"sources":{"a":"secret"},"series":[
            {"name":"CPU utilization","device":"host","unit":"%","points":[[1,20],[23,9]]}
        ]}
    });
    fs::write(dir.path().join("private run.json"), input.to_string()).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_prof"));
    command
        .current_dir(dir.path())
        .env("PROF_SERVER", "invalid")
        .args([
            "export",
            "wandb",
            "--input",
            "private run.json",
            "--project",
            "example",
            "--name",
            "cpu",
            "--output-dir",
            "absent",
            "--metric",
            "latency",
            "--series",
            "CPU utilization",
            "host",
            "--dry-run",
            "--json",
        ]);
    let preview = command.output().unwrap();
    assert!(
        preview.status.success(),
        "{}",
        String::from_utf8_lossy(&preview.stderr)
    );
    let json: Value = serde_json::from_slice(&preview.stdout).unwrap();
    assert_eq!(json["ok"], true);
    assert_eq!(json["data"]["mode"], "dry_run");
    assert_eq!(json["data"]["metrics"], json!({"latency":0.5}));
    assert_eq!(json["data"]["series"][0]["point_count"], 2);
    assert!(!json.to_string().contains("private"));
    assert!(!json.to_string().contains("secret"));
    assert!(!dir.path().join("absent").exists());

    let bad = command
        .args(["--series", "CPU utilization", "missing"])
        .output()
        .unwrap();
    assert!(!bad.status.success());
    let response: Value = serde_json::from_slice(&bad.stdout).unwrap();
    assert_eq!(response["ok"], false);
    assert!(!dir.path().join("absent").exists());
}

#[test]
fn workspace_and_local_destinations_cannot_be_mixed() {
    for options in [
        &["--server", "http://127.0.0.1:1"][..],
        &["--request-id", "unused"],
        &["--runs-only"],
        &["--group", "1"],
        &["--project", "3"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_prof"))
            .arg("export")
            .args(options)
            .args([
                "wandb",
                "--python",
                "must-not-run",
                "--input",
                "absent.json",
                "--project",
                "demo",
                "--name",
                "test",
                "--metric",
                "x",
                "--output-dir",
                "absent",
                "--dry-run",
                "--json",
            ])
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stdout).contains("workspace"),
            "{out:?}"
        );
    }
}

#[test]
fn hyphenated_paths_and_device_labels_survive_the_adapter_boundary() {
    let dir = tempfile::tempdir().unwrap();
    let input = json!({"metrics":{},"profile":{"series":[
        {"name":"loss","device":"-worker","unit":"ms","points":[[0,3.25]]}
    ]}});
    fs::write(dir.path().join("-input.json"), input.to_string()).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_prof"))
        .current_dir(dir.path())
        .args([
            "export",
            "wandb",
            "--input=-input.json",
            "--output-dir=-output",
            "--project",
            "tests",
            "--name",
            "candidate",
            "--series",
            "loss",
            "-worker",
            "--dry-run",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(response["data"]["series"][0]["device"], "-worker");
    assert!(!dir.path().join("-output").exists());
}

#[test]
fn capture_includes_the_wandb_helper_without_installing_an_sdk() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("test.py"),
        "from baseline_profiler.export import log_wandb\nassert callable(log_wandb)\n",
    )
    .unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_prof"))
        .current_dir(dir.path())
        .args(["python", "--no-system", "--no-source", "test.py"])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}

#[test]
fn a_missing_device_cannot_consume_the_preview_flag() {
    let dir = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_prof"))
        .current_dir(dir.path())
        .args([
            "export",
            "wandb",
            "--python",
            "must-not-run",
            "--input",
            "missing.json",
            "--output-dir",
            "absent",
            "--name",
            "test",
            "--project",
            "demo",
            "--series",
            "loss",
            "--dry-run",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("--series"));
    assert!(!dir.path().join("absent").exists());
}
