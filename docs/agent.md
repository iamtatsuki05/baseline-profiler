# Local comparison and agent workflow

These commands read local JSON and never launch workloads, call a model, reserve budget, publish data, or send notifications. Output is JSON (also when `--json` is omitted). Files containing profiles, source or evidence remain private local artifacts.

## Compare and filter

```sh
prof compare --input runs.json --x args.pool_size --y metrics.p95_ms --where 'args.concurrency=64 metrics.p95_ms<100' --json
prof compare --input runs.json --x args.pool_size --y metrics.req_s --where='--pool-size 12' --json
prof diff --input runs.json --runs 41,42 --json
```

Input accepts one Run, an array of Runs, a `runs` wrapper, a complete `prof export --json` response, or server rows containing `id`, `project`, `group` and `run`. Pass `--input -` to read standard input. Plain Run IDs are `R` followed by the SHA-256 digest of their canonical JSON content. Server IDs are preserved as strings. Duplicate JSON object keys are rejected. Numbers must fit the shared finite binary64 display range (absolute value at most 9,007,199,254,740,991). Duplicate IDs are rejected, including exact duplicate plain Runs; give repeated measurements distinct names or server IDs. Changing a plain Run produces a new ID. A display name is never used as identity.

The filter uses JSON scalar values. `args.chunk=32` and `args.chunk="32"` select different types. Quoted strings can contain spaces and JSON escapes. Conditions separated by whitespace are ANDed. Operators are `=`, `!=`, `<`, `<=`, `>`, `>=`. Ordering requires numbers. Missing values never match, including `!=`. An unqualified key must resolve uniquely across args and metrics. Hyphen/underscore aliases are accepted only when unambiguous; use the exact namespace-qualified key for collisions. `--pool-size 12` is shorthand for `args.pool_size=12`. Invalid syntax and unknown or ambiguous keys fail rather than broaden selection.

Comparison returns points, explicit excluded IDs and reasons, and `unverified`. It does not synthesize confidence intervals or profile events. `--runs` preserves the explicitly supplied order and restricts the input selection. Diff returns changed args, metrics and context values; missing fields are JSON null rather than zero.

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

`grid.json` is an object such as `{"workers":[4,8,12],"quality":[80,90]}`. The command keeps every base argument outside the grid, deduplicates numeric equivalents while preserving string/number/bool types, and rejects more than 256 combinations before expansion. Each candidate is `succeeded`, `unrun`, or `retry_or_unresolved`. Records with capture status `completed` or existing status `succeeded` are successful. Only a successful record with matching project, all five context fields, and typed effective arguments can count as succeeded. Missing project or context never counts as prior success. The command does not generate an executable shell command because a summary record does not establish the original launch method.

## Handoff, next and verify

```sh
prof handoff create --input runs.json --runs 41,42 --metric metrics.p95_ms --policy policy.json --output handoff.json --json
prof handoff show handoff.json --json
prof next --handoff handoff.json --max-runs 1 --json
prof verify --handoff handoff.json --comparison comparison.json --json
```

Handoff snapshots the selected runs and their content digests. Its ID is stable for the same ordered selection and metric. Repeating creation with identical contents is idempotent; different content at the same path is rejected. The artifact is immutable, revision 1; new files use owner-only permissions on Unix. It can contain raw private args and profiles; it is not a public sharing format.

Create the handoff before measuring confirmation pairs. Without `--policy`, handoff is exploratory and verification remains `unverified`. A confirmation policy is:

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

These values are explicit example choices, not universal defaults. The selected base and candidate args and contexts, metric definition, pair count, direction, threshold and interval method become part of the handoff content ID. Both source and argument changes are visible in the two fixed sides; no causal attribution to one change is implied.

Before saving a confirmation handoff, the selected records must have nonempty projects and all five context fields, and positive finite values for the selected metric. Projects, target, input, environment and measurement conditions must match between sides. Arguments and `source_id` may differ. Invalid selections fail with the affected field and must be corrected before collecting measurements. `next` checks these conditions again for previously saved handoffs. Exploratory handoffs without a policy do not require these confirmation prerequisites.

