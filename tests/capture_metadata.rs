use serde_json::{Value, json};
use std::{fs, process::Command};

fn prof(dir: &std::path::Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_prof"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn invalid_metadata_stops_both_launchers_before_workload() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("work.py"),
        "open('ran.marker', 'w').close()\n",
    )
    .unwrap();
    for text in [
        r#"{"args":{"x":1,"x":2}}"#,
        r#"{"args":{"x":null}}"#,
        r#"{"context":{"target":false}}"#,
        r#"{"context":{"unknown":"x"}}"#,
        r#"{"env":{"secret":"must not appear"}}"#,
    ] {
        fs::write(dir.path().join("experiment metadata.json"), text).unwrap();
        for args in [
            vec![
                "python",
                "--metadata",
                "experiment metadata.json",
                "work.py",
            ],
            vec!["cargo", "--metadata", "experiment metadata.json", "run"],
        ] {
            let output = prof(dir.path(), &args);
            assert!(!output.status.success());
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(stderr.contains("metadata"), "{stderr}");
            assert!(!stderr.contains("must not appear"));
            assert!(!dir.path().join("ran.marker").exists());
            assert!(!dir.path().join("prof-run.json").exists());
        }
    }
}

#[test]
fn python_metadata_preserves_types_and_rejects_sdk_collisions() {
    let dir = tempfile::tempdir().unwrap();
    let metadata = json!({"args":{"flag":false,"text":"false","tiny":0.00001},"context":{"target":"evaluate batch","source_id":"rev-1","input_id":"input-1","environment_id":"env-1","measurement_id":"wall-1"}});
    fs::write(
        dir.path().join("experiment metadata.json"),
        metadata.to_string(),
    )
    .unwrap();
    fs::write(
        dir.path().join("work.py"),
        "from baseline_profiler import argument\nargument('extra', 32)\n",
    )
    .unwrap();
    let output = prof(
        dir.path(),
        &[
            "python",
            "--no-system",
            "--no-source",
            "--metadata",
            "experiment metadata.json",
            "work.py",
        ],
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let run: Value =
        serde_json::from_slice(&fs::read(dir.path().join("prof-run.json")).unwrap()).unwrap();
    let mut args = metadata["args"].clone();
    args["extra"] = json!(32);
    assert_eq!(run["args"], args);
    assert_eq!(run["context"], metadata["context"]);
    fs::write(dir.path().join("work.py"), "from baseline_profiler import argument\nargument('flag', True)\nopen('ran.marker', 'w').close()\n").unwrap();
    let output = prof(
        dir.path(),
        &[
            "python",
            "--no-system",
            "--no-source",
            "--metadata",
            "experiment metadata.json",
            "--output",
            "collision.json",
            "work.py",
        ],
    );
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("each recorded once"));
    assert!(!dir.path().join("ran.marker").exists());
    let run: Value =
        serde_json::from_slice(&fs::read(dir.path().join("collision.json")).unwrap()).unwrap();
    assert_eq!(run["status"], "failed");
    assert_eq!(run["args"]["flag"], false);
}

#[test]
fn python_sdk_and_metadata_share_the_argument_budget() {
    let dir = tempfile::tempdir().unwrap();
    let args: serde_json::Map<String, Value> = (0..64)
        .map(|i| (format!("arg{i}"), json!("a".repeat(1024))))
        .collect();
    fs::write(
        dir.path().join("experiment metadata.json"),
        json!({"args":args}).to_string(),
    )
    .unwrap();
    fs::write(
        dir.path().join("work.py"),
        "from baseline_profiler import argument\nargument('extra', 32)\n",
    )
    .unwrap();
    let output = prof(
        dir.path(),
        &[
            "python",
            "--no-system",
            "--no-source",
            "--metadata",
            "experiment metadata.json",
            "work.py",
        ],
    );
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("at most 64 distinct arguments"));
    let run: Value =
        serde_json::from_slice(&fs::read(dir.path().join("prof-run.json")).unwrap()).unwrap();
    assert_eq!(run["status"], "failed");
    assert_eq!(run["args"].as_object().unwrap().len(), 64);
}

#[test]
fn python_script_name_is_clipped_at_a_utf8_boundary() {
    let dir = tempfile::tempdir().unwrap();
    let filename = format!("{}.py", "実".repeat(53));
    fs::write(
        dir.path().join(&filename),
        "from baseline_profiler import span\nwith span('work'): pass\n",
    )
    .unwrap();
    let output = prof(dir.path(), &["python", "--no-system", &filename]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let run: Value =
        serde_json::from_slice(&fs::read(dir.path().join("prof-run.json")).unwrap()).unwrap();
    assert_eq!(run["name"], "実".repeat(42));
    assert!(run["profile"]["sources"].get(&filename).is_some());
}
