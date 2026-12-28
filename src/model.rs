use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(untagged)]
pub enum Scalar {
    String(String),
    Bool(bool),
    Number(serde_json::Number),
}

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Run<P = serde_json::Value> {
    pub name: String,
    pub args: BTreeMap<String, Scalar>,
    pub metrics: BTreeMap<String, serde_json::Number>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<BTreeMap<String, String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<P>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub evidence: Option<serde_json::Value>,
}

/// Keep server rows intact until the caller has read the project and run IDs.
pub(crate) fn run_entries(
    value: serde_json::Value,
) -> Result<Vec<serde_json::Value>, &'static str> {
    use serde_json::Value;
    match value {
        Value::Array(rows) => Ok(rows),
        Value::Object(mut object) if object.contains_key("ok") => {
            if object.len() == 3
                && object.get("schema").and_then(Value::as_u64) == Some(1)
                && object.get("ok") == Some(&Value::Bool(true))
                && let Some(Value::Array(rows)) = object.remove("data")
            {
                return Ok(rows);
            }
            Err("expected a successful schema 1 run export with an array in data")
        }
        Value::Object(mut object) if object.contains_key("runs") => {
            if object.contains_key("next_after") || object.contains_key("name") {
                return Err("expected a complete run export, not a summary page or ambiguous run");
            }
            match object.remove("runs") {
                Some(Value::Array(rows)) => Ok(rows),
                _ => Err("runs must be an array"),
            }
        }
        row => Ok(vec![row]),
    }
}

pub(crate) fn text(s: &str, limit: usize) -> bool {
    !s.trim().is_empty() && s.len() <= limit && !s.chars().any(char::is_control)
}
fn key(s: &str) -> bool {
    text(s, 96)
        && s.trim_start_matches("--")
            .starts_with(|c: char| c.is_ascii_alphabetic())
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "_.-/".contains(c))
        && !matches!(
            s,
            "constructor" | "prototype" | "toString" | "valueOf" | "hasOwnProperty"
        )
}

// Browser clients use binary64. Never silently round integer IDs during a share.
fn displayable(number: &serde_json::Number) -> bool {
    number
        .as_f64()
        .is_some_and(|v| v.abs() <= 9_007_199_254_740_991.0)
}

pub(crate) fn valid_arguments(args: &BTreeMap<String, Scalar>) -> bool {
    args.len() <= 64
        && args.keys().all(|k| key(k))
        && args.values().all(|v| match v {
            Scalar::String(s) => s.len() <= 1024 && !s.chars().any(char::is_control),
            Scalar::Number(n) => displayable(n),
            Scalar::Bool(_) => true,
        })
}

impl Run {
    pub fn valid(&self) -> bool {
        self.valid_with_limit(4_194_304)
    }
    pub fn valid_with_limit(&self, profile_limit: usize) -> bool {
        text(&self.name, 128)
            && [(&self.profile, profile_limit), (&self.evidence, 4_194_304)]
                .into_iter()
                .all(|(v, limit)| {
                    v.as_ref()
                        .is_none_or(|v| v.is_object() && v.to_string().len() <= limit)
                })
            && valid_arguments(&self.args)
            && self.metrics.len() <= 64
            && !self.metrics.is_empty()
            && self.metrics.keys().all(|k| key(k))
            && self.metrics.values().all(displayable)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Batch {
    pub project: String,
    pub group: String,
    pub runs: Vec<Run>,
}
impl Batch {
    pub fn valid_with_limit(&self, profile_limit: usize) -> bool {
        text(&self.project, 100)
            && text(&self.group, 100)
            && (1..=100).contains(&self.runs.len())
            && self
                .runs
                .iter()
                .all(|run| run.valid_with_limit(profile_limit))
    }
}
#[derive(Serialize)]
pub struct SavedRun {
    pub id: i64,
    pub project: String,
    pub group: String,
    pub run: Run,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShareRequest {
    pub title: String,
    pub ttl_hours: u32,
    #[serde(default)]
    pub run_ids: Vec<i64>,
    #[serde(default)]
    pub runs: Vec<Run>,
    pub metrics: BTreeSet<String>,
    #[serde(default)]
    pub args: BTreeSet<String>,
    #[serde(default)]
    pub include_names: bool,
}

// Public payloads deliberately have no access to input metadata, source, or the workspace.
#[derive(Serialize, Deserialize)]
pub struct PublicRun {
    pub name: String,
    pub args: BTreeMap<String, Scalar>,
    pub metrics: BTreeMap<String, serde_json::Number>,
}
#[derive(Serialize, Deserialize)]
pub struct Snapshot {
    pub schema: u8,
    pub title: String,
    pub runs: Vec<PublicRun>,
}
impl ShareRequest {
    pub fn valid(&self) -> bool {
        text(&self.title, 160)
            && (1..=720).contains(&self.ttl_hours)
            && (self.runs.is_empty() != self.run_ids.is_empty())
            && (1..=32).contains(&(self.run_ids.len() + self.runs.len()))
            && self.runs.iter().all(Run::valid)
            && self.run_ids.iter().collect::<BTreeSet<_>>().len() == self.run_ids.len()
            && !self.metrics.is_empty()
    }

    pub fn project(&self, selected: Vec<Run>) -> Option<Snapshot> {
        if self
            .args
            .iter()
            .any(|key| !selected.iter().any(|r| r.args.contains_key(key)))
            || self
                .metrics
                .iter()
                .any(|key| !selected.iter().any(|r| r.metrics.contains_key(key)))
        {
            return None;
        }
        let mut runs = Vec::new();
        for (i, record) in selected.into_iter().enumerate() {
            let Run {
                name,
                mut args,
                mut metrics,
                ..
            } = record;
            args.retain(|k, _| self.args.contains(k));
            metrics.retain(|k, _| self.metrics.contains(k));
            if metrics.is_empty() {
                return None;
            }
            runs.push(PublicRun {
                name: if self.include_names {
                    name
                } else {
                    format!("Run {}", i + 1)
                },
                args,
                metrics,
            });
        }
        Some(Snapshot {
            schema: 1,
            title: self.title.clone(),
            runs,
        })
    }
}
