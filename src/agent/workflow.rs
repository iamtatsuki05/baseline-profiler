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
            if let Some(p) = &policy {
                validate_policy(p)?;
                if selected.len() != 2 {
                    return Err("confirmation policy requires exactly two selected runs".into());
                }
            }
            let selection = json!({"runs":snapshots,"metric":metric,"policy":policy});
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
            let v = json!({"schema":1,"kind":"handoff","handoff_id":format!("H{}",digest(&selection)),"revision":1,"selection":selection,"verdict":"unverified","missing":missing,"budget":{"reserved":0,"used":0},"side_effects":"local_artifact_only"});
            save_new(&output, &v)?;
            emit(&v)
        }
    }
}
pub fn next(path: &Path, max_runs: usize) -> Result<Value> {
    let h = artifact(path, "handoff")?;
    let policy = &h["selection"]["policy"];
    let planned = policy["pairs"].as_u64().map(|n| n as usize * 2);
    let action = if planned.is_some_and(|n| max_runs >= n) {
        "collect_fixed_confirmation_pairs"
    } else if planned.is_some() {
        "budget_insufficient"
    } else {
        "inspect_existing_evidence"
    };
    Ok(
        json!({"schema":1,"handoff_id":h["handoff_id"],"revision":h["revision"],"verdict":"unverified","next":{"action":action,"effect":"proposal_only","reason":"Use the complete frozen pair count; do not stop when results look favorable. Resolve input/output checks before interpreting performance.","required_additional_runs":planned.unwrap_or(0),"completion":"Provide a comparison evidence artifact and run prof verify.","stop_if":"output_mismatch"},"budget":{"max_runs":max_runs,"reserved":0,"used":0},"budget_sufficient":planned.map(|n|max_runs>=n),"budget_shortfall":planned.map(|n|n.saturating_sub(max_runs))}),
    )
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
    } else {
        missing.push("pre_measurement_policy".to_owned());
    }
    if prepared && c["plan_id"] != h["handoff_id"] {
        mismatches.push("plan_id does not match frozen handoff".to_owned());
    }
    let definition = if prepared {
        &policy["metric_definition"]
    } else {
        &c["metric_definition"]
    };
    if prepared && c["metric_definition"] != policy["metric_definition"] {
        mismatches.push("metric_definition differs from frozen policy".to_owned());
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
            if selected.iter().any(|r| r["id"] == row["id"]) {
                mismatches.push(format!(
                    "pairs.{index}.{side}: exploratory ID reused as confirmation"
                ));
            }
            if prepared && row["plan_id"] != h["handoff_id"] {
                mismatches.push(format!(
                    "pairs.{index}.{side}: missing or incorrect plan_id"
                ));
            }
            if prepared && row["metric_definition"] != policy["metric_definition"] {
                mismatches.push(format!("pairs.{index}.{side}: metric definition mismatch"));
            }
            if row["project"].as_str().is_none_or(str::is_empty) {
                missing.push(format!("pairs.{index}.{side}.project"));
            }
            if row["id"].as_str().is_none_or(str::is_empty) {
                missing.push(format!("pairs.{index}.{side}.id"));
            }
            if !seen.insert(row["id"].to_string()) {
                mismatches.push(format!("pairs.{index}.{side}: repeated measurement ID"));
            }
            if !successful(run) {
                missing.push(format!("pairs.{index}.{side}.succeeded"));
            }
            if !complete_context(run) {
                missing.push(format!("pairs.{index}.{side}.context"));
            }
            if run.get("context") != expected["run"].get("context")
                || !filter::equal(&run["args"], &expected["run"]["args"])
                || row.get("project") != expected.get("project")
            {
                mismatches.push(format!(
                    "pairs.{index}.{side}: differs from fixed side conditions"
                ));
            }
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
                let gain = if d == "lower" {
                    1.0 - candidate / base
                } else {
                    candidate / base - 1.0
                };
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
    let output = json!({"schema":1,"kind":"verification","comparison_id":format!("C{}",digest(&c)),"handoff_id":h["handoff_id"],"verdict":verdict,"missing":missing,"mismatches":mismatches,"pair_count":pairs.len(),"observed_relative_improvements":gains,"median_interval":interval.map(|(lo,hi,coverage)|json!({"lower":lo,"upper":hi,"coverage_at_least":coverage,"method":"exact_binomial_order_statistics"})),"minimum_improvement":threshold,"adopted":false,"reason":"Verdict is conditional on authentic independent confirmation records collected under the saved policy. Candidate is evidence for review, not automatic adoption."});
    Ok(output)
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
        if coverage + 1e-14 >= confidence {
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
