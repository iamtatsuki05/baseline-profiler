use super::*;
#[derive(Debug, Serialize)]
pub struct Predicate {
    pub field: String,
    pub op: String,
    pub value: Value,
}
pub fn equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len() && a.iter().all(|(k, v)| b.get(k).is_some_and(|w| equal(v, w)))
        }
        _ => a == b,
    }
}
pub fn resolve(key: &str, rows: &[Record]) -> Result<String> {
    let mut keys = BTreeSet::new();
    for row in rows {
        for ns in ["args", "metrics"] {
            if let Some(o) = row.run[ns].as_object() {
                for k in o.keys() {
                    keys.insert(format!("{ns}.{k}"));
                }
            }
        }
    }
    if key.contains('.') && keys.contains(key) {
        return Ok(key.to_owned());
    }
    let found: Vec<_> = keys
        .into_iter()
        .filter(|k| {
            let candidate = if key.contains('.') {
                k.as_str()
            } else {
                k.split_once('.').unwrap().1
            };
            candidate.replace('-', "_") == key.replace('-', "_")
        })
        .collect();
    match found.as_slice() {
        [one] => Ok(one.clone()),
        [] => Err(format!("unknown_field: {key}").into()),
        _ => Err(format!("ambiguous_field: {key}; use exact args.KEY or metrics.KEY").into()),
    }
}
fn tokens(text: &str) -> Result<Vec<String>> {
    let mut result = Vec::new();
    let mut token = String::new();
    let mut quoted = false;
    let mut escape = false;
    for c in text.chars() {
        if escape {
            token.push(c);
            escape = false;
            continue;
        }
        if quoted && c == '\\' {
            token.push(c);
            escape = true;
            continue;
        }
        if c == '"' {
            quoted = !quoted;
            token.push(c);
        } else if c.is_whitespace() && !quoted {
            if !token.is_empty() {
                result.push(std::mem::take(&mut token));
            }
        } else {
            token.push(c);
        }
    }
    if quoted || escape {
        return Err("filter_syntax: unterminated JSON string".into());
    }
    if !token.is_empty() {
        result.push(token);
    }
    Ok(result)
}
pub fn parse(text: &str, rows: &[Record]) -> Result<Vec<Predicate>> {
    let parts = tokens(text)?;
    let mut i = 0;
    let mut result = Vec::new();
    while i < parts.len() {
        let token = &parts[i];
        let (key, op, value) = if token.starts_with("--") && !token.contains(['=', '<', '>', '!']) {
            i += 1;
            (
                format!("args.{}", token.trim_start_matches("--")),
                "=",
                parts
                    .get(i)
                    .ok_or("filter_syntax: flag missing value")?
                    .as_str(),
            )
        } else {
            let start = token
                .find(['=', '!', '<', '>'])
                .ok_or("filter_syntax: expected key operator JSON-value")?;
            let rest = &token[start..];
            let len = if rest.starts_with("<=") || rest.starts_with(">=") || rest.starts_with("!=")
            {
                2
            } else {
                1
            };
            (token[..start].to_owned(), &rest[..len], &rest[len..])
        };
        if !["=", "!=", "<", "<=", ">", ">="].contains(&op) {
            return Err("filter_syntax: unsupported operator".into());
        }
        let value: Value =
            serde_json::from_str(value).map_err(|e| format!("filter_syntax: {e}"))?;
        if !scalar(&value) {
            return Err("filter_syntax: value must be a JSON scalar".into());
        }
        if !["=", "!="].contains(&op) && !value.is_number() {
            return Err("filter_type: ordering requires numbers".into());
        }
        result.push(Predicate {
            field: resolve(&key, rows)?,
            op: op.to_owned(),
            value,
        });
        i += 1;
    }
    Ok(result)
}
pub fn matches(row: &Record, predicates: &[Predicate]) -> Result<bool> {
    for p in predicates {
        let Some(v) = field(row, &p.field) else {
            return Ok(false);
        };
        let same_type = (v.is_number() && p.value.is_number())
            || (v.is_string() && p.value.is_string())
            || (v.is_boolean() && p.value.is_boolean());
        if !same_type {
            if !["=", "!="].contains(&p.op.as_str()) {
                return Err(format!(
                    "filter_type: {} does not have the numeric type required by ordering",
                    p.field
                )
                .into());
            }
            return Ok(false);
        }
        let matched = match p.op.as_str() {
            "=" => equal(v, &p.value),
            "!=" => !equal(v, &p.value),
            op => {
                let (Some(a), Some(b)) = (v.as_f64(), p.value.as_f64()) else {
                    return Err(format!("filter_type: {} is not numeric", p.field).into());
                };
                match op {
                    "<" => a < b,
                    "<=" => a <= b,
                    ">" => a > b,
                    ">=" => a >= b,
                    _ => unreachable!(),
                }
            }
        };
        if !matched {
            return Ok(false);
        }
    }
    Ok(true)
}
#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Vec<Record> {
        records(json!([
        {"name":"a","args":{"chunk":32,"label":"pool test","pool_size":4,"lr":0.0003},"metrics":{"ms":10}},
        {"name":"b","args":{"chunk":"32","label":"other","pool_size":8},"metrics":{"ms":5}}
    ])).unwrap()
    }
    #[test]
    fn typed_filters_and_alias() {
        let rows = fixture();
        for expr in [
            "args.chunk=32",
            "args.label=\"pool test\"",
            "--pool-size 4",
            "args.lr=3e-4",
        ] {
            let p = parse(expr, &rows).unwrap();
            assert!(matches(&rows[0], &p).unwrap());
            assert!(!matches(&rows[1], &p).unwrap());
        }
    }
    #[test]
    fn bad_syntax_and_missing() {
        let rows = fixture();
        assert!(parse("ms<\"fast\"", &rows).is_err());
        assert!(parse("chunk=raw", &rows).is_err());
        let p = parse("lr!=1", &rows).unwrap();
        assert!(!matches(&rows[1], &p).unwrap());
    }
    #[test]
    fn ambiguous_namespace() {
        let rows = records(json!({"name":"x","args":{"ms":3},"metrics":{"ms":1}})).unwrap();
        assert!(parse("ms<2", &rows).is_err());
        assert!(parse("metrics.ms<2", &rows).is_ok());
    }
}
