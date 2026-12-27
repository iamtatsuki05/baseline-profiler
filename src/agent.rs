//! Local, deterministic comparison and investigation commands.
mod filter;
mod workflow;

use clap::{Args, Subcommand};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    error::Error,
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
pub type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Subcommand)]
pub enum AgentCommand {
    /// Compare recorded runs without claiming an improvement was validated.
    Compare(CompareArgs),
    /// Create or inspect a local investigation artifact.
    Handoff {
        #[command(subcommand)]
        command: HandoffCommand,
    },
    /// Recommend one evidence-gathering step without executing it.
    Next {
        #[arg(long)]
        handoff: PathBuf,
        #[arg(long, default_value_t = 0)]
        max_runs: usize,
        #[arg(long)]
        json: bool,
    },
    /// Check fixed paired measurements against a handoff and local evidence.
    Verify {
        #[arg(long)]
        handoff: PathBuf,
        #[arg(long)]
        comparison: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Enumerate a typed parameter grid; never launch a job.
    Plan {
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        base: String,
        #[arg(long)]
        grid: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Show parameter and metric differences in selected run order.
    Diff {
        #[arg(long)]
        input: PathBuf,
        #[arg(long, value_delimiter = ',')]
        runs: Vec<String>,
        #[arg(long)]
        json: bool,
    },
    /// Read a durable JSONL event log from a cursor; optionally follow appends.
    Watch {
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        after: Option<String>,
        #[arg(long)]
        follow: bool,
        #[arg(long)]
        jsonl: bool,
    },
}
#[derive(Args)]
pub struct CompareArgs {
    #[arg(long)]
    pub input: PathBuf,
    #[arg(long)]
    pub x: String,
    #[arg(long)]
    pub y: String,
    #[arg(long)]
    pub color: Option<String>,
    #[arg(long = "where")]
    pub expression: Option<String>,
    #[arg(long, value_delimiter = ',')]
    pub runs: Vec<String>,
    #[arg(long)]
    pub json: bool,
}
#[derive(Subcommand)]
pub enum HandoffCommand {
    Create {
        #[arg(long)]
        input: PathBuf,
        #[arg(long, value_delimiter = ',', required = true)]
        runs: Vec<String>,
        #[arg(long)]
        metric: String,
        #[arg(long)]
        output: PathBuf,
        /// Freeze confirmation rules before collecting new paired measurements.
        #[arg(long)]
        policy: Option<PathBuf>,
        #[arg(long)]
        json: bool,
    },
    Show {
        file: PathBuf,
        #[arg(long)]
        json: bool,
    },
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Record {
    pub id: String,
    pub project: Option<String>,
    pub run: Value,
}
pub fn digest(value: &Value) -> String {
    let bytes = serde_json::to_vec(value).expect("JSON values serialize");
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
pub fn read_json(path: &Path) -> Result<Value> {
    let mut text = String::new();
    if path == Path::new("-") {
        io::stdin().read_to_string(&mut text)?;
    } else {
        text = fs::read_to_string(path)?;
    }
    Ok(serde_json::from_str::<StrictJson>(&text)?.0)
}
fn scalar(v: &Value) -> bool {
    v.is_string()
        || v.is_boolean()
        || v.as_f64()
            .is_some_and(|n| n.is_finite() && n.abs() <= 9_007_199_254_740_991.0)
}
fn record_id(value: &Value) -> Option<String> {
    match value {
        Value::String(id) if !id.is_empty() => Some(id.clone()),
        Value::Number(id) => Some(id.to_string()),
        _ => None,
    }
}

pub fn records(value: Value) -> Result<Vec<Record>> {
    let entries = crate::model::run_entries(value)?;
    let mut ids = BTreeSet::new();
    let mut result = Vec::new();
    for mut entry in entries {
        let wrapped = entry.get("run").is_some();
        let project = entry
            .get("project")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let run = if wrapped {
            entry["run"].take()
        } else {
            entry.take()
        };
        if run["name"].as_str().is_none_or(|s| s.trim().is_empty()) {
            return Err("invalid_run: name must be nonempty".into());
        }
        let args = run["args"]
            .as_object()
            .ok_or("invalid_run: args must be an object")?;
        let metrics = run["metrics"]
            .as_object()
            .ok_or("invalid_run: metrics must be an object")?;
        if !args.values().all(scalar)
            || !metrics.values().all(|v| {
                v.as_f64()
                    .is_some_and(|n| n.is_finite() && n.abs() <= 9_007_199_254_740_991.0)
            })
        {
            return Err("invalid_run: args must be scalars and metrics finite numbers".into());
        }
        let id = if wrapped {
            record_id(&entry["id"]).ok_or("invalid_run: server row requires id")?
        } else {
            format!("R{}", digest(&run))
        };
        if !ids.insert(id.clone()) {
            return Err(format!("duplicate_run_id: {id}").into());
        }
        result.push(Record { id, project, run });
    }
    Ok(result)
}
pub fn load(path: &Path) -> Result<Vec<Record>> {
    records(read_json(path)?)
}
pub fn select<'a>(rows: &'a [Record], ids: &[String]) -> Result<Vec<&'a Record>> {
    if ids.is_empty() {
        return Ok(rows.iter().collect());
    }
    if ids.iter().collect::<BTreeSet<_>>().len() != ids.len() {
        return Err("duplicate_selection".into());
    }
    ids.iter()
        .map(|id| {
            rows.iter()
                .find(|r| &r.id == id)
                .ok_or_else(|| format!("unknown_run: {id}").into())
        })
        .collect()
}
pub fn field<'a>(row: &'a Record, key: &str) -> Option<&'a Value> {
    let (namespace, name) = key.split_once('.')?;
    match namespace {
        "args" | "metrics" => row.run.get(namespace)?.get(name),
        _ => None,
    }
}
pub fn emit(v: &Value) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(v)?);
    Ok(())
}
pub fn save_new(path: &Path, value: &Value) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(value)?;
    if path.exists() {
        if read_json(path)? == *value {
            return Ok(());
        }
        return Err("artifact_conflict: output already exists with different content".into());
    }
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    Ok(())
}
pub fn run(command: AgentCommand) -> Result<()> {
    let outcome = (|| -> Result<()> {
        match command {
            AgentCommand::Compare(a) => compare(a).and_then(|v| emit(&v)),
            AgentCommand::Handoff { command } => workflow::handoff(command),
            AgentCommand::Next {
                handoff, max_runs, ..
            } => workflow::next(&handoff, max_runs).and_then(|v| emit(&v)),
            AgentCommand::Verify {
                handoff,
                comparison,
                ..
            } => workflow::verify(&handoff, &comparison).and_then(|v| emit(&v)),
            AgentCommand::Plan {
                input, base, grid, ..
            } => plan(&load(&input)?, &base, read_json(&grid)?).and_then(|v| emit(&v)),
            AgentCommand::Diff { input, runs, .. } => {
                diff(&load(&input)?, &runs).and_then(|v| emit(&v))
            }
            AgentCommand::Watch {
                input,
                after,
                follow,
                ..
            } => workflow::watch(&input, after.as_deref(), follow),
        }
    })();
    if let Err(error) = &outcome {
        emit(
            &json!({"schema":1,"error":{"code":"invalid_request","message":error.to_string(),"retryable":false}}),
        )?;
    }
    outcome
}
pub fn compare(a: CompareArgs) -> Result<Value> {
    let rows = load(&a.input)?;
    let x = filter::resolve(&a.x, &rows)?;
    let y = filter::resolve(&a.y, &rows)?;
    if !y.starts_with("metrics.") {
        return Err("invalid_axis: y must be a metric".into());
    }
    let color = a
        .color
        .as_deref()
        .map(|c| filter::resolve(c, &rows))
        .transpose()?;
    let predicates = filter::parse(a.expression.as_deref().unwrap_or(""), &rows)?;
    let mut points = Vec::new();
    let mut excluded = Vec::new();
    for r in select(&rows, &a.runs)? {
        if !filter::matches(r, &predicates)? {
            excluded.push(json!({"id":r.id,"reason":"filter"}));
            continue;
        }
        let (Some(xv), Some(yv)) = (field(r, &x), field(r, &y)) else {
            excluded.push(json!({"id":r.id,"reason":"missing_axis"}));
            continue;
        };
        points.push(json!({
            "id": r.id,
            "name": r.run["name"],
            "x": xv,
            "y": yv,
            "color": color.as_deref().and_then(|c| field(r, c))
        }));
    }
    Ok(json!({
        "schema": 1,
        "verdict": "unverified",
        "reason": "Exploratory points are not confirmation measurements.",
        "x": x,
        "y": y,
        "points": points,
        "excluded": excluded,
        "where": predicates
    }))
}

