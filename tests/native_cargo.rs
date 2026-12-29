use serde_json::Value;
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
};

const APP: &str = r#"use std::hint::black_box;

#[inline(never)]
fn project_leaf(value: u64) -> u64 {
    black_box(value * 2)
}

#[inline(never)]
fn pipeline(value: u64) -> u64 {
    fixture_dep::transform(project_leaf(black_box(value)))
}

#[inline(never)]
fn finalize(total: u64) -> u64 {black_box(total ^ 0x55)}

#[inline(never)]
fn timed_leaf() -> u128 {
    let start = std::time::Instant::now();
    std::thread::sleep(std::time::Duration::from_millis(1));
    start.elapsed().as_nanos()
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    assert_eq!(args[1], "argument with spaces");
    std::fs::write("ran.marker", "ran").unwrap();
    if args[2]=="clock" {
        for _ in 0..12 {
            let outer = std::time::Instant::now();
            let inner = timed_leaf();
            let elapsed = outer.elapsed().as_nanos();
            println!("{inner} {elapsed}");
        }
        return;
    }
    if args[2]=="workers" {
        let mut ids = std::collections::HashSet::new();
        for i in 0..100 {
            let (id, result) = std::thread::spawn(move || {
                (std::thread::current().id(), project_leaf(i))
            }).join().unwrap();
            assert_eq!(result, i * 2);
            ids.insert(id);
        }
        println!("{}", ids.len());
        return;
    }
    if args[2]=="long" {
        let run = || (0..25_000).map(pipeline).sum::<u64>();
        let workers: Vec<_> = (0..9).map(|_| std::thread::spawn(run)).collect();
        let total = run() + workers.into_iter().map(|worker| worker.join().unwrap()).sum::<u64>();
        println!("{}",finalize(total));
        return;
    }
    let total = pipeline(5) + pipeline(7);
    println!("payload={} total={total}", args[1]);
    if args[2] == "fail" {
        std::process::exit(7);
    }
}
"#;

const DEP: &str = r#"#[inline(never)]
pub fn transform(value: u64) -> u64 {
    std::hint::black_box(value + 3)
}
"#;

struct Fixture {
    root: tempfile::TempDir,
    originals: Vec<(PathBuf, String)>,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::Builder::new()
            .prefix("prof cargo fixture ")
            .tempdir()
            .unwrap();
        let mut manifest = String::from(
            "[package]\nname = \"cargo_fixture\"\nversion = \"0.0.0\"\nedition = \"2024\"\ndefault-run = \"worker\"\n\n[dependencies]\nfixture_dep = { path = \"dependency\" }\n\n[[bin]]\nname = \"worker\"\npath = \"src/main.rs\"\n\n[[bin]]\nname = \"decoy\"\npath = \"src/decoy.rs\"\n",
        );
        if cfg!(windows) {
            // LLVM function instrumentation on MSVC requires aborting panics.
            manifest.push_str("\n[profile.release]\npanic = \"abort\"\n");
        }
        let originals = vec![
            ("Cargo.toml", manifest),
            ("src/main.rs", APP.to_owned()),
            (
                "src/decoy.rs",
                "fn main() { panic!(\"wrong binary\"); }\n".to_owned(),
            ),
            (
                "dependency/Cargo.toml",
                "[package]\nname = \"fixture_dep\"\nversion = \"0.0.0\"\nedition = \"2024\"\n"
                    .to_owned(),
            ),
            ("dependency/src/lib.rs", DEP.to_owned()),
        ]
        .into_iter()
        .map(|(name, body)| {
            let path = root.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, &body).unwrap();
            (path, body)
        })
        .collect();
        Self { root, originals }
    }

    fn prof(&self, args: &[&str]) -> Output {
        let scratch = tempfile::tempdir().unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_prof"))
            .current_dir(self.root.path())
            .env("TMPDIR", scratch.path())
            .env("TMP", scratch.path())
            .env("CARGO_NET_OFFLINE", "true")
            .env("CARGO_TARGET_DIR", self.root.path().join("target"))
            .env_remove("RUSTFLAGS")
            .env_remove("CARGO_ENCODED_RUSTFLAGS")
            .env_remove("RUSTC_WRAPPER")
            .env_remove("RUSTC_WORKSPACE_WRAPPER")
            .args(args)
            .output()
            .unwrap();
        if let Some(entry) = fs::read_dir(scratch.path()).unwrap().next() {
            panic!(
                "temporary entry left behind: {:?}\nstderr={}",
                entry.unwrap().file_name(),
                String::from_utf8_lossy(&output.stderr)
            );
        }
        output
    }

    fn record(&self, name: &str) -> Value {
        serde_json::from_slice(&fs::read(self.root.path().join(name)).unwrap()).unwrap()
    }

    fn assert_sources_unchanged(&self) {
        for (path, before) in &self.originals {
            assert_eq!(
                &fs::read_to_string(path).unwrap(),
                before,
                "{}",
                path.display()
            );
        }
    }
}

