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

## W&B and MLflow

`integrations/export_metrics.py` accepts a single Run JSON object and copies only explicitly selected numeric summary metrics. It never copies arguments, context, profile/source data, evidence, or the original name. Provide an export alias and project name explicitly. Each real export creates a new local run. Re-running creates another run.

### Preview selected metrics

The standard-library dry run needs neither SDK nor credentials.

```sh
python3 integrations/export_metrics.py wandb --input run.json \
  --metric latency_ms --output-dir ./exports/wandb \
  --name candidate --project demo --dry-run
```

The result reports `mode: "dry_run"` and the selected metric names and values. It creates no output directory.

### Write a local export

Install your chosen SDK in a virtual environment with `pip install wandb` or `pip install mlflow`. Remove `--dry-run` to create local output.

- W&B uses `mode='offline'` with code and Git collection disabled.
- MLflow uses an explicit local `file:` store and ignores any ambient tracking-server URI.
- The script provides no account access, cloud upload, synchronization, or automatic import back into Baseline Profiler.

A later manual W&B sync is a separate external action. It may send SDK metadata in addition to the selected metrics.

```sh
python3 integrations/export_metrics.py mlflow --input run.json \
  --metric latency_ms --metric accuracy --output-dir ./exports/mlflow \
  --name candidate --project demo
```

## Offline checks

Tests use SDK doubles and never contact Slack, W&B, or MLflow services.

```sh
python3 -m unittest discover -s integrations -p 'test_*.py'
cargo test notify::tests
```

Optional SDK installations and live service delivery are not part of the offline test suite.