pub fn diff(rows: &[Record], ids: &[String]) -> Result<Value> {
    if ids.len() < 2 {
        return Err("diff requires at least two run IDs".into());
    }
    let selected = select(rows, ids)?;
    let mut changes = BTreeMap::new();
    for ns in ["args", "metrics", "context"] {
        let keys: BTreeSet<_> = selected
            .iter()
            .filter_map(|r| r.run[ns].as_object())
            .flat_map(|o| o.keys())
            .collect();
        for k in keys {
            let values: Vec<_> = selected.iter().map(|r| r.run[ns].get(k).cloned()).collect();
            if values.windows(2).any(|w| w[0] != w[1]) {
                changes.insert(format!("{ns}.{k}"), values);
            }
        }
    }
    Ok(json!({"schema":1,"runs":ids,"changes":changes}))
}
fn successful(run: &Value) -> bool {
    matches!(run["status"].as_str(), Some("completed" | "succeeded"))
}

pub fn plan(rows: &[Record], base: &str, grid: Value) -> Result<Value> {
    let base = select(rows, &[base.to_owned()])?[0];
    let axes = grid
        .as_object()
        .ok_or("grid must be an object of nonempty scalar arrays")?;
    if axes.is_empty() {
        return Err("grid must contain an axis".into());
    }
    let mut combinations = vec![base.run["args"].clone()];
    for (key, values) in axes {
        let values = values.as_array().ok_or("grid values must be arrays")?;
        let mut unique = Vec::new();
        for v in values {
            if !scalar(v) {
                return Err("grid values must be scalars".into());
            }
            if !unique.iter().any(|u| filter::equal(u, v)) {
                unique.push(v.clone());
            }
        }
        if unique.is_empty() || combinations.len().saturating_mul(unique.len()) > 256 {
            return Err("grid must have 1..256 combinations".into());
        }
        combinations = combinations
            .into_iter()
            .flat_map(|a| {
                unique.iter().map(move |v| {
                    let mut n = a.clone();
                    n[key] = v.clone();
                    n
                })
            })
            .collect();
    }
    let complete = base
        .project
        .as_deref()
        .is_some_and(|p| !p.trim().is_empty())
        && workflow::complete_context(&base.run);
    let candidates: Vec<_> = combinations
        .into_iter()
        .map(|args| {
            let mut matching_runs = Vec::new();
            let mut succeeded = false;
            for row in rows {
                if row.project == base.project
                    && filter::equal(&row.run["args"], &args)
                    && row.run.get("context") == base.run.get("context")
                {
                    matching_runs.push(&row.id);
                    succeeded |= complete && successful(&row.run);
                }
            }
            let status = if succeeded {
                "succeeded"
            } else if matching_runs.is_empty() {
                "unrun"
            } else {
                "retry_or_unresolved"
            };
            json!({"args": args, "status": status, "matching_runs": matching_runs})
        })
        .collect();
    Ok(json!({
        "schema": 1,
        "base": base.id,
        "count": candidates.len(),
        "candidates": candidates,
        "execution": "not_started",
        "context_complete": complete
    }))
}