fn success(output: &Output) {
    assert!(
        output.status.success(),
        "status={}\nstdout={}\nstderr={}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn named<'a>(events: &'a [Value], function: &str) -> Vec<&'a Value> {
    events
        .iter()
        .filter(|event| {
            let name = event["name"].as_str().unwrap();
            name == function || name.ends_with(&format!("::{function}"))
        })
        .collect()
}

fn location<'a>(event: &'a Value, suffix: &str, source: &str) -> (&'a str, u64) {
    let file = event["definition_file"]
        .as_str()
        .unwrap_or_else(|| event["file"].as_str().unwrap());
    assert!(
        file.replace('\\', "/").ends_with(suffix),
        "unexpected source label {file}"
    );
    let line = event["definition_line"]
        .as_u64()
        .unwrap_or_else(|| event["line"].as_u64().unwrap());
    assert!(line >= 1 && line <= source.lines().count() as u64);
    assert!(
        !source
            .lines()
            .nth(line as usize - 1)
            .unwrap()
            .trim()
            .is_empty()
    );
    (file, line)
}

#[test]
fn short_cargo_capture_keeps_events_within_recorded_duration() {
    let fixture = Fixture::new();
    fs::write(fixture.root.path().join("src/main.rs"), "fn main() {}\n").unwrap();
    let output = fixture.prof(&["cargo", "--no-system", "run", "--release"]);
    success(&output);
    let record = fixture.record("prof-run.json");
    let duration = record["profile"]["duration_ns"].as_u64().unwrap();
    let events = record["profile"]["events"].as_array().unwrap();
    assert!(!events.is_empty());
    for event in events {
        assert!(
            event["start_ns"].as_u64().unwrap() + event["duration_ns"].as_u64().unwrap()
                <= duration
        );
    }
}

