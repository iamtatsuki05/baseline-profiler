use super::*;
const CONTEXT: [&str; 5] = [
    "target",
    "source_id",
    "input_id",
    "environment_id",
    "measurement_id",
];
pub fn complete_context(run: &Value) -> bool {
    CONTEXT.iter().all(|k| {
        run["context"][k]
            .as_str()
            .is_some_and(|s| !s.trim().is_empty())
    })
}
fn artifact(path: &Path, kind: &str) -> Result<Value> {
    let v = read_json(path)?;
    if v["schema"] != 1 || v["kind"] != kind {
        return Err(format!("invalid_artifact: expected schema 1 {kind}").into());
    }
    if kind == "handoff" {
        if v["handoff_id"] != format!("H{}", digest(&v["selection"])) {
            return Err("handoff_integrity_mismatch".into());
        }
        for row in v["selection"]["runs"]
            .as_array()
            .ok_or("invalid_handoff_runs")?
        {
            if row["digest"] != digest(&row["run"]) {
                return Err("handoff_run_digest_mismatch".into());
            }
        }
    }
    Ok(v)
}
pub fn handoff(command: HandoffCommand) -> Result<()> {
    match command {
        HandoffCommand::Show { file, .. } => emit(&artifact(&file, "handoff")?),
        HandoffCommand::Create {
            input,
            runs,
            metric,
            output,
            policy,
            ..
        } => {
            let rows = load(&input)?;
            let selected = select(&rows, &runs)?;
            let metric = filter::resolve(&metric, &rows)?;
            if !metric.starts_with("metrics.") {
                return Err("handoff metric must be in metrics namespace".into());
            }
            let snapshots: Vec<_> = selected
                .iter()
                .map(|r| json!({"id":r.id,"project":r.project,"digest":digest(&r.run),"run":r.run}))
                .collect();
            let policy = policy.as_deref().map(read_json).transpose()?;
            let mut selection = json!({"metric":metric,"policy":policy});
            selection["runs"] = Value::Array(snapshots);
            if let Some(p) = &policy {
                validate_policy(p)?;
                validate_confirmation_selection(&selection)?;
            }
            let missing = if policy.is_some() {
                vec!["output_check", "confirmation_pairs"]
            } else {
                vec![
                    "metric_definition",
                    "output_check",
                    "confirmation_pairs",
                    "frozen_policy",
                ]
            };
            let mut v = json!({
                "schema": 1,
                "kind": "handoff",
                "handoff_id": format!("H{}", digest(&selection)),
                "revision": 1,
                "verdict": "unverified",
                "missing": missing,
                "budget": {"reserved": 0, "used": 0},
                "side_effects": "local_artifact_only"
            });
            v["selection"] = selection;
            save_new(&output, &v)?;
            emit(&v)
        }
    }
}
pub fn next(path: &Path, max_runs: usize) -> Result<Value> {
    let h = artifact(path, "handoff")?;
    let policy = &h["selection"]["policy"];
    if !policy.is_null() {
        validate_policy(policy)?;
        validate_confirmation_selection(&h["selection"])?;
    }
    let planned = policy["pairs"].as_u64().map(|n| n as usize * 2);
    let action = if planned.is_some_and(|n| max_runs >= n) {
        "collect_fixed_confirmation_pairs"
    } else if planned.is_some() {
        "budget_insufficient"
    } else {
        "inspect_existing_evidence"
    };
    Ok(json!({
        "schema": 1,
        "handoff_id": h["handoff_id"],
        "revision": h["revision"],
        "verdict": "unverified",
        "next": {
            "action": action,
            "effect": "proposal_only",
            "reason": "Use the complete frozen pair count; do not stop when results look favorable. Resolve input/output checks before interpreting performance.",
            "required_additional_runs": planned.unwrap_or(0),
            "completion": "Provide a comparison evidence artifact and run prof verify.",
            "stop_if": "output_mismatch"
        },
        "budget": {"max_runs": max_runs, "reserved": 0, "used": 0},
        "budget_sufficient": planned.map(|n| max_runs >= n),
        "budget_shortfall": planned.map(|n| n.saturating_sub(max_runs))
    }))
}

