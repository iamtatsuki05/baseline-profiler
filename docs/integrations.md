# Explicit notifications and local metric exports

## Slack notifications

`prof notify` is a local CLI feature. The server never sends notifications automatically. It does not register targets or rules. A webhook environment name is resolved only on the machine running the CLI; it is not fetched from the workspace server. Provision the secret outside shell command history. The webhook URL is never stored in the delivery database or printed.

Create a deliberately small `notice.json`:

```json
{"alias":"API benchmark","change":"Verification pending","evidence":"Response parity has not been checked","next":"prof run list"}
```

All four fields are required. Unknown fields are rejected. The CLI does not extract raw arguments, profiles, source, input examples, or share tokens. Review the four strings yourself: arbitrary text can still contain confidential data. Slack notifications cannot be recalled by this tool.

```sh
prof notify preview --input notice.json --webhook-env PROF_SLACK_TEAM
prof notify send --input notice.json --webhook-env PROF_SLACK_TEAM \
  --request-id benchmark-01 --approve APPROVAL_FROM_PREVIEW --dry-run
# Only after reviewing both the text and the configured destination:
prof notify send --input notice.json --webhook-env PROF_SLACK_TEAM \
  --request-id benchmark-01 --approve APPROVAL_FROM_PREVIEW --allow-send
prof notify status --request-id benchmark-01
```

Preview returns the exact text and an approval digest binding that text and the environment variable name. A changed message or environment name requires another preview. The digest does not bind the secret value; changing that variable changes the destination, so manage the variable as trusted host configuration. Only HTTPS Slack Incoming Webhooks are accepted; redirects are disabled. Slack text markup, mention expansion, and link previews are disabled.

Preview and dry run perform no network requests, do not read the webhook secret, and do not write state. Real send requires `--allow-send` and the secret. Delivery state lives in `.prof/notifications.sqlite3`; use the same `--data-dir` for send and status and preserve it across retries. An ID is unique within that directory. The database stores only the ID, approval digest and state, not text or secrets.

A delivery is recorded as `unknown` before the request starts. Repeating the same ID and digest never sends again, including after a crash, timeout or rejected request; a different digest conflicts. A Slack `ok` response records `delivered`. Other HTTP responses record `rejected`; transport failures or unclear successful responses remain `unknown`. Unconfirmed delivery exits nonzero. There is no automatic retry, including for HTTP 429. Inspect Slack and respect its retry guidance before explicitly authorizing a new request ID. This prevents local duplicate attempts, not duplicate sends from separate state directories or different IDs. No end-to-end exactly-once guarantee is claimed.

## W&B and MLflow

`integrations/export_metrics.py` accepts a single Run JSON object and copies only explicitly selected numeric summary metrics. It never copies arguments, context, profile/source data, evidence, or the original name. Provide an export alias and project name explicitly. Each real export creates a new local run; re-running creates another run.

The standard-library dry run needs neither SDK nor credentials:

```sh
python3 integrations/export_metrics.py wandb --input run.json \
  --metric latency_ms --output-dir ./exports/wandb --name candidate --project demo --dry-run
```

Install only the SDK you choose in a virtual environment (`pip install wandb` or `pip install mlflow`). Removing `--dry-run` creates local output. W&B is forced to `mode='offline'` with code and Git collection disabled. MLflow uses an explicit local `file:` store, ignoring any ambient tracking-server URI. No account access, cloud upload, synchronization or automatic import back into Baseline Profiler is provided. A future manual W&B sync is a separate external action and may send SDK metadata in addition to these metrics.

```sh
python3 integrations/export_metrics.py mlflow --input run.json \
  --metric latency_ms --metric accuracy --output-dir ./exports/mlflow --name candidate --project demo
```

Tests use SDK doubles and never contact Slack, W&B or MLflow services:

```sh
python3 -m unittest discover -s integrations -p 'test_*.py'
cargo test notify::tests
```

Optional SDK installations and live service delivery are not part of the offline test suite.
