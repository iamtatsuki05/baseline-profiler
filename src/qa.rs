use clap::Subcommand;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{error::Error, fs, path::PathBuf};

#[derive(Subcommand)]
pub enum QaCommand {
    /// Re-rank the recorded per-window winners without running the model.
    Replay {
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        run: String,
        #[arg(long)]
        example: String,
        #[arg(long)]
        prefix: usize,
        #[arg(long)]
        json: bool,
        /// Also print the answer text. Default output contains offsets only.
        #[arg(long)]
        text: bool,
    },
}
#[derive(Deserialize)]
struct Example {
    id: String,
    context: String,
    gold: Vec<[usize; 2]>,
    windows: Vec<Window>,
}
#[derive(Deserialize)]
struct Window {
    start: usize,
    end: usize,
    answer_start: usize,
    answer_end: usize,
    score: f64,
}

fn replay(ex: Example, k: usize, text: bool) -> Result<Value, Box<dyn Error>> {
    let prefix = ex
        .windows
        .get(..k)
        .filter(|v| !v.is_empty())
        .ok_or("prefix must be between 1 and the recorded window count")?;
    let len = ex.context.chars().count();
    if ex.gold.iter().any(|[a, b]| a >= b || *b > len)
        || prefix.iter().any(|w| {
            w.start > w.answer_start
                || w.answer_start >= w.answer_end
                || w.answer_end > w.end
                || w.end > len
        })
    {
        return Err("invalid Unicode span".into());
    }
    let mut best = 0;
    for (i, w) in prefix.iter().enumerate() {
        if w.score > prefix[best].score {
            best = i
        }
    }
    let w = &prefix[best];
    let covered = ex
        .gold
        .iter()
        .any(|[a, b]| prefix.iter().any(|s| s.start <= *a && s.end >= *b));
    let mut out = json!({"schema":1,"mode":"recorded_candidates","example":ex.id,"prefix":k,"winner":best+1,"span":[w.answer_start,w.answer_end],"annotation_covered":covered});
    if text {
        out["answer"] = ex
            .context
            .chars()
            .skip(w.answer_start)
            .take(w.answer_end - w.answer_start)
            .collect::<String>()
            .into()
    }
    Ok(out)
}
pub fn run(action: QaCommand) -> Result<(), Box<dyn Error>> {
    let QaCommand::Replay {
        input,
        run,
        example,
        prefix,
        json,
        text,
    } = action;
    let data: Value = serde_json::from_slice(&fs::read(input)?)?;
    let items = data
        .as_array()
        .map_or(std::slice::from_ref(&data), Vec::as_slice);
    let mut matches = items
        .iter()
        .map(|v| v.get("run").unwrap_or(v))
        .filter(|v| v["name"] == run);
    let selected = matches.next().ok_or("run not found")?;
    if matches.next().is_some() {
        return Err("ambiguous run".into());
    }
    let profile = &selected["profile"];
    if profile["schema"] != 1 {
        return Err("unsupported profile".into());
    }
    let mut examples = profile["qa"]["examples"]
        .as_array()
        .ok_or("no recorded QA examples")?
        .iter()
        .filter(|e| e["id"] == example);
    let ex = examples.next().ok_or("question not found")?;
    if examples.next().is_some() {
        return Err("ambiguous question".into());
    }
    let mut output = replay(serde_json::from_value(ex.clone())?, prefix, text)?;
    output["run"] = run.into();
    if json {
        println!("{output}")
    } else {
        println!("{}", serde_json::to_string_pretty(&output)?)
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_demo_prefixes_match_independent_sorted_reference() {
        let data: Value = serde_json::from_str(include_str!("../research/qa/demo.json")).unwrap();
        let mut checked = 0;
        for run in data.as_array().unwrap() {
            for row in run["profile"]["qa"]["examples"].as_array().unwrap() {
                let windows = row["windows"].as_array().unwrap();
                for k in 1..=windows.len() {
                    let mut candidates = windows[..k].to_vec();
                    candidates.sort_by(|a, b| {
                        b["score"]
                            .as_f64()
                            .unwrap()
                            .total_cmp(&a["score"].as_f64().unwrap())
                    });
                    let result =
                        replay(serde_json::from_value(row.clone()).unwrap(), k, false).unwrap();
                    assert_eq!(
                        result["span"],
                        json!([candidates[0]["answer_start"], candidates[0]["answer_end"]])
                    );
                    assert!(result.get("answer").is_none());
                    checked += 1
                }
            }
        }
        assert_eq!(checked, 12);
    }
    #[test]
    fn unicode_tie_and_invalid_prefix() {
        let sample = || Example {
            id: "test".into(),
            context: "漢😀字".into(),
            gold: vec![[2, 3]],
            windows: (1..3)
                .map(|i| Window {
                    start: i,
                    end: i + 1,
                    answer_start: i,
                    answer_end: i + 1,
                    score: 1.0,
                })
                .collect(),
        };
        assert!(replay(sample(), 0, false).is_err());
        assert!(replay(sample(), 3, false).is_err());
        assert_eq!(replay(sample(), 2, true).unwrap()["answer"], "😀");
    }
}