/// Checks a supplied evidence record; never converts exploratory summaries into adoption.
pub fn verify(handoff_path: &Path, comparison_path: &Path) -> Result<Value> {
    let h = artifact(handoff_path, "handoff")?;
    let c = artifact(comparison_path, "comparison")?;
    if c["handoff_id"] != h["handoff_id"] {
        return Err("comparison_handoff_mismatch".into());
    }
    let mut missing = Vec::new();
    let mut mismatches = Vec::new();
    let selected = h["selection"]["runs"]
        .as_array()
        .ok_or("invalid_handoff_selection")?;
    if selected.len() != 2 {
        return Err("verification requires a handoff selecting exactly two runs".into());
    }
    let metric = h["selection"]["metric"].as_str().ok_or("missing metric")?;
    let key = metric.strip_prefix("metrics.").ok_or("invalid metric")?;
    let policy = &h["selection"]["policy"];
    let prepared = !policy.is_null();
    if prepared {
        validate_policy(policy)?;
        if let Err(error) = validate_confirmation_selection(&h["selection"]) {
            mismatches.push(error.to_string());
        }
    } else {
        missing.push("pre_measurement_policy".to_owned());
    }
    if prepared {
        check_fixed_evidence(
            c.get("plan_id"),
            &h["handoff_id"],
            "plan_id",
            &mut missing,
            &mut mismatches,
            Value::eq,
        );
    }
    let definition = if prepared {
        &policy["metric_definition"]
    } else {
        &c["metric_definition"]
    };
    if prepared {
        check_fixed_evidence(
            c.get("metric_definition"),
            &policy["metric_definition"],
            "metric_definition",
            &mut missing,
            &mut mismatches,
            Value::eq,
        );
    }
    for k in ["unit", "population", "aggregation", "window", "direction"] {
        if definition[k].as_str().is_none_or(str::is_empty) {
            missing.push(format!("metric_definition.{k}"));
        }
    }
    let direction = definition["direction"].as_str();
    if !matches!(direction, Some("lower" | "higher")) {
        missing.push("metric_definition.direction must be lower or higher".to_owned());
    }
    let pairs = c["pairs"]
        .as_array()
        .ok_or("comparison pairs must be an array")?;
    if prepared && pairs.len() != policy["pairs"].as_u64().unwrap() as usize {
        missing.push("exact_frozen_pair_count".to_owned());
    }
    let mut gains = Vec::new();
    let mut seen = BTreeSet::new();
    for (index, pair) in pairs.iter().enumerate() {
        let mut numbers = Vec::new();
        for (side, expected) in [("base", &selected[0]), ("candidate", &selected[1])] {
            let row = &pair[side];
            let run = &row["run"];
            if let Some(id) = record_id(&row["id"]) {
                if selected
                    .iter()
                    .any(|r| record_id(&r["id"]).as_ref() == Some(&id))
                {
                    mismatches.push(format!(
                        "pairs.{index}.{side}: exploratory ID reused as confirmation"
                    ));
                }
                if !seen.insert(id) {
                    mismatches.push(format!("pairs.{index}.{side}: repeated measurement ID"));
                }
            } else {
                missing.push(format!("pairs.{index}.{side}.id"));
            }
            if prepared {
                for (field, expected) in [
                    ("plan_id", &h["handoff_id"]),
                    ("metric_definition", &policy["metric_definition"]),
                ] {
                    check_fixed_evidence(
                        row.get(field),
                        expected,
                        &format!("pairs.{index}.{side}.{field}"),
                        &mut missing,
                        &mut mismatches,
                        Value::eq,
                    );
                }
            }
            if !successful(run) {
                missing.push(format!("pairs.{index}.{side}.succeeded"));
            }
            if run.get("context").is_some() && !complete_context(run) {
                missing.push(format!("pairs.{index}.{side}.context"));
            }
            for field in ["context", "args"] {
                check_fixed_evidence(
                    run.get(field),
                    &expected["run"][field],
                    &format!("pairs.{index}.{side}.{field}"),
                    &mut missing,
                    &mut mismatches,
                    if field == "args" {
                        filter::equal
                    } else {
                        Value::eq
                    },
                );
            }
            check_fixed_evidence(
                row.get("project"),
                &expected["project"],
                &format!("pairs.{index}.{side}.project"),
                &mut missing,
                &mut mismatches,
                Value::eq,
            );
            numbers.push(
                run["metrics"][key]
                    .as_f64()
                    .filter(|v| v.is_finite() && *v > 0.0),
            );
        }
        let a = pair["base"]["output_digest"].as_str();
        let b = pair["candidate"]["output_digest"].as_str();
        if a.is_none_or(str::is_empty) || b.is_none_or(str::is_empty) {
            missing.push(format!("pairs.{index}.output_digest"));
        } else if a != b {
            mismatches.push(format!("pairs.{index}: output_mismatch"));
        }
        if let (Some(base), Some(candidate)) = (numbers[0], numbers[1]) {
            if let Some(d) = direction {
                let mut gain = if d == "lower" {
                    (base - candidate) / base
                } else {
                    (candidate - base) / base
                };
                if let Some(threshold) = policy["minimum_improvement"].as_f64() {
                    let signed_threshold = if d == "lower" { -threshold } else { threshold };
                    let boundary = base.mul_add(signed_threshold, base);
                    if gain.is_finite() && candidate != base {
                        let exceeds = if d == "lower" {
                            candidate < boundary
                        } else {
                            candidate > boundary
                        };
                        // Preserve the strict boundary side when the rate rounds onto or across it.
                        if candidate == boundary {
                            gain = threshold;
                        } else if exceeds && gain <= threshold {
                            gain = threshold.next_up();
                        } else if !exceeds && gain >= threshold {
                            gain = threshold.next_down();
                        }
                    }
                }
                if gain.is_finite() {
                    gains.push(gain);
                } else {
                    missing.push(format!("pairs.{index}: relative improvement overflows"));
                }
            }
        } else {
            missing.push(format!("pairs.{index}: positive finite metric required"));
        }
    }
    for k in ["target", "input_id", "environment_id", "measurement_id"] {
        if selected[0]["run"]["context"][k] != selected[1]["run"]["context"][k] {
            mismatches.push(format!("selected context differs: {k}"));
        }
    }
    if selected[0].get("project") != selected[1].get("project") {
        mismatches.push("selected projects differ".to_owned());
    }
    if pairs.is_empty() {
        missing.push("confirmation_pairs".to_owned());
    }
    let interval = if prepared && gains.len() == pairs.len() {
        median_interval(&gains, policy["confidence"].as_f64().unwrap())
    } else {
        None
    };
    let threshold = policy["minimum_improvement"].as_f64();
    let verdict = if !mismatches.is_empty() {
        "incomparable"
    } else if !missing.is_empty() {
        "unverified"
    } else if let (Some((lower, upper, coverage)), Some(threshold)) = (interval, threshold) {
        let _ = coverage;
        if lower > threshold {
            "candidate"
        } else if upper <= threshold {
            "no_gain"
        } else {
            "inconclusive"
        }
    } else {
        "inconclusive"
    };
    let output = json!({
        "schema": 1,
        "kind": "verification",
        "comparison_id": format!("C{}", digest(&c)),
        "handoff_id": h["handoff_id"],
        "verdict": verdict,
        "missing": missing,
        "mismatches": mismatches,
        "pair_count": pairs.len(),
        "observed_relative_improvements": gains,
        "median_interval": interval.map(|(lo, hi, coverage)| json!({
            "lower": lo,
            "upper": hi,
            "coverage_at_least": coverage,
            "method": "exact_binomial_order_statistics"
        })),
        "minimum_improvement": threshold,
        "adopted": false,
        "reason": "Verdict is conditional on authentic independent confirmation records collected under the saved policy. Candidate is evidence for review, not automatic adoption."
    });
    Ok(output)
}

