use crate::{
    agent::StrictJson,
    model::{Scalar, valid_arguments},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::{error::Error, fs::File, io::Read, path::PathBuf};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const MAX_BYTES: u64 = 128 * 1024;
const CONTEXT: [&str; 5] = [
    "target",
    "source_id",
    "input_id",
    "environment_id",
    "measurement_id",
];

#[derive(Debug, Default, PartialEq, clap::Args)]
pub(crate) struct Options {
    /// Opt-in JSON args and comparison context; place before run or the script.
    #[arg(long, value_name = "PATH")]
    metadata: Option<PathBuf>,
}

impl Options {
    pub(crate) fn load(&self) -> Result<Option<Value>> {
        let Some(path) = &self.metadata else {
            return Ok(None);
        };
        let mut bytes = Vec::new();
        File::open(path)?
            .take(MAX_BYTES + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err("metadata exceeds 128 KiB".into());
        }
        let parsed = serde_json::from_slice::<StrictJson>(&bytes)
            .map_err(|_| "metadata must be valid JSON without duplicate keys")?
            .0;
        validate(parsed).map(Some)
    }
}

fn valid_args(args: &Value) -> bool {
    BTreeMap::<String, Scalar>::deserialize(args).is_ok_and(|args| {
        valid_arguments(&args)
            && args
                .keys()
                .all(|key| key.starts_with(|c: char| c.is_ascii_alphabetic()))
    })
}

pub(crate) fn validate(mut value: Value) -> Result<Value> {
    let object = value.as_object_mut().ok_or("metadata must be an object")?;
    if object.is_empty()
        || object
            .keys()
            .any(|k| !matches!(k.as_str(), "args" | "context"))
    {
        return Err("metadata supports only args and context fields".into());
    }
    if let Some(context) = object.get("context") {
        let context = context
            .as_object()
            .ok_or("metadata context must be an object")?;
        if context.is_empty()
            || context.iter().any(|(key, value)| {
                !CONTEXT.contains(&key.as_str())
                    || !value
                        .as_str()
                        .is_some_and(|s| crate::model::text(s, 1024) && s.trim() == s)
            })
        {
            return Err("metadata context requires canonical nonempty strings (at most 1024 bytes) for target, source_id, input_id, environment_id or measurement_id".into());
        }
    }
    let args = object.entry("args").or_insert_with(|| json!({}));
    if !valid_args(args) {
        return Err("metadata args must contain at most 64 public Run scalar arguments with ASCII identifier names; null, arrays, objects and out-of-range numbers are not supported".into());
    }
    Ok(value)
}

pub(crate) fn apply(record: &mut Value, metadata: &Value) -> Result<()> {
    // The Python runner seeds these before the workload; argument() enforces
    // collisions and the combined argument limit at the point of registration.
    if !valid_args(&record["args"]) {
        return Err("captured arguments exceed the public Run limits".into());
    }
    if let Some(context) = metadata.get("context") {
        record["context"] = context.clone();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_exact_scalar_types_and_canonical_context() {
        let value = json!({"args":{"flag":false,"text":"false","tiny":0.00001,"count":3},"context":{"target":"evaluate batch","input_id":"fixture-1"}});
        assert_eq!(validate(value.clone()).unwrap(), value);
    }

    #[test]
    fn rejects_unsupported_fields_types_and_limits() {
        for value in [
            json!({"argv":[]}),
            json!({"args":null}),
            json!({"args":{"x":null}}),
            json!({"args":{"x":[]}}),
            json!({"args":{"x":{}}}),
            json!({"args":{"x":9007199254740992_u64}}),
            json!({"args":{"x":"x".repeat(1025)}}),
            json!({"args":{"--x":1}}),
            json!({"args":{"constructor":1}}),
            json!({"context":null}),
            json!({"context":{"project":"private"}}),
            json!({"context":{"target":false}}),
            json!({"context":{"target":"  "}}),
            json!({"context":{"target":" padded"}}),
            json!({"context":{"target":"a\nb"}}),
        ] {
            assert!(validate(value.clone()).is_err(), "{value}");
        }
        let args: serde_json::Map<String, Value> =
            (0..65).map(|i| (format!("arg{i}"), json!(i))).collect();
        assert!(validate(json!({"args":args})).is_err());
    }

    #[test]
    fn rejects_duplicate_keys_and_large_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("metadata.json");
        let options = Options {
            metadata: Some(path.clone()),
        };
        for text in [
            r#"{"args":{"x":1,"x":2}}"#,
            r#"{"args":{},"args":{}}"#,
            r#"{"context":{"target":"a","target":"b"}}"#,
        ] {
            std::fs::write(&path, text).unwrap();
            assert!(
                options
                    .load()
                    .unwrap_err()
                    .to_string()
                    .contains("duplicate keys")
            );
        }
        std::fs::write(path, vec![b' '; MAX_BYTES as usize + 1]).unwrap();
        assert!(options.load().unwrap_err().to_string().contains("128 KiB"));
    }
}