pub(crate) struct StrictJson(pub(crate) Value);
impl<'de> Deserialize<'de> for StrictJson {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = StrictJson;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("JSON without duplicate object keys")
            }
            fn visit_bool<E: serde::de::Error>(
                self,
                v: bool,
            ) -> std::result::Result<Self::Value, E> {
                Ok(StrictJson(json!(v)))
            }
            fn visit_i64<E: serde::de::Error>(self, v: i64) -> std::result::Result<Self::Value, E> {
                Ok(StrictJson(json!(v)))
            }
            fn visit_u64<E: serde::de::Error>(self, v: u64) -> std::result::Result<Self::Value, E> {
                Ok(StrictJson(json!(v)))
            }
            fn visit_f64<E: serde::de::Error>(self, v: f64) -> std::result::Result<Self::Value, E> {
                serde_json::Number::from_f64(v)
                    .map(|n| StrictJson(Value::Number(n)))
                    .ok_or_else(|| E::custom("nonfinite number"))
            }
            fn visit_str<E: serde::de::Error>(
                self,
                v: &str,
            ) -> std::result::Result<Self::Value, E> {
                Ok(StrictJson(json!(v)))
            }
            fn visit_string<E: serde::de::Error>(
                self,
                v: String,
            ) -> std::result::Result<Self::Value, E> {
                Ok(StrictJson(json!(v)))
            }
            fn visit_unit<E: serde::de::Error>(self) -> std::result::Result<Self::Value, E> {
                Ok(StrictJson(Value::Null))
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                let mut out = Vec::new();
                while let Some(v) = seq.next_element::<StrictJson>()? {
                    out.push(v.0);
                }
                Ok(StrictJson(Value::Array(out)))
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                let mut out = serde_json::Map::new();
                while let Some(key) = map.next_key::<String>()? {
                    if out.contains_key(&key) {
                        return Err(serde::de::Error::custom(format!("duplicate key: {key}")));
                    }
                    out.insert(key, map.next_value::<StrictJson>()?.0);
                }
                Ok(StrictJson(Value::Object(out)))
            }
        }
        deserializer.deserialize_any(Visitor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn example() -> Value {
        json!({"name":"a","args":{"workers":4,"quality":90},"metrics":{"elapsed_s":12},"status":"succeeded","context":{"target":"demo","source_id":"v1","input_id":"input1","environment_id":"cpu1","measurement_id":"wall1"}})
    }
    #[test]
    fn ids_are_content_stable_and_names_not_identity() {
        let a = records(example()).unwrap();
        let mut b = example();
        b["metrics"]["elapsed_s"] = json!(10);
        let b = records(b).unwrap();
        assert_ne!(a[0].id, b[0].id);
        assert_eq!(a[0].id, records(example()).unwrap()[0].id);
    }
    #[test]
    fn selection_is_ordered_and_rejects_unknown() {
        let rows=records(json!([{"id":1,"project":"demo","run":example()},{"id":2,"project":"demo","run":example()}])).unwrap();
        let ids = vec!["2".into(), "1".into()];
        assert_eq!(select(&rows, &ids).unwrap()[0].id, "2");
        assert!(select(&rows, &["missing".into()]).is_err());
    }
    #[test]
    fn grid_deduplicates_numbers_and_preserves_types() {
        let rows = records(example()).unwrap();
        let p = plan(&rows, &rows[0].id, json!({"workers":[4,4.0,"4",8]})).unwrap();
        assert_eq!(p["count"], 3);
        assert_eq!(p["candidates"][0]["args"]["quality"], 90);
        assert_eq!(p["candidates"][1]["args"]["workers"], "4");
    }
    #[test]
    fn grid_cap_before_materialization() {
        let rows = records(example()).unwrap();
        let axis: Vec<_> = (0..17).collect();
        assert!(plan(&rows, &rows[0].id, json!({"a":axis,"b":axis})).is_err());
    }
    #[test]
    fn compare_excludes_missing_without_zero_fill() {
        let temp = tempfile::tempdir().unwrap();
        let p = temp.path().join("runs.json");
        fs::write(
            &p,
            serde_json::to_vec(
                &json!([example(),{"name":"missing","args":{"workers":8},"metrics":{"other":1}}]),
            )
            .unwrap(),
        )
        .unwrap();
        let result = compare(CompareArgs {
            input: p,
            x: "args.workers".into(),
            y: "metrics.elapsed_s".into(),
            color: None,
            expression: None,
            runs: vec![],
            json: true,
        })
        .unwrap();
        assert_eq!(result["points"].as_array().unwrap().len(), 1);
        assert_eq!(result["excluded"][0]["reason"], "missing_axis");
        assert_eq!(result["verdict"], "unverified");
    }
}