fn check_fixed_evidence(
    actual: Option<&Value>,
    expected: &Value,
    path: &str,
    missing: &mut Vec<String>,
    mismatches: &mut Vec<String>,
    equal: fn(&Value, &Value) -> bool,
) {
    let Some(actual) = actual else {
        missing.push(path.to_owned());
        return;
    };
    if let (Some(actual), Some(expected)) = (actual.as_object(), expected.as_object()) {
        for (key, expected) in expected {
            check_fixed_evidence(
                actual.get(key),
                expected,
                &format!("{path}.{key}"),
                missing,
                mismatches,
                equal,
            );
        }
        for key in actual.keys().filter(|key| !expected.contains_key(*key)) {
            mismatches.push(format!("{path}.{key}: differs from fixed conditions"));
        }
    } else if !equal(actual, expected) {
        mismatches.push(format!("{path}: differs from fixed conditions"));
    }
}

fn validate_confirmation_selection(selection: &Value) -> Result<()> {
    // Selected recordings can carry megabytes of profiles and source. Reuse
    // the run-field checks without cloning unrelated payloads on every read.
    let rows = selection["runs"]
        .as_array()
        .ok_or("invalid_handoff_selection")?;
    let selected = records(Value::Array(rows.iter().map(|row| {
        let run = &row["run"];
        json!({"id":row["id"],"project":row["project"],"run":{
            "name":run["name"],"args":run["args"],"metrics":run["metrics"],"context":run["context"]
        }})
    }).collect()))?;
    if selected.len() != 2 {
        return Err("confirmation policy requires exactly two selected runs".into());
    }
    let metric = selection["metric"]
        .as_str()
        .and_then(|metric| metric.strip_prefix("metrics."))
        .ok_or("confirmation requires a metrics namespace field")?;
    for (side, row) in ["base", "candidate"].into_iter().zip(&selected) {
        if row.project.as_deref().is_none_or(|p| p.trim().is_empty()) {
            return Err(format!("confirmation {side} requires a nonempty project; correct the selected record before creating a new handoff").into());
        }
        for key in CONTEXT {
            if row.run["context"][key]
                .as_str()
                .is_none_or(|s| s.trim().is_empty())
            {
                return Err(format!("confirmation {side} requires context.{key}; correct the selected record before creating a new handoff").into());
            }
        }
        if row.run["metrics"][metric]
            .as_f64()
            .is_none_or(|v| !v.is_finite() || v <= 0.0)
        {
            return Err(format!("confirmation {side} requires a positive finite metrics.{metric}; select a measured run before creating a new handoff").into());
        }
    }
    if selected[0].project != selected[1].project {
        return Err("confirmation projects differ; select runs from the same project before creating a new handoff".into());
    }
    for key in ["target", "input_id", "environment_id", "measurement_id"] {
        if selected[0].run["context"][key] != selected[1].run["context"][key] {
            return Err(format!("confirmation context.{key} differs; select runs with matching conditions before creating a new handoff").into());
        }
    }
    Ok(())
}

fn validate_policy(p: &Value) -> Result<()> {
    if p["schema"] != 1 {
        return Err("policy schema must be 1".into());
    }
    if p["pairs"].as_u64().is_none_or(|n| !(2..=512).contains(&n)) {
        return Err("policy pairs must be an integer in 2..512".into());
    }
    if p["minimum_improvement"]
        .as_f64()
        .is_none_or(|n| !n.is_finite() || n < 0.0)
    {
        return Err("policy minimum_improvement must be finite and nonnegative".into());
    }
    if p["confidence"]
        .as_f64()
        .is_none_or(|n| !n.is_finite() || !(0.5..1.0).contains(&n))
    {
        return Err("policy confidence must be in [0.5, 1)".into());
    }
    let pairs = p["pairs"].as_u64().unwrap();
    let confidence = p["confidence"].as_f64().unwrap();
    let maximum_coverage = |n: u64| 1.0 - 2.0f64.powi(1 - n as i32);
    if maximum_coverage(pairs) < confidence {
        let required = (2..=512)
            .find(|&n| maximum_coverage(n) >= confidence)
            .unwrap();
        return Err(format!("policy pairs={pairs} cannot provide a finite interval at confidence={confidence}; set pairs to at least {required} before collecting confirmation measurements").into());
    }
    for key in ["unit", "population", "aggregation", "window", "direction"] {
        if p["metric_definition"][key]
            .as_str()
            .is_none_or(|s| s.trim().is_empty())
        {
            return Err(format!("policy metric_definition.{key} is required").into());
        }
    }
    if !matches!(
        p["metric_definition"]["direction"].as_str(),
        Some("lower" | "higher")
    ) {
        return Err("policy direction must be lower or higher".into());
    }
    if p["interval_method"] != "exact_binomial_order_statistics" {
        return Err("policy interval_method must be exact_binomial_order_statistics".into());
    }
    Ok(())
}
fn median_interval(values: &[f64], confidence: f64) -> Option<(f64, f64, f64)> {
    if values.is_empty() || values.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let n = values.len();
    let mut ordered = values.to_vec();
    ordered.sort_by(f64::total_cmp);
    let mut probability = 2.0f64.powi(-(n as i32));
    let mut tail = 0.0;
    let mut result = None;
    for k in 1..=(n / 2) {
        tail += probability;
        let coverage = 1.0 - 2.0 * tail;
        if coverage >= confidence {
            result = Some((ordered[k - 1], ordered[n - k], coverage));
        } else {
            break;
        }
        probability *= ((n - k + 1) as f64) / (k as f64);
    }
    result
}