The frozen pair count must permit a finite interval at the requested confidence. For example, 95% confidence requires at least six pairs. Policies with two to five pairs are rejected before collection. The exact maximum coverage for `n` pairs is `1 - 2^(1-n)`.

Next reports the full required run count (two per fixed pair), budget sufficiency and shortfall. It never reserves or consumes budget, changes pair counts, or starts jobs.

Verify accepts this evidence shape:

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

Replace each empty `run` with its full measurement Run and each row's `metric_definition` with the frozen definition. Supply exactly the planned number of pairs in recorded order. Each row must reference the handoff ID as `plan_id`, match the corresponding fixed args and context, have a distinct confirmation ID (not an exploratory ID), and report successful completion. Both sides need matching output digests, the same project, target, input, environment and measurement conditions. Failed or missing measurements keep verification incomplete rather than being dropped from the denominator.

Confirmation IDs use the same string representation as server-row IDs. For example, numeric `41` and string `"41"` identify the same recording. Only valid, nonempty IDs participate in duplicate and exploratory-ID checks. Missing or invalid IDs leave verification incomplete.

Verify reports missing evidence, mismatches, each pair's relative improvement and a confidence interval for the population median. Missing fields are incomplete evidence. Supplied values that contradict the frozen conditions remain mismatches, even if other fields are missing. Arguments retain numeric equivalence, while context and metric definitions use exact JSON value equality. For metrics where lower is better, the rate is `(base - candidate)/base`. For metrics where higher is better, it is `(candidate - base)/base`.

At the decision boundary the comparison uses `base ± base * minimum_improvement` rounded once to binary64 with a fused multiply-add. If the candidate value changed and exactly matches this boundary, the reported improvement equals the threshold. For example, both 100 to 95 and 1 to 0.95 count as exactly 5% for a 5% threshold. Otherwise, if rounding puts the computed rate on or across the threshold despite the candidate being strictly on one side of the boundary, the reported rate is the nearest binary64 value above or below the threshold on that side. For example, 1 to 0.49999999999999994 reports the value immediately above 0.5 for a 50% lower-is-better threshold. The interval and verdict use these same reported rates; no tolerance applies to neighboring measurements. Unchanged measurements give zero improvement. Missing, nonpositive or nonfinite measurements, and rates that overflow either before or after this correction, have no usable rate.

The interval uses the narrowest symmetric bounds from exact binomial order statistics that meet the frozen confidence. It assumes independent confirmation pairs from the same population. It covers the population median improvement and makes no assumption of normally distributed rates. The preflight check rejects pair counts that cannot provide finite bounds at the requested confidence.

When every required check passes, a lower interval bound strictly above the threshold yields `candidate`; an upper bound at or below it yields `no_gain`; a crossing interval yields `inconclusive`. Missing evidence is `unverified`, and incompatible conditions or output mismatch are `incomparable`. `adopted` remains false: this command supplies an evidence-based review recommendation and never changes code or deployment.

**Verification scope:** the saved handoff provides a local immutable-by-command preregistration artifact and rejects accidental edits using its content ID. Record it before collection and retain the original artifact. Local files are not a trusted timestamp service: a user who rewrites records and recomputes IDs can forge chronology. The command checks supplied output digests and measurement definitions, not their authenticity; it does not rerun the domain output checker or verify independence of samples. Shared budget transactions and server-side handoff updates are not implemented. QA replay is a separate `prof qa` command.

## Durable event replay

```sh
prof watch --input events.jsonl --after E81 --jsonl
prof watch --input events.jsonl --follow --jsonl
```

Each input line must be an event object with a unique nonempty string `id`. The first command emits existing events after the cursor and exits. `--follow` polls for append-only changes every 500 ms; stop with Ctrl-C. Unknown cursors, removed events or rewrites require resynchronization and fail explicitly. Empty lines are ignored. This reads an existing local log; it does not create a server event stream. Each output event is wrapped as `{"schema":1,"event":...}`.
