<p align="center">
  <a href="https://iamtatsuki05.github.io/baseline-profiler/"><img src="web/project/public/preview.png" alt="Baseline Profiler — select a call in a Python timeline to see its source line" width="100%"></a>
</p>

<h1 align="center">Baseline Profiler</h1>

<p align="center">
  <a href="https://iamtatsuki05.github.io/baseline-profiler/demo/"><strong>Try the demo</strong></a> ·
  <a href="https://iamtatsuki05.github.io/baseline-profiler/">Project</a> ·
  <a href="https://iamtatsuki05.github.io/baseline-profiler/docs/">Docs</a> ·
  <a href="https://iamtatsuki05.github.io/baseline-profiler/#watch">Video</a> ·
  <a href="docs/release-notes.md">Release notes</a> ·
  <a href="README.ja.md">日本語</a>
</p>
<p align="center">
  <a href="https://github.com/iamtatsuki05/baseline-profiler/actions/workflows/ci.yml"><img src="https://github.com/iamtatsuki05/baseline-profiler/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
  <a href="pyproject.toml"><img src="https://img.shields.io/badge/Python-3.9%2B-246c54" alt="Python 3.9+"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-246c54" alt="MIT License"></a>
</p>

Record Python and Rust calls, find time-consuming work, and inspect its source. The browser and the `prof` command read the same JSON recording.

- To try the viewer, open the [batch demo](https://iamtatsuki05.github.io/baseline-profiler/demo/) and select `make_csv`.
- To record Python, follow the commands in [Start locally](#start-locally).
- For distributed or accelerator runs, [record torchrun workers](docs/capture.md#capture-torchrun-workers) or [monitor Apple MPS and Cloud TPU](docs/monitor.md#python-accelerator-metrics).
- For Rust, build the CLI and run `prof cargo run --release` in your project. See the [Rust guide](docs/rust.md) for toolchain requirements and the SDK.

## Try a recording

| Example | What to look for |
| --- | --- |
| [Batch job](https://iamtatsuki05.github.io/baseline-profiler/demo/) | Select `make_csv` and follow the highlighted call to its definition. |
| [Web API](https://iamtatsuki05.github.io/baseline-profiler/demo/?sample=api) | Choose **Scatter** and plot `args.compact` against `response_bytes`. The two runs return the same decoded records. |
| [Question answering](https://iamtatsuki05.github.io/baseline-profiler/demo/?sample=qa) | Choose `all_fixed` in **Run** and `synthetic-late` in **Question**, then press **3** under **KEEP THE FIRST**. The saved prediction changes to "Mira Chen" without rerunning the model. |
| [Answer reversals](https://iamtatsuki05.github.io/baseline-profiler/demo/?sample=reversal) | Press **Replay**. Only the middle step is correct. Switch between the year and span examples. [Data credits](web/project/demo/squad/README.md) |
| [Rust tasks](https://iamtatsuki05.github.io/baseline-profiler/demo/?sample=rust) | Inspect nested futures, time inside and outside polls, and jump to the recorded source. |

The examples run in your browser. [Download the standalone viewer](https://iamtatsuki05.github.io/baseline-profiler/baseline-profiler.html) to inspect your own files offline. Save the HTML file, open it locally, then select **Import** to replace the bundled example with your recordings.

## Start locally

**0.1.0 is in preparation.** The Python package and Rust crates have not been published. To build the CLI and its embedded viewer, use Make, Rust, Bun 1.5.0 and Python 3.9+ on macOS or Linux.

On Windows, [build the native CLI with PowerShell](docs/windows.md) or open a recording directly in the browser.

```sh
git clone https://github.com/iamtatsuki05/baseline-profiler
cd baseline-profiler
make build
export PATH="$PWD/target/release:$PATH"

prof --trace python --output run.json python/examples/report.py
prof view --input run.json
```

Open the private URL printed by `prof view`. In **Profile**, select `make_csv` in **Calls** to inspect its recorded source. Press `Ctrl+C` when finished.

The recorder refuses to overwrite `run.json`. Use a new output filename for each capture. See the [quick start](docs/quickstart.md) for more steps or [Build a distribution](docs/releasing.md) for a wheel containing the CLI and Python SDK.

## Profile a Python command

Put `--` before the command you normally run. Use the same environment and
arguments as an unprofiled run.

```sh
prof run --output tests.json -- pytest tests/
prof --trace run --output api.json -- uvicorn app:app --workers 2
prof run --output batch.json -- uv run batch.py
```

Stop a server gracefully so its workers can save. Open the recording with
`prof view --input api.json` and select each process in **Run** under **Profile**.
Each recording has its own clock. Isolated interpreters and detached or forcibly
stopped workers can escape capture. See [Python commands and workers](docs/capture.md#capture-a-python-command)
for subprocess coverage, source privacy and output options.
See [performance measurements](docs/performance.md) for tracing costs and
tests with concurrent workers and multiple GPUs.

## Choose how much to record

```sh
prof python --no-source --output sample.json app.py
prof hotspots --input sample.json --json
prof --trace python --include-dependencies --output trace.json app.py
prof view --input trace.json
```

- **Sample** to find frequently observed frames, then **trace** a repeat run to inspect call intervals and source. Sample counts are not call counts or measured function durations. Long native calls holding the Python interpreter lock can go unobserved.
- **Trace** for Python call intervals. Use unprofiled runs to compare speed.
- **Mark one operation** with the Python SDK. Run the example below under `prof python` or with an installed wheel.

Source snapshots can contain sensitive code. Use `--no-source` to omit them. See [capture boundaries](docs/capture.md) and [system measurements](docs/monitor.md).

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
# Replace 3 with an event ID returned by prof calls.
prof explain --input run.json --event 3 --json
```

[Inspect](docs/inspect.md) call sites, imported definitions and system metrics. To [compare runs](docs/agent.md), save a handoff, check the required run count and verify paired measurements.

[Log training loss and function timings together](docs/integrations.md#profile-training-steps) with `baseline_profiler.wandb.StepProfile` and one `run.log()` call per step in your existing W&B run.

[Export selected metrics to W&B](docs/integrations.md#export-selected-metrics) with `prof export wandb --dry-run`. Preview summaries and time series before creating an offline run.

## Run a private workspace

```sh
prof serve --data-dir .prof
```

Sign in to [localhost](http://127.0.0.1:8787/) with the workspace admin key. Organize runs by project and group. The server listens on loopback. Read the [server guide](docs/cli-server.md) before enabling remote access.

Expiring links expose selected fields. They exclude profiles and source code. Anyone with the link can read the snapshot until it expires or you revoke it.

[Integrations](docs/integrations.md) · [QA results](research/qa/RESULTS.md) · [Architecture](docs/architecture.md) · [Contributing](CONTRIBUTING.md) · [MIT](LICENSE)
