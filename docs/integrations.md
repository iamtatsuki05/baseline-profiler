# Explicit notifications and local metric exports

## Slack notifications

`prof notify` runs locally. The server never sends notifications automatically or registers targets or rules.

Set the webhook environment variable on the machine running the CLI. Keep the secret out of shell history. The CLI keeps the URL out of its output and delivery database.

### Prepare the message

Create `notice.json` with only the text you intend to send.

```json
{"alias":"API benchmark","change":"Verification pending","evidence":"Response parity has not been checked","next":"prof run list"}
```

All four fields are required. Unknown fields are rejected. The CLI does not extract raw arguments, profiles, source, input examples, or share tokens. Review the four strings for confidential data. Slack notifications cannot be recalled by this tool.

### Preview and approve

Preview the text, then copy the returned approval digest into the dry-run command.

```sh
prof notify preview --input notice.json --webhook-env PROF_SLACK_TEAM
prof notify send --input notice.json --webhook-env PROF_SLACK_TEAM \
  --request-id benchmark-01 --approve APPROVAL_FROM_PREVIEW --dry-run
```

Review both the text and the configured destination before sending. `--allow-send` makes the external request.

```sh
prof notify send --input notice.json --webhook-env PROF_SLACK_TEAM \
  --request-id benchmark-01 --approve APPROVAL_FROM_PREVIEW --allow-send
prof notify status --request-id benchmark-01
```

Preview returns the exact text and an approval digest.

- The digest binds the text and environment variable name. Changing either requires another preview.
- It does not bind the secret value. Changing the variable changes the destination, so treat it as trusted host configuration.
- Only HTTPS Slack Incoming Webhooks are accepted. Redirects, Slack text markup, mention expansion, and link previews are disabled.

Preview and dry run make no network requests, read no webhook secret, and write no state. Real send requires `--allow-send` and the secret.

Delivery state lives in `.prof/notifications.sqlite3`. Use the same `--data-dir` for send and status, and preserve it across retries. IDs are unique within that directory. The database stores only the ID, approval digest and state. Message text and secrets stay out of it.

### Check delivery state

A delivery is recorded as `unknown` before the request starts. Repeating the same ID and digest never sends again, including after a crash, timeout or rejected request. A different digest conflicts.

| State | Meaning |
| --- | --- |
| `delivered` | Slack returned a successful response with `ok`. |
| `rejected` | Slack returned an unsuccessful HTTP response. |
| `unknown` | The request is pending, a transport failure occurred, or a successful response was unclear. |

Unconfirmed delivery exits nonzero. There is no automatic retry, including for HTTP 429.

Before authorizing a new request ID, inspect Slack and follow its retry guidance. Duplicate prevention applies only within one state directory and request ID. Separate directories or IDs can send duplicates. Delivery has no end-to-end exactly-once guarantee.

## Export selected metrics

To use Weights & Biases (W&B), select a Run JSON file, a project and a new run name. The CLI creates a local
offline run. The original recording stays on your machine.

### Preview a selection

Run this example from the checkout with `prof` on your path. The dry run needs
only Python. It does not create a directory or start the W&B SDK.

```sh
prof python --output example.json python/examples/workload.py
prof system --input example.json --json
prof export wandb --input example.json --name candidate --project demo \
  --metric score --series completed_batches application \
  --output-dir ./exports --dry-run --json
```

- Repeat `--metric KEY` for numeric summaries. Repeat `--series NAME DEVICE`
  for time series. Use either selector alone or combine them.
- Copy the exact name and device from `prof system`. For example, select
  `--series "CPU utilization" host` if the recording contains that series.
- Check the selected values, units, device labels, point counts and first and
  last timestamps. Missing or ambiguous selections fail before SDK startup.

### Create an offline run

Install `wandb` in a virtual environment and select its interpreter. The CLI
uses isolated Python mode and ignores user-site packages and `PYTHONPATH`.

```sh
prof export wandb --python .venv/bin/python --input example.json \
  --name candidate --project demo --metric score \
  --series completed_batches application --output-dir ./exports --json
```

The result includes the new run ID and directory. A second export creates
another run. Summary values appear in the first step and the run summary.
Time series use `elapsed_ns` as the horizontal axis. It measures time since
capture started. Separate steps preserve repeated observations with the same
timestamp. Compacted recordings export only retained points.

The CLI isolates local W&B settings, inherited `WANDB_*` variables and the
working directory. It excludes arguments, source code, unselected profile
data, evidence and the original run name. The SDK may still save runtime
metadata and local logs. Review the offline run before using
[wandb sync](https://docs.coreweave.com/products/wandb/ref/cli/wandb-sync) to upload it.

Use `prof export` without `wandb` for a [workspace export](cli-server.md).
Server filters and credentials do not apply to local metric exports.

### Append to an existing run

With the Python SDK installed, call `log_wandb` after the last training step
has been committed and before finishing your W&B run.

```python
from baseline_profiler.export import log_wandb

log_wandb(
    run, "example.json",
    metrics=["score"],
    series=[("completed_batches", "application")],
)
```

The helper writes under `profiler/`, advances the run's history and leaves
the run open. **An online run can send the selected data to W&B immediately.**
Use the offline CLI to inspect the selection first.

## Local MLflow and checkout commands

The checkout command `python3 integrations/export_metrics.py wandb` accepts
the same selection options. For local MLflow tracking, install `mlflow` in
the selected Python environment and choose summary metrics.

```sh
python3 integrations/export_metrics.py mlflow --input example.json \
  --metric score --metric wall_time_s --output-dir ./exports/mlflow \
  --name candidate --project demo
```

MLflow uses an explicit local `file:` store. It ignores the ambient
tracking-server URI. Add `--dry-run` to preview without installing the SDK.

## Offline checks

The [offline W&B checks](performance.md#device-readings) compared saved
values and timestamps with the original recordings. The following tests
use local fixtures or SDK doubles.

```sh
python3 -m unittest discover -s integrations -p 'test_*.py'
cargo test --test export_wandb
cargo test notify::tests
```
