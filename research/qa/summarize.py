import collections
import json
import statistics
from pathlib import Path

root = Path(__file__).resolve().parent
raw = json.loads((root / "results.json").read_text())
groups = collections.defaultdict(list)
for r in raw["runs"]:
    groups[(r["dataset"], r["name"])].append(r)
summary = []
for (dataset, name), runs in sorted(groups.items()):
    seconds = [r["metrics"]["seconds"] for r in runs]
    row = dict(
        dataset=dataset,
        condition=name,
        repetitions=len(runs),
        seconds_median=statistics.median(seconds),
        seconds_min=min(seconds),
        seconds_max=max(seconds),
        **{
            k: runs[0]["metrics"][k]
            for k in [
                "questions",
                "windows",
                "actual_tokens",
                "padding_tokens",
                "exact_match",
                "f1",
            ]
        },
        same_input_as_base=all(r["evidence"]["same_input_as_base"] for r in runs),
        changed_predictions=sum(r["evidence"]["changed_predictions"] for r in runs),
        lost_gold_per_repetition=runs[0]["evidence"]["lost_gold"],
        replay_checks=sum(r["evidence"]["prefix_checks"] for r in runs),
        replay_mismatches=sum(r["evidence"]["replay_mismatches"] for r in runs),
        first_actual_vs_replay_mismatches=sum(
            r["evidence"]["first_actual_vs_replay_mismatches"] for r in runs
        ),
    )
    summary.append(row)
(root / "summary.json").write_text(
    json.dumps(dict(environment=raw["environment"], conditions=summary), indent=2)
)
lines = [
    "|Dataset|Condition|n|Windows|Seconds median [min,max]|EM|F1|Lost annotation|",
    "|---|---|---:|---:|---|---:|---:|---:|",
]
for r in summary:
    lines.append(
        f"|{r['dataset']}|{r['condition']}|{r['questions']}|{r['windows']}|{r['seconds_median']:.3f} [{r['seconds_min']:.3f},{r['seconds_max']:.3f}]|{r['exact_match']:.2f}|{r['f1']:.2f}|{r['lost_gold_per_repetition']}|"
    )
(root / "table.md").write_text("\n".join(lines) + "\n")
print("\n".join(lines))
