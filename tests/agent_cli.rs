use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};
fn cli(args: &[&str]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_prof"))
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}
fn write(path: &Path, value: &Value) {
    fs::write(path, serde_json::to_vec_pretty(value).unwrap()).unwrap();
}
#[test]
fn local_confirmation_workflow_and_grid() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let input = dir.join("runs.json");
    let policy_path = dir.join("policy.json");
    let hp = dir.join("handoff.json");
    let cp = dir.join("comparison.json");
    let grid = dir.join("grid.json");
    let definition = json!({"unit":"ms","population":"fixed","aggregation":"median","window":"whole","direction":"lower"});
    let policy = json!({"schema":1,"pairs":6,"minimum_improvement":0.05,"confidence":0.95,"interval_method":"exact_binomial_order_statistics","metric_definition":definition});
    let base = json!({"name":"base","args":{"workers":1},"metrics":{"time":100},"status":"completed","context":{"target":"demo","source_id":"v1","input_id":"i1","environment_id":"e1","measurement_id":"m1"}});
    let mut candidate = base.clone();
    candidate["name"] = json!("candidate");
    candidate["args"]["workers"] = json!(2);
    candidate["metrics"]["time"] = json!(80);
    write(
        &input,
        &json!([{"id":41,"project":"demo","run":base},{"id":42,"project":"demo","run":candidate}]),
    );
    write(&policy_path, &policy);
    write(&grid, &json!({"workers":[1,2,3]}));
    let comparison = cli(&[
        "compare",
        "--input",
        input.to_str().unwrap(),
        "--x",
        "args.workers",
        "--y",
        "metrics.time",
        "--where",
        "metrics.time<90",
        "--json",
    ]);
    assert_eq!(comparison["points"].as_array().unwrap().len(), 1);
    assert_eq!(comparison["verdict"], "unverified");
    let plan = cli(&[
        "plan",
        "--input",
        input.to_str().unwrap(),
        "--base",
        "41",
        "--grid",
        grid.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(plan["count"], 3);
    assert_eq!(plan["candidates"][0]["status"], "succeeded");
    assert_eq!(plan["candidates"][2]["status"], "unrun");
    let difference = cli(&[
        "diff",
        "--input",
        input.to_str().unwrap(),
        "--runs",
        "41,42",
        "--json",
    ]);
    assert_eq!(difference["changes"]["args.workers"], json!([1, 2]));
    let handoff = cli(&[
        "handoff",
        "create",
        "--input",
        input.to_str().unwrap(),
        "--runs",
        "41,42",
        "--metric",
        "metrics.time",
        "--policy",
        policy_path.to_str().unwrap(),
        "--output",
        hp.to_str().unwrap(),
        "--json",
    ]);
    let shown = cli(&["handoff", "show", hp.to_str().unwrap(), "--json"]);
    assert_eq!(shown, handoff);
    let next = cli(&[
        "next",
        "--handoff",
        hp.to_str().unwrap(),
        "--max-runs",
        "1",
        "--json",
    ]);
    assert_eq!(next["next"]["action"], "budget_insufficient");
    assert_eq!(next["budget_shortfall"], 11);
    let id = &handoff["handoff_id"];
    let pairs:Vec<_>=(0..6).map(|i|json!({"base":{"id":format!("b{i}"),"project":"demo","run":base,"plan_id":id,"metric_definition":definition,"output_digest":"same"},"candidate":{"id":format!("c{i}"),"project":"demo","run":candidate,"plan_id":id,"metric_definition":definition,"output_digest":"same"}})).collect();
    write(
        &cp,
        &json!({"schema":1,"kind":"comparison","handoff_id":id,"plan_id":id,"metric_definition":definition,"pairs":pairs}),
    );
    let verified = cli(&[
        "verify",
        "--handoff",
        hp.to_str().unwrap(),
        "--comparison",
        cp.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(verified["verdict"], "candidate");
    assert_eq!(verified["adopted"], false);
    let events = dir.join("events.jsonl");
    fs::write(
        &events,
        "{\"id\":\"E1\"}\n{\"id\":\"E2\",\"type\":\"comparison.verified\"}\n",
    )
    .unwrap();
    let replay = cli(&[
        "watch",
        "--input",
        events.to_str().unwrap(),
        "--after",
        "E1",
        "--jsonl",
    ]);
    assert_eq!(replay["event"]["id"], "E2");
}
#[test]
fn malformed_json_reports_a_versioned_error() {
    let temp = tempfile::tempdir().unwrap();
    let p = temp.path().join("duplicate.json");
    fs::write(
        &p,
        "{\"name\":\"a\",\"args\":{\"n\":1,\"n\":2},\"metrics\":{\"ms\":1}}",
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_prof"))
        .args([
            "compare",
            "--input",
            p.to_str().unwrap(),
            "--x",
            "args.n",
            "--y",
            "metrics.ms",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["schema"], 1);
    assert!(
        v["error"]["message"]
            .as_str()
            .unwrap()
            .contains("duplicate key")
    );
}

#[test]
fn confirmation_handoff_preflight_blocks_unusable_plans_before_saving() {
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("runs.json");
    let policy_path = temp.path().join("policy.json");
    let output = temp.path().join("handoff.json");
    let base = json!({"name":"base","args":{"workers":1},"metrics":{"time":100},"status":"completed","context":{"target":"demo","source_id":"v1","input_id":"i1","environment_id":"e1","measurement_id":"m1"}});
    let mut candidate = base.clone();
    candidate["args"]["workers"] = json!(2);
    candidate["context"]["source_id"] = json!("v2");
    let rows =
        json!([{"id":41,"project":"demo","run":base},{"id":42,"project":"demo","run":candidate}]);
    let policy = json!({"schema":1,"pairs":6,"minimum_improvement":0.05,"confidence":0.95,"interval_method":"exact_binomial_order_statistics","metric_definition":{"unit":"ms","population":"fixed","aggregation":"median","window":"whole","direction":"lower"}});
    let args = [
        "handoff",
        "create",
        "--input",
        input.to_str().unwrap(),
        "--runs",
        "41,42",
        "--metric",
        "metrics.time",
        "--output",
        output.to_str().unwrap(),
    ];
    for (field, message) in [
        ("project", "projects differ"),
        ("input_id", "context.input_id differs"),
        ("source_id", "requires context.source_id"),
        ("pairs", "at least 6"),
    ] {
        let mut broken_rows = rows.clone();
        let mut broken_policy = policy.clone();
        match field {
            "project" => broken_rows[1]["project"] = json!("other"),
            "input_id" => broken_rows[1]["run"]["context"]["input_id"] = json!("other"),
            "source_id" => {
                broken_rows[1]["run"]["context"]
                    .as_object_mut()
                    .unwrap()
                    .remove("source_id");
            }
            _ => broken_policy["pairs"] = json!(5),
        }
        write(&input, &broken_rows);
        write(&policy_path, &broken_policy);
        let result = Command::new(env!("CARGO_BIN_EXE_prof"))
            .args(args)
            .args(["--policy", policy_path.to_str().unwrap()])
            .output()
            .unwrap();
        assert!(!result.status.success());
        let error: Value = serde_json::from_slice(&result.stdout).unwrap();
        assert!(
            error["error"]["message"]
                .as_str()
                .unwrap()
                .contains(message),
            "{error}"
        );
        assert!(!output.exists());
    }
    write(&input, &rows);
    write(&policy_path, &policy);
    let mut prepared_args = args.to_vec();
    prepared_args.extend(["--policy", policy_path.to_str().unwrap()]);
    let handoff = cli(&prepared_args);
    assert_eq!(
        handoff["selection"]["runs"][1]["run"]["context"]["source_id"],
        "v2"
    );
    let next = cli(&[
        "next",
        "--handoff",
        output.to_str().unwrap(),
        "--max-runs",
        "12",
    ]);
    assert_eq!(next["next"]["action"], "collect_fixed_confirmation_pairs");

    let exploratory = temp.path().join("exploratory.json");
    let mut incomplete = rows;
    incomplete[1]["project"] = Value::Null;
    incomplete[1]["run"]
        .as_object_mut()
        .unwrap()
        .remove("context");
    write(&input, &incomplete);
    let handoff = cli(&[
        "handoff",
        "create",
        "--input",
        input.to_str().unwrap(),
        "--runs",
        "41,42",
        "--metric",
        "metrics.time",
        "--output",
        exploratory.to_str().unwrap(),
    ]);
    assert_eq!(handoff["verdict"], "unverified");
    let next = cli(&[
        "next",
        "--handoff",
        exploratory.to_str().unwrap(),
        "--max-runs",
        "12",
    ]);
    assert_eq!(next["next"]["action"], "inspect_existing_evidence");
}