#[test]
fn cargo_capture_preserves_program_behavior_and_records_dependency_calls() {
    let fixture = Fixture::new();
    let metadata = serde_json::json!({"args":{"flag":false,"text":"false","tiny":0.00001},"context":{"target":"fixture with spaces","source_id":"revision-1","input_id":"input-1","environment_id":"host-1","measurement_id":"wall-1"}});
    fs::write(
        fixture.root.path().join("metadata.json"),
        metadata.to_string(),
    )
    .unwrap();
    let output = fixture.prof(&[
        "cargo",
        "--metadata",
        "metadata.json",
        "run",
        "--release",
        "--",
        "argument with spaces",
        "ok",
    ]);
    success(&output);
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "payload=argument with spaces total=30"
    );
    fixture.assert_sources_unchanged();

    let run = fixture.record("prof-run.json");
    assert_eq!(run["args"], metadata["args"]);
    assert_eq!(run["context"], metadata["context"]);
    assert_eq!(run["status"], "completed");
    assert_eq!(run["profile"]["mode"], "trace");
    assert_eq!(run["profile"]["dropped"], 0);
    let events = run["profile"]["events"].as_array().unwrap();
    let parents = named(events, "pipeline");
    let children = named(events, "transform");
    let locals = named(events, "project_leaf");
    assert_eq!(parents.len(), 2, "one event for each application call");
    assert_eq!(children.len(), 2, "one event for each dependency call");
    assert_eq!(locals.len(), 2, "one event for each local helper call");
    for child in children.iter().chain(locals.iter()) {
        let parent = parents
            .iter()
            .find(|parent| parent["id"] == child["parent"])
            .expect("the project pipeline must be the recorded caller");
        let begin = child["start_ns"].as_u64().unwrap();
        let end = begin
            .checked_add(child["duration_ns"].as_u64().unwrap())
            .unwrap();
        let parent_begin = parent["start_ns"].as_u64().unwrap();
        let parent_end = parent_begin + parent["duration_ns"].as_u64().unwrap();
        assert!(begin >= parent_begin && end <= parent_end);
        assert_eq!(child["complete"], true);
    }
    let (app_file, _) = location(parents[0], "src/main.rs", APP);
    let (dep_file, _) = location(children[0], "dependency/src/lib.rs", DEP);
    assert_eq!(run["profile"]["sources"][app_file], APP);
    assert_eq!(run["profile"]["sources"][dep_file], DEP);

    let hotspots = fixture.prof(&[
        "hotspots",
        "--input",
        "prof-run.json",
        "--limit",
        "1000",
        "--json",
    ]);
    success(&hotspots);
    let report: Value = serde_json::from_slice(&hotspots.stdout).unwrap();
    let rows = report["rows"].as_array().unwrap();
    for name in ["pipeline", "transform", "project_leaf"] {
        let count: u64 = named(rows, name)
            .iter()
            .map(|row| row["recorded_count"].as_u64().unwrap())
            .sum();
        assert_eq!(count, 2, "hotspot count for {name}");
    }

    let before = fs::read(fixture.root.path().join("prof-run.json")).unwrap();
    fs::remove_file(fixture.root.path().join("ran.marker")).unwrap();
    let repeated = fixture.prof(&[
        "cargo",
        "run",
        "--release",
        "--",
        "argument with spaces",
        "ok",
    ]);
    assert!(!repeated.status.success());
    assert_eq!(
        fs::read(fixture.root.path().join("prof-run.json")).unwrap(),
        before
    );
    assert!(!fixture.root.path().join("ran.marker").exists());

    let failed = fixture.prof(&[
        "cargo",
        "--output",
        "no-source.json",
        "--no-source",
        "run",
        "--release",
        "--bin",
        "worker",
        "--",
        "argument with spaces",
        "fail",
    ]);
    assert_eq!(
        failed.status.code(),
        Some(7),
        "{}",
        String::from_utf8_lossy(&failed.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&failed.stdout).trim(),
        "payload=argument with spaces total=30"
    );
    let private = fixture.record("no-source.json");
    assert_eq!(private["status"], "failed");
    assert_eq!(private["profile"]["mode"], "trace");
    assert_eq!(private["profile"]["sources"], serde_json::json!({}));
    let private_events = private["profile"]["events"].as_array().unwrap();
    assert_eq!(named(private_events, "transform").len(), 2);
    location(named(private_events, "pipeline")[0], "src/main.rs", APP);
    location(
        named(private_events, "transform")[0],
        "dependency/src/lib.rs",
        DEP,
    );
    fixture.assert_sources_unchanged();
    assert!(fixture.root.path().join("ran.marker").exists());
    // A trace interval must contain the timer inside the callee and be
    // contained by the caller's timer. No fixed scheduling tolerance is needed.
    for (file, with_monitor) in [("clock.json", false), ("monitored.json", true)] {
        let mut args = vec!["cargo"];
        if !with_monitor {
            args.push("--no-system");
        }
        args.extend([
            "--output",
            file,
            "run",
            "--release",
            "--",
            "argument with spaces",
            "clock",
        ]);
        let clock = fixture.prof(&args);
        success(&clock);
        let clock_run = fixture.record(file);
        let profile = &clock_run["profile"];
        assert_eq!(profile["summary"]["lost_transitions"], 0);
        assert_eq!(profile["summary"]["incomplete_calls"], 0);
        let calls = named(profile["events"].as_array().unwrap(), "timed_leaf");
        let stdout = String::from_utf8(clock.stdout).unwrap();
        assert_eq!(stdout.lines().count(), 12);
        assert_eq!(calls.len(), 12);
        for (call, times) in calls.iter().zip(stdout.lines()) {
            let (inner, outer) = times.split_once(' ').unwrap();
            let elapsed = call["duration_ns"].as_u64().unwrap();
            assert!(
                inner.parse::<u64>().unwrap() <= elapsed,
                "{times} {elapsed}"
            );
            assert!(
                elapsed <= outer.parse::<u64>().unwrap(),
                "{times} {elapsed}"
            );
        }
    }

    // The OS can recycle a joined worker's handle before the next spawn.
    let workers = fixture.prof(&[
        "cargo",
        "--no-system",
        "--output",
        "workers.json",
        "run",
        "--release",
        "--",
        "argument with spaces",
        "workers",
    ]);
    success(&workers);
    assert_eq!(String::from_utf8_lossy(&workers.stdout).trim(), "100");
    let workers = fixture.record("workers.json");
    let profile = &workers["profile"];
    let calls = named(profile["events"].as_array().unwrap(), "project_leaf");
    let lanes = calls
        .iter()
        .map(|call| call["thread"].as_u64().unwrap())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(calls.len(), 100);
    assert_eq!(lanes.len(), 100);
    assert!(profile["summary"]["threads"].as_u64().unwrap() >= 101);
    assert_eq!(profile["summary"]["lost_transitions"], 0);
    assert_eq!(profile["summary"]["incomplete_calls"], 0);

    let short = fixture.prof(&[
        "cargo",
        "--output",
        "short.json",
        "--max-events",
        "3",
        "run",
        "--release",
        "--",
        "argument with spaces",
        "ok",
    ]);
    success(&short);
    let capped = fixture.record("short.json");
    assert_eq!(capped["profile"]["events"].as_array().unwrap().len(), 3);
    assert!(capped["profile"]["dropped"].as_u64().unwrap() > 0);

    let long = fixture.prof(&[
        "cargo",
        "--max-events",
        "512",
        "--output",
        "long.json",
        "run",
        "--release",
        "--",
        "argument with spaces",
        "long",
    ]);
    success(&long);
    // The initial thread wraps its own queue and nine workers force shared reservations.
    let expected = 10u64 * 25_000 * (25_000 + 2);
    assert_eq!(
        String::from_utf8_lossy(&long.stdout).trim(),
        (expected ^ 0x55).to_string()
    );
    let run = fixture.record("long.json");
    let p = &run["profile"];
    let events = p["events"].as_array().unwrap();
    assert!(events.len() <= 512);
    assert!(events.windows(2).all(|pair| {
        pair[0]["start_ns"].as_u64().unwrap() <= pair[1]["start_ns"].as_u64().unwrap()
    }));
    assert_eq!(p["summary"]["incomplete_calls"], 0);
    assert_eq!(named(events, "finalize").len(), 1);
    assert_eq!(p["summary"]["lost_transitions"], 0);
    assert!(p["summary"]["threads"].as_u64().unwrap() >= 10);
    assert!(p["summary"]["total_calls"].as_u64().unwrap() > 750_000);
    let hotspots = fixture.prof(&[
        "hotspots",
        "--input",
        "long.json",
        "--limit",
        "1000",
        "--json",
    ]);
    success(&hotspots);
    let report: Value = serde_json::from_slice(&hotspots.stdout).unwrap();
    assert_eq!(report["aggregation_source"], "summary");
    for name in ["pipeline", "transform", "project_leaf"] {
        let count: u64 = named(report["rows"].as_array().unwrap(), name)
            .iter()
            .map(|row| row["recorded_count"].as_u64().unwrap())
            .sum();
        assert_eq!(count, 250_000, "whole-run count for {name}");
    }
}

#[test]
fn project_runner_and_compiler_settings_are_not_overridden() {
    let fixture = Fixture::new();
    let config_dir = fixture.root.path().join(".cargo");
    fs::create_dir(&config_dir).unwrap();
    for config in [
        "[target.'cfg(all())']\nrunner = 'unexpected-runner'\n",
        "[build]\nrustc = 'unexpected-compiler'\n",
        "[build]\nrustc-wrapper = 'unexpected-wrapper'\n",
        "[build]\ntarget = 'wasm32-unknown-unknown'\n",
    ] {
        fs::write(config_dir.join("config.toml"), config).unwrap();
        let out = fixture.prof(&["cargo", "run", "--release"]);
        assert!(!out.status.success(), "{config}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("prof cargo"),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(!fixture.root.path().join("ran.marker").exists());
        assert!(!fixture.root.path().join("prof-run.json").exists());
    }
}