fn events(path: &Path, following: bool) -> Result<Vec<Value>> {
    let text = fs::read_to_string(path)?;
    let mut ids = BTreeSet::new();
    let mut out = Vec::new();
    let lines_count = text.lines().count();
    for (index, line) in text.lines().enumerate() {
        if following && !text.ends_with('\n') && index + 1 == lines_count {
            break;
        }
        if line.trim().is_empty() {
            continue;
        }
        let event: Value =
            serde_json::from_str(line).map_err(|e| format!("event line {}: {e}", index + 1))?;
        let id = event["id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("event requires nonempty string id")?;
        if !ids.insert(id.to_owned()) {
            return Err("duplicate_event_id".into());
        }
        out.push(event);
    }
    Ok(out)
}
pub fn watch(path: &Path, after: Option<&str>, follow: bool) -> Result<()> {
    let mut previous: Vec<Value> = Vec::new();
    let mut initial = true;
    loop {
        let current = events(path, follow)?;
        let start = if initial {
            match after {
                Some(id) => {
                    current
                        .iter()
                        .position(|e| e["id"] == id)
                        .ok_or("resync_required: cursor unavailable")?
                        + 1
                }
                None => 0,
            }
        } else {
            if current.len() < previous.len() || current[..previous.len()] != previous {
                return Err("resync_required: event log was rewritten".into());
            }
            previous.len()
        };
        for event in &current[start..] {
            println!(
                "{}",
                serde_json::to_string(&json!({"schema":1,"event":event}))?
            );
        }
        io::stdout().flush()?;
        if !follow {
            return Ok(());
        }
        previous = current;
        initial = false;
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_false_success_without_context() {
        let rows =
            records(json!({"name":"a","args":{"n":1},"metrics":{"ms":1},"status":"succeeded"}))
                .unwrap();
        let p = plan(&rows, &rows[0].id, json!({"n":[1,2]})).unwrap();
        assert_eq!(p["candidates"][0]["status"], "retry_or_unresolved");
    }
    #[test]
    fn output_artifacts_do_not_overwrite() {
        let temp = tempfile::tempdir().unwrap();
        let p = temp.path().join("a.json");
        save_new(&p, &json!({"a":1})).unwrap();
        save_new(&p, &json!({"a":1})).unwrap();
        assert!(save_new(&p, &json!({"a":2})).is_err());
    }
    #[test]
    fn event_cursor_errors() {
        let temp = tempfile::tempdir().unwrap();
        let p = temp.path().join("events.jsonl");
        fs::write(&p, "{\"id\":\"E1\",\"type\":\"run.created\"}\n").unwrap();
        assert!(watch(&p, Some("E0"), false).is_err());
        assert!(watch(&p, Some("E1"), false).is_ok());
    }
}
#[cfg(test)]
mod confirmation_tests {
    use super::*;
    fn fixtures(dir: &Path, direction: &str, candidate: f64) -> (PathBuf, PathBuf, Value) {
        let definition = json!({"unit":"ms","population":"fixed","aggregation":"median","window":"whole","direction":direction});
        let policy = json!({"schema":1,"pairs":6,"minimum_improvement":0.05,"confidence":0.95,"interval_method":"exact_binomial_order_statistics","metric_definition":definition});
        let run = json!({"name":"baseline","args":{"workers":1},"metrics":{"time":100},"status":"succeeded","context":{"target":"demo","source_id":"v1","input_id":"i1","environment_id":"e1","measurement_id":"m1"}});
        let mut candidate_run = run.clone();
        candidate_run["args"]["workers"] = json!(2);
        let selection = json!({"runs":[{"id":"base","project":"demo","run":run,"digest":digest(&run)},{"id":"candidate","project":"demo","run":candidate_run,"digest":digest(&candidate_run)}],"metric":"metrics.time","policy":policy});
        let id = format!("H{}", digest(&selection));
        let handoff =
            json!({"schema":1,"kind":"handoff","handoff_id":id,"revision":1,"selection":selection});
        let mut pairs = Vec::new();
        for index in 0..6 {
            let mut cr = candidate_run.clone();
            cr["metrics"]["time"] = json!(candidate);
            pairs.push(json!({"base":{"id":format!("b{index}"),"project":"demo","run":run,"plan_id":id,"metric_definition":definition,"output_digest":"equal"},"candidate":{"id":format!("c{index}"),"project":"demo","run":cr,"plan_id":id,"metric_definition":definition,"output_digest":"equal"}}));
        }
        let comparison = json!({"schema":1,"kind":"comparison","handoff_id":id,"plan_id":id,"metric_definition":definition,"pairs":pairs});
        let hp = dir.join("handoff.json");
        let cp = dir.join("comparison.json");
        fs::write(&hp, serde_json::to_vec(&handoff).unwrap()).unwrap();
        fs::write(&cp, serde_json::to_vec(&comparison).unwrap()).unwrap();
        (hp, cp, comparison)
    }
    #[test]
    fn confirmation_fixed_conditions_keep_exact_integer_identity() {
        for pointer in [
            "/pairs/0/base/run/context/seed",
            "/pairs/0/base/metric_definition/seed",
            "/metric_definition/seed",
        ] {
            let temp = tempfile::tempdir().unwrap();
            let (hp, cp, mut comparison) = fixtures(temp.path(), "lower", 80.);
            let mut handoff = read_json(&hp).unwrap();
            for row in handoff["selection"]["runs"].as_array_mut().unwrap() {
                row["run"]["context"]["seed"] = json!(9_007_199_254_740_992u64);
                row["digest"] = json!(digest(&row["run"]));
            }
            handoff["selection"]["policy"]["metric_definition"]["seed"] =
                json!(9_007_199_254_740_992u64);
            handoff["handoff_id"] = json!(format!("H{}", digest(&handoff["selection"])));
            comparison["handoff_id"] = handoff["handoff_id"].clone();
            comparison["plan_id"] = handoff["handoff_id"].clone();
            comparison["metric_definition"] =
                handoff["selection"]["policy"]["metric_definition"].clone();
            for pair in comparison["pairs"].as_array_mut().unwrap() {
                for side in ["base", "candidate"] {
                    pair[side]["plan_id"] = handoff["handoff_id"].clone();
                    pair[side]["metric_definition"] =
                        handoff["selection"]["policy"]["metric_definition"].clone();
                    pair[side]["run"]["context"]["seed"] = json!(9_007_199_254_740_992u64);
                }
            }
            *comparison.pointer_mut(pointer).unwrap() = json!(9_007_199_254_740_993u64);
            fs::write(&hp, serde_json::to_vec(&handoff).unwrap()).unwrap();
            fs::write(&cp, serde_json::to_vec(&comparison).unwrap()).unwrap();
            let result = verify(&hp, &cp).unwrap();
            assert_eq!(result["verdict"], "incomparable", "{pointer}: {result}");
            assert_eq!(result["missing"], json!([]));
        }
    }

    #[test]
    fn confirmation_args_preserve_numeric_equivalence() {
        let temp = tempfile::tempdir().unwrap();
        let (hp, cp, mut comparison) = fixtures(temp.path(), "lower", 80.);
        for pair in comparison["pairs"].as_array_mut().unwrap() {
            pair["base"]["run"]["args"]["workers"] = json!(1.0);
            pair["candidate"]["run"]["args"]["workers"] = json!(2.0);
        }
        fs::write(&cp, serde_json::to_vec(&comparison).unwrap()).unwrap();
        assert_eq!(verify(&hp, &cp).unwrap()["verdict"], "candidate");
    }

    #[test]
    fn confirmation_missing_evidence_is_not_a_contradiction() {
        for pointer in [
            "/pairs/0/base/run",
            "/pairs/0/base/run/context",
            "/pairs/0/base/run/args",
            "/pairs/0/base/metric_definition",
        ] {
            let temp = tempfile::tempdir().unwrap();
            let (hp, cp, mut comparison) = fixtures(temp.path(), "lower", 80.);
            *comparison.pointer_mut(pointer).unwrap() = json!({});
            fs::write(&cp, serde_json::to_vec(&comparison).unwrap()).unwrap();
            let result = verify(&hp, &cp).unwrap();
            assert_eq!(result["verdict"], "unverified", "{pointer}: {result}");
            assert_eq!(result["mismatches"], json!([]));
            assert_eq!(result["adopted"], false);
        }
        for key in ["id", "project", "plan_id", "metric_definition"] {
            let temp = tempfile::tempdir().unwrap();
            let (hp, cp, mut comparison) = fixtures(temp.path(), "lower", 80.);
            for index in 0..2 {
                comparison["pairs"][index]["base"]
                    .as_object_mut()
                    .unwrap()
                    .remove(key);
            }
            fs::write(&cp, serde_json::to_vec(&comparison).unwrap()).unwrap();
            let result = verify(&hp, &cp).unwrap();
            assert_eq!(result["verdict"], "unverified", "{key}: {result}");
            assert_eq!(result["mismatches"], json!([]));
        }
    }

    #[test]
    fn confirmation_empty_ids_do_not_form_duplicate_measurements() {
        for id in [Value::Null, json!(""), json!([]), json!(false)] {
            let temp = tempfile::tempdir().unwrap();
            let (hp, cp, mut comparison) = fixtures(temp.path(), "lower", 80.);
            for index in 0..2 {
                comparison["pairs"][index]["base"]["id"] = id.clone();
            }
            fs::write(&cp, serde_json::to_vec(&comparison).unwrap()).unwrap();
            let result = verify(&hp, &cp).unwrap();
            assert_eq!(result["verdict"], "unverified", "{id}: {result}");
            assert_eq!(result["mismatches"], json!([]));
        }
    }

    #[test]
    fn confirmation_missing_plan_fields_stay_unverified() {
        for key in ["plan_id", "metric_definition"] {
            let temp = tempfile::tempdir().unwrap();
            let (hp, cp, mut comparison) = fixtures(temp.path(), "lower", 80.);
            comparison.as_object_mut().unwrap().remove(key);
            fs::write(&cp, serde_json::to_vec(&comparison).unwrap()).unwrap();
            let result = verify(&hp, &cp).unwrap();
            assert_eq!(result["verdict"], "unverified", "{key}: {result}");
            assert_eq!(result["mismatches"], json!([]));
        }
    }

    #[test]
    fn confirmation_ids_share_server_record_identity() {
        let temp = tempfile::tempdir().unwrap();
        let (hp, cp, mut comparison) = fixtures(temp.path(), "lower", 80.);
        for (index, pair) in comparison["pairs"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .enumerate()
        {
            pair["base"]["id"] = json!(100 + index * 2);
            pair["candidate"]["id"] = json!(101 + index * 2);
        }
        fs::write(&cp, serde_json::to_vec(&comparison).unwrap()).unwrap();
        assert_eq!(verify(&hp, &cp).unwrap()["verdict"], "candidate");
        comparison["pairs"][1]["base"]["id"] = json!("100");
        fs::write(&cp, serde_json::to_vec(&comparison).unwrap()).unwrap();
        assert_eq!(verify(&hp, &cp).unwrap()["verdict"], "incomparable");
        let mut handoff = read_json(&hp).unwrap();
        handoff["selection"]["runs"][0]["id"] = json!("100");
        handoff["handoff_id"] = json!(format!("H{}", digest(&handoff["selection"])));
        comparison["handoff_id"] = handoff["handoff_id"].clone();
        comparison["plan_id"] = handoff["handoff_id"].clone();
        comparison["pairs"][1]["base"]["id"] = json!(102);
        for pair in comparison["pairs"].as_array_mut().unwrap() {
            for side in ["base", "candidate"] {
                pair[side]["plan_id"] = handoff["handoff_id"].clone();
            }
        }
        fs::write(&hp, serde_json::to_vec(&handoff).unwrap()).unwrap();
        fs::write(&cp, serde_json::to_vec(&comparison).unwrap()).unwrap();
        let result = verify(&hp, &cp).unwrap();
        assert_eq!(result["verdict"], "incomparable");
        assert!(
            result["mismatches"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v.as_str().unwrap().contains("exploratory ID reused"))
        );
    }

    #[test]
    fn confirmation_supplied_contradictions_survive_missing_fields() {
        for pointer in [
            "/pairs/0/base/project",
            "/pairs/0/base/plan_id",
            "/pairs/0/base/run/context/input_id",
            "/pairs/0/base/run/args/workers",
            "/pairs/0/base/metric_definition/unit",
        ] {
            let temp = tempfile::tempdir().unwrap();
            let (hp, cp, mut comparison) = fixtures(temp.path(), "lower", 80.);
            comparison["pairs"][0]["base"]["run"]["context"]
                .as_object_mut()
                .unwrap()
                .remove("source_id");
            *comparison.pointer_mut(pointer).unwrap() = json!("different");
            fs::write(&cp, serde_json::to_vec(&comparison).unwrap()).unwrap();
            let result = verify(&hp, &cp).unwrap();
            assert_eq!(result["verdict"], "incomparable", "{pointer}: {result}");
            assert!(!result["missing"].as_array().unwrap().is_empty());
            assert_eq!(result["adopted"], false);
        }
    }

    #[test]
    fn exact_median_interval_has_expected_coverage() {
        let (lo, hi, c) = median_interval(&[0., 1., 2., 3., 4., 5.], 0.95).unwrap();
        assert_eq!((lo, hi), (0., 5.));
        assert!((c - 0.96875).abs() < 1e-10);
        assert!(median_interval(&[0., 1., 2., 3., 4.], 0.95).is_none());
        let values: Vec<_> = (1..=20).map(f64::from).collect();
        let (lo, hi, c) = median_interval(&values, 0.95).unwrap();
        assert_eq!((lo, hi), (6., 15.));
        assert!(c >= 0.95);
    }
    #[test]
    fn exact_threshold_and_adjacent_measurements_keep_interval_and_verdict_consistent() {
        for (direction, base, threshold, boundary) in [
            ("lower", 100.0, 0.05, 95.0f64),
            ("higher", 100.0, 0.05, 105.0f64),
            ("lower", 1.0, 0.05, 0.95f64),
            ("higher", 1.0, 0.05, 1.05f64),
            ("lower", 0.1, 0.05, 0.095f64),
            ("higher", 0.1, 0.05, 0.1f64.mul_add(0.05, 0.1)),
            ("lower", 1.0, 0.5, 0.5f64),
            ("higher", 1.0, 0.5, 1.5f64),
        ] {
            for (value, expected) in [
                (boundary, "no_gain"),
                (base, "no_gain"),
                (
                    boundary.next_down(),
                    if direction == "lower" {
                        "candidate"
                    } else {
                        "no_gain"
                    },
                ),
                (
                    boundary.next_up(),
                    if direction == "higher" {
                        "candidate"
                    } else {
                        "no_gain"
                    },
                ),
            ] {
                let temp = tempfile::tempdir().unwrap();
                let (hp, cp, mut comparison) = fixtures(temp.path(), direction, value);
                let mut handoff = read_json(&hp).unwrap();
                handoff["selection"]["policy"]["minimum_improvement"] = json!(threshold);
                let id = json!(format!("H{}", digest(&handoff["selection"])));
                handoff["handoff_id"] = id.clone();
                comparison["handoff_id"] = id.clone();
                comparison["plan_id"] = id.clone();
                for pair in comparison["pairs"].as_array_mut().unwrap() {
                    pair["base"]["plan_id"] = id.clone();
                    pair["candidate"]["plan_id"] = id.clone();
                }
                fs::write(&hp, serde_json::to_vec(&handoff).unwrap()).unwrap();
                for pair in comparison["pairs"].as_array_mut().unwrap() {
                    pair["base"]["run"]["metrics"]["time"] = json!(base);
                }
                fs::write(&cp, serde_json::to_vec(&comparison).unwrap()).unwrap();
                let result = verify(&hp, &cp).unwrap();
                assert_eq!(result["verdict"], expected, "{direction}: {value}");
                let lower = result["median_interval"]["lower"].as_f64().unwrap();
                let upper = result["median_interval"]["upper"].as_f64().unwrap();
                assert_eq!(lower, upper);
                assert_eq!(lower, result["observed_relative_improvements"][0]);
                assert_eq!(lower > threshold, expected == "candidate");
                if value == base {
                    assert_eq!(lower, 0.0);
                } else if value != boundary {
                    assert_ne!(lower, threshold);
                }
                if value == boundary {
                    assert_eq!(lower, threshold);
                }
            }
        }
    }

    #[test]
    fn out_of_range_thresholds_keep_finite_rates() {
        for direction in ["lower", "higher"] {
            for (base, candidate, threshold) in [
                (1.0, 0.5, 2.0),
                (f64::MAX, f64::MAX / 2.0, f64::MAX),
                (f64::MAX, f64::MAX, f64::MAX),
                (f64::MIN_POSITIVE, f64::MIN_POSITIVE, 0.0),
                (f64::MIN_POSITIVE, f64::MIN_POSITIVE, f64::from_bits(1)),
            ] {
                let temp = tempfile::tempdir().unwrap();
                let (hp, cp, mut comparison) = fixtures(temp.path(), direction, candidate);
                let mut handoff = read_json(&hp).unwrap();
                handoff["selection"]["policy"]["minimum_improvement"] = json!(threshold);
                let id = json!(format!("H{}", digest(&handoff["selection"])));
                handoff["handoff_id"] = id.clone();
                comparison["handoff_id"] = id.clone();
                comparison["plan_id"] = id.clone();
                for pair in comparison["pairs"].as_array_mut().unwrap() {
                    pair["base"]["plan_id"] = id.clone();
                    pair["candidate"]["plan_id"] = id.clone();
                    pair["base"]["run"]["metrics"]["time"] = json!(base);
                }
                fs::write(&hp, serde_json::to_vec(&handoff).unwrap()).unwrap();
                fs::write(&cp, serde_json::to_vec(&comparison).unwrap()).unwrap();
                let result = verify(&hp, &cp).unwrap();
                assert_eq!(result["verdict"], "no_gain");
                let expected = if direction == "lower" {
                    (base - candidate) / base
                } else {
                    (candidate - base) / base
                };
                assert_eq!(
                    result["observed_relative_improvements"],
                    json!(vec![expected; 6])
                );
                assert_eq!(result["median_interval"]["lower"], expected);
                assert_eq!(result["median_interval"]["upper"], expected);
            }
        }
    }

    #[test]
    fn overflowing_confirmation_rate_stays_unverified() {
        for direction in ["lower", "higher"] {
            let temp = tempfile::tempdir().unwrap();
            let (hp, cp, mut comparison) = fixtures(temp.path(), direction, f64::MAX);
            for pair in comparison["pairs"].as_array_mut().unwrap() {
                pair["base"]["run"]["metrics"]["time"] = json!(f64::MIN_POSITIVE);
            }
            fs::write(&cp, serde_json::to_vec(&comparison).unwrap()).unwrap();
            let result = verify(&hp, &cp).unwrap();
            assert_eq!(result["verdict"], "unverified");
            assert!(result["median_interval"].is_null());
            assert_eq!(result["observed_relative_improvements"], json!([]));
            assert!(result["missing"].as_array().unwrap().iter().all(|v| {
                v.as_str()
                    .unwrap()
                    .contains("relative improvement overflows")
            }));
        }
    }

    #[test]
    fn confirmation_preflight_rejects_impossible_policies_and_conditions() {
        let temp = tempfile::tempdir().unwrap();
        let (hp, _, _) = fixtures(temp.path(), "lower", 80.);
        let handoff = read_json(&hp).unwrap();
        let selection = &handoff["selection"];
        for pairs in 2..=5 {
            let mut policy = selection["policy"].clone();
            policy["pairs"] = json!(pairs);
            assert!(
                validate_policy(&policy)
                    .unwrap_err()
                    .to_string()
                    .contains("at least 6")
            );
        }
        assert!(validate_policy(&selection["policy"]).is_ok());
        let mut low_confidence = selection["policy"].clone();
        low_confidence["pairs"] = json!(2);
        low_confidence["confidence"] = json!(0.5);
        assert!(validate_policy(&low_confidence).is_ok());
        low_confidence["confidence"] = json!(0.5f64.next_up());
        assert!(validate_policy(&low_confidence).is_err());
        assert!(median_interval(&[0., 1.], 0.5f64.next_up()).is_none());
        for side in 0..2 {
            for key in CONTEXT {
                let mut broken = selection.clone();
                broken["runs"][side]["run"]["context"]
                    .as_object_mut()
                    .unwrap()
                    .remove(key);
                assert!(
                    validate_confirmation_selection(&broken)
                        .unwrap_err()
                        .to_string()
                        .contains(&format!("context.{key}"))
                );
            }
            for project in [Value::Null, json!(" ")] {
                let mut broken = selection.clone();
                broken["runs"][side]["project"] = project;
                assert!(
                    validate_confirmation_selection(&broken)
                        .unwrap_err()
                        .to_string()
                        .contains("project")
                );
            }
            for metric in [Value::Null, json!(0), json!(-1)] {
                let mut broken = selection.clone();
                if metric.is_null() {
                    broken["runs"][side]["run"]["metrics"]
                        .as_object_mut()
                        .unwrap()
                        .remove("time");
                } else {
                    broken["runs"][side]["run"]["metrics"]["time"] = metric;
                }
                assert!(
                    validate_confirmation_selection(&broken)
                        .unwrap_err()
                        .to_string()
                        .contains("metrics.time")
                );
            }
        }
        let mut different = selection.clone();
        different["runs"][1]["project"] = json!("other");
        assert!(
            validate_confirmation_selection(&different)
                .unwrap_err()
                .to_string()
                .contains("projects differ")
        );
        for key in ["target", "input_id", "environment_id", "measurement_id"] {
            let mut different = selection.clone();
            different["runs"][1]["run"]["context"][key] = json!("other");
            assert!(
                validate_confirmation_selection(&different)
                    .unwrap_err()
                    .to_string()
                    .contains(&format!("context.{key} differs"))
            );
        }
        let mut allowed = selection.clone();
        allowed["runs"][1]["run"]["context"]["source_id"] = json!("v2");
        allowed["runs"][1]["run"]["args"]["workers"] = json!(8);
        assert!(validate_confirmation_selection(&allowed).is_ok());
    }

    #[test]
    fn older_ineligible_handoff_cannot_recommend_collection_or_verify() {
        let temp = tempfile::tempdir().unwrap();
        let (hp, cp, mut comparison) = fixtures(temp.path(), "lower", 80.);
        let mut handoff = read_json(&hp).unwrap();
        let row = &mut handoff["selection"]["runs"][1];
        row["run"]["context"]["input_id"] = json!("other");
        row["digest"] = json!(digest(&row["run"]));
        handoff["handoff_id"] = json!(format!("H{}", digest(&handoff["selection"])));
        fs::write(&hp, serde_json::to_vec(&handoff).unwrap()).unwrap();
        assert!(
            next(&hp, 12)
                .unwrap_err()
                .to_string()
                .contains("context.input_id differs")
        );
        comparison["handoff_id"] = handoff["handoff_id"].clone();
        comparison["plan_id"] = handoff["handoff_id"].clone();
        for pair in comparison["pairs"].as_array_mut().unwrap() {
            for side in ["base", "candidate"] {
                pair[side]["plan_id"] = handoff["handoff_id"].clone();
            }
            pair["candidate"]["run"]["context"]["input_id"] = json!("other");
        }
        fs::write(&cp, serde_json::to_vec(&comparison).unwrap()).unwrap();
        let verified = verify(&hp, &cp).unwrap();
        assert_eq!(verified["verdict"], "incomparable");
        assert!(
            verified["mismatches"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v.as_str().unwrap().contains("context.input_id differs"))
        );
    }

    #[test]
    fn collector_completed_status_is_eligible_for_confirmation() {
        let temp = tempfile::tempdir().unwrap();
        let (hp, cp, mut comparison) = fixtures(temp.path(), "lower", 80.);
        for pair in comparison["pairs"].as_array_mut().unwrap() {
            for side in ["base", "candidate"] {
                pair[side]["run"]["status"] = json!("completed");
            }
        }
        fs::write(&cp, serde_json::to_vec(&comparison).unwrap()).unwrap();
        assert_eq!(verify(&hp, &cp).unwrap()["verdict"], "candidate");
        comparison["pairs"][0]["base"]["run"]["status"] = json!("failed");
        fs::write(&cp, serde_json::to_vec(&comparison).unwrap()).unwrap();
        assert_eq!(verify(&hp, &cp).unwrap()["verdict"], "unverified");
    }
    #[test]
    fn directional_candidate_and_no_gain() {
        for (direction, value, expected) in [
            ("lower", 80., "candidate"),
            ("lower", 100., "no_gain"),
            ("higher", 120., "candidate"),
            ("higher", 80., "no_gain"),
        ] {
            let temp = tempfile::tempdir().unwrap();
            let (hp, cp, _) = fixtures(temp.path(), direction, value);
            let v = verify(&hp, &cp).unwrap();
            assert_eq!(v["verdict"], expected);
            assert_eq!(v["adopted"], false);
        }
    }
    #[test]
    fn mismatch_and_missing_pairs_block_acceptance() {
        let temp = tempfile::tempdir().unwrap();
        let (hp, cp, mut c) = fixtures(temp.path(), "lower", 50.);
        c["pairs"][0]["candidate"]["output_digest"] = json!("different");
        fs::write(&cp, serde_json::to_vec(&c).unwrap()).unwrap();
        assert_eq!(verify(&hp, &cp).unwrap()["verdict"], "incomparable");
        c["pairs"][0]["candidate"]["output_digest"] = json!("equal");
        c["pairs"].as_array_mut().unwrap().pop();
        fs::write(&cp, serde_json::to_vec(&c).unwrap()).unwrap();
        assert_eq!(verify(&hp, &cp).unwrap()["verdict"], "unverified");
    }
    #[test]
    fn interval_crossing_threshold_is_inconclusive() {
        let temp = tempfile::tempdir().unwrap();
        let (hp, cp, mut c) = fixtures(temp.path(), "lower", 80.);
        c["pairs"][0]["candidate"]["run"]["metrics"]["time"] = json!(110);
        fs::write(&cp, serde_json::to_vec(&c).unwrap()).unwrap();
        assert_eq!(verify(&hp, &cp).unwrap()["verdict"], "inconclusive");
    }
    #[test]
    fn tampered_policy_is_rejected() {
        let temp = tempfile::tempdir().unwrap();
        let (hp, cp, _) = fixtures(temp.path(), "lower", 50.);
        let mut h = read_json(&hp).unwrap();
        h["selection"]["policy"]["minimum_improvement"] = json!(0);
        fs::write(&hp, serde_json::to_vec(&h).unwrap()).unwrap();
        assert!(verify(&hp, &cp).is_err());
    }
}
