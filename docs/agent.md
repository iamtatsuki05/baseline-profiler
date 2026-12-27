# Local comparison and agent workflow

Comparison, planning, handoff, verification and replay operate on local files. They return JSON without launching jobs, reserving budget or sending notifications.

Use [comparison and filters](#compare-and-filter) to explore results, [a configuration grid](#clone-a-configuration-grid) to find unrun settings, and [handoff and verification](#handoff-next-and-verify) to evaluate fixed confirmation pairs.

## Compare and filter

Start with the bundled batch records. This command needs no server.

```sh
prof compare --input examples/image-batch.json \
  --x args.workers --y metrics.elapsed_s \
  --where 'args.quality=80' --json
```

The result contains five points. Use their `id` values for `prof diff`.

### Compare two captures

A local file can hold one run or a JSON array. To keep server IDs and project membership, start a [workspace](quickstart.md#start-a-local-server), [authenticate](cli-server.md#connection-and-output) and [create a project and group](cli-server.md#create-a-destination). Substitute their numeric IDs below. Use a new file for each export.

**Before importing**, check the contents and server address. The commands below send the full recordings, including any captured source, to that server.

```sh
prof import base.json --project 1 --group 1 --json
prof import candidate.json --project 1 --group 1 --json
prof export --project 1 --json > runs.json
```

The following examples assume API runs with `pool_size`, `concurrency`, `p95_ms` and `req_s`. Replace `41,42` with the IDs returned by your server. Keep exports private.

```sh
prof compare --input runs.json \
  --x args.pool_size --y metrics.p95_ms \
  --where 'args.concurrency=64 metrics.p95_ms<100' --json
prof compare --input runs.json \
  --x args.pool_size --y metrics.req_s \
  --where='--pool-size 12' --json
prof diff --input runs.json --runs 41,42 --json
```

### Input and identity

| Input | ID |
| --- | --- |
| Run, array or `runs` wrapper | `R` plus the SHA-256 digest of each run's canonical JSON |
| Complete `prof export --json` or server rows | Original server ID as a string |

Use `--input -` for standard input. A name alone does not identify a run. Changing a plain run changes its ID. Give repeated measurements distinct names or server IDs. Duplicate JSON keys and duplicate IDs are rejected. Numbers must fit the [shared display range](data-format.md#run).

### Filter rules

- Use JSON values. `args.chunk=32` and `args.chunk="32"` select different types. Quoted strings support spaces and JSON escapes.
- Separate conditions with whitespace to require all of them. Use `=` or `!=` for equality and `<`, `<=`, `>` or `>=` for numbers. Missing values never match, including `!=`.
- `--pool-size 12` abbreviates `args.pool_size=12`. Hyphen and underscore aliases must be unambiguous. Qualify names with `args.` or `metrics.` to resolve collisions. Invalid filters, unknown keys and ambiguous keys fail.

### Read the result

- `compare` returns points, excluded IDs with reasons, and `unverified`. It generates no confidence intervals or profile events.
- `--runs` limits the selection and preserves the given order.
- `diff` returns changed arguments, metrics and context. A missing value appears as JSON `null`.

### Record comparison conditions

Capture declared conditions with `prof python --metadata experiment.json app.py`
or `prof cargo --metadata experiment.json run --release`. The shared
[metadata file](capture.md#explicit-experiment-metadata) supplies typed `args`
and `target`, `source_id`, `input_id`, `environment_id`, `measurement_id`
context strings. These commands do not infer provenance or add a project.
For prior-success and confirmation checks, supply project provenance through
the existing server-row input shape as well as complete context.

## Clone a configuration grid

```sh
prof plan --input runs.json --base 41 --grid grid.json --json
```

`grid.json` is an object such as `{"workers":[4,8,12],"quality":[80,90]}`, which requests six combinations. The command preserves base arguments outside the grid and deduplicates numeric equivalents. String, number, and bool types remain distinct. Grids exceeding 256 combinations are rejected before expansion.

Each candidate has one of three states.

| State | Meaning |
| --- | --- |
| `succeeded` | A matching successful record exists. |
| `unrun` | No matching record exists. |
| `retry_or_unresolved` | A matching record exists without confirmed success. |

Only `completed` and `succeeded` count as successful statuses. A match also requires a project, all five context fields and the same typed arguments. Missing project or context prevents a success match.

The command does not generate an executable shell command because a summary record does not establish the original launch method.

## Handoff, next and verify

1. Select the base and candidate runs in that order.
2. Freeze their conditions and confirmation policy with `handoff create`.
3. Check the required run count with `next`.
4. Collect the fixed confirmation pairs separately and save `comparison.json`.
5. Run `verify` against the saved handoff and evidence.

```sh
prof handoff create --input runs.json --runs 41,42 \
  --metric metrics.p95_ms --policy policy.json \
  --output handoff.json --json
prof handoff show handoff.json --json
prof next --handoff handoff.json --max-runs 1 --json
prof verify --handoff handoff.json --comparison comparison.json --json
```

### Freeze the handoff

Handoff snapshots the selected runs and their content digests as an immutable revision 1 artifact. Its ID is stable for the same ordered selection and metric. Repeating creation with identical contents is idempotent. Different content at the same path is rejected.

New files use owner-only permissions on Unix. They can contain raw private args and profiles and are not a public sharing format.

Create the handoff before measuring confirmation pairs. Without `--policy`, the handoff is exploratory and verification remains `unverified`. Save this example as `policy.json` for a confirmation handoff.

```json
{
  "schema": 1,
  "pairs": 20,
  "minimum_improvement": 0.05,
  "confidence": 0.95,
  "interval_method": "exact_binomial_order_statistics",
  "metric_definition": {
    "unit": "ms", "population": "all successful and failed requests",
    "aggregation": "p95", "window": "fixed workload", "direction": "lower"
  }
}
```

Set the policy for your experiment. The handoff content ID includes the selected base and candidate args and contexts, metric definition, pair count, direction, threshold, and interval method. Both source and argument changes remain visible, without implying causal attribution to one change.

Before saving a confirmation handoff, check the selected records.

- Each needs a nonempty project, all five context fields, and a positive finite value for the selected metric.
- Projects, target, input, environment, and measurement conditions must match between sides.
- Arguments and `source_id` may differ.

Invalid selections fail with the affected field. Correct them before collecting measurements. `next` repeats these checks for saved handoffs. Exploratory handoffs without a policy do not require them.

The frozen pair count must permit a finite interval at the requested confidence. For example, 95% confidence requires at least six pairs. Policies with two to five pairs are rejected before collection. The exact maximum coverage for `n` pairs is `1 - 2^(1-n)`.

### Check the run budget

`next` reports the full required run count, with two runs per fixed pair, plus budget sufficiency and shortfall. The example policy requires 40 runs, so `--max-runs 1` reports a shortfall of 39. The command never reserves or consumes budget, changes pair counts, or starts jobs.

### Supply confirmation evidence

`verify` accepts this evidence shape. The empty objects below mark fields you must fill.

```json
{
  "schema": 1,
  "kind": "comparison",
  "handoff_id": "H...",
  "plan_id": "H...",
  "metric_definition": {
    "unit": "ms", "population": "all successful and failed requests",
    "aggregation": "p95", "window": "fixed workload",
    "direction": "lower"
  },
  "pairs": [
    {
      "base": {"id": "confirmation-base-1", "project": "demo", "plan_id": "H...", "metric_definition": {}, "run": {}, "output_digest": "recorded-output-digest"},
      "candidate": {"id": "confirmation-candidate-1", "project": "demo", "plan_id": "H...", "metric_definition": {}, "run": {}, "output_digest": "recorded-output-digest"}
    }
  ]
}
```

Fill the evidence fields before verification.

- Replace each empty `run` with its full measurement Run and each row's `metric_definition` with the frozen definition.
- Supply exactly the planned number of pairs in recorded order.
- Each row needs the handoff ID as `plan_id`, matching fixed args and context, a distinct confirmation ID unused in exploration, and successful completion.
- Both sides need matching output digests, project, target, input, environment, and measurement conditions.

Failed or missing measurements keep verification incomplete. They are not dropped from the denominator.

Confirmation IDs use the same string representation as server-row IDs. For example, numeric `41` and string `"41"` identify the same recording. Only valid, nonempty IDs participate in duplicate and exploratory-ID checks. Missing or invalid IDs leave verification incomplete.

### Interpret verification

`prof verify` reports missing evidence, mismatches, each pair's relative improvement, and a confidence interval for the population median.

- Missing fields are incomplete evidence. Contradictions with frozen conditions remain mismatches even when other fields are missing.
- Arguments retain numeric equivalence. Context and metric definitions use exact JSON value equality.
- Relative improvement is `(base - candidate)/base` when lower is better, or `(candidate - base)/base` when higher is better.

#### Threshold precision

The decision boundary is `base ± base * minimum_improvement`, rounded once to binary64 with a fused multiply-add.

- A changed candidate exactly on the boundary reports improvement equal to the threshold. Both 100 to 95 and 1 to 0.95 count as exactly 5% for a 5% threshold.
- If rounding puts a rate on or across the threshold while the candidate is strictly on one side, the rate becomes the nearest binary64 value on that side of the threshold. For a 50% lower-is-better threshold, 1 to 0.49999999999999994 reports the value immediately above 0.5.
- Unchanged measurements give zero improvement. Missing, nonpositive, or nonfinite measurements have no usable rate. Neither do rates that overflow before or after correction.

The interval and verdict use these reported rates. No tolerance applies to neighboring measurements.

#### Confidence interval and verdict

The interval estimates the population median improvement from independent pairs in the same population. Rates can have a non-normal distribution. The method chooses the narrowest symmetric interval meeting the saved confidence using exact binomial order statistics. Preflight rejects pair counts that cannot give finite bounds.

The verdict depends on evidence completeness, compatibility, and the interval.

| Verdict | Condition |
| --- | --- |
| `candidate` | All checks pass and the lower interval bound is strictly above the threshold. |
| `no_gain` | All checks pass and the upper bound is at or below the threshold. |
| `inconclusive` | All checks pass and the interval crosses the threshold. |
| `unverified` | Required evidence is missing and no supplied conditions conflict. |
| `incomparable` | Supplied conditions conflict or output digests differ. |

`adopted` remains false. The command supplies a review recommendation and never changes code or deployment.

### Verification limits

Save the original handoff before collecting evidence. The CLI refuses to replace it. The content ID detects accidental edits but provides no trusted timestamp. Someone who can rewrite the files and recompute IDs can also change the apparent order of events.

`verify` compares the supplied output digests and measurement definitions. You must validate the outputs and the independence of the pairs separately. Budget and handoff files are local. See [QA replay](web.md#compare-recorded-answers) for an example of checking recorded predictions.

## Durable event replay

```sh
prof watch --input events.jsonl --after E81 --jsonl
prof watch --input events.jsonl --follow --jsonl
```

Each nonempty input line must be an event object with a unique nonempty string `id`. Empty lines are ignored. Output events use the wrapper `{"schema":1,"event":...}`.

The first command emits existing events after the cursor and exits. `--follow` polls for append-only changes every 500 ms. Stop with Ctrl-C. Unknown cursors, removed events, or rewrites fail and require resynchronization.

These commands read an existing local log. They do not create a server event stream.
