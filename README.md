<p align="center">
  <a href="https://iamtatsuki05.github.io/baseline-profiler/"><img src="web/project/public/preview.png" alt="Baseline Profiler — select a call in a Python timeline to see its source line" width="100%"></a>
</p>

<h1 align="center">Baseline Profiler</h1>

<p align="center">
  <a href="https://iamtatsuki05.github.io/baseline-profiler/demo/"><strong>Try the demo</strong></a> ·
  <a href="https://iamtatsuki05.github.io/baseline-profiler/">Project</a> ·
  <a href="https://iamtatsuki05.github.io/baseline-profiler/docs/">Docs</a> ·
  <a href="https://iamtatsuki05.github.io/baseline-profiler/demo.mp4">Video</a> ·
  <a href="docs/release-notes.md">Release notes</a> ·
  <a href="README.ja.md">日本語</a>
</p>
<p align="center">
  <a href="https://github.com/iamtatsuki05/baseline-profiler/actions/workflows/ci.yml"><img src="https://github.com/iamtatsuki05/baseline-profiler/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
  <a href="pyproject.toml"><img src="https://img.shields.io/badge/Python-3.9%2B-246c54" alt="Python 3.9+"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-246c54" alt="MIT License"></a>
</p>

**Select a call, jump to its Python source, then compare the work across runs.** The browser and the Rust `prof` command read the same JSON recording. You can send an agent straight to an event ID without copying a screenshot or starting a cloud workspace.

**Working in Rust?** Run `prof cargo run --release` to [trace your project and compiled Rust dependencies](docs/rust.md) without editing code. For long runs, **Hotspots** counts completed calls across the entire recording. `--max-events` controls timeline detail. For task lifetimes and custom metrics, use the [Rust SDK](crates/baseline-profiler) from this checkout. It builds without Python or Bun. Both crates are awaiting publication.

### Try a recording

| Example | What to look for |
| --- | --- |
| [Batch job](https://iamtatsuki05.github.io/baseline-profiler/demo/) | Select `make_csv` and follow the highlighted call to its definition. |
| [Web API](https://iamtatsuki05.github.io/baseline-profiler/demo/?sample=api) | Choose **Scatter** and plot `args.compact` against `response_bytes`. The two runs return the same decoded records. |
| [Question answering](https://iamtatsuki05.github.io/baseline-profiler/demo/?sample=qa) | Restore the third window. The saved prediction changes to “Mira Chen” without rerunning the model. |
| [Rust tasks](https://iamtatsuki05.github.io/baseline-profiler/demo/?sample=rust) | Inspect nested futures, time inside and outside polls, and jump to the recorded source. |

The examples run in your browser. [Download the standalone viewer](https://iamtatsuki05.github.io/baseline-profiler/baseline-profiler.html) to inspect your own files offline. Save the HTML file, open it locally, then choose **Import**.

## Start locally

**0.1.0 is in preparation.** The package has not been published to PyPI. To build the CLI and its embedded viewer, use Make, Rust, Bun 1.5.0 and Python 3.9+ on macOS or Linux.

On Windows, [build the native CLI with PowerShell](docs/windows.md) or open a recording directly in the browser.

```sh
git clone https://github.com/iamtatsuki05/baseline-profiler
cd baseline-profiler
make build
export PATH="$PWD/target/release:$PATH"

prof --trace python --output run.json python/examples/report.py
prof view --input run.json
```

Open the private URL printed by `prof view`. Press Ctrl+C when finished. For a wheel containing both the CLI and Python SDK, see [Build a distribution](docs/releasing.md).

## Choose how much to record

```sh
prof python --no-source --output sample.json app.py
prof --trace python --include-dependencies --output trace.json app.py
```

Sampling records stack observations. It can miss long native calls that hold the Python interpreter lock. Tracing records Python call intervals and adds overhead. Compare speed with separate unprofiled runs. Source snapshots may contain sensitive code. See [capture boundaries](docs/capture.md) and [system measurements](docs/monitor.md).

To measure just one operation, use the Python SDK under `prof python` or from an installed wheel.

```python
from baseline_profiler import argument, metric, profile

@profile
def summarize(rows):
    metric("items", len(rows))
    return sum(rows)

argument("batch_size", 32)
print(summarize(range(32)))
```

## Investigate with an agent

```sh
prof hotspots --input run.json --limit 5 --json
prof calls --input run.json --json
prof explain --input run.json --event 3 --json
```

Use an ID from the current recording. [Inspect](docs/inspect.md) call sites, imported definitions and system series. [Compare](docs/agent.md) runs, save a handoff, check the remaining measurement budget and verify paired results before recommending a change.

## Run a private workspace

```sh
prof serve --data-dir .prof
```

Open [localhost](http://127.0.0.1:8787/) with the admin key stored in the workspace. Organize runs by project and group. Expiring share links include selected fields and omit source code and profiles. The default listener is loopback only. Read the [server guide](docs/cli-server.md) before enabling remote access.

[Integrations](docs/integrations.md) · [QA pilot results](research/qa/RESULTS.md) · [Architecture](docs/architecture.md) · [Contributing](CONTRIBUTING.md) · [MIT](LICENSE)
